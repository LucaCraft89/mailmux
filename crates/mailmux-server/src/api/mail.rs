//! Mail endpoints: mailboxes, threads, messages, search, change feed, live events.

use std::collections::{BTreeSet, HashMap};
use std::convert::Infallible;

use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, NaiveTime, TimeZone, Utc};
use futures::Stream;
use mailmux_core::{AccountId, Flags, MailboxId, MessageId, RemoteAction, ThreadId};
use mailmux_store::messages::{self, ThreadQuery, ThreadSummary};
use mailmux_store::{accounts, actions, groups, receipts, vectors};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio_stream::wrappers::{BroadcastStream, WatchStream};
use crate::disk::Level;
use crate::state::Event;
use tokio_stream::StreamExt;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::openpgp::{load_open, Encryption};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

pub async fn list_mailboxes(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<accounts::Mailbox>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let list = accounts::list_mailboxes(&mut tx, None).await?;
    tx.commit().await?;
    Ok(Json(list))
}

#[derive(Deserialize)]
pub struct ThreadListParams {
    /// Mailbox role (`inbox`, `sent`, ...). Omit for all mail.
    role: Option<String>,
    account: Option<Uuid>,
    /// Only messages from or to this address of `account`.
    address: Option<String>,
    /// Only messages of the accounts in this group.
    group: Option<Uuid>,
    /// Only threads with a message in this mailbox (folder or label).
    mailbox_id: Option<Uuid>,
    before: Option<DateTime<Utc>>,
    /// Id of the last thread of the previous page (tie-breaker for `before`).
    before_id: Option<Uuid>,
    /// Oldest first. `before` and `before_id` are the last thread of the
    /// previous page all the same.
    #[serde(default)]
    oldest: bool,
    limit: Option<i64>,
    /// Only snoozed threads (the Snoozed view).
    #[serde(default)]
    snoozed: bool,
    /// Only threads with a starred message (the Starred view).
    #[serde(default)]
    starred: bool,
    /// Only threads with an unread message.
    #[serde(default)]
    unread: bool,
    /// Only threads in this inbox category (an inbox tab).
    category: Option<String>,
    /// Only threads with this Mailmux label, in any mailbox.
    label: Option<Uuid>,
}

pub async fn list_threads(
    State(st): State<AppState>,
    user: AuthUser,
    Query(p): Query<ThreadListParams>,
) -> ApiResult<Json<Vec<ThreadSummary>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let within = within(&mut tx, p.account, p.address.as_deref(), p.group).await?;
    let list = messages::list_threads(&mut tx, &p.query(within.as_deref(), p.limit.unwrap_or(50))).await?;
    tx.commit().await?;
    Ok(Json(list))
}

impl ThreadListParams {
    fn query<'a>(&'a self, within: Option<&'a str>, limit: i64) -> ThreadQuery<'a> {
        ThreadQuery {
            role: self.role.as_deref(),
            within,
            mailbox: self.mailbox_id.map(MailboxId),
            before: self.before,
            before_id: self.before_id.map(ThreadId),
            oldest: self.oldest,
            limit,
            snoozed: self.snoozed,
            starred: self.starred,
            unread: self.unread,
            category: self.category.as_deref(),
            label: self.label,
        }
    }
}

/// Conversations that can be selected at once.
const MAX_SELECT: usize = 10_000;

#[derive(Serialize)]
pub struct Selected {
    ids: Vec<Uuid>,
    /// There are more than these.
    more: bool,
    /// The accounts they are in.
    account_ids: Vec<Uuid>,
}

async fn selected(tx: &mut mailmux_store::Tx, mut ids: Vec<Uuid>) -> ApiResult<Json<Selected>> {
    let more = ids.len() > MAX_SELECT;
    ids.truncate(MAX_SELECT);
    let account_ids = messages::thread_accounts(tx, &ids).await?;
    Ok(Json(Selected { ids, more, account_ids }))
}

/// "Select all" in a list, also what it has not loaded.
pub async fn list_ids(State(st): State<AppState>, user: AuthUser, Query(p): Query<ThreadListParams>) -> ApiResult<Json<Selected>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let within = within(&mut tx, p.account, p.address.as_deref(), p.group).await?;
    let ids = messages::list_thread_ids(&mut tx, &p.query(within.as_deref(), MAX_SELECT as i64 + 1)).await?;
    selected(&mut tx, ids).await
}

/// The same for a search (by words, not by meaning).
pub async fn search_ids(State(st): State<AppState>, user: AuthUser, Query(p): Query<SearchParams>) -> ApiResult<Json<Selected>> {
    let node = mailmux_search::parse(&p.q).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let mut tx = st.store.search_tx(user.id).await?;
    let within = within(&mut tx, p.account, p.address.as_deref(), p.group).await?;
    let mut ids = Vec::new();
    // The same as the list shows.
    for node in std::iter::once(node.clone()).chain(mailmux_search::widened(&node)) {
        let filter = mailmux_search::build_where(&node, 2);
        let where_sql = scoped(&filter.sql, &node, within.as_deref());
        ids = messages::search_thread_ids(&mut tx, &where_sql, |q| bind(q, filter.params, p.tz.as_deref()), MAX_SELECT as i64 + 1).await?;
        if !ids.is_empty() {
            break;
        }
    }
    selected(&mut tx, ids).await
}

#[derive(Serialize)]
pub struct ThreadMessage {
    #[serde(flatten)]
    row: messages::MessageRow,
    thread_muted: bool,
    /// The user's note on the conversation; empty without one.
    thread_note: String,
}

pub async fn get_thread(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<ThreadMessage>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let msgs = messages::thread_messages(&mut tx, ThreadId(id)).await?;
    let thread_muted = messages::thread_muted(&mut tx, ThreadId(id)).await?;
    let note = mailmux_store::notes::get(&mut tx, ThreadId(id)).await?;
    tx.commit().await?;
    if msgs.is_empty() {
        return Err(ApiError::NotFound);
    }
    Ok(Json(msgs.into_iter().map(|row| ThreadMessage { row, thread_muted, thread_note: note.clone() }).collect()))
}

/// In characters.
const MAX_NOTE: usize = 10_000;

#[derive(Deserialize)]
pub struct NoteRequest {
    note: String,
}

/// Write a note on a conversation, for the user only; an empty one removes it.
pub async fn set_note(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<NoteRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let note = req.note.replace("\r\n", "\n").replace('\0', "");
    let note = note.trim();
    if note.chars().count() > MAX_NOTE {
        return Err(ApiError::BadRequest(format!("note: at most {MAX_NOTE} characters")));
    }
    let mut tx = st.store.user_tx(user.id).await?;
    mailmux_store::notes::set(&mut tx, user.id, ThreadId(id), note).await?;
    tx.commit().await?;
    st.notify(user.id, crate::state::Event::Changed { seq_hint: None });
    Ok(Json(serde_json::json!({ "note": note })))
}

pub(crate) async fn load_raw(st: &AppState, user: mailmux_core::UserId, id: MessageId) -> ApiResult<(messages::MessageRow, Vec<u8>)> {
    let mut tx = st.store.user_tx(user).await?;
    let mut row = messages::get_message(&mut tx, id).await?;
    tx.commit().await?;
    let raw = crate::refetch::raw(st, user, &mut row).await?;
    Ok((row, raw))
}

