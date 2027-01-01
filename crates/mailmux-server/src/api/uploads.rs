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
    Ok(Json(store(&st, user.id, &filename, &content_type, &body).await?))
}

/// Encrypts and stores `data` as a new upload. `filename` and
/// `content_type` must already be cleaned.
async fn store(st: &AppState, user: mailmux_core::UserId, filename: &str, content_type: &str, data: &[u8]) -> ApiResult<UploadRow> {
    let hash = hash_raw(data);
    let dek = st.keys.dek(&st.store, user).await?;
    let ct = dek.encrypt(data, &blob_aad(user, &hash)).map_err(anyhow::Error::from)?;
    // Under the blob lock from the write until the row is committed, so the
    // cleanup cannot delete an identical old file in between.
    let mut tx = st.store.user_tx(user).await?;
    uploads::lock_blob_write(&mut tx).await?;
    st.blobs.put(user, &hash, Bytes::from(ct)).await?;
    let row = uploads::insert(&mut tx, user, &hash.0, filename, content_type, data.len() as i64).await?;
    tx.commit().await?;
    Ok(row)
}

#[derive(Deserialize, Default)]
pub struct ForwardFilesRequest {
    /// Forward the whole original as one `.eml` file instead of its
    /// attachments.
    #[serde(default)]
    as_attachment: bool,
}

#[derive(Serialize)]
pub struct ForwardFiles {
    pub(crate) attachments: Vec<AttachmentRef>,
    /// Files left out because the total would pass [`MAX_UPLOAD_BYTES`].
    skipped: Vec<String>,
    /// Files left out because the scanner found a virus in them.
    infected: Vec<String>,
}

/// A file of the original to forward: (part, filename, content type, size).
/// `None` part is the whole message.
type ForwardPart = (Option<u32>, String, String, usize);

/// What a forward carries: the original's attachments and inline images in
/// order (all as plain attachments: the forwarded body is text), or the
/// whole message as `Subject.eml`. Calendar invitations are left out so
/// recipients are not invited by a forward. Files past the size cap are
/// returned second.
fn forward_parts(parsed: &mailmux_mime::ParsedMessage, raw_len: usize, as_attachment: bool) -> (Vec<ForwardPart>, Vec<String>) {
    let candidates: Vec<ForwardPart> = if as_attachment {
        let subject = parsed.subject.as_deref().unwrap_or("").trim();
        let name = clean_filename(&format!("{}.eml", if subject.is_empty() { "message" } else { subject }));
        vec![(None, name, "message/rfc822".into(), raw_len)]
    } else {
        parsed
            .attachments
            .iter()
            .filter(|a| a.content_type != "text/calendar" && a.content_type != "application/ics")
            .map(|a| {
                let name = a.filename.as_deref().map(clean_filename).unwrap_or_else(|| default_name(&a.content_type));
                (Some(a.part_index), name, clean_content_type(Some(&a.content_type)), a.size)
            })
            .collect()
    };
    let mut total = 0usize;
    let (mut keep, mut skipped) = (Vec::new(), Vec::new());
    for c in candidates {
        if total + c.3 > MAX_UPLOAD_BYTES {
            skipped.push(c.1);
        } else {
            total += c.3;
            keep.push(c);
        }
    }
    (keep, skipped)
}

/// `image.png` for an unnamed inline image, `file` otherwise.
fn default_name(content_type: &str) -> String {
    match content_type.split_once('/') {
        Some(("image", sub)) if sub.bytes().all(|b| b.is_ascii_alphanumeric()) => format!("image.{sub}"),
        _ => "file".into(),
    }
}

/// `POST /messages/{id}/forward-files`: copies the original's files into
/// new uploads for a forward, so the composer can show them as removable
/// attachments and the send path needs nothing new. Unused copies are
/// collected like any other upload.
pub async fn forward_files(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    body: Option<Json<ForwardFilesRequest>>,
) -> ApiResult<Json<ForwardFiles>> {
    let req = body.map(|b| b.0).unwrap_or_default();
    let id = mailmux_core::MessageId(id);
    let raw = if req.as_attachment {
        // As it came, even if it came encrypted.
        crate::api::mail::load_raw(&st, user.id, id).await?.1
    } else {
        crate::openpgp::load_open(&st, user.id, id).await?.1
    };
    Ok(Json(files_of(&st, user.id, raw, req.as_attachment).await?.0))
}

