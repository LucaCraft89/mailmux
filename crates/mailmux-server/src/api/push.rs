//! Push subscription endpoints. See `crate::push` for delivery.

use axum::extract::{Path, State};
use axum::Json;
use mailmux_store::notices::{self, Notice};
use mailmux_store::push::{self, NewSubscription, PushSubscription};
use mailmux_store::quiet::{self, Quiet};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::push::{validate_subscription, PushEvent};
use crate::state::AppState;

/// What the notifications about new mail are for, for apps that show it. Only
/// what is still unread, one per conversation, newest first.
pub async fn mail(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<Notice>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let list = notices::list(&mut tx, 20).await?;
    tx.commit().await?;
    Ok(Json(list))
}

/// `applicationServerKey` for `pushManager.subscribe` (and UnifiedPush VAPID).
pub async fn vapid_key(State(st): State<AppState>, _user: AuthUser) -> ApiResult<Json<serde_json::Value>> {
    Ok(Json(json!({ "public_key": st.push.public_key(&st).await? })))
}

#[derive(Deserialize)]
pub struct Keys {
    p256dh: String,
    auth: String,
}

/// Same shape as the browser's `PushSubscription.toJSON()`, plus `kind` and a name.
#[derive(Deserialize)]
pub struct SubscribeRequest {
    #[serde(default = "default_kind")]
    kind: String,
    endpoint: String,
    keys: Keys,
    #[serde(default)]
    device_name: String,
}

fn default_kind() -> String {
    "webpush".into()
}

pub async fn subscribe(State(st): State<AppState>, user: AuthUser, Json(req): Json<SubscribeRequest>) -> ApiResult<Json<PushSubscription>> {
    if !matches!(req.kind.as_str(), "webpush" | "unifiedpush") {
        return Err(ApiError::BadRequest("kind must be webpush or unifiedpush".into()));
    }
    validate_subscription(&req.endpoint, &req.keys.p256dh, &req.keys.auth).map_err(ApiError::BadRequest)?;
    let name: String = req.device_name.chars().take(100).collect();
    let mut tx = st.store.user_tx(user.id).await?;
    let sub = push::upsert(
        &mut tx,
        user.id,
        &NewSubscription { kind: &req.kind, endpoint: &req.endpoint, p256dh: &req.keys.p256dh, auth: &req.keys.auth, device_name: &name, session: user.session_id },
    )
    .await?;
    tx.commit().await?;
    Ok(Json(sub))
}

pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<PushSubscription>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let subs = push::list(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(subs))
}

pub async fn delete(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let gone = push::delete(&mut tx, id).await?;
    tx.commit().await?;
    if !gone {
        return Err(ApiError::NotFound);
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct UnsubscribeRequest {
    endpoint: String,
}

/// A client that unsubscribed locally only knows its endpoint.
pub async fn unsubscribe(State(st): State<AppState>, user: AuthUser, Json(req): Json<UnsubscribeRequest>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    push::delete_endpoint(&mut tx, &req.endpoint).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

/// Send a test notification to all of the caller's devices.
pub async fn test(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<serde_json::Value>> {
    let (delivered, failed) = st.push.deliver(&st, user.id, &PushEvent::Test).await?;
    Ok(Json(json!({ "delivered": delivered, "failed": failed })))
}

/// Quiet hours; null until they are set.
pub async fn quiet(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Option<Quiet>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let q = quiet::get(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(q))
}

pub async fn set_quiet(State(st): State<AppState>, user: AuthUser, Json(q): Json<Quiet>) -> ApiResult<Json<serde_json::Value>> {
    if !q.valid() {
        return Err(ApiError::BadRequest("starts and ends are different minutes of the day, utc_offset is in minutes".into()));
    }
    let mut tx = st.store.user_tx(user.id).await?;
    quiet::set(&mut tx, user.id, &q).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}
