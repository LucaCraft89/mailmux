use axum::extract::{Path, State};
use axum::Json;
use mailmux_core::{AccountId, ProviderKind};
use mailmux_store::accounts::{self, Account};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::keys::account_aad;
use crate::state::AppState;

#[derive(Deserialize)]
pub struct NewAccount {
    provider: ProviderKind,
    email: String,
    #[serde(default)]
    display_name: String,
    /// Provider-specific settings including credentials (e.g. `ImapConfig`).
    config: serde_json::Value,
}

/// Add an account. Credentials are verified against the provider first, so a
/// typo fails here instead of surfacing later as a sync error.
pub async fn create(State(st): State<AppState>, user: AuthUser, Json(req): Json<NewAccount>) -> ApiResult<Json<Account>> {
    if !crate::providers::supported().contains(&req.provider) {
        return Err(ApiError::BadRequest(format!("provider {:?} is not available yet", req.provider)));
    }
    let provider = crate::providers::build(req.provider, &req.config).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    if let Err(e) = provider.check().await {
        if let Some(fp) = mailmux_imap::untrusted_certificate_fingerprint(&e) {
            return Err(ApiError::Conflict(format!("untrusted_certificate:{fp}")));
        }
        return Err(ApiError::Upstream(e.to_string()));
    }
    let dek = st.keys.dek(&st.store, user.id).await?;
    let enc = dek
        .encrypt(&serde_json::to_vec(&req.config).map_err(anyhow::Error::from)?, &account_aad(user.id))
        .map_err(anyhow::Error::from)?;
    let mut tx = st.store.user_tx(user.id).await?;
    let acc = accounts::create_account(&mut tx, user.id, req.provider, &req.email, &req.display_name, &enc).await?;
    tx.commit().await?;
    st.store
        .audit(Some(user.id), "user", "account.created", json!({ "account": acc.id, "provider": req.provider }), None)
        .await?;
    st.sync.reload();
    Ok(Json(acc))
}

pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<Account>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let list = accounts::list_accounts(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(list))
}

pub async fn delete(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let id = AccountId(id);
    st.sync.stop(id);
    let mut tx = st.store.user_tx(user.id).await?;
    if !accounts::delete_account(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    tx.commit().await?;
    st.store.audit(Some(user.id), "user", "account.deleted", json!({ "account": id }), None).await?;
    Ok(Json(json!({ "ok": true })))
}

/// Replace credentials (e.g. after "needs re-authentication") and restart sync.
pub async fn update_config(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(config): Json<serde_json::Value>,
) -> ApiResult<Json<serde_json::Value>> {
    let id = AccountId(id);
    let mut tx = st.store.user_tx(user.id).await?;
    let acc = accounts::get_account(&mut tx, id).await?;
    // OAuth accounts are re-authenticated through their sign-in flow. Letting a
    // user write their config would let them point token_url/api_base at their
    // own server and receive the admin's OAuth client secret on refresh.
    if !crate::providers::supported().contains(&acc.provider) {
        return Err(ApiError::BadRequest("this account is reconnected through its sign-in flow, not by editing its config".into()));
    }
    let provider = crate::providers::build(acc.provider, &config).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    provider.check().await.map_err(|e| ApiError::Upstream(e.to_string()))?;
    let dek = st.keys.dek(&st.store, user.id).await?;
    let enc = dek
        .encrypt(&serde_json::to_vec(&config).map_err(anyhow::Error::from)?, &account_aad(user.id))
        .map_err(anyhow::Error::from)?;
    accounts::update_account_config(&mut tx, id, &enc).await?;
    accounts::set_status(&mut tx, id, accounts::AccountStatus::Active, None).await?;
    tx.commit().await?;
    st.sync.stop(id);
    st.sync.reload();
    Ok(Json(json!({ "ok": true })))
}

pub async fn sync_now(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    accounts::get_account(&mut tx, AccountId(id)).await?; // ownership check via RLS
    tx.commit().await?;
    st.sync.sync_now(AccountId(id));
    Ok(Json(json!({ "ok": true })))
}