/// The files of `raw`, or all of it as one, as new uploads.
pub(crate) async fn files_of(st: &AppState, user: mailmux_core::UserId, raw: Vec<u8>, as_attachment: bool) -> ApiResult<(ForwardFiles, mailmux_mime::ParsedMessage)> {
    let (raw, parsed) = tokio::task::spawn_blocking(move || {
        let parsed = mailmux_mime::parse(&raw);
        (raw, parsed)
    })
    .await
    .map_err(anyhow::Error::from)?;
    let (parts, skipped) = forward_parts(&parsed, raw.len(), as_attachment);
    let mut attachments = Vec::with_capacity(parts.len());
    let mut infected = Vec::new();
    for (part, filename, content_type, _) in parts {
        let data = match part {
            None => raw.clone(),
            Some(p) => match mailmux_mime::extract_part(&raw, p) {
                Some(d) => d,
                None => continue,
            },
        };
        if let Some(scanner) = &st.virus_scanner {
            if matches!(scanner.scan(&data).await, crate::clamav::Verdict::Infected { .. }) {
                infected.push(filename);
                continue;
            }
        }
        let row = store(st, user, &filename, &content_type, &data).await?;
        attachments.push(AttachmentRef {
            upload_id: row.id,
            inline: false,
            filename: row.filename,
            content_type: row.content_type,
            size: row.size,
        });
    }
    Ok((ForwardFiles { attachments, skipped, infected }, parsed))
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

pub(super) async fn read(st: &AppState, user: mailmux_core::UserId, row: &UploadRow) -> ApiResult<Vec<u8>> {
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

/// Uploads nothing refers to are kept this long, for a composer that has not
/// autosaved yet, then deleted.
const UPLOAD_GRACE: chrono::Duration = chrono::Duration::days(7);

/// Hourly: deletes unreferenced uploads older than [`UPLOAD_GRACE`] and their
/// files. Skips a round while blob writes are in progress (see
/// [`uploads::try_lock_blob_gc`]); the grace period makes that harmless.
pub async fn gc_loop(st: AppState, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            _ = shutdown.changed() => return,
        }
        match collect_garbage(&st).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(files = n, "deleted unused uploads"),
            Err(e) => tracing::error!(error = ?e, "upload cleanup failed"),
        }
    }
}

pub(crate) async fn collect_garbage(st: &AppState) -> anyhow::Result<usize> {
    // Held from choosing the files until they are gone. Its own transaction,
    // so the rows are committed before any file is deleted.
    let mut lock = st.store.tx().await?;
    if !uploads::try_lock_blob_gc(&mut lock).await? {
        tracing::debug!("blob writes in progress; upload cleanup skipped this round");
        return Ok(0);
    }
    let mut tx = st.store.system_tx().await?;
    let files = uploads::collect_garbage(&mut tx, chrono::Utc::now() - UPLOAD_GRACE).await?;
    tx.commit().await?;
    let mut result = Ok(files.len());
    for (user, hash) in &files {
        if let Err(e) = st.blobs.delete(*user, &mailmux_core::BlobHash(hash.clone())).await {
            // The row is gone: an undeleted file is only wasted space.
            tracing::warn!(error = ?e, "could not delete an unused upload file");
            result = Err(e.into());
        }
    }
    lock.rollback().await?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(raw: &str) -> mailmux_mime::ParsedMessage {
        mailmux_mime::parse(raw.replace('\n', "\r\n").as_bytes())
    }

    const WITH_FILES: &str = "From: a@b.it\nTo: c@d.it\nSubject: Fattura marzo\nMIME-Version: 1.0\nContent-Type: multipart/mixed; boundary=X\n\n--X\nContent-Type: text/plain\n\nCiao\n--X\nContent-Type: application/pdf; name=\"f.pdf\"\nContent-Disposition: attachment; filename=\"f.pdf\"\nContent-Transfer-Encoding: base64\n\nJVBERg==\n--X\nContent-Type: image/png\nContent-ID: <logo>\nContent-Disposition: inline\nContent-Transfer-Encoding: base64\n\niVBORw==\n--X\nContent-Type: text/calendar; method=REQUEST\nContent-Disposition: attachment; filename=\"invite.ics\"\n\nBEGIN:VCALENDAR\nEND:VCALENDAR\n--X--\n";

    #[test]
    fn forward_copies_files_but_not_invitations() {
        let p = parsed(WITH_FILES);
        let (keep, skipped) = forward_parts(&p, 100, false);
        let names: Vec<&str> = keep.iter().map(|k| k.1.as_str()).collect();
        assert_eq!(names, ["f.pdf", "image.png"]);
        assert_eq!(keep[0].2, "application/pdf");
        assert!(keep.iter().all(|k| k.0.is_some()));
        assert!(skipped.is_empty());
    }

    #[test]
    fn forward_as_attachment_is_the_whole_message() {
        let p = parsed(WITH_FILES);
        let (keep, _) = forward_parts(&p, 1234, true);
        assert_eq!(keep.len(), 1);
        assert_eq!(keep[0], (None, "Fattura marzo.eml".to_string(), "message/rfc822".to_string(), 1234));
        let (keep, skipped) = forward_parts(&p, MAX_UPLOAD_BYTES + 1, true);
        assert!(keep.is_empty());
        assert_eq!(skipped, ["Fattura marzo.eml"]);
    }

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
