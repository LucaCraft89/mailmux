//! The user's queued messages: list, take back (undo/edit), send now.

use axum::extract::{Path, State};
use axum::Json;
use chrono::{DateTime, Utc};
use mailmux_store::outbox;
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::api::send::SendRequest;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, Event};

#[derive(Serialize)]
pub struct OutboxItem {
    id: Uuid,
    account_id: Uuid,
    to: Vec<String>,
    subject: String,
    send_at: DateTime<Utc>,
    status: String,
    attempts: i32,
    last_error: Option<String>,
}

pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<OutboxItem>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let rows = outbox::list(&mut tx).await?;
    tx.commit().await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let req = crate::outbox::open(&st, &r).await?;
        out.push(OutboxItem {
            id: r.id,
            account_id: r.account_id.0,
            to: req.to.iter().chain(&req.cc).chain(&req.bcc).cloned().collect(),
            subject: req.subject,
            send_at: r.send_at,
            status: r.status,
            attempts: r.attempts,
            last_error: r.last_error,
        });
    }
    Ok(Json(out))
}

/// Takes a message back before it goes (undo send, or edit a scheduled one):
/// the response is its content, for the composer. `409 already_sending` when
/// the sender has it right now.
pub async fn take(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<SendRequest>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let Some(row) = outbox::take(&mut tx, id).await? else {
        let busy = outbox::exists(&mut tx, id).await?;
        return Err(if busy { ApiError::Conflict("already_sending".into()) } else { ApiError::NotFound });
    };
    let req = crate::outbox::open(&st, &row).await?;
    tx.commit().await?;
    st.notify(user.id, Event::Changed { seq_hint: None });
    Ok(Json(req))
}

pub async fn send_now(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    if !outbox::send_now(&mut tx, id).await? {
        let busy = outbox::exists(&mut tx, id).await?;
        return Err(if busy { ApiError::Conflict("already_sending".into()) } else { ApiError::NotFound });
    }
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}
