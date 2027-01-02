//! Drafts kept by Mailmux, encrypted with the user's data key and synced
//! across their clients through the change feed. Saves carry the revision the
//! client edited; a save based on an older revision gets 409 and the current
//! draft, so two devices never silently overwrite each other.

use axum::extract::{Path, Query, State};
use axum::Json;
use chrono::{DateTime, Utc};
use mailmux_core::{AccountId, MessageId, UserId};
use mailmux_store::{accounts, contacts, drafts, messages, StoreError};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::api::send::{already, parse_recipient, send_or_queue, SendRequest, SendTiming};
use crate::error::{ApiError, ApiResult};
use crate::keys::draft_aad;
use crate::state::{AppState, Event};

/// Body of a draft (what gets encrypted).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DraftContent {
    #[serde(default)]
    pub to: Vec<String>,
    #[serde(default)]
    pub cc: Vec<String>,
    #[serde(default)]
    pub bcc: Vec<String>,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub text: String,
    pub html: Option<String>,
    /// One of the account's `aliases` to write from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub in_reply_to_message: Option<Uuid>,
    #[serde(default)]
    pub attachments: Vec<crate::api::uploads::AttachmentRef>,
    /// How the client edits the body ("markdown", "html", "plain"); kept
    /// for reopening, not used when sending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// What the user typed in that format (Markdown or HTML source); `text`
    /// and `html` are what gets sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// As in a send request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remind_days: Option<u16>,
    /// As in a send request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ask_receipt: bool,
    /// As in a send request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub track_opens: bool,
    /// As in a send request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_of: Option<Uuid>,
    /// As in a send request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub encrypt: bool,
    /// The assistant that asks to send this. Gone once a client saves over
    /// it: then it is the user's own draft.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_by: Option<String>,
}

impl DraftContent {
    pub fn upload_ids(&self) -> Vec<Uuid> {
        self.attachments.iter().map(|a| a.upload_id).collect()
    }
}

#[derive(Serialize)]
pub struct Draft {
    id: Uuid,
    account_id: Option<Uuid>,
    revision: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    #[serde(flatten)]
    content: DraftContent,
    /// With `asked_by`: recipients the user has never written to.
    #[serde(skip_serializing_if = "Option::is_none")]
    new_recipients: Option<Vec<String>>,
}

#[derive(Deserialize)]
pub struct SaveRequest {
    account_id: Option<Uuid>,
    /// Required on update: the revision this edit started from.
    revision: Option<i64>,
    #[serde(flatten)]
    content: DraftContent,
}

const MAX_DRAFT_BYTES: usize = 5 << 20;

async fn open(st: &AppState, user: UserId, row: drafts::DraftRow) -> ApiResult<Draft> {
    let dek = st.keys.dek(&st.store, user).await?;
    let plain = dek.decrypt(&row.content_enc, &draft_aad(user, row.id)).map_err(anyhow::Error::from)?;
    let content: DraftContent = serde_json::from_slice(&plain).map_err(anyhow::Error::from)?;
    Ok(Draft {
        id: row.id,
        account_id: row.account_id.map(|a| a.0),
        revision: row.revision,
        created_at: row.created_at,
        updated_at: row.updated_at,
        content,
        new_recipients: None,
    })
}

async fn seal(st: &AppState, user: UserId, id: Uuid, c: &DraftContent) -> ApiResult<Vec<u8>> {
    let plain = serde_json::to_vec(c).map_err(anyhow::Error::from)?;
    if plain.len() > MAX_DRAFT_BYTES {
        return Err(ApiError::BadRequest("draft is too large".into()));
    }
    let dek = st.keys.dek(&st.store, user).await?;
    Ok(dek.encrypt(&plain, &draft_aad(user, id)).map_err(anyhow::Error::from)?)
}

#[derive(Deserialize)]
pub struct ListParams {
    limit: Option<i64>,
    /// Only what an assistant asks to send.
    #[serde(default)]
    asked: bool,
}

pub async fn list(State(st): State<AppState>, user: AuthUser, Query(p): Query<ListParams>) -> ApiResult<Json<Vec<Draft>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let rows = drafts::list(&mut tx, p.asked, p.limit.unwrap_or(100)).await?;
    tx.commit().await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(reviewed(&st, user.id, open(&st, user.id, r).await?).await?);
    }
    Ok(Json(out))
}

