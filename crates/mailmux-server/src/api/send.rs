//! Sending: build the MIME message server-side and submit it through the
//! account that owns the identity, so the provider keeps its Sent copy.

use axum::extract::State;
use axum::Json;
use chrono::{DateTime, Utc};
use mail_builder::headers::address::Address;
use mail_builder::headers::content_type::ContentType;
use mail_builder::mime::MimePart;
use mail_builder::MessageBuilder;

use crate::api::uploads::{AttachmentRef, OutFile};
use mailmux_core::{AccountId, Envelope, MessageId, OutgoingFile, ProviderError};
use mailmux_store::{accounts, messages, outbox, tracking};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

#[derive(Clone, Serialize, Deserialize)]
pub struct SendRequest {
    pub(crate) account_id: Uuid,
    /// One of the account's `aliases`; its main address when missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) from: Option<String>,
    #[serde(default)]
    pub(crate) to: Vec<String>,
    #[serde(default)]
    pub(crate) cc: Vec<String>,
    #[serde(default)]
    pub(crate) bcc: Vec<String>,
    #[serde(default)]
    pub(crate) subject: String,
    #[serde(default)]
    pub(crate) text: String,
    pub(crate) html: Option<String>,
    pub(crate) in_reply_to_message: Option<Uuid>,
    /// What the answered message is called in mail headers, and what it
    /// refers to: a queued answer may outlive it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) answers: Option<(String, Vec<String>)>,
    /// Uploaded files: attachments, and inline images the HTML refers to
    /// as `cid:{upload_id}@mailmux`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) attachments: Vec<AttachmentRef>,
    /// The client's editing format, handed back when a queued message is
    /// taken back for editing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) format: Option<String>,
    /// What the user typed in that format (Markdown or HTML source); `text`
    /// and `html` are what gets sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) source: Option<String>,
    /// Bring the message up again if nobody has answered this many days
    /// after it was sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) remind_days: Option<u16>,
    /// Ask the recipients to confirm that they read it (RFC 8098).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) ask_receipt: bool,
    /// Put a picture in that shows when it is opened (`api::tracking`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) track_opens: bool,
    /// The draft in the account's Drafts that this was continued from: it
    /// goes to Trash once this is sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) draft_of: Option<Uuid>,
    /// Encrypt with OpenPGP to all recipients, and sign.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) encrypt: bool,
}

/// When to send: now (neither set), after `delay_secs` ("undo send"), or at
/// `send_at` (scheduled).
#[derive(Default, Deserialize)]
pub struct SendTiming {
    pub(crate) send_at: Option<DateTime<Utc>>,
    pub(crate) delay_secs: Option<u32>,
    /// The client's own id for this message. Asking again with the same id
    /// (no answer came the first time) does not send it twice.
    pub(crate) client_id: Option<Uuid>,
    /// Earlier versions of this message that got no answer either: if one of
    /// them did arrive, this one is refused (409 `already_sent`).
    #[serde(default)]
    pub(crate) replaces: Vec<Uuid>,
}

/// Longest "undo send" window.
pub const MAX_DELAY_SECS: u32 = 120;

impl SendTiming {
    /// `None` for an immediate send.
    pub(crate) fn resolve(&self, now: DateTime<Utc>) -> ApiResult<Option<DateTime<Utc>>> {
        match (self.send_at, self.delay_secs) {
            (Some(_), Some(_)) => Err(ApiError::BadRequest(
                "give send_at or delay_secs, not both".into(),
            )),
            (None, None) | (None, Some(0)) => Ok(None),
            (None, Some(d)) if d <= MAX_DELAY_SECS => {
                Ok(Some(now + chrono::Duration::seconds(d.into())))
            }
            (None, Some(_)) => Err(ApiError::BadRequest(format!(
                "delay_secs is at most {MAX_DELAY_SECS}"
            ))),
            (Some(at), None) if at < now - chrono::Duration::minutes(1) => {
                Err(ApiError::BadRequest("send_at is in the past".into()))
            }
            (Some(at), None) if at > now + chrono::Duration::days(366) => Err(
                ApiError::BadRequest("send_at is more than a year away".into()),
            ),
            (Some(at), None) => Ok(Some(at.max(now))),
        }
    }
}

#[derive(Deserialize)]
pub struct SendBody {
    #[serde(flatten)]
    req: SendRequest,
    #[serde(flatten)]
    timing: SendTiming,
}

pub(crate) fn valid_addr(a: &str) -> bool {
    let a = a.trim();
    let Some((local, domain)) = a.rsplit_once('@') else {
        return false;
    };
    !local.is_empty() && domain.contains('.') && !a.contains(['\r', '\n', '<', '>', ',', ' ', '"'])
}

/// `a@b.c` or `Name <a@b.c>` (name optionally quoted) as `(name, address)`.
pub(crate) fn parse_recipient(s: &str) -> Option<(Option<String>, String)> {
    let s = s.trim();
    let (name, addr) = match s.strip_suffix('>').and_then(|t| t.rsplit_once('<')) {
        Some((name, addr)) => {
            let name = name.trim().trim_matches('"').trim();
            (name, addr.trim())
        }
        None => ("", s),
    };
    if !valid_addr(addr) || name.contains(['\r', '\n', '<', '>', '"']) {
        return None;
    }
    Some(((!name.is_empty()).then(|| name.to_string()), in_ascii(addr)))
}

