//! Mail as one mbox file, which most mail programs read.
//!
//! It can be gigabytes, so the browser downloads it by itself. As it cannot
//! send the session's token along, it gets an address that is good for a few
//! minutes and for this one file.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderName};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use mailmux_core::{AccountId, MailboxId, MessageId, UserId};
use mailmux_store::accounts;
use mailmux_store::messages::{self, MessageRow};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::{mpsc, Semaphore};
use uuid::Uuid;

use super::auth::{new_token, AuthUser};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

/// Long enough for a download manager that asks twice.
const LIFETIME: Duration = Duration::from_secs(300);
const MAX_WAITING: usize = 1000;
/// Files written at the same time, on the whole server.
static TURNS: Semaphore = Semaphore::const_new(3);
/// After so many messages the provider could not give again either, the rest
/// is not asked for: each may take a minute.
const MAX_LOST: usize = 20;

#[derive(Clone)]
struct Export {
    user: UserId,
    account: AccountId,
    mailbox: Option<MailboxId>,
    name: String,
}

#[derive(Default)]
pub struct Exports(Mutex<HashMap<String, (Instant, Export)>>);

impl Exports {
    fn put(&self, e: Export) -> ApiResult<String> {
        let mut map = self.0.lock().unwrap();
        map.retain(|_, (at, _)| at.elapsed() < LIFETIME);
        if map.len() >= MAX_WAITING {
            return Err(ApiError::TooManyRequests);
        }
        let ticket = new_token();
        map.insert(ticket.clone(), (Instant::now(), e));
        Ok(ticket)
    }

    fn get(&self, ticket: &str) -> Option<Export> {
        let map = self.0.lock().unwrap();
        map.get(ticket).filter(|(at, _)| at.elapsed() < LIFETIME).map(|(_, e)| e.clone())
    }
}

#[derive(Deserialize)]
pub struct ExportReq {
    /// One folder; all mail of the account without it.
    mailbox_id: Option<Uuid>,
}

#[derive(Serialize)]
pub struct Ready {
    ticket: String,
    messages: usize,
}

pub async fn start(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(req): Json<ExportReq>) -> ApiResult<Json<Ready>> {
    let account = AccountId(id);
    let mut tx = st.store.user_tx(user.id).await?;
    let mut name = accounts::get_account(&mut tx, account).await?.email;
    if let Some(m) = req.mailbox_id {
        let m = accounts::list_mailboxes(&mut tx, Some(account)).await?.into_iter().find(|b| b.id.0 == m).ok_or(ApiError::NotFound)?;
        name += &format!(" {}", m.name);
    }
    let mailbox = req.mailbox_id.map(MailboxId);
    let messages = messages::to_export(&mut tx, account, mailbox).await?.len();
    tx.commit().await?;
    let ticket = st.exports.put(Export { user: user.id, account, mailbox, name: file_name(&name) })?;
    st.store.audit(Some(user.id), "user", "mail.export", json!({ "account_id": id, "messages": messages }), None).await?;
    Ok(Json(Ready { ticket, messages }))
}

pub async fn download(State(st): State<AppState>, Path(ticket): Path<String>) -> ApiResult<Response> {
    let e = st.exports.get(&ticket).ok_or(ApiError::NotFound)?;
    let turn = TURNS.try_acquire().map_err(|_| ApiError::TooManyRequests)?;
    let headers = [
        (header::CONTENT_TYPE, "application/mbox".to_string()),
        (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{}.mbox\"", e.name)),
        (header::CACHE_CONTROL, "no-store".to_string()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        (HeaderName::from_static("x-accel-buffering"), "no".to_string()),
    ];
    let mut tx = st.store.user_tx(e.user).await?;
    let ids = messages::to_export(&mut tx, e.account, e.mailbox).await?;
    tx.commit().await?;
    let (out, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(2);
    tokio::spawn(async move {
        let _turn = turn;
        if let Err(err) = write(&st, e.user, ids, &out).await {
            tracing::warn!(error = ?err, "an export of mail broke off");
            // The download must fail, not look complete.
            let _ = out.send(Err(std::io::Error::other("broke off"))).await;
        }
    });
    Ok((headers, Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(rx))).into_response())
}

