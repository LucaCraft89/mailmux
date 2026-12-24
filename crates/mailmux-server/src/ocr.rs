//! Makes scans searchable: recognises the text in PDF files that have none
//! and in pictures, with Tesseract and Poppler where they are installed
//! (the `ocr` image in the Dockerfile). Slow, so one page at a time, at the
//! lowest priority, after the quick work in `file_index.rs`.
//!
//! Both programs read files from strangers: they run like the readers in
//! `extract.rs`, with a time and a memory limit and an empty environment.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use mailmux_core::{BlobHash, UserId};
use mailmux_store::messages;
use tokio::sync::watch;

use crate::extract::{self, Kind};
use crate::state::AppState;

/// For one page.
pub const TIME_LIMIT: Duration = Duration::from_secs(60);
const IDLE: Duration = Duration::from_secs(60);
const MAX_FILES: usize = 10;
const MAX_PAGES: usize = 10;
/// Long side of a rendered page in pixels: about 200 dpi on A4.
const PAGE_SIZE: &str = "2400";
/// A grey page of that size, and some room.
const MAX_IMAGE: usize = 8 << 20;
/// A PDF with less text than this is a scan, perhaps with a stamp on it.
const FEW_LETTERS: usize = 40;
/// Smaller pictures are icons and logos.
const MIN_PICTURE: usize = 30 << 10;

struct Tools {
    tesseract: PathBuf,
    pdftoppm: PathBuf,
    languages: String,
}

fn find(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).filter(|p| p.is_absolute()).map(|p| p.join(program)).find(|p| p.is_file())
}

impl Tools {
    /// None when a program or a language is missing.
    async fn new(languages: &str) -> Option<Tools> {
        let t = Tools { tesseract: find("tesseract")?, pdftoppm: find("pdftoppm")?, languages: languages.into() };
        let list = t.run(&t.tesseract, &["--list-langs"], b"", 1 << 16).await?;
        let list = String::from_utf8_lossy(&list).into_owned();
        languages.split('+').all(|l| list.lines().any(|x| x.trim() == l)).then_some(t)
    }

    async fn run(&self, program: &Path, args: &[&str], input: &[u8], max: usize) -> Option<Vec<u8>> {
        let mut all: Vec<&OsStr> = vec!["run".as_ref(), program.as_os_str()];
        all.extend(args.iter().map(|a| OsStr::new(*a)));
        extract::in_child(&all, input, max, TIME_LIMIT).await
    }

    /// The text in a picture, turned upright if needed.
    async fn picture(&self, image: &[u8]) -> Option<String> {
        let args = ["stdin", "stdout", "-l", &self.languages, "--psm", "1"];
        let out = self.run(&self.tesseract, &args, image, extract::MAX_TEXT).await?;
        Some(String::from_utf8_lossy(&out).trim().to_string()).filter(|t| !t.is_empty())
    }

