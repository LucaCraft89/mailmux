//! Per-user UI preferences shared by all clients: `GET /prefs` and
//! `PATCH /prefs` with a JSON merge patch. Every change is announced to the
//! user's other clients as a `prefs_changed` event.

use axum::extract::State;
use axum::Json;
use mailmux_store::ui_prefs::{self, UiPrefs, MAX_DOC_BYTES};
use serde_json::Value;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, Event};

pub async fn get(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<UiPrefs>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let p = ui_prefs::get(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(p))
}

pub async fn patch(State(st): State<AppState>, user: AuthUser, Json(patch): Json<Value>) -> ApiResult<Json<UiPrefs>> {
    if !patch.is_object() {
        return Err(ApiError::BadRequest("prefs patch must be a JSON object".into()));
    }
    if serde_json::to_vec(&patch).map_or(usize::MAX, |v| v.len()) > MAX_DOC_BYTES {
        return Err(ApiError::BadRequest("prefs patch too large".into()));
    }
    let mut tx = st.store.user_tx(user.id).await?;
    let p = ui_prefs::patch(&mut tx, user.id, &patch).await?;
    tx.commit().await?;
    st.notify(user.id, Event::PrefsChanged { revision: p.revision });
    Ok(Json(p))
}
