//! What takes up space, and how full an account is.

use axum::extract::{Path, Query, State};
use axum::Json;
use mailmux_core::AccountId;
use mailmux_store::{accounts, storage};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

const LARGEST: i64 = 100;

#[derive(Deserialize)]
pub struct Params {
    /// Largest conversations of this account only.
    account: Option<Uuid>,
}

pub async fn overview(State(st): State<AppState>, user: AuthUser, Query(p): Query<Params>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let used = storage::accounts(&mut tx).await?;
    let folders = storage::folders(&mut tx).await?;
    let largest = storage::largest(&mut tx, p.account, LARGEST).await?;
    tx.commit().await?;
    let accounts: Vec<_> = used
        .into_iter()
        .map(|a| {
            let own: Vec<_> = folders.iter().filter(|f| f.account_id == a.account_id).collect();
            json!({ "account_id": a.account_id, "messages": a.messages, "bytes": a.bytes, "folders": own })
        })
        .collect();
    Ok(Json(json!({ "accounts": accounts, "largest": largest })))
}

/// Asks the provider, so it can take a while.
pub async fn quota(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let acc = accounts::get_account(&mut tx, AccountId(id)).await?;
    tx.commit().await?;
    let provider = super::import::provider(&st, &acc).await?;
    let q = provider.quota().await.map_err(|e| ApiError::Upstream(e.to_string()))?;
    Ok(Json(json!({ "quota": q })))
}
