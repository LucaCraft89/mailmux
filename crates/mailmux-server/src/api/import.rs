//! Adds mail from files (mbox, eml) to a folder of an account. The app takes
//! the file apart and hands in one message at a time, so a file can be any
//! size, and one that broke off can be handed in again: what is there already
//! is passed over.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::Json;
use bytes::Bytes;
use mailmux_core::{AccountId, Flags, MailProvider, ProviderError};
use mailmux_mime::ParsedMessage;
use mailmux_store::{accounts, messages};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

pub const MAX_BYTES: usize = super::parts::MAX_BODY;
/// A connection to the provider is kept this long for the next message.
const IDLE: Duration = Duration::from_secs(60);
/// By then a sync has brought in what was added.
const SYNCED: Duration = Duration::from_secs(600);
/// No provider takes longer for one message.
const UNDER_WAY: Duration = Duration::from_secs(900);
const REMEMBERED: Duration = Duration::from_secs(24 * 3600);

/// A provider, and when it was last used.
type Used = (Instant, Arc<dyn MailProvider>);

#[derive(Default)]
pub struct Imports {
    providers: Mutex<HashMap<AccountId, Used>>,
    /// What was handed in, and whether the provider took it.
    messages: Mutex<HashMap<(AccountId, String), (Instant, bool)>>,
}

/// The provider may change a message a little: not its hash.
fn key(p: &ParsedMessage) -> String {
    p.message_id.clone().unwrap_or_else(|| {
        let from = p.from.as_ref().map(|f| f.address.to_lowercase()).unwrap_or_default();
        format!("{from}\n{}\n{:?}", p.subject.as_deref().unwrap_or(""), p.date)
    })
}

impl Imports {
    /// The message comes from a file: it is no new mail.
    pub fn has(&self, account: AccountId, p: &ParsedMessage) -> bool {
        let all = self.messages.lock().unwrap();
        !all.is_empty() && all.contains_key(&(account, key(p)))
    }

    /// False when it was added a moment ago. Refused while it is being added:
    /// the app asks again when it gets no answer.
    fn begin(&self, account: AccountId, p: &ParsedMessage) -> ApiResult<bool> {
        let mut all = self.messages.lock().unwrap();
        // Now and then, as it walks through all of them.
        if all.len() % 1000 == 999 {
            all.retain(|_, (at, _)| at.elapsed() < REMEMBERED);
        }
        let k = (account, key(p));
        match all.get(&k) {
            Some((at, true)) if at.elapsed() < SYNCED => return Ok(false),
            Some((at, false)) if at.elapsed() < UNDER_WAY => return Err(ApiError::TooManyRequests),
            _ => {}
        }
        all.insert(k, (Instant::now(), false));
        Ok(true)
    }

    fn failed(&self, account: AccountId, p: &ParsedMessage) {
        self.messages.lock().unwrap().remove(&(account, key(p)));
    }

    fn added(&self, account: AccountId, p: &ParsedMessage) {
        self.messages.lock().unwrap().insert((account, key(p)), (Instant::now(), true));
    }

    fn provider(&self, account: AccountId) -> Option<Arc<dyn MailProvider>> {
        let mut all = self.providers.lock().unwrap();
        let e = all.get_mut(&account)?;
        e.0 = Instant::now();
        Some(e.1.clone())
    }
}

/// Keeps it for the next message, and closes it when none comes.
fn keep(st: &AppState, account: AccountId, p: Arc<dyn MailProvider>) {
    st.imports.providers.lock().unwrap().insert(account, (Instant::now(), p));
    let st = st.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(IDLE).await;
            let mut all = st.imports.providers.lock().unwrap();
            if all.get(&account).is_none_or(|e| e.0.elapsed() >= IDLE) {
                all.remove(&account);
                return;
            }
        }
    });
}

#[derive(Deserialize)]
pub struct Target {
    mailbox_id: Uuid,
}