#[derive(Serialize)]
pub struct MessageBody {
    #[serde(flatten)]
    meta: messages::MessageRow,
    text: String,
    /// Sanitised HTML: scripts, event handlers, forms and remote resources removed.
    /// Clients still render it in a sandboxed view.
    html: Option<String>,
    attachments: Vec<mailmux_mime::Attachment>,
    list_unsubscribe: Option<mailmux_mime::ListUnsubscribe>,
    has_calendar: bool,
    /// The event the message is about (docs/dev/api.md, `Invite`).
    invite: Option<InviteView>,
    /// Tickets and reservations (docs/dev/api.md, `Booking`); none next to an
    /// invitation.
    bookings: Vec<mailmux_mime::Booking>,
    /// A one-time code to copy, for a day.
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    parcels: Vec<mailmux_mime::Parcel>,
    /// Meetings the text talks about (docs/dev/api.md, `Plan`); none next to an
    /// invitation or a booking.
    plans: Vec<mailmux_mime::Plan>,
    /// The calendar these events went to on their own.
    auto_calendar: Option<String>,
    /// The user's own spam filter moved it to Spam.
    spam_filtered: bool,
    remote_content_blocked: bool,
    /// Trust badge and its reasons (docs/dev/api.md, `Trust`).
    trust: mailmux_mime::Trust,
    /// Everybody it names, and how it arrived (docs/dev/api.md, `Details`).
    details: Details,
    /// Its S/MIME or OpenPGP signature (docs/dev/api.md, `Signature`).
    signature: Option<crate::signatures::SignatureView>,
    /// Whether a message encrypted with OpenPGP could be opened
    /// (docs/dev/api.md, `Encryption`).
    encryption: Option<std::sync::Arc<Encryption>>,
    /// Italian certified mail or a receipt of it (docs/dev/api.md,
    /// `Certified`).
    certified: Option<CertifiedView>,
    /// Whether `/messages/{id}/viruses` checks the attachments.
    virus_scan: bool,
    /// The address that asked for a read receipt, until the user decided.
    receipt_to: Option<String>,
    /// Who confirmed to have read this message of the user.
    read_by: Vec<mailmux_store::receipts::ReadBy>,
    bounce: Option<BounceView>,
    /// Whether it was opened, when the user sent it with a picture for that.
    opens: Option<mailmux_store::tracking::Opens>,
}

#[derive(Serialize)]
pub struct CertifiedView {
    #[serde(flatten)]
    certified: mailmux_mime::Certified,
    /// The provider's signature was checked.
    verified: bool,
    /// The files of the message in the envelope, at `<id>.<part>`.
    attachments: Vec<mailmux_mime::Attachment>,
}

#[derive(Serialize)]
pub struct Details {
    from: Option<mailmux_mime::EmailAddress>,
    reply_to: Vec<mailmux_mime::EmailAddress>,
    to: Vec<mailmux_mime::EmailAddress>,
    cc: Vec<mailmux_mime::EmailAddress>,
    bcc: Vec<mailmux_mime::EmailAddress>,
    #[serde(flatten)]
    delivery: mailmux_mime::Delivery,
}

/// A mail server could not deliver a message.
#[derive(Serialize)]
pub struct BounceView {
    #[serde(flatten)]
    bounce: mailmux_mime::Bounce,
    /// The message, when it is one the user sent and is here.
    message: Option<Uuid>,
}

#[derive(Serialize)]
pub struct InviteView {
    #[serde(flatten)]
    invite: mailmux_mime::Invite,
    /// What the user answered.
    answer: Option<String>,
    /// The user's address an answer would come from; null when there is
    /// nothing to answer.
    answer_from: Option<String>,
    replaced: Option<Replaced>,
}

/// A later mail changed the event.
#[derive(Serialize)]
struct Replaced {
    date: Option<chrono::DateTime<Utc>>,
    cancelled: bool,
}

/// The account that answers `invite`, and the organizer's address. The
/// invited address decides, and is the one that answers; otherwise the
/// account the mail came to.
pub(crate) async fn answering(
    tx: &mut mailmux_store::Tx,
    account: mailmux_core::AccountId,
    invite: &mailmux_mime::Invite,
) -> ApiResult<Option<(accounts::Account, String)>> {
    if invite.method != "request" {
        return Ok(None);
    }
    let Some((_, organizer)) = invite.organizer.as_ref().and_then(|o| super::send::parse_recipient(&o.address)) else {
        return Ok(None);
    };
    let mut mine = accounts::list_accounts(tx).await?;
    if mine.iter().any(|a| a.is_me(&organizer)) {
        return Ok(None);
    }
    mine.sort_by_key(|a| a.id != account);
    let invited = |a: &accounts::Account| invite.attendees.iter().map(|p| &p.address).find(|p| a.is_me(p));
    if let Some((i, me)) = mine.iter().enumerate().find_map(|(i, a)| Some((i, invited(a)?))) {
        return Ok(Some((mine.swap_remove(i).writing_as(me), organizer)));
    }
    let i = mine.iter().position(|a| a.id == account);
    Ok(i.map(|i| (mine.swap_remove(i), organizer)))
}

#[derive(Deserialize)]
pub struct AnswerRequest {
    answer: String,
    /// Subject and text of the mail, in the user's language.
    subject: Option<String>,
}

