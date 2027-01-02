//! Account groups: CRUD for named sets of accounts. The group inbox is
//! `GET /threads?group={id}`; search takes `group:Name`.

use axum::extract::{Path, State};
use axum::Json;
use mailmux_store::groups::{self, AccountGroup, GroupAddress};
use mailmux_store::{saved_queries, ui_prefs};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, Event};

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
    let revision = ui_prefs::get(&mut tx).await?.revision;
    tx.commit().await?;
    // A saved search may name it.
    st.notify(user.id, Event::PrefsChanged { revision });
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
    let g = groups::get(&mut tx, id).await?.ok_or(ApiError::NotFound)?;
    if saved_queries::in_a_rule(&mut tx, user.id, saved_queries::Named::Group, &g.name).await? {
        return Err(ApiError::Conflict("used_in_rule".into()));
    }
    if !groups::delete(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}
