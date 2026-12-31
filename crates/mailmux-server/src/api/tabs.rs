//! Inbox tabs: the user's own ones, and mail put in another tab than its
//! headers say. All of it is Mailmux's; no provider is told.

use axum::extract::{Path, State};
use axum::Json;
use mailmux_store::tabs::{self, Tab, TabSender};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, Event};

const MAX_NAME: usize = 40;
const MAX_TABS: usize = 20;

fn clean_name(name: &str) -> ApiResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(ApiError::BadRequest(format!("name: 1 to {MAX_NAME} characters")));
    }
    Ok(name.to_string())
}

#[derive(Serialize)]
pub struct Tabs {
    tabs: Vec<Tab>,
    senders: Vec<TabSender>,
    /// Whose mail does not notify.
    quiet: Vec<String>,
}

pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Tabs>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let out = Tabs { tabs: tabs::list(&mut tx).await?, senders: tabs::senders(&mut tx).await?, quiet: tabs::quiet(&mut tx).await? };
    tx.commit().await?;
    Ok(Json(out))
}

#[derive(Deserialize)]
pub struct Named {
    name: String,
}

pub async fn create(State(st): State<AppState>, user: AuthUser, Json(req): Json<Named>) -> ApiResult<Json<Tab>> {
    let name = clean_name(&req.name)?;
    let mut tx = st.store.user_tx(user.id).await?;
    if tabs::list(&mut tx).await?.len() >= MAX_TABS {
        return Err(ApiError::BadRequest(format!("at most {MAX_TABS} tabs")));
    }
    let t = tabs::create(&mut tx, user.id, &name).await?;
    tx.commit().await?;
    st.notify(user.id, Event::Changed { seq_hint: None });
    Ok(Json(t))
}

pub async fn rename(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(req): Json<Named>) -> ApiResult<Json<Tab>> {
    let name = clean_name(&req.name)?;
    let mut tx = st.store.user_tx(user.id).await?;
    let t = tabs::rename(&mut tx, id, &name).await?;
    tx.commit().await?;
    st.notify(user.id, Event::Changed { seq_hint: None });
    Ok(Json(t))
}

pub async fn delete(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    tabs::delete(&mut tx, user.id, id).await?;
    tx.commit().await?;
    st.notify(user.id, Event::Changed { seq_hint: None });
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct MoveThreads {
    thread_ids: Vec<Uuid>,
    /// `null`: where they would go by themselves.
    tab: Option<String>,
    /// All mail of who wrote in them too, stored and to come.
    #[serde(default)]
    senders: bool,
}

/// Puts conversations in another inbox tab.
pub async fn move_threads(State(st): State<AppState>, user: AuthUser, Json(req): Json<MoveThreads>) -> ApiResult<Json<serde_json::Value>> {
    if req.thread_ids.is_empty() || req.thread_ids.len() > 1000 {
        return Err(ApiError::BadRequest("thread_ids: 1 to 1000".into()));
    }
    let mut tx = st.store.user_tx(user.id).await?;
    check(&mut tx, req.tab.as_deref()).await?;
    let mut senders = Vec::new();
    let mut changed = 0;
    if req.senders {
        senders = tabs::senders_of(&mut tx, &req.thread_ids).await?;
        changed += tabs::set_senders(&mut tx, user.id, &senders, req.tab.as_deref()).await?.len();
    }
    let ids = tabs::messages_of(&mut tx, &req.thread_ids).await?;
    changed += tabs::move_messages(&mut tx, user.id, &ids, req.tab.as_deref()).await?.len();
    tx.commit().await?;
    if changed > 0 {
        st.notify(user.id, Event::Changed { seq_hint: None });
    }
    Ok(Json(json!({ "senders": senders })))
}

#[derive(Deserialize)]
pub struct SetSender {
    address: String,
    /// `null`: back to what the headers say.
    tab: Option<String>,
}

pub async fn set_sender(State(st): State<AppState>, user: AuthUser, Json(req): Json<SetSender>) -> ApiResult<Json<serde_json::Value>> {
    if !req.address.contains('@') || req.address.len() > 320 {
        return Err(ApiError::BadRequest("address".into()));
    }
    let mut tx = st.store.user_tx(user.id).await?;
    check(&mut tx, req.tab.as_deref()).await?;
    tabs::set_senders(&mut tx, user.id, &[req.address], req.tab.as_deref()).await?;
    tx.commit().await?;
    st.notify(user.id, Event::Changed { seq_hint: None });
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct SetQuiet {
    tab: String,
    quiet: bool,
}

pub async fn set_quiet(State(st): State<AppState>, user: AuthUser, Json(req): Json<SetQuiet>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    check(&mut tx, Some(&req.tab)).await?;
    tabs::set_quiet(&mut tx, user.id, &req.tab, req.quiet).await?;
    tx.commit().await?;
    st.notify(user.id, Event::Changed { seq_hint: None });
    Ok(Json(json!({ "ok": true })))
}

async fn check(tx: &mut mailmux_store::Tx, tab: Option<&str>) -> ApiResult<()> {
    match tab {
        Some(t) if !tabs::exists(tx, t).await? => Err(ApiError::BadRequest("unknown tab".into())),
        _ => Ok(()),
    }
}
