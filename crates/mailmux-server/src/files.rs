//! What is attached to each message, for the list of all files. New mail is
//! listed as it arrives; this fills in what came before, and what the search
//! index has of older mail.

use std::time::Duration;

use mailmux_core::{BlobHash, UserId};
use mailmux_mime::ParsedMessage;
use mailmux_store::files;
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::extract::Kind;
use crate::keys::blob_aad;
use crate::state::AppState;

const BATCH: i64 = 50;
const PARTS_BATCH: i64 = 200;
const BUSY_PAUSE: Duration = Duration::from_millis(100);
const IDLE: Duration = Duration::from_secs(300);

/// The kinds that the list filters by.
pub const KINDS: [&str; 7] = ["image", "pdf", "document", "sheet", "slides", "archive", "media"];

/// By file name first: many senders label everything octet-stream.
fn kind(name: Option<&str>, content_type: &str) -> &'static str {
    let ext = name.and_then(|f| f.rsplit_once('.')).map(|(_, e)| e.trim().to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "heic" | "heif" | "tif" | "tiff" | "svg" | "avif" => return "image",
        "zip" | "rar" | "7z" | "gz" | "tgz" | "tar" | "bz2" | "xz" | "zst" => return "archive",
        "mp3" | "m4a" | "wav" | "ogg" | "opus" | "flac" | "aac" | "mp4" | "mov" | "mkv" | "webm" | "avi" | "3gp" => return "media",
        "csv" | "tsv" | "ods" => return "sheet",
        "odp" => return "slides",
        "rtf" | "pages" | "epub" => return "document",
        _ => {}
    }
    let ty = content_type.to_ascii_lowercase();
    match Kind::of(name, &ty) {
        Some(Kind::Pdf) => return "pdf",
        Some(Kind::Xlsx | Kind::Xls) => return "sheet",
        Some(Kind::Pptx | Kind::Ppt) => return "slides",
        Some(Kind::Odf) if ty.ends_with("spreadsheet") => return "sheet",
        Some(Kind::Odf) if ty.ends_with("presentation") => return "slides",
        Some(Kind::Docx | Kind::Doc | Kind::Odf | Kind::Text) => return "document",
        None => {}
    }
    match ty.split_once('/') {
        Some(("image", _)) => "image",
        Some(("audio" | "video", _)) => "media",
        Some((_, "zip" | "x-zip-compressed" | "gzip" | "x-7z-compressed" | "x-rar-compressed" | "vnd.rar" | "x-tar")) => "archive",
        _ => "other",
    }
}

/// Parts that are there for mail programs: signatures, keys, invitations.
fn for_programs(content_type: &str) -> bool {
    let t = content_type.to_ascii_lowercase();
    t.starts_with("application/pgp-")
        || t.starts_with("message/")
        || matches!(t.as_str(), "application/pkcs7-signature" | "application/x-pkcs7-signature" | "text/calendar" | "application/ics" | "application/ms-tnef")
}

/// As the column `messages.attachment_names` has it.
pub fn names(parsed: &ParsedMessage) -> Vec<String> {
    parsed.attachments.iter().filter_map(|a| a.filename.clone()).collect()
}

/// Whether anything is attached besides what the text shows.
pub fn any(parsed: &ParsedMessage) -> bool {
    parsed.attachments.iter().any(|a| !a.is_inline)
}

/// As the column `messages.files` has it. Pictures within the text are not files.
pub fn of(parsed: &ParsedMessage) -> Value {
    parsed
        .attachments
        .iter()
        .filter(|a| !a.is_inline && !for_programs(&a.content_type))
        .map(|a| {
            // Postgres takes no NUL.
            let name = a.filename.as_ref().map(|n| n.replace('\0', ""));
            let kind = kind(name.as_deref(), &a.content_type);
            json!({ "part": a.part_index, "name": name, "type": a.content_type.replace('\0', ""), "size": a.size, "kind": kind })
        })
        .collect()
}

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            _ = st.disk.room() => {}
            _ = shutdown.changed() => return,
        }
        let pause = tokio::select! {
            r = batch(&st) => match r {
                Ok(n) if n > 0 => BUSY_PAUSE,
                Ok(_) => IDLE,
                Err(e) => {
                    tracing::warn!(error = ?e, "listing the files of older mail failed");
                    IDLE
                }
            },
            _ = shutdown.changed() => return,
        };
        tokio::select! {
            _ = tokio::time::sleep(pause) => {}
            _ = shutdown.changed() => return,
        }
    }
}

async fn batch(st: &AppState) -> anyhow::Result<usize> {
    let mut tx = st.store.system_tx().await?;
    let indexed = mailmux_store::messages::index_parts(&mut tx, PARTS_BATCH).await?;
    let todo = files::unknown(&mut tx, BATCH).await?;
    tx.commit().await?;
    for (user, id, hash) in &todo {
        let (list, names) = match read(st, *user, &BlobHash(hash.clone())).await {
            Ok((list, names, any)) => (list, Some((names, any))),
            // A missing or unreadable blob must not stall the queue.
            Err(e) => {
                tracing::debug!(message = %id.0, error = ?e, "message unreadable");
                (json!([]), None)
            }
        };
        let mut tx = st.store.user_tx(*user).await?;
        files::set(&mut tx, *id, &list, names.as_ref().map(|(n, any)| (&n[..], *any))).await?;
        tx.commit().await?;
    }
    Ok(todo.len() + indexed)
}

async fn read(st: &AppState, user: UserId, hash: &BlobHash) -> anyhow::Result<(Value, Vec<String>, bool)> {
    let ct = st.blobs.get(user, hash).await?;
    let dek = st.keys.dek(&st.store, user).await?;
    let raw = dek.decrypt(&ct, &blob_aad(user, hash))?;
    Ok(tokio::task::spawn_blocking(move || {
        let parsed = mailmux_mime::parse(&raw);
        (of(&parsed), names(&parsed), any(&parsed))
    })
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        for (name, ty, want) in [
            (Some("Holiday.JPG"), "application/octet-stream", "image"),
            (None, "image/heic", "image"),
            (Some("bill.pdf"), "application/octet-stream", "pdf"),
            (Some("list.ods"), "application/zip", "sheet"),
            (Some("x"), "application/vnd.oasis.opendocument.spreadsheet", "sheet"),
            (Some("notes.txt"), "text/plain", "document"),
            (Some("talk.pptx"), "", "slides"),
            (Some("a.tar.gz"), "", "archive"),
            (Some("voice"), "audio/ogg", "media"),
            (Some("setup.exe"), "application/x-msdownload", "other"),
        ] {
            assert_eq!(kind(name, ty), want, "{name:?} {ty}");
            assert!(want == "other" || KINDS.contains(&want));
        }
    }

    #[test]
    fn what_counts_as_a_file() {
        let raw = b"From: a@b.example\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n\
            --b\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"bill.pdf\"\r\n\r\nabc\r\n\
            --b\r\nContent-Type: image/png\r\nContent-ID: <logo>\r\nContent-Disposition: inline; filename=\"logo.png\"\r\n\r\nx\r\n\
            --b\r\nContent-Type: application/pgp-signature\r\nContent-Disposition: attachment; filename=\"signature.asc\"\r\n\r\nx\r\n--b--\r\n";
        let got = of(&mailmux_mime::parse(raw));
        assert_eq!(got.as_array().unwrap().len(), 1, "{got}");
        assert_eq!((&got[0]["name"], &got[0]["kind"], &got[0]["size"]), (&json!("bill.pdf"), &json!("pdf"), &json!(3)));
    }
}
