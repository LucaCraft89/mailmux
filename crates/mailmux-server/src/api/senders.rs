//! Blocked and allowed senders: per address or whole domain. Blocked mail
//! goes to Spam as it arrives and no rule touches it; allowed mail is taken
//! out of Spam when the provider put it there. Nothing is deleted.

use axum::extract::{Path, State};
use axum::Json;
use mailmux_core::MessageId;
use mailmux_store::senders::{self, SenderEntry};
use serde::Deserialize;
use serde_json::json;

use crate::api::actions::ThreadOp;
use crate::api::auth::AuthUser;
use crate::api::rules::Run;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, Event};

/// Most entries a user may have.
const MAX_ENTRIES: usize = 5000;
/// Mail already there that a new entry moves, newest first.
const APPLY_LIMIT: i64 = 2000;

pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<SenderEntry>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let l = senders::list(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(l))
}

#[derive(Deserialize)]
pub struct SetSender {
    /// An address, or `@domain` for a whole domain.
    pattern: String,
    /// `block` or `allow`.
    kind: String,
    /// Also move mail already there: blocked senders' out of the inbox,
    /// allowed senders' out of Spam. Default true.
    #[serde(default = "yes")]
    apply: bool,
}

fn yes() -> bool {
    true
}

pub async fn set(State(st): State<AppState>, user: AuthUser, Json(req): Json<SetSender>) -> ApiResult<Json<serde_json::Value>> {
    let pattern =
        senders::normalize(&req.pattern).ok_or_else(|| ApiError::BadRequest("pattern: an address or @domain".into()))?;
    let (kind, role, op) = match req.kind.as_str() {
        "block" => ("block", "inbox", ThreadOp::Spam),
        "allow" => ("allow", "spam", ThreadOp::Inbox),
        _ => return Err(ApiError::BadRequest("kind: block or allow".into())),
    };
    let mut tx = st.store.user_tx(user.id).await?;
    if senders::list(&mut tx).await?.len() >= MAX_ENTRIES && senders::verdict(&mut tx, &pattern).await?.is_none() {
        return Err(ApiError::BadRequest(format!("at most {MAX_ENTRIES} senders")));
    }
    let entry = senders::set(&mut tx, user.id, &pattern, kind).await?;
    let mut run = Run::default();
    let mut moved = 0;
    if req.apply {
        let found = senders::existing(&mut tx, &pattern, role, APPLY_LIMIT).await?;
        // A more precise entry (an address inside a blocked domain) wins.
        let hits = senders::matching(&mut tx, kind, role, &found).await?;
        if !hits.is_empty() {
            let msgs: Vec<MessageId> = hits.iter().copied().map(MessageId).collect();
            run.op(&mut tx, user.id, op, None, &msgs).await?;
            moved = hits.len();
        }
    }
    tx.commit().await?;
    run.finish(&st, user.id);
    st.notify(user.id, Event::Changed { seq_hint: None });
    Ok(Json(json!({ "entry": entry, "moved": moved })))
}

pub async fn remove(State(st): State<AppState>, user: AuthUser, Path(pattern): Path<String>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let found = senders::remove(&mut tx, &pattern).await?;
    tx.commit().await?;
    if !found {
        return Err(ApiError::NotFound);
    }
    Ok(Json(json!({ "ok": true })))
}
