//! The AI assistants a user connected, and their keys. What they can do with
//! them is in `mcp.rs`.

use axum::extract::{Path, State};
use axum::Json;
use mailmux_store::{accounts, agents, labels};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::{new_token, token_hash, AuthUser};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

const MAX_AGENTS: usize = 20;
/// Marks a key as Mailmux's, for people and for secret scanners.
const KEY_PREFIX: &str = "mailmux_agent_";

pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<agents::Agent>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let l = agents::list(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(l))
}

#[derive(Deserialize)]
pub struct NewAgent {
    name: String,
    /// Accounts it may read; null: all, also ones added later.
    account_ids: Option<Vec<Uuid>>,
    /// Only conversations with one of these labels; null: no such limit.
    label_ids: Option<Vec<Uuid>>,
    /// May also organise mail and write drafts.
    #[serde(default)]
    can_change: bool,
}

#[derive(Deserialize)]
pub struct UpdateAgent {
    can_change: bool,
}

/// The key is in this answer only.
pub async fn create(State(st): State<AppState>, user: AuthUser, Json(req): Json<NewAgent>) -> ApiResult<Json<serde_json::Value>> {
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(ApiError::BadRequest("name: 1 to 60 characters".into()));
    }
    let mut tx = st.store.user_tx(user.id).await?;
    if let Some(ids) = &req.account_ids {
        let own = accounts::list_accounts(&mut tx).await?;
        if ids.is_empty() || !ids.iter().all(|id| own.iter().any(|a| a.id.0 == *id)) {
            return Err(ApiError::BadRequest("account_ids: some of your accounts".into()));
        }
    }
    if let Some(ids) = &req.label_ids {
        let own = labels::list(&mut tx).await?;
        if ids.is_empty() || !ids.iter().all(|id| own.iter().any(|l| l.id == *id)) {
            return Err(ApiError::BadRequest("label_ids: some of your labels".into()));
        }
    }
    if agents::list(&mut tx).await?.len() >= MAX_AGENTS {
        return Err(ApiError::BadRequest(format!("at most {MAX_AGENTS} assistants")));
    }
    let key = format!("{KEY_PREFIX}{}", new_token());
    let limits = agents::Limits { accounts: req.account_ids.as_deref(), labels: req.label_ids.as_deref(), can_change: req.can_change };
    let agent = agents::create(&mut tx, user.id, name, &token_hash(&key), limits).await?;
    tx.commit().await?;
    st.store.audit(Some(user.id), "user", "agent.created", json!({ "agent": agent.id, "name": name, "can_change": req.can_change }), None).await?;
    Ok(Json(json!({ "agent": agent, "key": key })))
}

/// What it may do, from its next request on.
pub async fn update(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateAgent>,
) -> ApiResult<Json<agents::Agent>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let agent = agents::set_can_change(&mut tx, id, req.can_change).await?.ok_or(ApiError::NotFound)?;
    tx.commit().await?;
    st.store.audit(Some(user.id), "user", "agent.updated", json!({ "agent": id, "can_change": req.can_change }), None).await?;
    Ok(Json(agent))
}

pub async fn remove(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let found = agents::remove(&mut tx, id).await?;
    tx.commit().await?;
    if !found {
        return Err(ApiError::NotFound);
    }
    st.store.audit(Some(user.id), "user", "agent.removed", json!({ "agent": id }), None).await?;
    Ok(Json(json!({ "ok": true })))
}
