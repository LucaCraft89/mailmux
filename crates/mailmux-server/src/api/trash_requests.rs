//! Mail an assistant asks to move to Trash: the user sees which, and decides.

use axum::extract::{Path, State};
use axum::Json;
use chrono::{DateTime, Utc};
use mailmux_core::MessageId;
use mailmux_store::messages::MessageRow;
use mailmux_store::trash_requests;
use serde::Serialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::actions::ThreadOp;
use super::auth::AuthUser;
use super::rules::Run;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, Event};

#[derive(Serialize)]
pub struct Request {
    id: Uuid,
    asked_by: String,
    created_at: DateTime<Utc>,
    messages: Vec<MessageRow>,
}

/// Oldest first, without what is in Trash or gone by now.
pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<Request>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let mut out = Vec::new();
    for r in trash_requests::list(&mut tx).await? {
        let messages = trash_requests::left(&mut tx, &r.message_ids).await?;
        if messages.is_empty() {
            trash_requests::take(&mut tx, r.id).await?;
        } else {
            out.push(Request { id: r.id, asked_by: r.asked_by, created_at: r.created_at, messages });
        }
    }
    tx.commit().await?;
    Ok(Json(out))
}

/// Moves the messages to Trash. `left`: how many could not be moved.
pub async fn approve(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let ids = trash_requests::take(&mut tx, id).await?.ok_or(ApiError::NotFound)?;
    let msgs: Vec<MessageId> = trash_requests::left(&mut tx, &ids).await?.iter().map(|m| m.id).collect();
    let mut run = Run::default();
    run.op(&mut tx, user.id, ThreadOp::Trash, None, &msgs).await?;
    let left = trash_requests::left(&mut tx, &ids).await?.len();
    run.changed = true;
    tx.commit().await?;
    run.finish(&st, user.id);
    Ok(Json(json!({ "moved": msgs.len() - left, "left": left })))
}

pub async fn decline(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    trash_requests::take(&mut tx, id).await?.ok_or(ApiError::NotFound)?;
    tx.commit().await?;
    st.notify(user.id, Event::Changed { seq_hint: None });
    Ok(Json(json!({ "ok": true })))
}
