//! Admin: the server's backups. Listing, taking one now and downloading one
//! (to keep a copy off the server). Restoring is a command-line step, run
//! with the server stopped: `mailmux restore <file>`.

use axum::extract::{Path, State};
use axum::http::header;
use axum::response::IntoResponse;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::auth::AdminUser;
use crate::backup::{self, BackupInfo};
use crate::backup_copy::{self, Kind, Target};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

#[derive(Serialize)]
pub struct BackupStatus {
    /// Hours between scheduled backups; 0 means scheduled backups are off.
    interval_hours: u64,
    keep: usize,
    dir: String,
    backups: Vec<BackupInfo>,
    /// Where each is copied to; null: nowhere.
    copy: Option<CopyStatus>,
}

#[derive(Serialize)]
pub struct CopyStatus {
    #[serde(flatten)]
    target: Target,
    last_ok: Option<DateTime<Utc>>,
    /// Why the last one failed.
    error: Option<String>,
}

pub async fn list(State(st): State<AppState>, _a: AdminUser) -> ApiResult<Json<BackupStatus>> {
    let dir = st.config.backup_dir();
    let copy = match backup_copy::target(&st).await? {
        Some(target) => {
            let s = backup_copy::state(&st).await?;
            Some(CopyStatus { target, last_ok: s.last_ok, error: s.error })
        }
        None => None,
    };
    Ok(Json(BackupStatus {
        copy,
        interval_hours: st.config.backup_interval_hours,
        keep: st.config.backup_keep,
        dir: dir.display().to_string(),
        backups: backup::list(&dir).await.map_err(ApiError::Internal)?,
    }))
}

pub async fn create(State(st): State<AppState>, AdminUser(admin): AdminUser) -> ApiResult<Json<BackupInfo>> {
    let dir = st.config.backup_dir();
    let b = backup::create(&st.store, st.blobs.as_ref(), &st.keys, &dir, "manual").await.map_err(ApiError::Internal)?;
    if let Err(e) = backup::prune(&dir, st.config.backup_keep).await {
        tracing::warn!(error = ?e, "deleting old backups failed");
    }
    st.backups.backup(true);
    backup_copy::now(&st).await;
    st.store.audit(Some(admin.id), "admin", "backup.create", json!({ "name": b.name }), None).await?;
    Ok(Json(b))
}

#[derive(Deserialize)]
pub struct CopyReq {
    kind: Kind,
    url: String,
    username: String,
    #[serde(default)]
    region: String,
    /// Empty keeps the stored one, for the same place and user.
    #[serde(default)]
    secret: String,
}

pub async fn put_copy(State(st): State<AppState>, AdminUser(admin): AdminUser, Json(req): Json<CopyReq>) -> ApiResult<Json<serde_json::Value>> {
    let url = backup_copy::parse_url(req.kind, &req.url).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let username = req.username.trim().to_string();
    let mut secret = req.secret;
    if secret.is_empty() {
        let same = |t: &Target| t.kind == req.kind && t.url == url && t.username == username;
        let kept = backup_copy::target(&st).await?.filter(same);
        secret = kept.ok_or_else(|| ApiError::BadRequest("copy_auth".into()))?.secret;
    }
    let region = match req.region.trim() {
        "" => "us-east-1".to_string(),
        r => r.to_string(),
    };
    backup_copy::set(&st, Some(Target { kind: req.kind, url: url.clone(), username, region, secret })).await?;
    backup_copy::now(&st).await;
    st.store.audit(Some(admin.id), "admin", "backup.copy.set", json!({ "url": url }), None).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_copy(State(st): State<AppState>, AdminUser(admin): AdminUser) -> ApiResult<Json<serde_json::Value>> {
    backup_copy::set(&st, None).await?;
    st.store.audit(Some(admin.id), "admin", "backup.copy.off", json!({}), None).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn download(
    State(st): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(name): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let path = backup::path_of(&st.config.backup_dir(), &name).ok_or(ApiError::NotFound)?;
    let data = match tokio::fs::read(&path).await {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ApiError::NotFound),
        Err(e) => return Err(ApiError::Internal(e.into())),
    };
    st.store.audit(Some(admin.id), "admin", "backup.download", json!({ "name": name }), None).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        data,
    ))
}
