//! Admin: the server's backups. Listing, taking one now and downloading one
//! (to keep a copy off the server). Restoring is a command-line step, run
//! with the server stopped: `mailmux restore <file>`.

use axum::extract::{Path, State};
use axum::http::header;
use axum::response::IntoResponse;
use axum::Json;
use serde::Serialize;
use serde_json::json;

use crate::api::auth::AdminUser;
use crate::backup::{self, BackupInfo};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

#[derive(Serialize)]
pub struct BackupStatus {
    /// Hours between scheduled backups; 0 means scheduled backups are off.
    interval_hours: u64,
    keep: usize,
    dir: String,
    backups: Vec<BackupInfo>,
}

pub async fn list(State(st): State<AppState>, _a: AdminUser) -> ApiResult<Json<BackupStatus>> {
    let dir = st.config.backup_dir();
    Ok(Json(BackupStatus {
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
    st.store.audit(Some(admin.id), "admin", "backup.create", json!({ "name": b.name }), None).await?;
    Ok(Json(b))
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
