//! Contact groups (distribution lists): a name for a set of addresses that
//! the composer expands into recipients.

use axum::extract::{Path, State};
use axum::Json;
use mailmux_store::contact_groups::{self, ContactGroup};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

const MAX_NAME: usize = 100;
const MAX_MEMBERS: usize = 1000;
const MAX_GROUPS: usize = 500;

fn clean_name(name: &str) -> ApiResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(ApiError::BadRequest(format!("name: 1 to {MAX_NAME} characters")));
    }
    Ok(name.to_string())
}

fn clean_members(members: &[String]) -> ApiResult<Vec<String>> {
    let m = contact_groups::normalize_members(members);
    if m.len() > MAX_MEMBERS {
        return Err(ApiError::BadRequest(format!("at most {MAX_MEMBERS} members")));
    }
    if let Some(bad) = m.iter().find(|a| !crate::vcard::valid(a)) {
        return Err(ApiError::BadRequest(format!("not an email address: {bad}")));
    }
    Ok(m)
}

pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<ContactGroup>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let l = contact_groups::list(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(l))
}

#[derive(Deserialize)]
pub struct CreateGroup {
    name: String,
    #[serde(default)]
    members: Vec<String>,
}

pub async fn create(State(st): State<AppState>, user: AuthUser, Json(req): Json<CreateGroup>) -> ApiResult<Json<ContactGroup>> {
    let name = clean_name(&req.name)?;
    let members = clean_members(&req.members)?;
    let mut tx = st.store.user_tx(user.id).await?;
    if contact_groups::list(&mut tx).await?.len() >= MAX_GROUPS {
        return Err(ApiError::BadRequest(format!("at most {MAX_GROUPS} groups")));
    }
    let g = contact_groups::create(&mut tx, user.id, &name, &members).await?;
    tx.commit().await?;
    Ok(Json(g))
}

#[derive(Deserialize)]
pub struct UpdateGroup {
    name: Option<String>,
    members: Option<Vec<String>>,
}

pub async fn update(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateGroup>,
) -> ApiResult<Json<ContactGroup>> {
    let name = req.name.as_deref().map(clean_name).transpose()?;
    let members = req.members.as_deref().map(clean_members).transpose()?;
    let mut tx = st.store.user_tx(user.id).await?;
    let g = contact_groups::update(&mut tx, id, name.as_deref(), members.as_deref()).await?;
    tx.commit().await?;
    Ok(Json(g))
}

pub async fn delete(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    contact_groups::delete(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}