/// Answers the invitation in a message with a mail to its organizer.
pub async fn answer_invite(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<AnswerRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let word = match req.answer.as_str() {
        "accepted" => "Accepted",
        "tentative" => "Tentative",
        "declined" => "Declined",
        _ => return Err(ApiError::BadRequest("answer is accepted, tentative or declined".into())),
    };
    let id = MessageId(id);
    let (row, raw, _) = load_open(&st, user.id, id).await?;
    let nothing = || ApiError::BadRequest("this message has no invitation to answer".into());
    let invite = mailmux_mime::invite(&raw).ok_or_else(nothing)?;
    let mut tx = st.store.user_tx(user.id).await?;
    let (acc, organizer) = answering(&mut tx, row.account_id, &invite).await?.ok_or_else(nothing)?;
    tx.commit().await?;
    let ics = mailmux_mime::invite_reply(&raw, &acc.email, &req.answer, Utc::now()).ok_or_else(nothing)?;
    let subject = req.subject.unwrap_or_else(|| format!("{word}: {}", invite.title.as_deref().unwrap_or(&row.subject)));
    let subject: String = subject.chars().map(|c| if c.is_control() { ' ' } else { c }).take(300).collect();
    super::send::send_invite_reply(&st, user.id, &acc, &organizer, &subject, &ics, row.message_id_hdr).await?;
    let mut tx = st.store.user_tx(user.id).await?;
    messages::set_invite_answer(&mut tx, id, &req.answer).await?;
    mailmux_store::calendar::answered(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct ReceiptRequest {
    /// False: the sender won't hear anything.
    send: bool,
    /// Subject and text of the mail, in the user's language.
    subject: Option<String>,
    text: Option<String>,
}

/// Sends the read receipt a message asks for, or settles that none is sent.
pub async fn answer_receipt(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<ReceiptRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let (row, raw) = load_raw(&st, user.id, MessageId(id)).await?;
    let nothing = || ApiError::BadRequest("this message asks for no read receipt".into());
    let (parsed, to) = tokio::task::spawn_blocking(move || {
        let p = mailmux_mime::parse(&raw);
        let to = mailmux_mime::receipt_to(&p, &raw);
        (p, to)
    })
    .await
    .map_err(anyhow::Error::from)?;
    let (Some(to), Some(message_id)) = (to, row.message_id_hdr.clone()) else { return Err(nothing()) };
    let mut tx = st.store.user_tx(user.id).await?;
    if accounts::own_addresses(&mut tx).await?.contains(&to) {
        return Err(nothing());
    }
    let acc = accounts::get_account(&mut tx, row.account_id).await?;
    // Kept only once it is sent: `tx` holds the row until then, so that a
    // second request waits and sends nothing.
    let first = receipts::answer(&mut tx, user.id, &message_id, req.send).await?;
    if first && req.send {
        // From the address it was written to.
        let me = parsed.to.iter().chain(&parsed.cc).map(|a| a.address.as_str()).find(|a| acc.is_me(a)).unwrap_or(&acc.email).to_string();
        let acc = acc.writing_as(&me);
        let line = |s: String| s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(300).collect::<String>();
        let subject = line(req.subject.unwrap_or_else(|| format!("Read: {}", row.subject)));
        let text = req.text.map_or_else(|| format!("Your message \"{}\" was read.", line(row.subject.clone())), |t| t.chars().take(2000).collect());
        super::send::send_receipt(&st, user.id, &acc, &to, &subject, &text, &message_id).await?;
    }
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

/// A message's calendar file, and the user's address and answer to it.
pub(super) async fn invite_for_calendar(
    st: &AppState,
    user: &AuthUser,
    id: MessageId,
) -> ApiResult<(AccountId, Option<String>, Option<(String, String)>)> {
    let (row, raw, _) = load_open(st, user.id, id).await?;
    let mut me = None;
    if let Some(invite) = mailmux_mime::invite(&raw) {
        let mut tx = st.store.user_tx(user.id).await?;
        if let Some(answer) = messages::invite_answer(&mut tx, id).await? {
            me = answering(&mut tx, row.account_id, &invite).await?.map(|(a, _)| (a.email, answer));
        }
        tx.commit().await?;
    }
    Ok((row.account_id, mailmux_mime::calendar_file(&raw), me))
}

/// The message's nth booking as a calendar file.
pub(super) async fn booking_for_calendar(st: &AppState, user: &AuthUser, id: MessageId, n: usize) -> ApiResult<(AccountId, String)> {
    let (row, raw, _) = load_open(st, user.id, id).await?;
    let find = move || {
        let parsed = mailmux_mime::parse(&raw);
        let b = mailmux_mime::bookings(parsed.html_body.as_deref()?).into_iter().nth(n)?;
        Some(b.ics(parsed.date.unwrap_or_default()))
    };
    let ics = tokio::task::spawn_blocking(find).await.map_err(anyhow::Error::from)?.ok_or(ApiError::NotFound)?;
    Ok((row.account_id, ics))
}

#[derive(Deserialize)]
pub struct MessageParams {
    /// Fetch remote images and put them in the HTML.
    #[serde(default)]
    images: bool,
}

/// What [`fill_remote`] has to fetch, by its place in the text.
type Remote = Vec<Option<String>>;

/// A message as the reader gets to see it: its formatted text made safe, and
/// whether that left remote images out.
fn shown(raw: &[u8], images: bool) -> (mailmux_mime::ParsedMessage, Option<String>, bool, Remote) {
    let mut parsed = mailmux_mime::parse(raw);
    // Built to stall the server: the text will do.
    parsed.html_body = parsed.html_body.filter(|h| mailmux_mime::html_depth(h) <= mailmux_mime::MAX_HTML_NESTING);
    let (html, blocked, remote) = match parsed.html_body.as_deref() {
        Some(h) if images => {
            let (clean, remote) = crate::sanitize::sanitize_with_images(h);
            (Some(inline_images(&clean, &mut parsed.attachments, raw)), false, remote)
        }
        Some(h) => {
            let (clean, blocked) = crate::sanitize::sanitize_html(h);
            (Some(inline_images(&clean, &mut parsed.attachments, raw)), blocked, Vec::new())
        }
        None => (None, false, Vec::new()),
    };
    (parsed, html, blocked, remote)
}

/// Fetches the remote images of `html` and puts them in.
async fn fill_remote(st: &AppState, html: &mut Option<String>, remote: Remote) {
    let Some(h) = html.as_mut().filter(|_| !remote.is_empty()) else { return };
    let (at, urls): (Vec<usize>, Vec<String>) = remote.into_iter().enumerate().filter_map(|(i, u)| Some((i, u?))).unzip();
    let got: HashMap<usize, String> = st.web.images(&urls).await.into_iter().map(|(n, data)| (at[n], data)).collect();
    // An empty image where one is missing, rather than a broken one.
    *h = crate::sanitize::inline_cid(h, |id| {
        let i = crate::sanitize::remote_index(id)?;
        Some(got.get(&i).cloned().unwrap_or_else(|| BLANK.to_string()))
    });
}

/// A message, or a mail attached to it: `<id>`, or `<id>.3` for the mail in
/// part 3, whose own attached mail in part 2 is `<id>.3.2`.
#[derive(Deserialize)]
#[serde(try_from = "String")]
pub struct Within {
    id: Uuid,
    parts: Vec<u32>,
}

/// More mail within mail than anybody attaches.
const MAX_WITHIN: usize = 8;

impl TryFrom<String> for Within {
    type Error = &'static str;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        const BAD: &str = "not a message id";
        let mut it = s.split('.');
        let id = it.next().and_then(|id| id.parse().ok()).ok_or(BAD)?;
        let parts = it.map(|p| p.parse().map_err(|_| BAD)).collect::<Result<Vec<u32>, _>>()?;
        if parts.len() > MAX_WITHIN {
            return Err(BAD);
        }
        Ok(Self { id, parts })
    }
}

impl Within {
    /// The mail itself, opened if it came encrypted.
    async fn load(&self, st: &AppState, user: mailmux_core::UserId) -> ApiResult<Vec<u8>> {
        let (_, mut raw, _) = load_open(st, user, MessageId(self.id)).await?;
        if self.parts.is_empty() {
            return Ok(raw);
        }
        let parts = self.parts.clone();
        tokio::task::spawn_blocking(move || {
            for p in parts {
                let att = mailmux_mime::parse(&raw).attachments.into_iter().find(|a| a.part_index == p)?;
                raw = att.is_mail().then(|| mailmux_mime::extract_part(&raw, p)).flatten()?;
            }
            Some(raw)
        })
        .await
        .map_err(anyhow::Error::from)?
        .ok_or(ApiError::NotFound)
    }
}

#[derive(Serialize)]
pub struct AttachedMail {
    subject: Option<String>,
    from: Option<mailmux_mime::EmailAddress>,
    to: Vec<mailmux_mime::EmailAddress>,
    cc: Vec<mailmux_mime::EmailAddress>,
    date: Option<DateTime<Utc>>,
    text: String,
    /// Sanitised, as in [`MessageBody`].
    html: Option<String>,
    attachments: Vec<mailmux_mime::Attachment>,
    remote_content_blocked: bool,
    virus_scan: bool,
}

/// A mail attached to a message, to read like any other. Nothing vouches for
/// it: whoever attached it can have written it.
pub async fn attached_mail(
    State(st): State<AppState>,
    user: AuthUser,
    Path(at): Path<Within>,
    Query(p): Query<MessageParams>,
) -> ApiResult<impl IntoResponse> {
    if at.parts.is_empty() {
        return Err(ApiError::NotFound);
    }
    let raw = at.load(&st, user.id).await?;
    let (parsed, mut html, blocked, remote) = tokio::task::spawn_blocking(move || shown(&raw, p.images)).await.map_err(anyhow::Error::from)?;
    fill_remote(&st, &mut html, remote).await;
    let mail = AttachedMail {
        subject: parsed.subject,
        from: parsed.from,
        to: parsed.to,
        cc: parsed.cc,
        date: parsed.date,
        text: parsed.text_body,
        html,
        attachments: parsed.attachments,
        remote_content_blocked: blocked,
        virus_scan: st.virus_scanner.is_some(),
    };
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(mail)))
}