/// `a@bücher.example` as mail servers know it: `a@xn--bcher-kva.example`.
fn in_ascii(addr: &str) -> String {
    let named = addr.rsplit_once('@').filter(|(_, domain)| !domain.is_ascii());
    match named.and_then(|(local, domain)| Some((local, url::Host::parse(domain).ok()?))) {
        Some((local, domain)) => format!("{local}@{domain}"),
        None => addr.to_string(),
    }
}

fn header_list(list: &[String]) -> Vec<Address<'static>> {
    list.iter()
        .filter_map(|a| parse_recipient(a))
        .map(|(name, addr)| Address::new_address(name, addr))
        .collect()
}

/// Of a message that refers to another: a forward, as the app names them.
fn is_forward(subject: &str) -> bool {
    subject.split_once(':').is_some_and(|(p, _)| ["fwd", "fw"].contains(&p.trim().to_lowercase().as_str()))
}

/// Without the angle brackets, as the store keeps it.
fn new_message_id(from_addr: &str) -> String {
    let domain = from_addr.rsplit_once('@').map_or("mailmux.local", |(_, d)| d);
    format!("{}@{}", Uuid::now_v7().simple(), domain)
}

#[allow(clippy::too_many_arguments)]
fn build_message(
    id: &str,
    from_name: &str,
    from_addr: &str,
    req_to: &[String],
    req_cc: &[String],
    req_bcc: &[String],
    subject: &str,
    text: &str,
    html: Option<&str>,
    reply: Option<(String, Vec<String>)>,
    files: &[OutFile],
) -> Vec<u8> {
    let body = mime_body(text, html, files);
    build_with(id, from_name, from_addr, req_to, req_cc, req_bcc, subject, reply, body)
}

#[allow(clippy::too_many_arguments)]
fn build_with(
    id: &str,
    from_name: &str,
    from_addr: &str,
    req_to: &[String],
    req_cc: &[String],
    req_bcc: &[String],
    subject: &str,
    reply: Option<(String, Vec<String>)>,
    body: MimePart<'_>,
) -> Vec<u8> {
    // A line break would begin another header. Names and subjects can come
    // from the mail that is answered, on its own too.
    let (from_name, subject) = (&mailmux_mime::one_line(from_name), mailmux_mime::one_line(subject));
    let reply = reply.map(|(parent, refs)| (mailmux_mime::one_line(&parent), refs.iter().map(|r| mailmux_mime::one_line(r)).collect::<Vec<_>>()));
    let to = header_list(req_to);
    let cc = header_list(req_cc);
    let from = if from_name.is_empty() {
        Address::new_address(None::<String>, from_addr.to_string())
    } else {
        Address::new_address(Some(from_name.to_string()), from_addr.to_string())
    };
    let mut b = MessageBuilder::new()
        .from(from)
        .to(Address::new_list(to))
        .subject(subject)
        .message_id(id.to_string())
        .header(
            "User-Agent",
            mail_builder::headers::raw::Raw::new("Mailmux"),
        )
        .body(body);
    if !cc.is_empty() {
        b = b.cc(Address::new_list(cc));
    }
    // Bcc is written only for providers that read recipients from the
    // headers (and strip it); over SMTP it goes in the envelope alone.
    let bcc = header_list(req_bcc);
    if !bcc.is_empty() {
        b = b.bcc(Address::new_list(bcc));
    }
    if let Some((parent, mut refs)) = reply {
        refs.push(parent.clone());
        b = b.in_reply_to(parent).references(refs);
    }
    b.write_to_vec().unwrap_or_default()
}

/// A file as a part. A whole message must go as it is, never in base64 (RFC
/// 2046, 5.2.1): many programs would show the base64 as its text. One that
/// cannot pass as it is goes as any file; its name still ends in `.eml`.
fn attached_file(f: &OutFile) -> MimePart<'_> {
    let kind = f.content_type.as_str();
    let part = match kind.split('/').next().unwrap_or_default().to_ascii_lowercase().as_str() {
        "message" | "multipart" => match kind.eq_ignore_ascii_case("message/rfc822").then(|| seven_bit(&f.data)).flatten() {
            Some(text) => MimePart::new("message/rfc822", text).transfer_encoding("7bit"),
            None => MimePart::new("application/octet-stream", f.data.as_slice()),
        },
        _ => MimePart::new(kind, f.data.as_slice()),
    };
    part.attachment(f.filename.as_str())
}

/// `data` with CRLF line ends, if it can go through any server unencoded.
fn seven_bit(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 40);
    for line in data.split_inclusive(|b| *b == b'\n') {
        let (text, end) = match line.strip_suffix(b"\n") {
            Some(l) => (l.strip_suffix(b"\r").unwrap_or(l), &b"\r\n"[..]),
            None => (line, &b""[..]),
        };
        if text.len() > 998 || text.iter().any(|b| !b.is_ascii() || matches!(b, 0 | b'\r')) {
            return None;
        }
        out.extend_from_slice(text);
        out.extend_from_slice(end);
    }
    Some(out)
}