    async fn pdf(&self, file: &[u8]) -> Option<String> {
        let mut out = String::new();
        for page in 1..=MAX_PAGES {
            let n = page.to_string();
            let args = ["-f", &n, "-l", &n, "-singlefile", "-gray", "-scale-to", PAGE_SIZE, "-"];
            // Fails after the last page.
            let Some(image) = self.run(&self.pdftoppm, &args, file, MAX_IMAGE).await.filter(|i| !i.is_empty()) else { break };
            if let Some(text) = self.picture(&image).await {
                out.push_str(&text);
                out.push('\n');
            }
        }
        (!out.is_empty()).then_some(out)
    }
}

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    let Some(languages) = st.config.ocr.clone() else { return };
    let Some(tools) = Tools::new(&languages).await else {
        tracing::error!(%languages, "MAILMUX_OCR is set, but tesseract, pdftoppm or one of the languages is missing; scans stay unsearchable");
        return;
    };
    tracing::info!(%languages, "reading text in scanned attachments");
    loop {
        tokio::select! {
            _ = st.disk.room() => {}
            _ = shutdown.changed() => return,
        }
        let pause = tokio::select! {
            r = next(&st, &tools) => match r {
                Ok(true) => Duration::ZERO,
                Ok(false) => IDLE,
                Err(e) => {
                    tracing::warn!(error = ?e, "reading scanned attachments failed");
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

/// The newest message still to be looked at; false when there is none.
async fn next(st: &AppState, tools: &Tools) -> anyhow::Result<bool> {
    let mut tx = st.store.system_tx().await?;
    let todo = messages::scans_to_index(&mut tx, 1).await?;
    tx.commit().await?;
    let Some((user, id, hash)) = todo.into_iter().next() else { return Ok(false) };
    let text = match scans(st, tools, user, &BlobHash(hash)).await {
        Ok(t) => t,
        // A missing or unreadable blob must not stall the queue.
        Err(e) => {
            tracing::debug!(message = %id.0, error = ?e, "scans unreadable");
            String::new()
        }
    };
    let mut tx = st.store.user_tx(user).await?;
    if let Err(e) = messages::add_scan_text(&mut tx, id, &text).await {
        // Too many distinct words for one index entry: go without.
        drop(tx);
        tracing::debug!(message = %id.0, error = ?e, "text of scans not indexed");
        tx = st.store.user_tx(user).await?;
        messages::add_scan_text(&mut tx, id, "").await?;
    }
    tx.commit().await?;
    Ok(true)
}

enum Scan {
    Pdf,
    Picture,
}

fn scan_kind(a: &mailmux_mime::Attachment) -> Option<Scan> {
    if a.size > extract::MAX_FILE {
        return None;
    }
    if Kind::of(a.filename.as_deref(), &a.content_type) == Some(Kind::Pdf) {
        return Some(Scan::Pdf);
    }
    let ext = a.filename.as_deref().and_then(|f| f.rsplit_once('.')).map(|(_, e)| e.trim().to_ascii_lowercase());
    let picture = matches!(a.content_type.to_ascii_lowercase().as_str(), "image/jpeg" | "image/jpg" | "image/png" | "image/tiff" | "image/webp")
        || matches!(ext.as_deref(), Some("jpg" | "jpeg" | "png" | "tif" | "tiff" | "webp"));
    (picture && a.size >= MIN_PICTURE).then_some(Scan::Picture)
}

async fn scans(st: &AppState, tools: &Tools, user: UserId, hash: &BlobHash) -> anyhow::Result<String> {
    let raw = crate::trust::read(st, user, hash).await?;
    let files = tokio::task::spawn_blocking(move || {
        mailmux_mime::parse(&raw)
            .attachments
            .iter()
            .filter_map(|a| Some((scan_kind(a)?, mailmux_mime::extract_part(&raw, a.part_index)?)))
            .take(MAX_FILES)
            .collect::<Vec<_>>()
    })
    .await?;
    let mut texts = Vec::new();
    for (kind, file) in files {
        texts.extend(match kind {
            Scan::Picture => tools.picture(&file).await,
            Scan::Pdf => {
                let own = extract::text(Kind::Pdf, &file).await.unwrap_or_default();
                if own.chars().filter(|c| c.is_alphanumeric()).count() >= FEW_LETTERS {
                    continue;
                }
                tools.pdf(&file).await
            }
        });
    }
    Ok(crate::file_index::join(texts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_scans_from_the_rest() {
        let kind = |name: &str, ct: &str, size| scan_kind(&mailmux_mime::Attachment { filename: Some(name.into()), content_type: ct.into(), size, ..Default::default() });
        assert!(matches!(kind("a.PDF", "application/octet-stream", 10), Some(Scan::Pdf)));
        assert!(matches!(kind("IMG_1.JPG", "application/octet-stream", 1 << 20), Some(Scan::Picture)));
        assert!(kind("logo.png", "image/png", 2000).is_none());
        assert!(kind("a.docx", "application/octet-stream", 1 << 20).is_none());
        assert!(kind("a.pdf", "application/pdf", 100 << 20).is_none());
    }
}