/// Adds what the user should know before approving a message.
async fn reviewed(st: &AppState, user: UserId, mut d: Draft) -> ApiResult<Draft> {
    if d.content.asked_by.is_some() {
        let c = &d.content;
        let to: Vec<String> = [&c.to, &c.cc, &c.bcc].into_iter().flatten().filter_map(|a| Some(parse_recipient(a)?.1.to_lowercase())).collect();
        let mut tx = st.store.user_tx(user).await?;
        let known = contacts::written_to(&mut tx, &to).await?;
        tx.commit().await?;
        d.new_recipients = Some(to.into_iter().filter(|a| !known.contains(a)).collect());
    }
    Ok(d)
}

pub async fn get(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Draft>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let row = drafts::get(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Json(reviewed(&st, user.id, open(&st, user.id, row).await?).await?))
}

pub async fn create(State(st): State<AppState>, user: AuthUser, Json(mut req): Json<SaveRequest>) -> ApiResult<Json<Draft>> {
    req.content.asked_by = None;
    let row = add(&st, user.id, req.account_id, &req.content).await?;
    Ok(Json(open(&st, user.id, row).await?))
}

/// Stores a new draft and tells the user's clients.
pub(crate) async fn add(st: &AppState, user: UserId, account: Option<Uuid>, content: &DraftContent) -> ApiResult<drafts::DraftRow> {
    let id = Uuid::now_v7();
    let enc = seal(st, user, id, content).await?;
    let mut tx = st.store.user_tx(user).await?;
    if let Some(a) = account {
        accounts::get_account(&mut tx, AccountId(a)).await?; // must be the caller's
    }
    let row = drafts::create(&mut tx, user, id, account.map(AccountId), &enc, &content.upload_ids(), content.asked_by.is_some()).await?;
    tx.commit().await?;
    st.notify(user, Event::Changed { seq_hint: None });
    Ok(row)
}

pub async fn update(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(mut req): Json<SaveRequest>,
) -> ApiResult<Json<Draft>> {
    let revision = req.revision.ok_or_else(|| ApiError::BadRequest("revision is required".into()))?;
    req.content.asked_by = None;
    let enc = seal(&st, user.id, id, &req.content).await?;
    let mut tx = st.store.user_tx(user.id).await?;
    if let Some(a) = req.account_id {
        accounts::get_account(&mut tx, AccountId(a)).await?;
    }
    let row = drafts::update(&mut tx, user.id, id, revision, req.account_id.map(AccountId), &enc, &req.content.upload_ids()).await?;
    tx.commit().await?;
    st.notify(user.id, Event::Changed { seq_hint: None });
    Ok(Json(open(&st, user.id, row).await?))
}

pub async fn delete(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let gone = drafts::delete(&mut tx, user.id, id).await?;
    tx.commit().await?;
    if !gone {
        return Err(ApiError::NotFound);
    }
    st.notify(user.id, Event::Changed { seq_hint: None });
    Ok(Json(json!({ "ok": true })))
}

#[derive(Default, Deserialize)]
pub struct OfMessage {
    /// A message the user sent, as a new one.
    #[serde(default)]
    again: bool,
    /// Only to these.
    to: Option<Vec<String>>,
}

