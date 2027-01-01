//! Push subscription endpoints. See `crate::push` for delivery.

use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderName};
use axum::response::sse::{Event as SseEvent, Sse};
use axum::Json;
use futures::Stream;
use mailmux_store::notices::{self, Notice};
use mailmux_store::push::{self, NewSubscription, PushSubscription};
use mailmux_store::groups::GroupAddress;
use mailmux_store::quiet::{self, Quiet};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::push::{validate_subscription, PushEvent};
use crate::state::{AppState, Event};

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
    st.push.look(user.id);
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

/// Accounts and single addresses whose mail does not notify.
#[derive(serde::Serialize, Deserialize)]
pub struct QuietAccounts {
    account_ids: Vec<Uuid>,
    addresses: Vec<GroupAddress>,
}

pub async fn quiet_accounts(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<QuietAccounts>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let (account_ids, addresses) = quiet::accounts(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(QuietAccounts { account_ids, addresses }))
}

pub async fn set_quiet_accounts(State(st): State<AppState>, user: AuthUser, Json(q): Json<QuietAccounts>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    quiet::set_accounts(&mut tx, user.id, &q.account_ids, &q.addresses).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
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

/// How often a phone's connection says that it is still there. Each one wakes
/// the phone up a little; proxies often end what is silent for a minute.
const ALIVE: Duration = Duration::from_secs(50);

/// A notification that a phone gets later than this is worth a line in the log.
const LATE_SECS: i64 = 10;

#[derive(Deserialize)]
pub struct AppRequest {
    #[serde(default)]
    device_name: String,
}

/// The phone with this sign-in will get its notifications from `listen`.
pub async fn subscribe_app(State(st): State<AppState>, user: AuthUser, Json(req): Json<AppRequest>) -> ApiResult<Json<PushSubscription>> {
    let name: String = req.device_name.chars().take(100).collect();
    let mut tx = st.store.user_tx(user.id).await?;
    let sub = push::upsert(
        &mut tx,
        user.id,
        &NewSubscription { kind: push::APP, endpoint: &push::app_endpoint(user.session_id), p256dh: "", auth: "", device_name: &name, session: user.session_id },
    )
    .await?;
    tx.commit().await?;
    Ok(Json(sub))
}

pub async fn unsubscribe_app(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    push::delete_endpoint(&mut tx, &push::app_endpoint(user.session_id)).await?;
    tx.commit().await?;
    st.push.look(user.id);
    Ok(Json(json!({ "ok": true })))
}

struct Listening {
    st: AppState,
    user: AuthUser,
    last: i64,
    new: tokio::sync::broadcast::Receiver<mailmux_core::UserId>,
    events: tokio::sync::broadcast::Receiver<crate::state::UserEvent>,
    ready: std::collections::VecDeque<push::Waiting>,
    look: bool,
    quiet: u32,
}

impl Listening {
    /// The next thing to say; None: this is over.
    async fn next(&mut self) -> Option<SseEvent> {
        use tokio::sync::broadcast::error::RecvError;
        loop {
            if let Some((id, notice, queued)) = self.ready.pop_front() {
                self.last = id;
                let waited = (chrono::Utc::now() - queued).num_seconds();
                if waited >= LATE_SECS {
                    tracing::info!(waited_secs = waited, "a notification waited for its phone to connect");
                }
                return Some(SseEvent::default().id(id.to_string()).data(notice.to_string()));
            }
            if std::mem::take(&mut self.look) {
                match self.waiting().await {
                    Ok(Some(list)) => self.ready = list.into(),
                    // Signed out, or turned off.
                    Ok(None) => return None,
                    Err(e) => {
                        tracing::warn!(error = ?e, "cannot tell what waits for a phone");
                        return None;
                    }
                }
                continue;
            }
            let alive = tokio::time::sleep(ALIVE);
            tokio::pin!(alive);
            loop {
                tokio::select! {
                    u = self.new.recv() => match u {
                        Ok(u) if u != self.user.id => {}
                        Err(RecvError::Closed) => return None,
                        // Or too many to tell.
                        _ => { self.look = true; break }
                    },
                    e = self.events.recv() => match e {
                        Ok(e) if matches!(e.event, Event::ServerGoingDown) => return None,
                        Err(RecvError::Closed) => return None,
                        _ => {}
                    },
                    _ = &mut alive => {
                        // Now and then: is it still signed in?
                        self.quiet += 1;
                        self.look = self.quiet % 6 == 0;
                        return Some(SseEvent::default().comment(""));
                    }
                }
            }
        }
    }

    async fn waiting(&self) -> anyhow::Result<Option<Vec<push::Waiting>>> {
        let mut tx = self.st.store.user_tx(self.user.id).await?;
        let list = push::waiting(&mut tx, self.user.session_id, self.last).await?;
        tx.commit().await?;
        Ok(list)
    }
}

/// The connection of a phone: the pushes as events. `Last-Event-ID` names the
/// last one it has; what came after it is sent (again).
pub async fn listen(
    State(st): State<AppState>,
    user: AuthUser,
    headers: HeaderMap,
) -> ApiResult<([(HeaderName, &'static str); 1], Sse<impl Stream<Item = Result<SseEvent, Infallible>>>)> {
    // Before looking, so that nothing falls in between.
    let (new, events) = (st.push.listen(), st.events.subscribe());
    let last: i64 = headers.get("last-event-id").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut tx = st.store.user_tx(user.id).await?;
    push::got(&mut tx, user.session_id, last).await?;
    let ready = push::waiting(&mut tx, user.session_id, last).await?.ok_or(ApiError::NotFound)?;
    tx.commit().await?;
    let listening = Listening { st, user, last, new, events, ready: ready.into(), look: false, quiet: 0 };
    let stream = futures::stream::unfold(listening, |mut l| async move { l.next().await.map(|e| (Ok(e), l)) });
    Ok(([(HeaderName::from_static("x-accel-buffering"), "no")], Sse::new(stream)))
}