pub async fn get_message(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Query(p): Query<MessageParams>,
) -> ApiResult<Response> {
    let (row, raw, encryption) = load_open(&st, user.id, MessageId(id)).await?;
    let raw = std::sync::Arc::new(raw);
    let encryption = encryption.map(std::sync::Arc::new);
    let signature = crate::signatures::check(&st, user.id, &row, &raw, encryption.as_ref()).await?;
    let (mut parsed, inside, invite, bookings, parcels, plans, mut html, blocked, remote, receipt_to, delivery, bounce, raw) = tokio::task::spawn_blocking(move || {
        let (mut parsed, mut html, mut blocked, mut remote) = shown(&raw, p.images);
        // Certified mail: what the envelope holds, with the pictures in there.
        let mut inside = Vec::new();
        if let Some(mailmux_mime::Certified { kind: mailmux_mime::CertifiedKind::Message, part: Some(part), .. }) = parsed.certified {
            if let Some(raw) = mailmux_mime::extract_part(&raw, part) {
                let inner;
                (inner, html, blocked, remote) = shown(&raw, p.images);
                (parsed.text_body, parsed.html_body) = (inner.text_body, inner.html_body);
                inside = inner.attachments;
            }
        }
        let invite = parsed.has_calendar.then(|| mailmux_mime::invite(&raw)).flatten();
        let bookings = match &parsed.html_body {
            Some(h) if invite.is_none() => mailmux_mime::bookings(h),
            _ => Vec::new(),
        };
        let plans = if invite.is_none() && bookings.is_empty() { mailmux_mime::plans(&parsed) } else { Vec::new() };
        let parcels = mailmux_mime::parcels(&parsed);
        let receipt_to = mailmux_mime::receipt_to(&parsed, &raw);
        let delivery = mailmux_mime::delivery(&parsed, &raw);
        let bounce = mailmux_mime::bounce(&raw);
        (parsed, inside, invite, bookings, parcels, plans, html, blocked, remote, receipt_to, delivery, bounce, raw)
    })
    .await
    .map_err(anyhow::Error::from)?;
    fill_remote(&st, &mut html, remote).await;
    let fresh = row.date.is_some_and(|d| chrono::Utc::now() - d < chrono::Duration::days(1));
    let code = fresh.then(|| mailmux_mime::login_code(&parsed)).flatten();
    let mut tx = st.store.user_tx(user.id).await?;
    let invite = match invite {
        Some(invite) => Some(InviteView {
            answer: messages::invite_answer(&mut tx, MessageId(id)).await?,
            answer_from: answering(&mut tx, row.account_id, &invite).await?.map(|(a, _)| a.email),
            replaced: mailmux_store::calendar::replaced_by(&mut tx, MessageId(id))
                .await?
                .map(|(date, cancelled)| Replaced { date, cancelled }),
            invite,
        }),
        None => None,
    };
    let auto_calendar = mailmux_store::calendar::auto_calendar(&mut tx, MessageId(id)).await?;
    let dkim = messages::dkim_domain(&mut tx, MessageId(id)).await?;
    let auth = crate::trust::AuthFacts::load(&mut tx, row.account_id, &parsed, dkim).await?;
    let auth = auth.vouched(&parsed, &raw, &st.smime_roots);
    let envelope = parsed.attachments.len();
    parsed.attachments.extend(inside);
    let trust = crate::trust::assess(&mut tx, &parsed, &auth).await?;
    let inside = parsed.attachments.split_off(envelope);
    // Headers the sender may have written prove nothing.
    let mut delivery = if auth.auth_results_trusted { delivery } else { mailmux_mime::Delivery::default() };
    delivery.signed_by = delivery.signed_by.or(auth.dkim_domain);
    let spam_filtered = mailmux_store::spam::is_filtered(&mut tx, id).await?;
    let mine = accounts::own_addresses(&mut tx).await?;
    let own = mine.contains(&row.from_addr.trim().to_lowercase());
    let bounce = match bounce {
        Some(bounce) => {
            let about = match &bounce.message_id {
                Some(m) => messages::by_message_id(&mut tx, m).await?,
                None => None,
            };
            let about = match about {
                Some(id) => Some(messages::get_message(&mut tx, id).await?),
                None => None,
            };
            let message = about.filter(|m| !m.is_draft && mine.contains(&m.from_addr.trim().to_lowercase())).map(|m| m.id.0);
            Some(BounceView { bounce, message })
        }
        None => None,
    };
    let (mut receipt_to, mut read_by, mut opens) = (receipt_to, Vec::new(), None);
    match &row.message_id_hdr {
        Some(m) if own => {
            read_by = receipts::readers(&mut tx, m).await?;
            opens = mailmux_store::tracking::of(&mut tx, m).await?;
        }
        // Likely scams only want to know whether the address is alive.
        Some(m) if crate::auto_calendar::in_reach(&row.mailboxes) && trust.level != mailmux_mime::TrustLevel::Suspicious => {
            if receipt_to.is_some() && receipts::is_answered(&mut tx, m).await? {
                receipt_to = None;
            }
        }
        _ => receipt_to = None,
    }
    if own {
        receipt_to = None;
    }
    tx.commit().await?;
    // Opened for the reader: clients keep no copy of it.
    let opened = encryption.as_ref().is_some_and(|e| e.opened.is_some());
    let body = Json(MessageBody {
        meta: row,
        text: parsed.text_body,
        html,
        attachments: parsed.attachments,
        list_unsubscribe: parsed.list_unsubscribe,
        has_calendar: parsed.has_calendar,
        invite,
        bookings,
        code,
        parcels,
        plans,
        auto_calendar,
        spam_filtered,
        remote_content_blocked: blocked,
        trust,
        details: Details {
            from: parsed.from,
            reply_to: parsed.reply_to,
            to: parsed.to,
            cc: parsed.cc,
            bcc: parsed.bcc,
            delivery,
        },
        signature,
        encryption,
        certified: parsed.certified.map(|certified| CertifiedView { certified, verified: auth.certified, attachments: inside }),
        virus_scan: st.virus_scanner.is_some(),
        receipt_to,
        read_by,
        bounce,
        opens,
    });
    Ok(if opened { ([(header::CACHE_CONTROL, "no-store")], body).into_response() } else { body.into_response() })
}

/// A transparent 1x1 GIF.
const BLANK: &str = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";

/// Looks up the OpenPGP key of a message's sender, and checks again. Only
/// when asked: the lookup tells the sender's domain that someone reads it.
pub async fn find_signing_key(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Query(q): Query<KeyQuery>) -> ApiResult<Json<serde_json::Value>> {
    let (row, raw, encryption) = load_open(&st, user.id, MessageId(id)).await?;
    let raw = std::sync::Arc::new(raw);
    let encryption = encryption.map(std::sync::Arc::new);
    let signature = crate::signatures::check(&st, user.id, &row, &raw, encryption.as_ref()).await?;
    if signature.is_none_or(|s| s.check.kind != mailmux_signature::Kind::Openpgp) {
        return Err(ApiError::BadRequest("this message has no OpenPGP signature".into()));
    }
    if let Some(accept) = q.accept {
        let key = crate::signatures::enclosed(&st, user.id, &row, &raw, encryption.as_ref()).await?;
        let key = key.filter(|k| k.fingerprint == accept).ok_or(ApiError::NotFound)?;
        super::keys::keep_given(&st, user.id, &row.from_addr, &key).await?;
        let signature = crate::signatures::check(&st, user.id, &row, &raw, encryption.as_ref()).await?;
        return Ok(Json(json!({ "found": true, "enclosed": null, "signature": signature })));
    }
    let found = crate::signatures::look_up(&st, user.id, &row.from_addr).await?;
    let signature = crate::signatures::check(&st, user.id, &row, &raw, encryption.as_ref()).await?;
    let unknown = signature.as_ref().is_some_and(|s| s.check.status == mailmux_signature::Status::NoKey);
    let enclosed = if unknown { crate::signatures::enclosed(&st, user.id, &row, &raw, encryption.as_ref()).await? } else { None };
    Ok(Json(json!({ "found": found, "enclosed": enclosed.map(|k| k.fingerprint), "signature": signature })))
}

#[derive(Deserialize)]
pub struct KeyQuery {
    /// Fingerprint of the key that came with the message: the user takes it
    /// for the sender's.
    accept: Option<String>,
}