/// Stops when nobody takes the messages any more.
async fn write(st: &AppState, user: UserId, ids: Vec<(MessageId, Vec<String>)>, out: &mpsc::Sender<Result<Bytes, std::io::Error>>) -> ApiResult<()> {
    let mut lost: Vec<String> = Vec::new();
    for (id, folders) in ids {
        let mut tx = st.store.user_tx(user).await?;
        let row = match messages::get_message(&mut tx, id).await {
            // Deleted since.
            Err(mailmux_store::StoreError::NotFound) => continue,
            r => r?,
        };
        tx.commit().await?;
        let mut row = row;
        let raw = match lost.len() < MAX_LOST {
            true => match crate::refetch::raw(st, user, &mut row).await {
                Ok(raw) => Some(raw),
                Err(ApiError::Upstream(_)) => None,
                Err(e) => return Err(e),
            },
            false => crate::refetch::stored(st, user, &row.blob_hash).await?,
        };
        let Some(raw) = raw else {
            lost.push(format!("{} | {} | {}", row.date.map(|d| d.to_rfc3339()).unwrap_or_default(), row.from_addr, row.subject));
            continue;
        };
        if out.send(Ok(entry(&row, &folders, &raw).into())).await.is_err() {
            return Ok(());
        }
    }
    if !lost.is_empty() {
        let _ = out.send(Ok(missing(&lost).into())).await;
    }
    Ok(())
}

fn file_name(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || "@.-_ ".contains(c) { c } else { '_' }).take(100).collect();
    s.trim_matches(['.', ' ']).to_string()
}

/// The line that begins each message.
fn first_line(from: &str, date: Option<DateTime<Utc>>) -> String {
    let from = if !from.is_empty() && from.bytes().all(|b| b.is_ascii_graphic()) { from } else { "MAILER-DAEMON" };
    format!("From {from} {}\n", date.unwrap_or_default().format("%a %b %e %H:%M:%S %Y"))
}

/// A header's text with only ASCII, on lines that are not too long.
fn encoded(s: &str) -> String {
    if s.len() < 900 && s.bytes().all(|b| (b' '..=b'~').contains(&b)) {
        return s.to_string();
    }
    let mut words = Vec::new();
    let mut part = String::new();
    for c in s.chars().chain(['\0']) {
        if c == '\0' || part.len() + c.len_utf8() > 42 {
            words.push(format!("=?UTF-8?B?{}?=", base64::engine::general_purpose::STANDARD.encode(&part)));
            part.clear();
        }
        part.push(c);
    }
    words.join("\n ")
}

/// A message as it stands in the file (the "mboxrd" kind), with its state and
/// folders in the headers other programs use for them.
fn entry(m: &MessageRow, folders: &[String], raw: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(raw.len() + raw.len() / 50 + 300);
    b.extend_from_slice(first_line(&m.from_addr, m.date).as_bytes());
    b.extend_from_slice(if m.is_seen { b"Status: RO\n" } else { b"Status: O\n" });
    let marks: String = [(m.is_answered, 'A'), (m.is_flagged, 'F'), (m.is_draft, 'T')].iter().filter(|f| f.0).map(|f| f.1).collect();
    if !marks.is_empty() {
        b.extend_from_slice(format!("X-Status: {marks}\n").as_bytes());
    }
    if !folders.is_empty() {
        b.extend_from_slice(format!("X-Gmail-Labels: {}\n", encoded(&folders.join(","))).as_bytes());
    }
    for line in raw.split_inclusive(|c| *c == b'\n') {
        let line = line.strip_suffix(b"\n").map_or(line, |l| l.strip_suffix(b"\r").unwrap_or(l));
        let quoted = line.iter().position(|c| *c != b'>').is_some_and(|i| line[i..].starts_with(b"From "));
        if quoted {
            b.push(b'>');
        }
        b.extend_from_slice(line);
        b.push(b'\n');
    }
    b.push(b'\n');
    b
}

