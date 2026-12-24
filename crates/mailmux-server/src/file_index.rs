//! Makes attachments searchable: reads the text in each message's files in
//! the background, newest mail first, and adds it to the search index.

use std::time::Duration;

use mailmux_core::{BlobHash, UserId};
use mailmux_store::messages;
use tokio::sync::watch;

use crate::extract::{self, Kind};
use crate::keys::blob_aad;
use crate::state::AppState;

const BATCH: i64 = 20;
const BUSY_PAUSE: Duration = Duration::from_millis(200);
/// How soon text in a new attachment becomes searchable, at most.
const IDLE: Duration = Duration::from_secs(60);
/// Files read per message.
const MAX_FILES: usize = 20;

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
                    tracing::warn!(error = ?e, "indexing attachments failed");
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
    let todo = messages::files_to_index(&mut tx, BATCH).await?;
    tx.commit().await?;
    for (user, id, hash) in &todo {
        let text = match file_text(st, *user, &BlobHash(hash.clone())).await {
            Ok(t) => t,
            // A missing or unreadable blob must not stall the queue.
            Err(e) => {
                tracing::debug!(message = %id.0, error = ?e, "attachments unreadable");
                String::new()
            }
        };
        let mut tx = st.store.user_tx(*user).await?;
        let added = messages::add_file_text(&mut tx, *id, &text).await;
        if let Err(e) = added {
            // Too many distinct words for one index entry: go without.
            drop(tx);
            tracing::debug!(message = %id.0, error = ?e, "attachment text not indexed");
            let mut tx = st.store.user_tx(*user).await?;
            messages::add_file_text(&mut tx, *id, "").await?;
            tx.commit().await?;
        } else {
            tx.commit().await?;
        }
    }
    Ok(todo.len())
}

async fn file_text(st: &AppState, user: UserId, hash: &BlobHash) -> anyhow::Result<String> {
    let ct = st.blobs.get(user, hash).await?;
    let dek = st.keys.dek(&st.store, user).await?;
    let raw = dek.decrypt(&ct, &blob_aad(user, hash))?;
    let files = tokio::task::spawn_blocking(move || {
        mailmux_mime::parse(&raw)
            .attachments
            .iter()
            .filter(|a| a.size <= extract::MAX_FILE)
            .filter_map(|a| Some((Kind::of(a.filename.as_deref(), &a.content_type)?, a.part_index)))
            .take(MAX_FILES)
            .filter_map(|(k, part)| Some((k, mailmux_mime::extract_part(&raw, part)?)))
            .collect::<Vec<_>>()
    })
    .await?;
    let mut texts = Vec::new();
    for (kind, file) in files {
        texts.extend(extract::text(kind, &file).await);
    }
    Ok(join(texts))
}

/// One text of at most `MAX_TEXT` bytes. Short files go in whole and long
/// ones share what is left, so none crowds out the others.
pub(crate) fn join(mut texts: Vec<String>) -> String {
    texts.sort_by_key(String::len);
    let mut out = String::new();
    let count = texts.len();
    for (i, t) in texts.iter().enumerate() {
        let share = extract::MAX_TEXT.saturating_sub(out.len()) / (count - i);
        out.push_str(extract::clip(t, share.saturating_sub(1)));
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_file_leaves_room_for_the_others() {
        let out = join(vec!["x".repeat(extract::MAX_TEXT), "zucchina".into(), "è".repeat(extract::MAX_TEXT)]);
        assert!(out.starts_with("zucchina\n"));
        assert!(out.contains('x') && out.contains('è'));
        assert!(out.len() <= extract::MAX_TEXT);
        assert_eq!(join(vec![]), "");
    }
}