/// `POST /messages/{id}/draft`: a draft from another mail program, to go on
/// writing here. The one made of it before, if there is one. Or a sent
/// message, to send again.
pub async fn of_message(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, body: Option<Json<OfMessage>>) -> ApiResult<Json<Draft>> {
    let (row, raw, encrypted) = crate::openpgp::load_open(&st, user.id, MessageId(id)).await?;
    let OfMessage { again, to } = body.map(|Json(b)| b).unwrap_or_default();
    if !again && !row.is_draft {
        return Err(ApiError::BadRequest("the message is no draft".into()));
    }
    let mut tx = st.store.user_tx(user.id).await?;
    if again && (row.is_draft || !accounts::own_addresses(&mut tx).await?.contains(&row.from_addr.trim().to_lowercase())) {
        return Err(ApiError::BadRequest("the message is not one you sent".into()));
    }
    let known = if again { Vec::new() } else { drafts::list(&mut tx, false, 500).await? };
    let acc = accounts::get_account(&mut tx, row.account_id).await?;
    tx.commit().await?;
    for r in known {
        let d = open(&st, user.id, r).await?;
        // Unless it was written on over there since.
        if d.content.draft_of == Some(id) && row.date.is_none_or(|at| at <= d.updated_at) {
            return Ok(Json(d));
        }
    }
    let (files, parsed) = crate::api::uploads::files_of(&st, user.id, raw, false).await?;
    let list = |l: &[mailmux_mime::EmailAddress]| -> Vec<String> {
        l.iter()
            .map(|a| match &a.name {
                Some(n) if !n.is_empty() => format!("{} <{}>", n.replace(['"', '<', '>'], ""), a.address),
                _ => a.address.clone(),
            })
            .filter(|a| parse_recipient(a).is_some())
            .collect()
    };
    let mut tx = st.store.user_tx(user.id).await?;
    let answers = match parsed.in_reply_to.first() {
        Some(id) => messages::by_message_id(&mut tx, id).await?,
        None => None,
    };
    tx.commit().await?;
    let html = parsed.html_body.filter(|h| mailmux_mime::html_depth(h) <= mailmux_mime::MAX_HTML_NESTING);
    let source = tokio::task::spawn_blocking(move || mailmux_mime::markdown(&html?)).await.map_err(anyhow::Error::from)?;
    let only = to.map(|t| t.into_iter().filter(|a| parse_recipient(a).is_some()).collect::<Vec<_>>());
    let rest = |l: &[mailmux_mime::EmailAddress]| if only.is_some() { Vec::new() } else { list(l) };
    let content = DraftContent {
        cc: rest(&parsed.cc),
        bcc: rest(&parsed.bcc),
        to: only.clone().unwrap_or_else(|| list(&parsed.to)),
        subject: parsed.subject.clone().unwrap_or_default(),
        text: parsed.text_body.replace("\r\n", "\n"),
        from: parsed.from.map(|f| f.address.to_lowercase()).filter(|f| acc.aliases.contains(f)),
        in_reply_to_message: answers.map(|m| m.0),
        attachments: files.attachments,
        format: Some(if source.is_some() { "markdown" } else { "plain" }.into()),
        source,
        draft_of: (!again).then_some(id),
        encrypt: encrypted.is_some(),
        ..Default::default()
    };
    let row = add(&st, user.id, Some(row.account_id.0), &content).await?;
    Ok(Json(open(&st, user.id, row).await?))
}

#[derive(Deserialize)]
pub struct SendDraft {
    /// Only if the draft is still at this revision, the one the user saw.
    revision: Option<i64>,
    #[serde(flatten)]
    timing: SendTiming,
}

/// Send a draft as saved, then delete it. The draft stays if sending fails.
pub async fn send(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    body: Option<Json<SendDraft>>,
) -> ApiResult<Json<serde_json::Value>> {
    let (revision, timing) = body.map(|Json(b)| (b.revision, b.timing)).unwrap_or_default();
    // Asked again: the draft is gone by now.
    if let Some(done) = already(&st, user.id, &timing).await? {
        return Ok(Json(done));
    }
    let mut tx = st.store.user_tx(user.id).await?;
    let row = drafts::get(&mut tx, id).await?;
    tx.commit().await?;
    if revision.is_some_and(|r| r != row.revision) {
        return Err(StoreError::Conflict(format!("draft is at revision {}", row.revision)).into());
    }
    let d = open(&st, user.id, row).await?;
    let account_id = d.account_id.ok_or_else(|| ApiError::BadRequest("choose the account to send from".into()))?;
    let c = d.content;
    let req = SendRequest {
        account_id,
        from: c.from,
        remind_days: c.remind_days,
        ask_receipt: c.ask_receipt,
        track_opens: c.track_opens && !c.encrypt,
        draft_of: c.draft_of,
        encrypt: c.encrypt,
        to: c.to,
        cc: c.cc,
        bcc: c.bcc,
        subject: c.subject,
        text: c.text,
        html: c.html,
        in_reply_to_message: c.in_reply_to_message,
        answers: None,
        attachments: c.attachments,
        format: c.format,
        source: c.source,
    };
    // Queued counts as sent for the draft: undo hands the content back.
    let out = send_or_queue(&st, user.id, &req, &timing).await?;
    let mut tx = st.store.user_tx(user.id).await?;
    drafts::delete(&mut tx, user.id, id).await?;
    tx.commit().await?;
    st.notify(user.id, Event::Changed { seq_hint: None });
    Ok(Json(out))
}
