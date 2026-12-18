//! Per-user threading engines, kept in memory and rebuilt from the database
//! on first use. Changes are written back to the `threads` table.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use mailmux_core::{MessageId, ThreadId, UserId};
use mailmux_store::messages::{self, ThreadingRow};
use mailmux_store::{accounts, Store, Tx};
use mailmux_threading::{Engine, MessageInput, ThreadChanges, ThreadingConfig};
use tokio::sync::Mutex;

#[derive(Clone, Default)]
pub struct Threader {
    engines: Arc<Mutex<HashMap<UserId, Arc<Mutex<Engine>>>>>,
}

pub fn input_from_row(r: &ThreadingRow, subject_is_reply: bool) -> MessageInput {
    let mut m = MessageInput::new(r.id, r.account_id);
    m.message_id = r.message_id_hdr.clone();
    m.in_reply_to = r.in_reply_to.clone();
    m.references = r.references.clone();
    m.normalized_subject = r.normalized_subject.clone();
    m.subject_is_reply = subject_is_reply;
    m.participants = r.participants.iter().filter(|s| !s.is_empty()).map(|s| s.to_lowercase()).collect();
    m.date = r.date;
    m
}

impl Threader {
    /// Engine for a user, loading it from the database the first time.
    pub async fn engine(&self, store: &Store, user: UserId) -> anyhow::Result<Arc<Mutex<Engine>>> {
        let mut map = self.engines.lock().await;
        if let Some(e) = map.get(&user) {
            return Ok(e.clone());
        }
        let mut tx = store.user_tx(user).await?;
        let own: BTreeSet<String> =
            accounts::list_accounts(&mut tx).await?.into_iter().map(|a| a.email.to_lowercase()).collect();
        let rows = messages::threading_rows(&mut tx).await?;
        let cfg = ThreadingConfig { own_addresses: own, ..Default::default() };
        // Stored rows have no raw subject; a reply marker is inferred from headers.
        let inputs = rows.iter().map(|r| (input_from_row(r, false), r.thread_id));
        let (engine, changes) = Engine::load(cfg, Vec::new(), inputs);
        apply_changes(&mut tx, user, &changes).await?;
        tx.commit().await?;
        let e = Arc::new(Mutex::new(engine));
        map.insert(user, e.clone());
        Ok(e)
    }

    pub async fn users(&self) -> Vec<UserId> {
        self.engines.lock().await.keys().copied().collect()
    }

    /// Forget a user's engine (after account changes) so it reloads.
    pub async fn invalidate(&self, user: UserId) {
        self.engines.lock().await.remove(&user);
    }
}

/// Persist thread assignments and merges reported by the engine.
pub async fn apply_changes(tx: &mut Tx, user: UserId, ch: &ThreadChanges) -> anyhow::Result<()> {
    let mut touched: BTreeSet<ThreadId> = BTreeSet::new();
    for (msg, thread) in &ch.assignments {
        messages::assign_thread(tx, user, *msg, *thread).await?;
        touched.insert(*thread);
    }
    for m in &ch.merged {
        messages::merge_threads(tx, user, m.from, m.into).await?;
        touched.insert(m.into);
    }
    for t in &ch.retired {
        touched.insert(*t);
    }
    for t in touched {
        messages::refresh_thread(tx, user, t).await?;
    }
    Ok(())
}

/// Insert a freshly stored message into the user's engine and persist the result.
pub async fn thread_new_message(
    tx: &mut Tx,
    engine: &Mutex<Engine>,
    user: UserId,
    input: MessageInput,
) -> anyhow::Result<ThreadId> {
    let out = engine.lock().await.insert(input);
    apply_changes(tx, user, &out.changes).await?;
    if !out.changes.assignments.contains_key(&out.message) {
        messages::assign_thread(tx, user, out.message, out.thread).await?;
        messages::refresh_thread(tx, user, out.thread).await?;
    }
    Ok(out.thread)
}

pub async fn unthread_message(tx: &mut Tx, engine: &Mutex<Engine>, user: UserId, id: MessageId) -> anyhow::Result<()> {
    let ch = engine.lock().await.remove(id);
    apply_changes(tx, user, &ch).await
}