/// Tells in the file itself what is not in it.
fn missing(lost: &[String]) -> Vec<u8> {
    let now = Utc::now();
    let mut b = first_line("", Some(now));
    b += &format!(
        "From: Mailmux <mailmux@localhost>\nDate: {}\nSubject: {} messages are missing from this export\nMIME-Version: 1.0\n\
         Content-Type: text/plain; charset=utf-8\nContent-Transfer-Encoding: base64\n\n",
        now.to_rfc2822(),
        lost.len()
    );
    let list: String = lost.iter().map(|l| l.replace(['\r', '\n'], " ") + "\r\n").collect();
    let text = format!("Their files are missing or damaged on the server, and the mail provider did not give them again:\r\n\r\n{list}");
    for l in base64::engine::general_purpose::STANDARD.encode(text).as_bytes().chunks(76) {
        b += std::str::from_utf8(l).unwrap_or_default();
        b.push('\n');
    }
    b.push('\n');
    b.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_that_look_like_a_new_message_are_marked() {
        let m = MessageRow {
            id: MessageId(Uuid::nil()),
            account_id: AccountId(Uuid::nil()),
            thread_id: None,
            blob_hash: mailmux_core::BlobHash(String::new()),
            message_id_hdr: None,
            subject: String::new(),
            from_addr: "a@x.example".into(),
            from_name: String::new(),
            to_addrs: vec![],
            cc_addrs: vec![],
            date: DateTime::from_timestamp(1_798_000_000, 0),
            snippet: String::new(),
            has_attachments: false,
            attachment_names: vec![],
            is_seen: true,
            is_flagged: true,
            is_answered: false,
            is_draft: false,
            mailboxes: vec![],
        };
        let raw = b"Subject: x\r\n\r\nFrom here\r\n>From there\r\nFromage\r\n> From\r\nend";
        let got = String::from_utf8(entry(&m, &["INBOX".into(), "Città\r\nBcc: x".into()], raw)).unwrap();
        let (head, body) = got.split_once("Subject: x\n").unwrap();
        assert!(head.starts_with("From a@x.example Wed Dec 23 "), "{head}");
        assert!(head.contains("\nStatus: RO\nX-Status: F\nX-Gmail-Labels: =?UTF-8?B?"), "{head}");
        assert!(!head.contains("Bcc"));
        assert_eq!(body, "\n>From here\n>>From there\nFromage\n> From\nend\n\n");
        assert!(first_line("a b\nc", None).starts_with("From MAILER-DAEMON "));
        let long = encoded(&"è, ".repeat(200));
        assert!(long.lines().all(|l| l.len() < 80));
    }

    #[test]
    fn what_is_missing_is_told_in_a_message() {
        let b = missing(&["2026-12-24 | a@x.example | Città\r\nx".into(), "two".into()]);
        let start = b.iter().position(|c| *c == b'\n').unwrap() + 1;
        assert!(b.starts_with(b"From MAILER-DAEMON "));
        let p = mailmux_mime::parse(&b[start..]);
        assert_eq!(p.subject.as_deref(), Some("2 messages are missing from this export"));
        assert!(p.text_body.contains("Città  x") && p.text_body.contains("two"), "{}", p.text_body);
    }

    #[test]
    fn names_make_safe_files() {
        assert_eq!(file_name("me@x.example Posta/\"inviata\"\r\n"), "me@x.example Posta__inviata___");
        assert_eq!(file_name("../.."), "_");
    }

    #[test]
    fn tickets_are_for_one_export() {
        let all = Exports::default();
        let e = |n: &str| Export { user: UserId(Uuid::nil()), account: AccountId(Uuid::nil()), mailbox: None, name: n.into() };
        let (a, b) = (all.put(e("a")).unwrap(), all.put(e("b")).unwrap());
        assert_eq!(all.get(&a).unwrap().name, "a");
        assert_eq!(all.get(&b).unwrap().name, "b");
        assert!(all.get("x").is_none());
        all.0.lock().unwrap().get_mut(&a).unwrap().0 = Instant::now() - LIFETIME;
        assert!(all.get(&a).is_none());
    }
}