/// mixed[ alternative[ text, related[ html, inline images ] ], attachments ],
/// leaving out each layer that would hold a single part.
fn mime_body<'x>(text: &'x str, html: Option<&'x str>, files: &'x [OutFile]) -> MimePart<'x> {
    let text_part = MimePart::new("text/plain", text);
    let (inline, attached): (Vec<&OutFile>, Vec<&OutFile>) =
        files.iter().partition(|f| f.cid.is_some());
    let mut core = match html {
        Some(h) => {
            let html_part = MimePart::new("text/html", h);
            let html_part = if inline.is_empty() {
                html_part
            } else {
                let mut parts = vec![html_part];
                for f in &inline {
                    parts.push(
                        MimePart::new(f.content_type.as_str(), f.data.as_slice())
                            .inline()
                            .cid(f.cid.as_deref().unwrap_or_default()),
                    );
                }
                MimePart::new("multipart/related", parts)
            };
            MimePart::new("multipart/alternative", vec![text_part, html_part])
        }
        // No HTML to show them in: inline files go as attachments.
        None => text_part,
    };
    let mut rest: Vec<&OutFile> = attached;
    if html.is_none() {
        rest.extend(inline);
    }
    if !rest.is_empty() {
        let mut parts = vec![core];
        for f in rest {
            parts.push(attached_file(f));
        }
        core = MimePart::new("multipart/mixed", parts);
    }
    core
}

pub async fn send(
    State(st): State<AppState>,
    user: AuthUser,
    Json(body): Json<SendBody>,
) -> ApiResult<Json<serde_json::Value>> {
    send_or_queue(&st, user.id, &body.req, &body.timing)
        .await
        .map(Json)
}

/// The answer when the client's message was handed in before.
pub(crate) async fn already(st: &AppState, user_id: mailmux_core::UserId, timing: &SendTiming) -> ApiResult<Option<serde_json::Value>> {
    let Some(client) = timing.client_id else { return Ok(None) };
    let mut tx = st.store.user_tx(user_id).await?;
    let id = outbox::sent_as(&mut tx, &[client]).await?;
    let earlier = outbox::sent_as(&mut tx, &timing.replaces).await?;
    tx.commit().await?;
    match (id, earlier) {
        (Some(id), _) => Ok(Some(json!({ "ok": true, "outbox_id": id }))),
        (None, Some(_)) => Err(ApiError::Conflict("already_sent".into())),
        (None, None) => Ok(None),
    }
}

/// Sends now, or validates and queues in the outbox for later. A message with
/// a `client_id` always goes through the outbox, which sends it once.
pub(crate) async fn send_or_queue(
    st: &AppState,
    user_id: mailmux_core::UserId,
    req: &SendRequest,
    timing: &SendTiming,
) -> ApiResult<serde_json::Value> {
    if let Some(done) = already(st, user_id, timing).await? {
        return Ok(done);
    }
    if req.track_opens && (req.encrypt || !crate::api::tracking::available(&st.config)) {
        return Err(ApiError::BadRequest("track_opens needs a server others can reach, and a message that is not encrypted".into()));
    }
    let now = Utc::now();
    match timing.resolve(now)?.or(timing.client_id.map(|_| now)) {
        None => {
            send_mail(st, user_id, req).await?;
            Ok(json!({ "ok": true }))
        }
        Some(at) => {
            let rcpts = recipients(req)?;
            if req.encrypt {
                // Now, while the user is there to do something about it.
                let without = crate::openpgp::missing(st, user_id, &rcpts).await?;
                if !without.is_empty() {
                    return Err(ApiError::BadRequest(format!("pgp_no_key: {}", without.join(", "))));
                }
            }
            let id = crate::outbox::queue(st, user_id, req, at, timing.client_id).await?;
            Ok(json!({ "ok": true, "outbox_id": id, "send_at": at }))
        }
    }
}

/// Validated envelope recipients (bare addresses, no duplicates).
fn recipients(req: &SendRequest) -> ApiResult<Vec<String>> {
    let all: Vec<&String> = req.to.iter().chain(&req.cc).chain(&req.bcc).collect();
    if all.is_empty() {
        return Err(ApiError::BadRequest("no recipients".into()));
    }
    if let Some(bad) = all.iter().find(|a| parse_recipient(a).is_none()) {
        return Err(ApiError::BadRequest(format!("invalid address: {bad}")));
    }
    // The envelope carries bare addresses; names only go in the headers.
    let mut rcpts: Vec<String> = Vec::new();
    for (_, addr) in all.iter().filter_map(|a| parse_recipient(a)) {
        if !rcpts.iter().any(|r| r.eq_ignore_ascii_case(&addr)) {
            rcpts.push(addr);
        }
    }
    if req.remind_days.is_some_and(|d| !(1..=365).contains(&d)) {
        return Err(ApiError::BadRequest("remind_days must be 1 to 365".into()));
    }
    if rcpts.len() > 500 {
        return Err(ApiError::BadRequest("too many recipients".into()));
    }
    Ok(rcpts)
}

fn bare(list: &[String]) -> Vec<String> {
    list.iter().filter_map(|a| parse_recipient(a)).map(|(_, a)| a).collect()
}