/// `POST /accounts/{id}/import?mailbox_id=…` with one message as the body: an
/// eml file, or a message of an mbox file with its `From ` line.
pub async fn add(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Query(to): Query<Target>,
    body: Bytes,
) -> ApiResult<Json<serde_json::Value>> {
    let account = AccountId(id);
    let done = |result: &str| Ok(Json(json!({ "result": result })));
    let read = tokio::task::spawn_blocking(move || {
        let e = entry(&body)?;
        let p = mailmux_mime::parse(&e.raw);
        Some((e, p))
    });
    let Some((e, parsed)) = read.await.map_err(anyhow::Error::from)? else { return done("deleted") };
    if parsed.from.is_none() && parsed.message_id.is_none() && parsed.date.is_none() {
        return Err(ApiError::BadRequest("not_mail".into()));
    }
    let mut tx = st.store.user_tx(user.id).await?;
    let acc = accounts::get_account(&mut tx, account).await?;
    let folder = accounts::list_mailboxes(&mut tx, Some(account)).await?.into_iter().find(|b| b.id.0 == to.mailbox_id && b.selectable);
    let folder = folder.ok_or(ApiError::NotFound)?;
    let there = messages::in_account(&mut tx, account, parsed.message_id.as_deref(), &mailmux_store::blob::hash_raw(&e.raw).0).await?;
    tx.commit().await?;
    if there || !st.imports.begin(account, &parsed)? {
        return done("present");
    }
    // To its end also when the app stops waiting, or it would not be known
    // whether the message is there.
    let run = tokio::spawn(async move {
        let r = hand_over(&st, &acc, &folder.remote_id, &e, &parsed).await;
        match &r {
            Ok(()) => st.imports.added(account, &parsed),
            Err(_) => st.imports.failed(account, &parsed),
        }
        r
    });
    run.await.map_err(anyhow::Error::from)??;
    done("added")
}

/// A connection of its own, so that it does not wait for a sync.
pub async fn provider(st: &AppState, acc: &accounts::Account) -> ApiResult<Arc<dyn MailProvider>> {
    if let Some(p) = st.imports.provider(acc.id) {
        return Ok(p);
    }
    let p = crate::sync::provider_for(st, acc).await?;
    keep(st, acc.id, p.clone());
    Ok(p)
}

async fn hand_over(st: &AppState, acc: &accounts::Account, folder: &str, e: &Entry, parsed: &ParsedMessage) -> ApiResult<()> {
    let provider = provider(st, acc).await?;
    match provider.import(folder, &e.raw, &e.flags, parsed.date).await {
        Ok(()) => Ok(()),
        // This message will not go; the next one may.
        Err(ProviderError::Permanent(m)) => Err(ApiError::BadRequest(format!("refused: {m}"))),
        Err(ProviderError::Unsupported(_)) => Err(ApiError::BadRequest("import_unsupported".into())),
        Err(e) => {
            st.imports.providers.lock().unwrap().remove(&acc.id);
            Err(ApiError::Upstream(e.to_string()))
        }
    }
}

struct Entry {
    raw: Vec<u8>,
    flags: Flags,
}

