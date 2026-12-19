//! Composer uploads: attachments and inline images, stored encrypted.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap};
use axum::response::IntoResponse;
use axum::Json;
use mailmux_store::blob::hash_raw;
use mailmux_store::uploads::{self, UploadRow};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::keys::blob_aad;
use crate::state::AppState;

/// Largest single upload. Providers commonly cap whole messages at 25 MB.
pub const MAX_UPLOAD_BYTES: usize = 25 * 1024 * 1024;

/// A file a draft or send request carries. `inline` files are referenced
/// from the HTML body as `cid:{upload_id}@mailmux`; the rest are attachments.
/// The name, type and size are the client's copy for display; sending uses
/// the stored upload.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachmentRef {
    pub upload_id: Uuid,
    #[serde(default)]
    pub inline: bool,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub content_type: String,
    #[serde(default)]
    pub size: i64,
}

pub fn content_id(upload: Uuid) -> String {
    format!("{upload}@mailmux")
}

/// A file ready to go into a message.
pub struct OutFile {
    pub filename: String,
    pub content_type: String,
    pub data: Vec<u8>,
    /// Content-ID for inline files.
    pub cid: Option<String>,
}

#[derive(Deserialize)]
pub struct UploadQuery {
    #[serde(default)]
    filename: String,
}

/// `type/subtype` made of token characters, else octet-stream.
fn clean_content_type(ct: Option<&str>) -> String {
    let ct = ct.unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let token = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&b));
    match ct.split_once('/') {
        Some((a, b)) if token(a) && token(b) => ct,
        _ => "application/octet-stream".into(),
    }
}

fn clean_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base.chars().filter(|c| !c.is_control() && *c != '"').take(200).collect();
    let cleaned = cleaned.trim().trim_start_matches('.').to_string();
    if cleaned.is_empty() {
        "file".into()
    } else {
        cleaned
    }
}

/// `POST /uploads?filename=…` with the file as the raw body.
pub async fn create(
    State(st): State<AppState>,
    user: AuthUser,
    Query(q): Query<UploadQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<UploadRow>> {
    if body.is_empty() {
        return Err(ApiError::BadRequest("empty file".into()));
    }
    let content_type = clean_content_type(headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()));
    let filename = clean_filename(&q.filename);
    let hash = hash_raw(&body);
    let dek = st.keys.dek(&st.store, user.id).await?;
    let ct = dek.encrypt(&body, &blob_aad(user.id, &hash)).map_err(anyhow::Error::from)?;
    st.blobs.put(user.id, &hash, Bytes::from(ct)).await?;
    let mut tx = st.store.user_tx(user.id).await?;
    let row = uploads::insert(&mut tx, user.id, &hash.0, &filename, &content_type, body.len() as i64).await?;
    tx.commit().await?;
    Ok(Json(row))
}

/// `GET /uploads/{id}`: the bytes, always as a download.
pub async fn get(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<impl IntoResponse> {
    let mut tx = st.store.user_tx(user.id).await?;
    let row = uploads::get(&mut tx, id).await?.ok_or(ApiError::NotFound)?;
    tx.commit().await?;
    let data = read(&st, user.id, &row).await?;
    let filename = row.filename.replace(['"', '\r', '\n', '\\'], "_");
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{filename}\"")),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        data,
    ))
}

async fn read(st: &AppState, user: mailmux_core::UserId, row: &UploadRow) -> ApiResult<Vec<u8>> {
    let hash = mailmux_core::BlobHash(row.blob_hash.clone());
    let ct = st.blobs.get(user, &hash).await?;
    let dek = st.keys.dek(&st.store, user).await?;
    Ok(dek.decrypt(&ct, &blob_aad(user, &hash)).map_err(anyhow::Error::from)?)
}

/// Loads the files of a send request, in its order. Unknown ids are a 400.
pub async fn load(st: &AppState, user: mailmux_core::UserId, refs: &[AttachmentRef]) -> ApiResult<Vec<OutFile>> {
    if refs.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = refs.iter().map(|r| r.upload_id).collect();
    let mut tx = st.store.user_tx(user).await?;
    let rows = uploads::get_many(&mut tx, &ids).await?;
    tx.commit().await?;
    let mut out = Vec::with_capacity(refs.len());
    let mut total = 0usize;
    for r in refs {
        let row = rows
            .iter()
            .find(|x| x.id == r.upload_id)
            .ok_or_else(|| ApiError::BadRequest(format!("unknown upload: {}", r.upload_id)))?;
        let data = read(st, user, row).await?;
        total += data.len();
        if total > MAX_UPLOAD_BYTES {
            return Err(ApiError::BadRequest("attachments_too_large".into()));
        }
        out.push(OutFile {
            filename: row.filename.clone(),
            content_type: row.content_type.clone(),
            data,
            cid: r.inline.then(|| content_id(row.id)),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_names_and_types() {
        assert_eq!(clean_filename("../../etc/passwd"), "passwd");
        assert_eq!(clean_filename("C:\\x\\a\"b.png"), "ab.png");
        assert_eq!(clean_filename("\r\n"), "file");
        assert_eq!(clean_filename(".hidden"), "hidden");
        assert_eq!(clean_content_type(Some("image/PNG; charset=x")), "image/png");
        assert_eq!(clean_content_type(Some("text/html\r\nX: y")), "application/octet-stream");
        assert_eq!(clean_content_type(None), "application/octet-stream");
    }
}
