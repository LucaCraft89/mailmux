//! Account groups: CRUD for named sets of accounts. The group inbox is
//! `GET /threads?group={id}`; search takes `group:Name`.

use axum::extract::{Path, State};
use axum::Json;
use mailmux_store::groups::{self, AccountGroup, GroupAddress};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

const MAX_NAME: usize = 64;

#[derive(Deserialize)]
pub struct GroupBody {
    name: String,
    #[serde(default)]
    account_ids: Vec<Uuid>,
    /// Single addresses of other accounts. Missing in older apps.
    addresses: Option<Vec<GroupAddress>>,
}

impl GroupBody {
    fn name(&self) -> ApiResult<&str> {
        let n = self.name.trim();
        if n.is_empty() || n.chars().count() > MAX_NAME {
            return Err(ApiError::BadRequest("invalid_group_name".into()));
        }
        Ok(n)
    }
}

pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<AccountGroup>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let list = groups::list(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(list))
}

pub async fn create(State(st): State<AppState>, user: AuthUser, Json(b): Json<GroupBody>) -> ApiResult<Json<AccountGroup>> {
    let name = b.name()?;
    let mut tx = st.store.user_tx(user.id).await?;
    let g = groups::create(&mut tx, user.id, name, &b.account_ids, b.addresses.as_deref().unwrap_or_default()).await?;
    tx.commit().await?;
    Ok(Json(g))
}

pub async fn update(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(b): Json<GroupBody>) -> ApiResult<Json<AccountGroup>> {
    let name = b.name()?;
    let mut tx = st.store.user_tx(user.id).await?;
    let g = groups::update(&mut tx, id, name, &b.account_ids, b.addresses.as_deref()).await?.ok_or(ApiError::NotFound)?;
    tx.commit().await?;
    Ok(Json(g))
}

#[derive(Deserialize)]
pub struct OrderBody {
    ids: Vec<Uuid>,
}

pub async fn reorder(State(st): State<AppState>, user: AuthUser, Json(b): Json<OrderBody>) -> ApiResult<Json<Vec<AccountGroup>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    groups::reorder(&mut tx, &b.ids).await?;
    let list = groups::list(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(list))
}

pub async fn delete(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    if !groups::delete(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}