/// Takes a message out of its mbox form, with the state other programs keep
/// in headers. None for one that Thunderbird has only marked as deleted.
fn entry(body: &[u8]) -> Option<Entry> {
    let mut lines = body.split_inclusive(|c| *c == b'\n').map(|l| l.strip_suffix(b"\n").map_or(l, |l| l.strip_suffix(b"\r").unwrap_or(l))).peekable();
    let mbox = lines.next_if(|l| l.starts_with(b"From ")).is_some();
    let mut raw = Vec::with_capacity(body.len() + body.len() / 40);
    // Old mail counts as read unless the file says otherwise.
    let mut flags = Flags { seen: true, ..Default::default() };
    let (mut head, mut skipping) = (true, false);
    let mut labels: Option<String> = None;
    while let Some(line) = lines.next() {
        // The empty line between two messages.
        if mbox && line.is_empty() && lines.peek().is_none() && !head {
            break;
        }
        head &= !line.is_empty();
        if mbox && head {
            if line.starts_with(b" ") || line.starts_with(b"\t") {
                if skipping {
                    if let Some(l) = &mut labels {
                        l.push_str(&String::from_utf8_lossy(line));
                    }
                    continue;
                }
            } else {
                let text = String::from_utf8_lossy(&line[..line.len().min(2000)]);
                let (name, value) = text.split_once(':').unwrap_or((&text, ""));
                let value = value.trim();
                skipping = true;
                match name.to_ascii_lowercase().as_str() {
                    "status" => flags.seen = value.contains('R'),
                    "x-status" => {
                        flags.answered = value.contains('A');
                        flags.flagged = value.contains('F');
                    }
                    "x-mozilla-status" => {
                        let bits = u32::from_str_radix(value, 16).unwrap_or(1);
                        if bits & 8 != 0 {
                            return None;
                        }
                        (flags.seen, flags.answered, flags.flagged) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
                    }
                    "x-gmail-labels" => labels = Some(value.to_string()),
                    "x-mozilla-status2" | "x-mozilla-keys" | "x-keywords" | "x-uid" | "x-imapbase" => {}
                    _ => skipping = false,
                }
                if skipping {
                    continue;
                }
            }
        }
        let quoted = mbox && !head && line.iter().position(|c| *c != b'>').is_some_and(|i| i > 0 && line[i..].starts_with(b"From "));
        raw.extend_from_slice(if quoted { &line[1..] } else { line });
        raw.extend_from_slice(b"\r\n");
    }
    // Google Takeout, in the account's language. One label with an accent and
    // the whole list is encoded, as a subject would be.
    let labels = labels.map(|l| mailmux_mime::parse(format!("Subject: {l}\r\n\r\n").as_bytes()).subject.unwrap_or(l));
    for l in labels.unwrap_or_default().split(',').map(str::trim) {
        match l {
            "Unread" | "Da leggere" | "Non lus" | "Ungelesen" | "No leídos" | "Não lidas" => flags.seen = false,
            "Starred" | "Speciali" | "Suivis" | "Markiert" | "Destacados" | "Com estrela" => flags.flagged = true,
            _ => {}
        }
    }
    Some(Entry { raw, flags })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(s: &str) -> (String, bool, bool, bool) {
        let e = entry(s.as_bytes()).unwrap();
        (String::from_utf8(e.raw).unwrap(), e.flags.seen, e.flags.flagged, e.flags.answered)
    }

    #[test]
    fn takes_messages_out_of_an_mbox_file() {
        // As the export writes them.
        let m = "From a@x Thu Dec 24 21:00:00 2026\nStatus: O\nX-Status: AF\nX-Gmail-Labels: =?UTF-8?B?eA==?=\n =?UTF-8?B?eA==?=\nSubject: x\n y\n\n>From here\n>>From there\n> From\n\n\n";
        assert_eq!(read(m), ("Subject: x\r\n y\r\n\r\nFrom here\r\n>From there\r\n> From\r\n\r\n".into(), false, true, true));
        // Thunderbird.
        assert_eq!(read("From - Thu\r\nX-Mozilla-Status: 0005\r\nX-Mozilla-Status2: 00\r\nSubject: x\r\n\r\ny\r\n\r\n"), ("Subject: x\r\n\r\ny\r\n".into(), true, true, false));
        assert!(entry(b"From - Thu\nX-Mozilla-Status: 0009\nSubject: x\n\ny\n").is_none());
        // Google Takeout.
        assert_eq!(read("From 1@xxx Thu\nX-Gmail-Labels: Inbox,Unread\nSubject: x\n\ny\n"), ("Subject: x\r\n\r\ny\r\n".into(), false, false, false));
        let m = "From 1@xxx Thu\nX-Gmail-Labels: =?UTF-8?Q?Posta_in_arrivo,Speciali,Novit=C3=A0,Da_legg?=\n =?UTF-8?Q?ere?=\nSubject: x\n\ny\n";
        assert_eq!(read(m), ("Subject: x\r\n\r\ny\r\n".into(), false, true, false));
    }

    #[test]
    fn leaves_a_single_message_as_it_is() {
        assert_eq!(read("Status: O\nSubject: x\n\n>From me\n\n"), ("Status: O\r\nSubject: x\r\n\r\n>From me\r\n\r\n".into(), true, false, false));
    }

    #[test]
    fn remembers_what_was_added() {
        let (i, a) = (Imports::default(), AccountId(Uuid::nil()));
        let p = mailmux_mime::parse(b"From: a@x.example\r\nSubject: x\r\n\r\ny");
        assert!(!i.has(a, &p));
        assert!(i.begin(a, &p).unwrap() && i.has(a, &p));
        assert!(matches!(i.begin(a, &p), Err(ApiError::TooManyRequests)));
        i.failed(a, &p);
        assert!(i.begin(a, &p).unwrap());
        i.added(a, &p);
        assert!(!i.begin(a, &p).unwrap());
        assert!(!i.has(a, &mailmux_mime::parse(b"From: a@x.example\r\nSubject: z\r\n\r\ny")));
    }
}