/// One-click unsubscribe (RFC 8058): the server tells the sender. Mail
/// that only offers a web page or an address is left to the client.
pub async fn unsubscribe(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let (row, raw) = load_raw(&st, user.id, MessageId(id)).await?;
    let parsed = tokio::task::spawn_blocking(move || mailmux_mime::parse(&raw)).await.map_err(anyhow::Error::from)?;
    let url = parsed
        .list_unsubscribe
        .filter(|u| u.one_click)
        .and_then(|u| u.uris.into_iter().find(|u| u.to_ascii_lowercase().starts_with("https:")))
        .ok_or_else(|| ApiError::BadRequest("this message has no one-click unsubscribe".into()))?;
    if !st.web.unsubscribe(&url).await {
        return Err(ApiError::Upstream("the sender did not accept the request".into()));
    }
    let mut tx = st.store.user_tx(user.id).await?;
    mailmux_store::newsletters::unsubscribed(&mut tx, user.id, row.account_id, &row.from_addr, true).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

/// Inline images referenced as `cid:` become `data:` URIs: the sandboxed
/// mail view has no credentials to fetch attachments. Raster types only (no
/// SVG), with per-image and per-message caps so a huge message stays usable.
fn inline_images(html: &str, atts: &mut [mailmux_mime::Attachment], raw: &[u8]) -> String {
    use base64::Engine;
    const MAX_IMAGE: usize = 5 << 20;
    const MAX_TOTAL: usize = 15 << 20;
    const TYPES: [&str; 6] = ["image/png", "image/jpeg", "image/gif", "image/webp", "image/bmp", "image/avif"];
    let mut total = 0usize;
    crate::sanitize::inline_cid(html, |id| {
        let at = atts
            .iter()
            .position(|a| a.content_id.as_deref() == Some(id))
            .or_else(|| atts.iter().position(|a| a.content_id.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(id))))?;
        let att = &mut atts[at];
        let ct = if att.content_type == "image/jpg" { "image/jpeg" } else { att.content_type.as_str() };
        if !TYPES.contains(&ct) || att.size > MAX_IMAGE || total + att.size > MAX_TOTAL {
            return None;
        }
        let bytes = mailmux_mime::extract_part(raw, att.part_index)?;
        total += bytes.len();
        att.in_body = true;
        Some(format!("data:{ct};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
    })
}

pub async fn get_raw(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<impl IntoResponse> {
    let (_, raw) = load_raw(&st, user.id, MessageId(id)).await?;
    Ok(([(header::CONTENT_TYPE, "message/rfc822")], raw))
}

/// What the virus scanner says about each attachment; 404 without one.
pub async fn scan_attachments(State(st): State<AppState>, user: AuthUser, Path(at): Path<Within>) -> ApiResult<Json<serde_json::Value>> {
    let scanner = st.virus_scanner.as_ref().ok_or(ApiError::NotFound)?;
    let raw = at.load(&st, user.id).await?;
    let files = tokio::task::spawn_blocking(move || {
        let parsed = mailmux_mime::parse(&raw);
        parsed.attachments.iter().filter_map(|a| Some((a.part_index, mailmux_mime::extract_part(&raw, a.part_index)?))).collect::<Vec<_>>()
    })
    .await
    .map_err(anyhow::Error::from)?;
    let started = std::time::Instant::now();
    let mut out = Vec::with_capacity(files.len());
    for (part, file) in files {
        // Someone is waiting: the rest is checked when it is downloaded.
        let verdict = if started.elapsed().as_secs() < 60 { scanner.scan(&file).await } else { crate::clamav::Verdict::Unchecked };
        let mut v = serde_json::to_value(verdict).map_err(anyhow::Error::from)?;
        v["part_index"] = part.into();
        out.push(v);
    }
    Ok(Json(json!({ "files": out })))
}

/// An attachment and its content; a conflict when the scanner finds a virus
/// in it, unless `infected` ones are wanted too.
async fn file_of(st: &AppState, user: &AuthUser, at: &Within, part: u32, infected: bool) -> ApiResult<(mailmux_mime::Attachment, Vec<u8>)> {
    let raw = at.load(st, user.id).await?;
    let (att, bytes) = tokio::task::spawn_blocking(move || {
        let att = mailmux_mime::parse(&raw).attachments.into_iter().find(|a| a.part_index == part)?;
        Some((att, mailmux_mime::extract_part(&raw, part)?))
    })
    .await
    .map_err(anyhow::Error::from)?
    .ok_or(ApiError::NotFound)?;
    if let Some(scanner) = st.virus_scanner.as_ref().filter(|_| !infected) {
        if let crate::clamav::Verdict::Infected { virus } = scanner.scan(&bytes).await {
            return Err(ApiError::Conflict(format!("virus found: {virus}")));
        }
    }
    Ok((att, bytes))
}

/// Longest side of an attached picture's small copy: sharp in a tile on a
/// phone, some tens of kB.
const THUMBNAIL: u32 = 480;

/// A small JPEG copy of an attached picture; 400 for what is none.
pub async fn attachment_thumbnail(State(st): State<AppState>, user: AuthUser, Path((at, part)): Path<(Within, u32)>) -> ApiResult<impl IntoResponse> {
    let (_, bytes) = file_of(&st, &user, &at, part, false).await?;
    let small = crate::api::theme_files::thumbnail(bytes, THUMBNAIL)
        .await?
        .ok_or_else(|| ApiError::BadRequest("not a picture that can be read".into()))?;
    Ok(([(header::CONTENT_TYPE, "image/jpeg"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")], small))
}

/// The text of an Office, PDF or text attachment, to look at without the
/// program for it; null when it has none.
pub async fn attachment_text(State(st): State<AppState>, user: AuthUser, Path((at, part)): Path<(Within, u32)>) -> ApiResult<Json<serde_json::Value>> {
    let (att, bytes) = file_of(&st, &user, &at, part, false).await?;
    let kind = crate::extract::Kind::of(att.filename.as_deref(), &att.content_type)
        .ok_or_else(|| ApiError::BadRequest("no text can be read from this kind of file".into()))?;
    let text = crate::extract::text(kind, &bytes).await;
    // Cut inside the last character at most, and trimmed.
    let cut = text.as_ref().is_some_and(|t| t.len() + 8 > crate::extract::MAX_TEXT);
    Ok(Json(json!({ "text": text, "cut": cut })))
}

#[derive(Deserialize)]
pub struct AttachmentParams {
    /// Hand it out even if the scanner finds a virus: it can be wrong.
    #[serde(default)]
    infected: bool,
}

pub async fn get_attachment(
    State(st): State<AppState>,
    user: AuthUser,
    Path((at, part)): Path<(Within, u32)>,
    Query(p): Query<AttachmentParams>,
) -> ApiResult<impl IntoResponse> {
    let (att, bytes) = file_of(&st, &user, &at, part, p.infected).await?;
    Ok((
        [
            // Always download, never render inline: attachment HTML/SVG must not run in our origin.
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_DISPOSITION, super::download_as(att.filename.as_deref().unwrap_or("attachment"))),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        bytes,
    ))
}

#[derive(Deserialize)]
pub struct ZipParams {
    /// The files wanted, by part: `2,3,5`.
    parts: String,
}

/// Several files of a message in one zip file; a conflict when the scanner
/// finds a virus in one.
pub async fn attachments_zip(
    State(st): State<AppState>,
    user: AuthUser,
    Path(at): Path<Within>,
    Query(p): Query<ZipParams>,
) -> ApiResult<impl IntoResponse> {
    let parts: std::collections::BTreeSet<u32> =
        p.parts.split(',').map(str::parse).collect::<Result<_, _>>().map_err(|_| ApiError::BadRequest("parts: 2,3,5".into()))?;
    let raw = at.load(&st, user.id).await?;
    let files = tokio::task::spawn_blocking(move || {
        let all = mailmux_mime::parse(&raw).attachments;
        let wanted = all.into_iter().filter(|a| parts.contains(&a.part_index));
        wanted.filter_map(|a| Some((a.filename.unwrap_or_default(), mailmux_mime::extract_part(&raw, a.part_index)?))).collect::<Vec<_>>()
    })
    .await
    .map_err(anyhow::Error::from)?;
    if files.is_empty() {
        return Err(ApiError::NotFound);
    }
    if let Some(scanner) = st.virus_scanner.as_ref() {
        for (name, bytes) in &files {
            if let crate::clamav::Verdict::Infected { virus } = scanner.scan(bytes).await {
                return Err(ApiError::Conflict(format!("virus found in {name}: {virus}")));
            }
        }
    }
    let zip = tokio::task::spawn_blocking(move || zipped(files)).await.map_err(anyhow::Error::from)?.map_err(anyhow::Error::from)?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/zip"),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"attachments.zip\""),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        zip,
    ))
}

/// A zip file of `files`. Their names come from the sender: never a path, and
/// told apart when they are the same.
fn zipped(files: Vec<(String, Vec<u8>)>) -> zip::result::ZipResult<Vec<u8>> {
    use std::io::Write;
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut taken = std::collections::HashSet::new();
    for (name, bytes) in files {
        let name = name.replace(|c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c), "_");
        let name = match name.trim_matches(['.', ' ']) {
            "" => "attachment",
            n => n,
        };
        let (stem, ext) = match name.rfind('.') {
            Some(i) if i > 0 => name.split_at(i),
            _ => (name, ""),
        };
        let mut free = name.to_string();
        let mut n = 2;
        while !taken.insert(free.to_lowercase()) {
            free = format!("{stem} ({n}){ext}");
            n += 1;
        }
        out.start_file(free, zip::write::SimpleFileOptions::default())?;
        out.write_all(&bytes)?;
    }
    Ok(out.finish()?.into_inner())
}

#[derive(Deserialize)]
pub struct FlagUpdate {
    seen: Option<bool>,
    flagged: Option<bool>,
    /// As in `ThreadActionRequest`; for a whole conversation only.
    as_of: Option<chrono::DateTime<Utc>>,
}

#[derive(Deserialize)]
pub struct SnoozeRequest {
    thread_ids: Vec<Uuid>,
    /// When the threads come back; null brings them back now.
    until: Option<DateTime<Utc>>,
    /// As in `ThreadActionRequest`: conversations with newer mail stay.
    as_of: Option<chrono::DateTime<Utc>>,
}

/// Snooze threads (local only: providers have no snooze). The inbox hides
/// them until `until`, then they return at the top.
pub async fn snooze_threads(
    State(st): State<AppState>,
    user: AuthUser,
    Json(req): Json<SnoozeRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    if req.thread_ids.is_empty() || req.thread_ids.len() > 1000 {
        return Err(ApiError::BadRequest("thread_ids: 1 to 1000".into()));
    }
    if let Some(until) = req.until {
        let now = Utc::now();
        if until <= now || until > now + chrono::Duration::days(3660) {
            return Err(ApiError::BadRequest("until must be in the next ten years".into()));
        }
    }
    let mut tx = st.store.user_tx(user.id).await?;
    let newer = match req.as_of {
        Some(t) => messages::newer_than(&mut tx, &req.thread_ids, t).await?,
        None => Vec::new(),
    };
    let ids: Vec<ThreadId> = req.thread_ids.into_iter().filter(|t| !newer.contains(t)).map(ThreadId).collect();
    let changed = messages::snooze_threads(&mut tx, user.id, &ids, req.until).await?;
    tx.commit().await?;
    if !changed.is_empty() {
        st.notify(user.id, crate::state::Event::Changed { seq_hint: None });
    }
    Ok(Json(json!({ "changed": changed.len() })))
}

/// Thread-level read/star: one request for the whole conversation.
pub async fn update_thread_flags(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<FlagUpdate>,
) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let changed = messages::set_thread_flags(&mut tx, user.id, ThreadId(id), req.seen, req.flagged, req.as_of).await?;
    let mut touched = BTreeSet::new();
    for mid in &changed {
        touched.extend(queue_flags(&mut tx, user.id, *mid).await?);
    }
    tx.commit().await?;
    for account in touched {
        st.sync.actions_queued(account);
    }
    st.notify(user.id, crate::state::Event::Changed { seq_hint: None });
    Ok(Json(json!({ "ok": true, "changed": changed.len() })))
}

/// Queues the flags `id` has now for every copy of it; the accounts they are in.
async fn queue_flags(tx: &mut mailmux_store::Tx, user: mailmux_core::UserId, id: MessageId) -> ApiResult<Vec<mailmux_core::AccountId>> {
    queue_marks(tx, user, id, vec![]).await
}

/// Tells the provider, and so other mail programs, that `id` was answered or
/// forwarded.
pub(crate) async fn answered(st: &AppState, user: mailmux_core::UserId, id: MessageId, forwarded: bool) -> ApiResult<()> {
    let mut tx = st.store.user_tx(user).await?;
    if !forwarded {
        messages::set_answered(&mut tx, id).await?;
    }
    let touched = queue_marks(&mut tx, user, id, if forwarded { vec!["$Forwarded".into()] } else { vec![] }).await?;
    tx.commit().await?;
    for account in touched {
        st.sync.actions_queued(account);
    }
    Ok(())
}

async fn queue_marks(tx: &mut mailmux_store::Tx, user: mailmux_core::UserId, id: MessageId, keywords: Vec<String>) -> ApiResult<Vec<mailmux_core::AccountId>> {
    let row = messages::get_message(tx, id).await?;
    let flags = Flags { seen: row.is_seen, flagged: row.is_flagged, answered: row.is_answered, draft: row.is_draft, keywords };
    let mut touched = Vec::new();
    for (account, remote_id) in messages::message_copies(tx, id).await? {
        actions::enqueue(tx, user, account, &RemoteAction::SetFlags { remote_id, flags: flags.clone() }).await?;
        touched.push(account);
    }
    Ok(touched)
}

#[derive(Deserialize)]
pub struct ManyFlags {
    thread_ids: Vec<Uuid>,
    #[serde(flatten)]
    flags: FlagUpdate,
}

/// [`update_thread_flags`] for several conversations. `threads` are those it
/// changed, for an undo.
pub async fn update_many_flags(State(st): State<AppState>, user: AuthUser, Json(req): Json<ManyFlags>) -> ApiResult<Json<serde_json::Value>> {
    if req.thread_ids.is_empty() || req.thread_ids.len() > 500 {
        return Err(ApiError::BadRequest("thread_ids: 1 to 500".into()));
    }
    let f = req.flags;
    let mut tx = st.store.user_tx(user.id).await?;
    let (mut changed, mut threads, mut touched) = (0, Vec::new(), BTreeSet::new());
    for id in req.thread_ids {
        let ids = match messages::set_thread_flags(&mut tx, user.id, ThreadId(id), f.seen, f.flagged, f.as_of).await {
            Ok(ids) if ids.is_empty() => continue,
            Ok(ids) => ids,
            // Merged or deleted since the list was loaded.
            Err(mailmux_store::StoreError::NotFound) => continue,
            Err(e) => return Err(e.into()),
        };
        changed += ids.len();
        threads.push(id);
        for m in ids {
            touched.extend(queue_flags(&mut tx, user.id, m).await?);
        }
    }
    tx.commit().await?;
    for account in touched {
        st.sync.actions_queued(account);
    }
    if changed > 0 {
        st.notify(user.id, crate::state::Event::Changed { seq_hint: None });
    }
    Ok(Json(json!({ "changed": changed, "threads": threads })))
}

/// Update flags locally at once, then push to every provider copy in the background.
pub async fn update_flags(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<FlagUpdate>,
) -> ApiResult<Json<serde_json::Value>> {
    let id = MessageId(id);
    let mut tx = st.store.user_tx(user.id).await?;
    messages::set_local_flags(&mut tx, user.id, id, req.seen, req.flagged).await?;
    let touched = queue_flags(&mut tx, user.id, id).await?;
    tx.commit().await?;
    for account in touched {
        st.sync.actions_queued(account);
    }
    st.notify(user.id, crate::state::Event::Changed { seq_hint: None });
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct SearchParams {
    q: String,
    limit: Option<i64>,
    /// Keyset cursor: `last_date` and `id` of the last thread already shown.
    before: Option<DateTime<Utc>>,
    before_id: Option<Uuid>,
    /// Only messages of this account, or of the accounts in this group.
    account: Option<Uuid>,
    address: Option<String>,
    group: Option<Uuid>,
    /// By what the plain words mean, best first.
    #[serde(default)]
    meaning: bool,
    /// The user's time zone (see [`start_of`]).
    tz: Option<String>,
}

#[derive(Serialize)]
pub struct SearchResponse {
    threads: Vec<ThreadSummary>,
    highlight: Vec<String>,
    /// This server can search by meaning.
    meaning: bool,
    /// Found by meaning: best first, a single page.
    #[serde(skip_serializing_if = "Option::is_none")]
    by_meaning: Option<ByMeaning>,
    /// Nothing has the words: these have longer ones that begin like them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    begins: bool,
}

#[derive(Serialize)]
pub struct ByMeaning {
    /// Messages not read yet, which this search cannot find.
    pending: i64,
}

pub async fn search(State(st): State<AppState>, user: AuthUser, Query(p): Query<SearchParams>) -> ApiResult<Json<SearchResponse>> {
    let node = mailmux_search::parse(&p.q).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let mut tx = st.store.search_tx(user.id).await?;
    let within = within(&mut tx, p.account, p.address.as_deref(), p.group).await?;
    let limit = p.limit.unwrap_or(50).clamp(1, 200);
    if p.meaning {
        let e = st.embedder.as_ref().ok_or_else(|| ApiError::BadRequest("search by meaning is not set up".into()))?;
        let (words, rest) = mailmux_search::split_words(&node);
        // With only filters there is no meaning to look for.
        if !words.is_empty() {
            tx.commit().await?;
            let to = e.search_vector(&words).await?;
            let mut tx = st.store.search_tx(user.id).await?;
            let filter = mailmux_search::build_where(&rest, 1);
            let where_sql = scoped(&filter.sql, &node, within.as_deref());
            let next = 1 + filter.params.len();
            let found = vectors::nearest(&mut tx, &where_sql, |q| bind(q, filter.params, p.tz.as_deref()), next, e.model(), &to, limit.min(MAX_BY_MEANING)).await?;
            let ids: Vec<Uuid> = e.good(found).into_iter().map(|t| t.0 .0).collect();
            let page = messages::SearchPage { before: None, before_id: None, next_placeholder: 3 };
            let mut threads = messages::search_threads(&mut tx, "m.thread_id = ANY($2)", |q| q.bind(ids.clone()), MAX_BY_MEANING, page).await?;
            threads.sort_by_key(|t| ids.iter().position(|i| *i == t.id.0));
            let pending = vectors::pending(&mut tx, e.model(), e.outside).await?;
            tx.commit().await?;
            return Ok(Json(SearchResponse { threads, highlight: vec![], meaning: true, by_meaning: Some(ByMeaning { pending }), begins: false }));
        }
    }
    let after = (p.before, p.before_id.map(ThreadId));
    let tz = p.tz.as_deref();
    let mut threads = found(&mut tx, &node, within.as_deref(), tz, after, limit).await?;
    let mut begins = false;
    if threads.is_empty() {
        // Nothing at all, not only on this page.
        let none = after.0.is_none() || found(&mut tx, &node, within.as_deref(), tz, (None, None), 1).await?.is_empty();
        if let Some(wider) = mailmux_search::widened(&node).filter(|_| none) {
            threads = found(&mut tx, &wider, within.as_deref(), tz, after, limit).await?;
            begins = !threads.is_empty();
        }
    }
    tx.commit().await?;
    Ok(Json(SearchResponse { threads, highlight: mailmux_search::highlight_terms(&node), meaning: st.embedder.is_some(), by_meaning: None, begins }))
}

async fn found(
    tx: &mut mailmux_store::Tx,
    node: &mailmux_search::Node,
    within: Option<&str>,
    tz: Option<&str>,
    (before, before_id): (Option<DateTime<Utc>>, Option<ThreadId>),
    limit: i64,
) -> ApiResult<Vec<messages::ThreadSummary>> {
    let filter = mailmux_search::build_where(node, 2);
    let where_sql = scoped(&filter.sql, node, within);
    let page = messages::SearchPage { before, before_id, next_placeholder: 2 + filter.params.len() };
    Ok(messages::search_threads(tx, &where_sql, |q| bind(q, filter.params, tz), limit, page).await?)
}

/// Conversations found by meaning, at most: further ones hardly fit.
const MAX_BY_MEANING: i64 = 50;

/// SQL condition for the messages of an account or one address of it, else
/// of a group.
pub(super) async fn within(
    tx: &mut mailmux_store::Tx,
    account: Option<Uuid>,
    address: Option<&str>,
    group: Option<Uuid>,
) -> ApiResult<Option<String>> {
    Ok(match (account, group) {
        (Some(a), _) if address.is_some() => address.map(|x| groups::address_filter(a, x)),
        // Uuids print as plain hex and dashes, so they are safe to inline;
        // binding them would shift the filter's numbered placeholders.
        (Some(a), _) => Some(format!("m.account_id = '{a}'::uuid")),
        (None, Some(g)) => Some(groups::get(tx, g).await?.ok_or(ApiError::NotFound)?.filter()),
        (None, None) => None,
    })
}

/// The filter, only [`within`] a part of the mail. Like Gmail, trash and spam are excluded
/// unless the query names a location.
pub(super) fn scoped(filter: &str, node: &mailmux_search::Node, within: Option<&str>) -> String {
    let mut sql = filter.to_string();
    if !mailmux_search::has_location_filter(node) {
        sql.push_str(
            " AND NOT EXISTS (SELECT 1 FROM message_mailboxes mmx JOIN mailboxes mbx ON mbx.id = mmx.mailbox_id
               WHERE mmx.message_id = m.id AND mbx.role IN ('trash', 'spam'))",
        );
    }
    if let Some(within) = within {
        sql.push_str(&format!(" AND {within}"));
    }
    sql
}

type PgQuery<'q> = sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>;

/// When a day begins for the user: `tz` is the name of their time zone, or an
/// offset (`+02:00`) where that is all the app knows. None: by the database's
/// clock.
fn start_of(day: NaiveDate, tz: Option<&str>) -> Option<DateTime<Utc>> {
    let tz = tz?;
    if let Ok(offset) = tz.parse::<FixedOffset>() {
        return Some(offset.from_local_datetime(&day.and_time(NaiveTime::MIN)).earliest()?.to_utc());
    }
    let zone = jiff::tz::TimeZone::get(tz).ok()?;
    let part = |n: u32| i8::try_from(n).ok();
    let day = jiff::civil::Date::new(i16::try_from(day.year()).ok()?, part(day.month())?, part(day.day())?).ok()?;
    // Where the clocks change at midnight, the day begins at one.
    let start = zone.to_timestamp(day.at(0, 0, 0, 0)).ok()?;
    DateTime::from_timestamp(start.as_second(), 0)
}

/// The start of a day for Postgres. Always as text: a statement is prepared
/// once for a connection, so its parameters must not change their type.
pub(super) fn day_text(day: NaiveDate, tz: Option<&str>) -> String {
    match start_of(day, tz) {
        Some(t) if (1..=9999).contains(&t.year()) => t.to_rfc3339(),
        _ if day.year() < 1 => "0001-01-01".into(),
        _ => day.to_string(),
    }
}

/// The user's time zone for a search that no app is asking, if it has days.
pub(super) async fn zone_for(tx: &mut mailmux_store::Tx, user: mailmux_core::UserId, params: &[mailmux_search::SqlParam]) -> ApiResult<Option<String>> {
    if !params.iter().any(|p| matches!(p, mailmux_search::SqlParam::Date(_))) {
        return Ok(None);
    }
    Ok(mailmux_store::ui_prefs::time_zone(tx, user).await?)
}

pub(super) fn bind<'q>(mut q: PgQuery<'q>, params: Vec<mailmux_search::SqlParam>, tz: Option<&str>) -> PgQuery<'q> {
    for p in params {
        q = match p {
            mailmux_search::SqlParam::Text(s) => q.bind(s),
            mailmux_search::SqlParam::Int4(i) => q.bind(i),
            mailmux_search::SqlParam::Int8(i) => q.bind(i),
            mailmux_search::SqlParam::Date(d) => q.bind(day_text(d, tz)),
        };
    }
    q
}

