//! Fills in the inbox category of mail stored before categories existed:
//! reads each message back from the blob store, parses its headers and
//! classifies it. New mail is classified as it syncs.

use std::collections::BTreeSet;
use std::time::Duration;

use mailmux_core::BlobHash;
use mailmux_store::messages;
use tokio::sync::watch;

use crate::state::{AppState, Event};
use crate::keys::blob_aad;

/// Messages per batch, and the pause between batches while work remains.
const BATCH: i64 = 200;
const BUSY_PAUSE: Duration = Duration::from_millis(200);
/// How often to look again once everything is classified.
const IDLE: Duration = Duration::from_secs(600);

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    let mut first = true;
    loop {
        let pause = match batch(&st, first).await {
            Ok(n) if n > 0 => BUSY_PAUSE,
            Ok(_) => IDLE,
            Err(e) => {
                tracing::warn!(error = ?e, "classifying older mail failed");
                IDLE
            }
        };
        first = false;
        tokio::select! {
            _ = tokio::time::sleep(pause) => {}
            _ = shutdown.changed() => return,
        }
    }
}

/// Classifies one batch; returns how many messages it handled.
async fn batch(st: &AppState, first: bool) -> anyhow::Result<usize> {
    let mut tx = st.store.system_tx().await?;
    if first {
        let n = messages::mark_gmail_tabbed(&mut tx).await?;
        if n > 0 {
            tracing::info!(messages = n, "categories taken from Gmail tabs");
        }
    }
    let todo = messages::unclassified(&mut tx, BATCH).await?;
    tx.commit().await?;
    if todo.is_empty() {
        return Ok(0);
    }
    let mut done = Vec::with_capacity(todo.len());
    let mut users = BTreeSet::new();
    for (user, id, hash) in &todo {
        let hash = BlobHash(hash.clone());
        let category = match read(st, *user, &hash).await {
            Ok(raw) => {
                let parsed = tokio::task::spawn_blocking(move || mailmux_mime::parse(&raw)).await?;
                mailmux_mime::classify(&parsed)
            }
            // A missing or unreadable blob must not stall the queue.
            Err(e) => {
                tracing::debug!(message = %id.0, error = ?e, "blob unreadable; filed as primary");
                mailmux_mime::Category::Primary
            }
        };
        done.push((*id, category));
        users.insert(*user);
    }
    let mut tx = st.store.system_tx().await?;
    for (id, c) in &done {
        messages::set_category(&mut tx, *id, c.as_str()).await?;
    }
    tx.commit().await?;
    for user in users {
        st.notify(user, Event::Changed { seq_hint: None });
    }
    Ok(done.len())
}

async fn read(st: &AppState, user: mailmux_core::UserId, hash: &BlobHash) -> anyhow::Result<Vec<u8>> {
    let ct = st.blobs.get(user, hash).await?;
    let dek = st.keys.dek(&st.store, user).await?;
    Ok(dek.decrypt(&ct, &blob_aad(user, hash))?)
}