/// What gets encrypted: the body, with the real subject in its headers.
fn protected_content(subject: &str, mut body: MimePart<'_>) -> std::io::Result<Vec<u8>> {
    use mail_builder::headers::{text::Text, HeaderType};
    if let Some((_, HeaderType::ContentType(ct))) = body.headers.first_mut() {
        ct.attributes.push(("protected-headers".into(), "v1".into()));
    }
    body.headers.push(("Subject".into(), HeaderType::Text(Text::new(mailmux_mime::one_line(subject)))));
    let mut out = Vec::new();
    body.write_part(&mut out)?;
    Ok(out)
}

/// PGP/MIME (RFC 3156).
fn encrypted_body(armored: &str) -> MimePart<'_> {
    let as_is = |ct: &'static str, data: &str| MimePart::new(ct, data.as_bytes().to_vec()).transfer_encoding("7bit");
    let data = as_is("application/octet-stream; name=\"encrypted.asc\"", &armored.replace("\r\n", "\n").replace('\n', "\r\n"));
    MimePart::new(
        ContentType::new("multipart/encrypted").attribute("protocol", "application/pgp-encrypted"),
        vec![as_is("application/pgp-encrypted", "Version: 1\r\n"), data],
    )
}

/// Validate, build and send a message through the account's provider.
/// What an answer to `id` refers to. None also when that is gone by now, for
/// good or for a new copy of it: no reason not to send the answer.
pub(crate) async fn answers(tx: &mut mailmux_store::Tx, id: Option<Uuid>) -> ApiResult<Option<(String, Vec<String>)>> {
    let Some(id) = id else { return Ok(None) };
    Ok(messages::headers_to_answer(tx, MessageId(id)).await?)
}

pub(crate) async fn send_mail(
    st: &AppState,
    user_id: mailmux_core::UserId,
    req: &SendRequest,
) -> ApiResult<()> {
    let rcpts = recipients(req)?;

    let mut tx = st.store.user_tx(user_id).await?;
    let mut acc = accounts::get_account(&mut tx, AccountId(req.account_id)).await?;
    if let Some(from) = &req.from {
        if !acc.is_me(from) {
            return Err(ApiError::BadRequest("from is not an address of this account".into()));
        }
        acc = acc.writing_as(from);
    }
    let reply = match &req.answers {
        Some(known) => Some(known.clone()),
        None => answers(&mut tx, req.in_reply_to_message).await?,
    };
    tx.commit().await?;

    let files = crate::api::uploads::load(st, user_id, &req.attachments).await?;
    let provider = crate::sync::provider_for(st, &acc).await?;
    let bcc: &[String] = if provider.recipients_from_headers() {
        &req.bcc
    } else {
        &[]
    };
    // One id for all that is built: answers refer to it.
    let id = new_message_id(&acc.email);
    let picture = if req.track_opens && !req.encrypt { crate::api::tracking::Picture::new(&st.config) } else { None };
    let with_picture = picture.as_ref().map(|p| p.put_in(req.html.as_deref(), &req.text));
    let build = |files: &[OutFile], html: Option<&str>| {
        let mut raw = if req.ask_receipt { format!("Disposition-Notification-To: <{}>\r\n", acc.email).into_bytes() } else { Vec::new() };
        raw.extend(build_message(
            &id,
            &acc.display_name,
            &acc.email,
            &req.to,
            &req.cc,
            bcc,
            &req.subject,
            &req.text,
            html,
            reply.clone(),
            files,
        ));
        raw
    };
    let envelope = Envelope {
        from: acc.email.clone(),
        to: rcpts.clone(),
        // Without the picture: the user's own look at it is no opening.
        sent_copy: picture.is_some().then(|| build(&files, req.html.as_deref())),
    };
    let sealed = if req.encrypt {
        let hidden = bare(&req.bcc);
        let open: Vec<String> = rcpts.iter().filter(|r| !hidden.iter().any(|h| h.eq_ignore_ascii_case(r))).cloned().collect();
        let sealing = crate::openpgp::sealing(st, user_id, &acc.email, &open, &hidden).await?;
        let mut raw = if req.ask_receipt { format!("Disposition-Notification-To: <{}>\r\n", acc.email).into_bytes() } else { Vec::new() };
        raw.extend(sealing.autocrypt.as_bytes());
        let content = protected_content(&req.subject, mime_body(&req.text, req.html.as_deref(), &files)).map_err(anyhow::Error::from)?;
        let armored = sealing.seal(content).await?;
        raw.extend(build_with(&id, &acc.display_name, &acc.email, &req.to, &req.cc, bcc, "...", reply.clone(), encrypted_body(&armored)));
        Some(raw)
    } else {
        None
    };
    let html = with_picture.as_deref().or(req.html.as_deref());
    let raw = sealed.clone().unwrap_or_else(|| build(&files, html));
    if let Some(p) = &picture {
        // Before it is sent: some load it within a second.
        let mut tx = st.store.user_tx(user_id).await?;
        tracking::add(&mut tx, user_id, &p.token, &id).await?;
        tx.commit().await?;
    }
    let sent = match provider.max_send_size() {
        // Its files are inside, where the provider cannot put them.
        Some(max) if raw.len() > max && sealed.is_some() => return Err(ApiError::BadRequest("encrypted_too_large".into())),
        // Too large for one request: send the message without its files and
        // let the provider attach them separately.
        Some(max) if raw.len() > max && !files.is_empty() => {
            let out: Vec<OutgoingFile> = files
                .iter()
                .map(|f| OutgoingFile {
                    filename: f.filename.clone(),
                    content_type: f.content_type.clone(),
                    data: f.data.clone(),
                    content_id: f.cid.clone(),
                })
                .collect();
            drop(raw);
            provider.send_with_files(&envelope, &build(&[], html), &out).await
        }
        _ => provider.send(&envelope, &raw).await,
    };
    if let Err(e) = sent {
        if let Some(p) = picture.as_ref().filter(|_| !matches!(e, ProviderError::Unsure(_))) {
            let mut tx = st.store.user_tx(user_id).await?;
            tracking::remove(&mut tx, &p.token).await?;
            tx.commit().await?;
        }
        return Err(match e {
            // Not worth another try by itself: the user is told at once.
            ProviderError::Permanent(m) => ApiError::BadRequest(m),
            ProviderError::Unsure(m) => {
                tracing::warn!(error = %m, "a message may have been sent or not");
                ApiError::BadRequest(mailmux_store::outbox::INTERRUPTED.into())
            }
            e => ApiError::Upstream(e.to_string()),
        });
    }
    if let Some(days) = req.remind_days {
        // It is sent: a failure here must not make it look unsent.
        if let Err(e) = crate::follow_ups::add(st, user_id, acc.id, &id, req, days).await {
            tracing::warn!(error = ?e, "the reminder for a sent message was not saved");
        }
    }
    if let Some(id) = req.in_reply_to_message {
        // As above.
        if let Err(e) = crate::api::mail::answered(st, user_id, MessageId(id), is_forward(&req.subject)).await {
            tracing::warn!(error = ?e, "a message was not marked as answered");
        }
    }
    if let Some(id) = req.draft_of {
        // As above.
        if let Err(e) = bin_draft(st, user_id, MessageId(id)).await {
            tracing::warn!(error = ?e, "the draft of a sent message was not deleted");
        }
    }
    let copy = (!provider.capabilities().saves_sent_copy).then(|| sealed.unwrap_or_else(|| build(&files, req.html.as_deref())));
    sent_now(st, user_id, acc.id, copy, rcpts.len()).await;
    Ok(())
}

