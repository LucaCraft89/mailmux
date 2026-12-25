//! The user's own part of the audit log.

use std::time::Duration;

use axum::extract::{Query, State};
use axum::Json;
use mailmux_store::audit::{Entry, Kind};
use serde::Deserialize;

use super::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

const PAGE: i64 = 50;
/// What of an entry's details is of use to the user; the rest are ids.
const SHOWN: [&str; 8] = ["device", "name", "recipients", "messages", "error", "recovery_code", "ok", "sessions_revoked"];

#[derive(Deserialize)]
pub struct Params {
    /// `security`, `assistants` or, by default, everything.
    kind: Option<String>,
    before: Option<i64>,
}

pub async fn list(State(st): State<AppState>, user: AuthUser, Query(p): Query<Params>) -> ApiResult<Json<Vec<Entry>>> {
    let kind = match p.kind.as_deref() {
        None => Kind::All,
        Some("security") => Kind::Security,
        Some("assistants") => Kind::Assistants,
        Some(_) => return Err(ApiError::BadRequest("kind is security or assistants".into())),
    };
    let mut l = st.store.activity(user.id, kind, p.before, PAGE).await?;
    for e in &mut l {
        if let Some(d) = e.detail.as_object_mut() {
            d.retain(|k, _| SHOWN.contains(&k.as_str()));
        }
    }
    Ok(Json(l))
}

/// Forgets entries that are a year old.
pub async fn prune(st: AppState, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    loop {
        if let Err(e) = st.store.prune_audit().await {
            tracing::warn!(error = ?e, "could not clean up the audit log");
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(24 * 3600)) => {}
            _ = shutdown.changed() => return,
        }
    }
}
