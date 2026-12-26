//! Admin: is there a newer version, and installing it (see `crate::updates`).

use axum::extract::State;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::auth::AdminUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::updates::{Action, Install, Progress, Release};

#[derive(Serialize)]
pub struct UpdateStatus {
    current: &'static str,
    /// Null: nothing newer is known.
    latest: Option<Release>,
    checked_at: Option<DateTime<Utc>>,
    /// The last look for a new version failed.
    check_failed: bool,
    /// Whether the server looks by itself.
    check_daily: bool,
    install: Install,
    /// The last update, or the one that is running.
    last: Option<Progress>,
    /// The version to go back to.
    previous: Option<String>,
}

pub async fn get(State(st): State<AppState>, _a: AdminUser) -> Json<UpdateStatus> {
    let u = &st.updates;
    let found = u.found();
    Json(UpdateStatus {
        current: env!("CARGO_PKG_VERSION"),
        latest: found.latest,
        checked_at: found.checked_at,
        check_failed: found.failed,
        check_daily: st.config.update_check,
        install: u.install(),
        last: u.progress(),
        previous: u.previous(),
    })
}

/// Looks now, also when the daily look is off: somebody asked.
pub async fn check(State(st): State<AppState>, a: AdminUser) -> Json<UpdateStatus> {
    st.updates.check().await;
    get(State(st), a).await
}

#[derive(Deserialize)]
pub struct StartReq {
    action: Action,
}

pub async fn start(State(st): State<AppState>, AdminUser(admin): AdminUser, Json(req): Json<StartReq>) -> ApiResult<Json<UpdateStatus>> {
    let u = &st.updates;
    if u.install() != Install::Button {
        return Err(ApiError::BadRequest("update_by_hand".into()));
    }
    let ready = match req.action {
        Action::Update => u.found().latest.is_some(),
        Action::Rollback => u.previous().is_some(),
    };
    if !ready {
        return Err(ApiError::BadRequest("update_nothing".into()));
    }
    let what = match req.action {
        Action::Update => "server.update",
        Action::Rollback => "server.rollback",
    };
    st.store.audit(Some(admin.id), "admin", what, json!({ "from": env!("CARGO_PKG_VERSION") }), None).await?;
    if !u.start(req.action).map_err(ApiError::Internal)? {
        return Err(ApiError::BadRequest("update_running".into()));
    }
    Ok(get(State(st.clone()), AdminUser(admin)).await)
}
