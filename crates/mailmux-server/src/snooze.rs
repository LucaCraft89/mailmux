//! Wakes snoozed threads when their time comes: they return to the top of
//! the inbox, open clients refresh, and a push says so.

use std::collections::BTreeMap;
use std::time::Duration;

use mailmux_core::UserId;
use mailmux_store::messages;
use tokio::sync::watch;

use crate::push::PushEvent;
use crate::state::{AppState, Event};

/// How often due snoozes are checked; a thread returns at most this late.
const TICK: Duration = Duration::from_secs(30);

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    loop {
        if let Err(e) = wake(&st).await {
            tracing::warn!(error = ?e, "waking snoozed threads failed");
        }
        tokio::select! {
            _ = tokio::time::sleep(TICK) => {}
            _ = shutdown.changed() => return,
        }
    }
}

async fn wake(st: &AppState) -> anyhow::Result<()> {
    let mut tx = st.store.system_tx().await?;
    let woke = messages::wake_due(&mut tx).await?;
    tx.commit().await?;
    let mut per_user: BTreeMap<UserId, u64> = BTreeMap::new();
    for (user, _) in woke {
        *per_user.entry(user).or_default() += 1;
    }
    for (user, count) in per_user {
        st.notify(user, Event::Changed { seq_hint: None });
        st.push.send(user, PushEvent::SnoozeEnded { count });
    }
    Ok(())
}