/// Unread inbox conversations per account and group, for the switcher.
pub async fn unread(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<messages::UnreadCounts>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let mut c = messages::unread_counts(&mut tx).await?;
    c.labels = mailmux_store::labels::unread_counts(&mut tx).await?.into_iter().collect();
    tx.commit().await?;
    Ok(Json(c))
}

#[derive(Deserialize)]
pub struct ChangesParams {
    since: i64,
    limit: Option<i64>,
}

/// Catch-up for clients that were offline: everything after their cursor.
pub async fn changes(
    State(st): State<AppState>,
    user: AuthUser,
    Query(p): Query<ChangesParams>,
) -> ApiResult<Json<Vec<messages::Change>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let c = messages::changes_since(&mut tx, p.since, p.limit.unwrap_or(1000)).await?;
    tx.commit().await?;
    Ok(Json(c))
}

/// Server-sent events: content-free change notifications for this user.
pub async fn events(
    State(st): State<AppState>,
    user: AuthUser,
) -> ([(header::HeaderName, &'static str); 1], Sse<impl Stream<Item = Result<SseEvent, Infallible>>>) {
    let uid = user.id;
    let admin = user.role == mailmux_store::users::Role::Admin;
    // Sent on connecting too, so a client that missed the change catches up.
    let disk = WatchStream::new(st.disk.subscribe()).map(move |s| {
        let level = if s.level == Level::Low && !admin { Level::Ok } else { s.level };
        let event = Event::Disk { level, free_mb: if admin { s.free_mb } else { 0 } };
        Ok(SseEvent::default().json_data(&event).unwrap_or_default())
    });
    let clock = WatchStream::new(st.clock.subscribe())
        .filter(move |_| admin)
        .map(|ahead_secs| Ok(SseEvent::default().json_data(&Event::Clock { ahead_secs }).unwrap_or_default()));
    let backups = WatchStream::new(st.backups.subscribe()).filter(move |_| admin).map(|f| {
        let event = Event::Backup { failing: f.backup, copy_failing: f.copy };
        Ok(SseEvent::default().json_data(&event).unwrap_or_default())
    });
    let updates = WatchStream::new(st.updates.subscribe()).filter(move |_| admin).map(|f| {
        let event = Event::Update { version: f.latest.map(|r| r.version) };
        Ok(SseEvent::default().json_data(&event).unwrap_or_default())
    });
    let apps = WatchStream::new(st.updates.subscribe())
        .filter_map(|f| f.apps)
        .map(|a| Ok(SseEvent::default().json_data(Event::Apps(a)).unwrap_or_default()));
    let stream = BroadcastStream::new(st.events.subscribe()).filter_map(move |ev| match ev {
        Ok(e) if e.user == uid => Some(Ok(SseEvent::default().json_data(&e.event).unwrap_or_default())),
        // Lagged receivers get a generic "changed" so the client re-syncs via /changes.
        Err(_) => Some(Ok(SseEvent::default().data(r#"{"type":"changed","seq_hint":null}"#))),
        _ => None,
    });
    // An open connection would keep the server from stopping.
    let mut events = st.events.subscribe();
    let stop = async move {
        loop {
            match events.recv().await {
                Ok(e) if matches!(e.event, Event::ServerGoingDown) => break,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                _ => {}
            }
        }
        // After the event itself has gone out.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    };
    let live = futures::StreamExt::take_until(stream.merge(disk).merge(clock).merge(backups).merge(updates).merge(apps), Box::pin(stop));
    // nginx would otherwise hold the events back.
    ([(header::HeaderName::from_static("x-accel-buffering"), "no")], Sse::new(live).keep_alive(KeepAlive::default()))
}

#[cfg(test)]
mod within_tests {
    use super::Within;

    #[test]
    fn names_in_a_zip_file() {
        let files = ["a.pdf", "A.pdf", "../../etc/passwd", "", "", ".", "Città \u{1F600}.txt"].map(|n| (n.to_string(), n.as_bytes().to_vec()));
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(super::zipped(files.to_vec()).unwrap())).unwrap();
        let names: Vec<String> = (0..zip.len()).map(|i| zip.by_index(i).unwrap().name().unwrap().to_string()).collect();
        assert_eq!(names, ["a.pdf", "A (2).pdf", "_.._etc_passwd", "attachment", "attachment (2)", "attachment (3)", "Città \u{1F600}.txt"]);
    }

    #[test]
    fn mail_within_mail() {
        let id = "01a2b1d1-0c60-75a4-a734-7543fecb889b";
        let at = |s: &str| Within::try_from(s.to_string()).map(|w| (w.id.to_string(), w.parts));
        assert_eq!(at(id), Ok((id.into(), vec![])));
        assert_eq!(at(&format!("{id}.3.2")), Ok((id.into(), vec![3, 2])));
        for bad in ["", ".3", "x.3", &format!("{id}."), &format!("{id}.-1"), &format!("{id}.3/4"), &format!("{id}{}", ".1".repeat(9))] {
            assert!(at(bad).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_begins_where_the_user_is() {
        let at = |y, m, d, tz| start_of(NaiveDate::from_ymd_opt(y, m, d).unwrap(), tz).map(|t| t.format("%m-%d %H:%M").to_string());
        assert_eq!(at(2027, 1, 2, Some("Europe/Rome")).as_deref(), Some("01-01 23:00"));
        assert_eq!(at(2027, 7, 2, Some("Europe/Rome")).as_deref(), Some("07-01 22:00"));
        assert_eq!(at(2027, 1, 2, Some("America/New_York")).as_deref(), Some("01-02 05:00"));
        assert_eq!(at(2027, 1, 2, Some("+05:30")).as_deref(), Some("01-01 18:30"));
        // No midnight that day.
        assert_eq!(at(2023, 4, 28, Some("Africa/Cairo")).as_deref(), Some("04-27 22:00"));
        for unknown in [None, Some(""), Some("CET+1"), Some("'; DROP"), Some("+99:00")] {
            assert_eq!(at(2027, 1, 2, unknown), None, "{unknown:?}");
        }
        let text = |y, tz| day_text(NaiveDate::from_ymd_opt(y, 1, 1).unwrap(), tz);
        assert_eq!(text(2027, Some("+01:00")), "2026-12-31T23:00:00+00:00");
        assert_eq!(text(2027, None), "2027-01-01");
        assert_eq!(text(1, Some("+01:00")), "0001-01-01");
        assert_eq!(text(0, None), "0001-01-01");
    }

    /// On one connection, as the app and a rule may ask in turn.
    #[tokio::test]
    #[ignore = "needs MAILMUX_TEST_DATABASE_URL"]
    async fn days_with_and_without_a_time_zone() {
        let url = std::env::var("MAILMUX_TEST_DATABASE_URL").unwrap_or_else(|_| "postgres://mailmux:mailmux@localhost/mailmux".into());
        let store = mailmux_store::Store::connect(&url, 1).await.unwrap();
        store.migrate().await.unwrap();
        let mut tx = store.user_tx(mailmux_core::UserId::new()).await.unwrap();
        for day in ["2027/01/02", "0001/01/01", "9999/12/31"] {
            let node = mailmux_search::parse(&format!("after:{day} before:{day}")).unwrap();
            for tz in [None, Some("Europe/Rome"), None, Some("-11:00")] {
                let all = found(&mut tx, &node, None, tz, (None, None), 1).await;
                assert!(all.is_ok_and(|t| t.is_empty()), "{day} {tz:?}");
            }
        }
    }

    #[tokio::test]
    #[ignore = "needs MAILMUX_TEST_DATABASE_URL"]
    async fn without_an_app_the_users_days_still_count() {
        use mailmux_store::{ui_prefs, users};
        let url = std::env::var("MAILMUX_TEST_DATABASE_URL").unwrap_or_else(|_| "postgres://mailmux:mailmux@localhost/mailmux".into());
        let store = mailmux_store::Store::connect(&url, 2).await.unwrap();
        store.migrate().await.unwrap();
        let mut made = Vec::new();
        for zone in ["Europe/Rome", "+05:30"] {
            let id = mailmux_core::UserId::new();
            let email = format!("zone-{}@x.example", id.0);
            store.create_user(users::NewUser { id, email: &email, display_name: "Z", password_hash: None, role: users::Role::User, wrapped_dek: b"k" }).await.unwrap();
            let mut tx = store.user_tx(id).await.unwrap();
            ui_prefs::patch(&mut tx, id, &serde_json::json!({"time_zone": zone})).await.unwrap();
            tx.commit().await.unwrap();
            made.push((id, zone));
        }
        let params = |q: &str| mailmux_search::build_where(&mailmux_search::parse(q).unwrap(), 1).params;
        // Each their own, also where the transaction sees everybody's.
        let mut sys = store.system_tx().await.unwrap();
        for (u, zone) in &made {
            assert_eq!(zone_for(&mut sys, *u, &params("after:2027/01/02")).await.unwrap().as_deref(), Some(*zone));
            assert_eq!(zone_for(&mut sys, *u, &params("from:anna")).await.unwrap(), None);
        }
        sys.rollback().await.unwrap();
        for (u, _) in made {
            store.delete_user(u).await.unwrap();
        }
    }
}
