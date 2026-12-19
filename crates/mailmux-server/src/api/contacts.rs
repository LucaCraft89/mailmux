//! Recipient suggestions from the address book built during import.

use axum::extract::{Path, Query, State};
use axum::Json;
use mailmux_store::contacts::{self, Contact};
use serde::Deserialize;
use serde_json::json;

use crate::api::auth::AuthUser;
use crate::error::ApiResult;
use crate::state::AppState;

#[derive(Deserialize)]
pub struct SuggestParams {
    #[serde(default)]
    q: String,
    limit: Option<i64>,
}

pub async fn suggest(State(st): State<AppState>, user: AuthUser, Query(p): Query<SuggestParams>) -> ApiResult<Json<Vec<Contact>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let list = contacts::suggest(&mut tx, &p.q, p.limit.unwrap_or(8)).await?;
    tx.commit().await?;
    Ok(Json(list))
}

/// Stop suggesting an address.
pub async fn hide(State(st): State<AppState>, user: AuthUser, Path(email): Path<String>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    contacts::hide(&mut tx, user.id, &email).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}
