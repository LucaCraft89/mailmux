//! Reminders for sent messages nobody answered.

use axum::extract::{Path, State};
use axum::Json;
use mailmux_store::follow_ups::{self, FollowUp};
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, Event};

pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<FollowUp>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    Ok(Json(follow_ups::list(&mut tx).await?))
}

pub async fn remove(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    if !follow_ups::remove(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    tx.commit().await?;
    st.notify(user.id, Event::Changed { seq_hint: None });
    Ok(Json(json!({ "ok": true })))
}
