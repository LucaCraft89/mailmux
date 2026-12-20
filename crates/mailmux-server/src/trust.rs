//! Trust badges: worked out from the message and the address book when it
//! arrives (stored, for the list, search and rules) and again when it is
//! opened (with what is known then). Mail stored before badges existed is
//! filled in here in the background.

use std::collections::BTreeSet;
use std::time::Duration;

use mailmux_core::{BlobHash, UserId};
use mailmux_store::{contacts, messages, Tx};
use tokio::sync::watch;

use crate::keys::blob_aad;
use crate::state::{AppState, Event};

/// Badge for a parsed message, in the user's transaction.
pub async fn assess(tx: &mut Tx, parsed: &mailmux_mime::ParsedMessage) -> anyhow::Result<mailmux_mime::Trust> {
    let from = parsed.from.as_ref();
    let addr = from.map(|f| f.address.as_str()).unwrap_or("");
    let name = from.and_then(|f| f.name.as_deref()).unwrap_or("");
    let facts = contacts::sender_facts(tx, addr, name).await?;
    let cx = mailmux_mime::TrustContext {
        own: facts.own,
        sent_to: facts.sent_count > 0,
        // The count includes this message once it is stored.
        earlier_received: (facts.recv_count - 1).max(0),
        same_name_other_address: facts.same_name_other_address,
        known_domains: facts.known_domains,
        own_name: facts.own_name,
    };
    Ok(mailmux_mime::assess_trust(parsed, &cx))
}

pub fn level_str(t: &mailmux_mime::Trust) -> &'static str {
    match t.level {
        mailmux_mime::TrustLevel::Suspicious => "suspicious",
        mailmux_mime::TrustLevel::Caution => "caution",
        mailmux_mime::TrustLevel::Normal => "normal",
        mailmux_mime::TrustLevel::Trusted => "trusted",
    }
}

const BATCH: i64 = 100;
const BUSY_PAUSE: Duration = Duration::from_millis(200);
const IDLE: Duration = Duration::from_secs(600);

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    loop {
        let pause = match batch(&st).await {
            Ok(n) if n > 0 => BUSY_PAUSE,
            Ok(_) => IDLE,
            Err(e) => {
                tracing::warn!(error = ?e, "trust badges for older mail failed");
                IDLE
            }
        };
        tokio::select! {
            _ = tokio::time::sleep(pause) => {}
            _ = shutdown.changed() => return,
        }
    }
}

async fn batch(st: &AppState) -> anyhow::Result<usize> {
    let mut tx = st.store.system_tx().await?;
    let todo = messages::untrusted(&mut tx, BATCH).await?;
    tx.commit().await?;
    let mut users = BTreeSet::new();
    for (user, id, hash) in &todo {
        let parsed = match read(st, *user, &BlobHash(hash.clone())).await {
            Ok(raw) => Some(tokio::task::spawn_blocking(move || mailmux_mime::parse(&raw)).await?),
            Err(e) => {
                tracing::debug!(message = %id.0, error = ?e, "blob unreadable; badge left normal");
                None
            }
        };
        let mut tx = st.store.user_tx(*user).await?;
        let level = match &parsed {
            Some(p) => level_str(&assess(&mut tx, p).await?),
            None => "normal",
        };
        messages::set_trust(&mut tx, *id, level).await?;
        tx.commit().await?;
        users.insert(*user);
    }
    for user in users {
        st.notify(user, Event::Changed { seq_hint: None });
    }
    Ok(todo.len())
}

async fn read(st: &AppState, user: UserId, hash: &BlobHash) -> anyhow::Result<Vec<u8>> {
    let ct = st.blobs.get(user, hash).await?;
    let dek = st.keys.dek(&st.store, user).await?;
    Ok(dek.decrypt(&ct, &blob_aad(user, hash))?)
}