async fn bin_draft(st: &AppState, user: mailmux_core::UserId, id: MessageId) -> ApiResult<()> {
    let mut tx = st.store.user_tx(user).await?;
    if !messages::get_message(&mut tx, id).await?.is_draft {
        return Ok(());
    }
    let mut run = crate::api::rules::Run::default();
    run.op(&mut tx, user, crate::api::actions::ThreadOp::Trash, None, &[id]).await?;
    tx.commit().await?;
    for account in run.touched {
        st.sync.actions_queued(account);
    }
    Ok(())
}

/// Answers an invitation: a mail to its organizer with the iTIP reply `ics`.
pub(crate) async fn send_invite_reply(
    st: &AppState,
    user_id: mailmux_core::UserId,
    acc: &accounts::Account,
    organizer: &str,
    subject: &str,
    ics: &str,
    parent: Option<String>,
) -> ApiResult<()> {
    let to = [organizer.to_string()];
    let calendar = ContentType::new("text/calendar").attribute("method", "REPLY").attribute("charset", "utf-8");
    let body = MimePart::new(
        "multipart/alternative",
        vec![MimePart::new("text/plain", subject), MimePart::new(calendar, ics)],
    );
    let raw = build_with(&new_message_id(&acc.email), &acc.display_name, &acc.email, &to, &[], &[], subject, parent.map(|p| (p, vec![])), body);
    let provider = crate::sync::provider_for(st, acc).await?;
    let envelope = Envelope { from: acc.email.clone(), to: to.to_vec(), sent_copy: None };
    provider.send(&envelope, &raw).await.map_err(|e| ApiError::Upstream(e.to_string()))?;
    let copy = (!provider.capabilities().saves_sent_copy).then_some(raw);
    sent_now(st, user_id, acc.id, copy, 1).await;
    Ok(())
}

/// Confirms that the user read a message (RFC 8098).
pub(crate) async fn send_receipt(
    st: &AppState,
    user_id: mailmux_core::UserId,
    acc: &accounts::Account,
    to: &str,
    subject: &str,
    text: &str,
    message_id: &str,
) -> ApiResult<()> {
    let raw = receipt(&acc.display_name, &acc.email, to, subject, text, message_id);
    let provider = crate::sync::provider_for(st, acc).await?;
    let envelope = Envelope { from: acc.email.clone(), to: vec![to.to_string()], sent_copy: None };
    provider.send(&envelope, &raw).await.map_err(|e| ApiError::Upstream(e.to_string()))?;
    // Not worth a copy in Sent where the provider makes none.
    sent_now(st, user_id, acc.id, None, 1).await;
    Ok(())
}

