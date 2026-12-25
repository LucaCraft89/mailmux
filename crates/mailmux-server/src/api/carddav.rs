//! CardDAV sources: address books on a server that Mailmux reads, and
//! writes to where the user wants that.

use std::time::Duration;

use axum::extract::{Path, State};
use axum::Json;
use mailmux_store::carddav::{self as store, Source};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::carddav;
use crate::error::{ApiError, ApiResult};
use crate::keys::carddav_aad;
use crate::state::AppState;

const MAX_SOURCES: usize = 10;
/// How long a request waits for a sync; it goes on in the background.
const WAIT: Duration = Duration::from_secs(12);

pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<Source>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let l = store::list(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(l))
}

#[derive(Deserialize)]
pub struct AddSource {
    url: String,
    username: String,
    password: String,
}

/// Checks the sign-in, saves the source and syncs it. The same address and
/// user name again replaces the password.
pub async fn add(State(st): State<AppState>, user: AuthUser, Json(req): Json<AddSource>) -> ApiResult<Json<Source>> {
    let bad = |e: carddav::DavError| ApiError::BadRequest(e.to_string());
    let username = req.username.trim();
    if username.is_empty() || req.password.is_empty() || username.len() > 500 || req.password.len() > 1000 || req.url.len() > 2000 {
        return Err(ApiError::BadRequest("url, username and password are needed".into()));
    }
    let url = carddav::parse_url(&req.url).map_err(bad)?;
    let mut tx = st.store.user_tx(user.id).await?;
    let have = store::list(&mut tx).await?;
    tx.commit().await?;
    if have.len() >= MAX_SOURCES && !have.iter().any(|s| s.url == url.as_str() && s.username == username) {
        return Err(ApiError::BadRequest(format!("at most {MAX_SOURCES} CardDAV accounts")));
    }
    carddav::check(&url, username, &req.password).await.map_err(bad)?;
    let dek = st.keys.dek(&st.store, user.id).await?;
    let enc = dek.encrypt(req.password.as_bytes(), &carddav_aad(user.id)).map_err(anyhow::Error::from)?;
    let mut tx = st.store.user_tx(user.id).await?;
    let id = store::put(&mut tx, user.id, url.as_str(), username, &enc).await?;
    tx.commit().await?;
    sync_and_get(&st, &user, id).await
}

#[derive(Deserialize)]
pub struct Options {
    /// Write changes made here to the server.
    write_back: bool,
}

pub async fn update(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(req): Json<Options>) -> ApiResult<Json<Source>> {
    let mut tx = st.store.user_tx(user.id).await?;
    store::set_write_back(&mut tx, id, req.write_back).await?;
    tx.commit().await?;
    sync_and_get(&st, &user, id).await
}

pub async fn sync(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Source>> {
    sync_and_get(&st, &user, id).await
}

async fn sync_and_get(st: &AppState, user: &AuthUser, id: Uuid) -> ApiResult<Json<Source>> {
    let mut tx = st.store.user_tx(user.id).await?;
    store::get(&mut tx, id).await?;
    tx.commit().await?;
    let (st2, uid) = (st.clone(), user.id);
    let task = tokio::spawn(async move {
        if let Err(e) = carddav::sync(&st2, uid, id).await {
            tracing::warn!(source = %id, error = ?e, "CardDAV sync failed");
        }
    });
    let _ = tokio::time::timeout(WAIT, task).await;
    let mut tx = st.store.user_tx(user.id).await?;
    let s = store::get(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Json(s))
}

pub async fn delete(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    store::delete(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}