fn receipt(from_name: &str, from: &str, to: &str, subject: &str, text: &str, message_id: &str) -> Vec<u8> {
    let report = format!(
        "Reporting-UA: Mailmux\r\nFinal-Recipient: rfc822;{from}\r\nOriginal-Message-ID: <{message_id}>\r\nDisposition: manual-action/MDN-sent-manually; displayed\r\n"
    );
    let body = MimePart::new(
        ContentType::new("multipart/report").attribute("report-type", "disposition-notification"),
        vec![MimePart::new("text/plain", text), MimePart::new("message/disposition-notification", report.as_str())],
    );
    build_with(&new_message_id(from), from_name, from, &[to.to_string()], &[], &[], subject, Some((message_id.to_string(), vec![])), body)
}

/// A reply that goes out on its own (RFC 3834).
pub(crate) async fn send_auto_reply(
    st: &AppState,
    acc: &accounts::Account,
    to: &str,
    subject: &str,
    text: &str,
    reply: Option<(String, Vec<String>)>,
) -> Result<(), ProviderError> {
    let to = [to.to_string()];
    let raw = auto_reply(&acc.display_name, &acc.email, &to, subject, text, reply);
    let provider = crate::sync::provider_for(st, acc).await.map_err(|e| ProviderError::Transient(e.to_string()))?;
    provider.send(&Envelope { from: acc.email.clone(), to: to.to_vec(), sent_copy: None }, &raw).await?;
    if !provider.capabilities().saves_sent_copy {
        st.sync.store_sent(acc.id, bytes::Bytes::from(raw));
    }
    Ok(())
}

fn auto_reply(from_name: &str, from: &str, to: &[String], subject: &str, text: &str, reply: Option<(String, Vec<String>)>) -> Vec<u8> {
    let mut raw = b"Auto-Submitted: auto-replied\r\nX-Auto-Response-Suppress: All\r\n".to_vec();
    raw.extend(build_message(&new_message_id(from), from_name, from, to, &[], &[], subject, text, None, reply, &[]));
    raw
}

/// After a send: files the copy the provider does not keep, and logs it.
async fn sent_now(
    st: &AppState,
    user_id: mailmux_core::UserId,
    account: AccountId,
    copy: Option<Vec<u8>>,
    recipients: usize,
) {
    if let Some(raw) = copy {
        st.sync.store_sent(account, bytes::Bytes::from(raw));
    }
    // It is sent: a failure here must not make it look unsent.
    let noted = st
        .store
        .audit(
            Some(user_id),
            "user",
            "mail.sent",
            json!({ "account": account, "recipients": recipients }),
            None,
        )
        .await;
    if let Err(e) = noted {
        tracing::warn!(error = ?e, "a sent message was not logged");
    }
    st.sync.sync_now(account);
}

#[cfg(test)]
mod tests {
    /// A queued answer keeps what it refers to, and an older one without it
    /// can be read.
    #[test]
    fn a_queued_answer_knows_its_message() {
        let old = r#"{"account_id":"00000000-0000-0000-0000-000000000001","html":null,"in_reply_to_message":null}"#;
        let mut r: super::SendRequest = serde_json::from_str(old).unwrap();
        assert_eq!(r.answers, None);
        r.answers = Some(("a@x.example".into(), vec!["b@x.example".into()]));
        let back: super::SendRequest = serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
        assert_eq!(back.answers, r.answers);
    }

    use super::*;

    #[test]
    fn an_automatic_reply_says_so() {
        let to = ["a@x.example".to_string()];
        let raw = auto_reply("Me", "me@y.example", &to, "Città: x", "Back soon", Some(("1@x".into(), vec!["0@x".into()])));
        let p = mailmux_mime::parse(&raw);
        assert_eq!(p.auto_submitted.as_deref(), Some("auto-replied"));
        assert_eq!((p.subject.as_deref(), p.text_body.trim()), (Some("Città: x"), "Back soon"));
        assert_eq!((p.in_reply_to, p.references.len(), p.to[0].address.as_str()), (vec!["1@x".to_string()], 2, "a@x.example"));
        // Two of us must not answer each other.
        assert!(!mailmux_mime::may_auto_reply(&mailmux_mime::parse(&raw), &raw));
    }

    #[test]
    fn a_line_break_begins_no_header() {
        let to = ["a@x.example".to_string()];
        let bad = "Re: Offer\r\nBcc: spy@evil.example\r\n\r\nbody";
        let reply = || Some(("1@x\r\nX-A: 1".to_string(), vec!["0@x\nX-B: 1".to_string()]));
        let text = |raw: Vec<u8>| String::from_utf8(raw).unwrap();
        for raw in [
            text(auto_reply("Me\r\nX-C: 1", "me@y.example", &to, bad, "Back soon", reply())),
            text(receipt("Me", "me@y.example", "a@x.example", bad, "Read", "1@x")),
            text(protected_content(bad, MimePart::new("text/plain", "x")).unwrap()),
        ] {
            let head = raw.split("\r\n\r\n").next().unwrap();
            assert!(!head.lines().any(|l| l.starts_with("Bcc") || l.starts_with("X-A:") || l.starts_with("X-B") || l.starts_with("X-C")), "{head}");
            assert!(head.contains("Subject: Re: Offer Bcc: spy@evil.example body"), "{head}");
        }
    }

    #[test]
    fn a_domain_with_accents_goes_out_in_ascii() {
        let r = |s: &str| parse_recipient(s).unwrap();
        assert_eq!(r("Büro <info@bücher.example>"), (Some("Büro".into()), "info@xn--bcher-kva.example".into()));
        assert_eq!(r("Info@Shop.example").1, "Info@Shop.example");
    }

    #[test]
    fn a_receipt_reads_back_and_asks_for_none() {
        let raw = receipt("Me", "me@y.example", "a@x.example", "Read: Città", "Read, è vero", "1@x.example");
        let got = mailmux_mime::read_receipt(&raw).unwrap();
        assert_eq!((got.message_id.as_str(), got.reader.as_deref()), ("1@x.example", Some("me@y.example")));
        let p = mailmux_mime::parse(&raw);
        assert_eq!((p.subject.as_deref(), p.text_body.trim(), p.in_reply_to[0].as_str()), (Some("Read: Città"), "Read, è vero", "1@x.example"));
        assert!(mailmux_mime::receipt_to(&p, &raw).is_none());
        assert!(!mailmux_mime::may_auto_reply(&p, &raw));
    }

    #[test]
    fn builds_reply_with_threading_headers_and_no_bcc() {
        let raw = build_message(
            "1@example.com",
            "Luca",
            "luca@example.com",
            &["mario@vendor.it".into()],
            &[],
            &[],
            "Re: Fattura",
            "Grazie",
            None,
            Some(("a1@vendor.it".into(), vec!["a0@vendor.it".into()])),
            &[],
        );
        let p = mailmux_mime::parse(&raw);
        assert_eq!(p.in_reply_to, vec!["a1@vendor.it"]);
        assert_eq!(p.references, vec!["a0@vendor.it", "a1@vendor.it"]);
        assert_eq!(p.subject.as_deref(), Some("Re: Fattura"));
        assert!(p.message_id.unwrap().ends_with("@example.com"));
        assert!(!String::from_utf8_lossy(&raw).to_lowercase().contains("bcc"));
    }

    #[test]
    fn bcc_header_written_only_when_asked() {
        let raw = build_message(
            "1@example.com",
            "",
            "me@example.com",
            &["a@b.it".into()],
            &[],
            &["hidden@c.it".into()],
            "s",
            "t",
            None,
            None,
            &[],
        );
        let s = String::from_utf8_lossy(&raw).to_lowercase();
        assert!(
            s.contains("bcc: <hidden@c.it>") || s.contains("bcc: hidden@c.it"),
            "{s}"
        );
    }

    #[test]
    fn inline_images_go_in_related_and_files_in_mixed() {
        let files = [
            OutFile {
                filename: "cat.png".into(),
                content_type: "image/png".into(),
                data: b"PNGDATA".to_vec(),
                cid: Some("u1@mailmux".into()),
            },
            OutFile {
                filename: "notes.pdf".into(),
                content_type: "application/pdf".into(),
                data: b"%PDF".to_vec(),
                cid: None,
            },
        ];
        let raw = build_message(
            "1@example.com",
            "",
            "me@example.com",
            &["a@b.it".into()],
            &[],
            &[],
            "s",
            "text",
            Some("<p><img src=\"cid:u1@mailmux\"></p>"),
            None,
            &files,
        );
        let s = String::from_utf8_lossy(&raw).to_lowercase();
        let mixed = s.find("multipart/mixed").unwrap();
        let alt = s.find("multipart/alternative").unwrap();
        let rel = s.find("multipart/related").unwrap();
        assert!(mixed < alt && alt < rel, "nesting order");
        assert!(s.contains("content-id: <u1@mailmux>"));
        let p = mailmux_mime::parse(&raw);
        assert!(p
            .attachments
            .iter()
            .any(|a| a.filename.as_deref() == Some("notes.pdf")));

        // Without HTML the inline image becomes a plain attachment.
        let raw = build_message(
            "1@example.com",
            "",
            "me@example.com",
            &["a@b.it".into()],
            &[],
            &[],
            "s",
            "text",
            None,
            None,
            &files[..1],
        );
        let s = String::from_utf8_lossy(&raw).to_lowercase();
        assert!(s.contains("multipart/mixed") && !s.contains("multipart/related"));
    }

    #[test]
    fn a_whole_message_goes_unencoded() {
        let eml = |body: &str| format!("From: a@x.example\r\nSubject: Inner\r\n\r\n{body}");
        let sent = |data: String| {
            let f = OutFile { filename: "Inner.eml".into(), content_type: "message/rfc822".into(), data: data.into_bytes(), cid: None };
            build_message("1@x.example", "", "me@x.example", &["a@b.it".into()], &[], &[], "s", "text", None, None, std::slice::from_ref(&f))
        };
        for (body, ends) in [("Hello\r\n", "Hello\r\n"), ("Hello\nthere", "Hello\r\nthere")] {
            let raw = sent(eml(body));
            let s = String::from_utf8_lossy(&raw);
            assert!(s.contains("Content-Type: message/rfc822") && s.contains("Content-Transfer-Encoding: 7bit"), "{s}");
            let p = mailmux_mime::parse(&raw);
            let a = &p.attachments[0];
            assert_eq!((p.attachments.len(), a.filename.as_deref(), a.content_type.as_str()), (1, Some("Inner.eml"), "message/rfc822"));
            assert_eq!(String::from_utf8(mailmux_mime::extract_part(&raw, a.part_index).unwrap()).unwrap().trim_end(), eml(ends).trim_end());
        }
        // Not fit for every server: a file like any other, to the byte.
        for body in ["Perché".to_string(), "x".repeat(999), "a\rb".into(), "a\0b".into()] {
            let raw = sent(eml(&body));
            let s = String::from_utf8_lossy(&raw);
            assert!(!s.contains("message/rfc822") && s.contains("application/octet-stream"), "{s}");
            let p = mailmux_mime::parse(&raw);
            assert_eq!(p.attachments[0].filename.as_deref(), Some("Inner.eml"));
            assert_eq!(mailmux_mime::extract_part(&raw, p.attachments[0].part_index).unwrap(), eml(&body).into_bytes());
        }
    }

    #[test]
    fn an_encrypted_message_reads_back() {
        let me = mailmux_signature::secret::new_key("Me", "me@x.example").unwrap();
        let mine = mailmux_signature::pgp::keys_for(me.public.as_bytes(), "me@x.example").remove(0).bytes;
        let none: [&[u8]; 0] = [];
        let file = OutFile { filename: "città.pdf".into(), content_type: "application/pdf".into(), data: b"%PDF".to_vec(), cid: None };
        for files in [&[][..], std::slice::from_ref(&file)] {
            let content = protected_content("Perché no; \"sì\"", mime_body("Ciao, è tuo", None, files)).unwrap();
            let armored = mailmux_signature::secret::seal(content, &[&mine], &none, Some(&me.bytes)).unwrap();
            let raw = build_with("1@x.example", "Me", "me@x.example", &["a@b.it".into()], &[], &[], "...", None, encrypted_body(&armored));
            assert!(raw.split(|b| *b == b'\n').all(|l| l.len() < 200 && l.is_ascii()), "{}", String::from_utf8_lossy(&raw));
            let Some(mailmux_mime::Protected::PgpEncrypted { data }) = mailmux_mime::protected(&raw) else { panic!("not encrypted") };
            let got = mailmux_signature::secret::open(&data, &[&me.bytes[..]]).unwrap();
            assert_eq!(got.check("me@x.example", Utc::now(), std::slice::from_ref(&mine)).unwrap().status, mailmux_signature::Status::Valid);
            let (whole, subject) = mailmux_mime::with_content(&raw, &got.content).unwrap();
            assert_eq!(subject.as_deref(), Some("Perché no; \"sì\""));
            let p = mailmux_mime::parse(&whole);
            assert_eq!((p.text_body.trim(), p.subject.as_deref(), p.attachments.len()), ("Ciao, è tuo", Some("..."), files.len()));
        }
    }

    #[test]
    fn address_validation() {
        assert!(valid_addr("a@b.it"));
        assert!(!valid_addr("a@b"));
        assert!(!valid_addr("x\r\nBcc: evil@x.com"));
        assert!(!valid_addr("a b@c.it"));
    }

    #[test]
    fn timing() {
        let now = Utc::now();
        let t = |send_at: Option<DateTime<Utc>>, delay_secs: Option<u32>| {
            SendTiming {
                send_at,
                delay_secs,
                ..Default::default()
            }
            .resolve(now)
        };
        assert_eq!(t(None, None).unwrap(), None);
        assert_eq!(t(None, Some(0)).unwrap(), None);
        assert_eq!(
            t(None, Some(10)).unwrap(),
            Some(now + chrono::Duration::seconds(10))
        );
        assert!(t(None, Some(MAX_DELAY_SECS + 1)).is_err());
        let later = now + chrono::Duration::hours(3);
        assert_eq!(t(Some(later), None).unwrap(), Some(later));
        // A few seconds late (clock skew, slow submit) just sends now.
        assert_eq!(
            t(Some(now - chrono::Duration::seconds(5)), None).unwrap(),
            Some(now)
        );
        assert!(t(Some(now - chrono::Duration::hours(1)), None).is_err());
        assert!(t(Some(now + chrono::Duration::days(400)), None).is_err());
        assert!(t(Some(later), Some(5)).is_err());
    }

    #[test]
    fn named_recipients() {
        assert_eq!(parse_recipient(" a@b.it "), Some((None, "a@b.it".into())));
        assert_eq!(
            parse_recipient("Maria Bianchi <maria@b.it>"),
            Some((Some("Maria Bianchi".into()), "maria@b.it".into()))
        );
        assert_eq!(
            parse_recipient("\"Rossi, Mario\" <m@b.it>"),
            Some((Some("Rossi, Mario".into()), "m@b.it".into()))
        );
        assert_eq!(parse_recipient("<m@b.it>"), Some((None, "m@b.it".into())));
        assert_eq!(parse_recipient("Evil\r\nBcc: x <m@b.it>"), None);
        assert_eq!(parse_recipient("Name <m@b>"), None);

        let raw = build_message(
            "1@example.com",
            "",
            "me@example.com",
            &["Rossi, Mario <m@b.it>".into()],
            &[],
            &[],
            "s",
            "t",
            None,
            None,
            &[],
        );
        let p = mailmux_mime::parse(&raw);
        assert_eq!(p.to[0].address, "m@b.it");
        assert_eq!(p.to[0].name.as_deref(), Some("Rossi, Mario"));
    }
}
