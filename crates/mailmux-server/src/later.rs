//! Archives or deletes what a rule set aside for later (`RuleAction::Later`).

use std::time::Duration;

use mailmux_core::{MessageId, UserId};
use mailmux_store::rules::{self, Then};
use tokio::sync::watch;

use crate::api::actions::ThreadOp;
use crate::api::rules::Run;
use crate::state::AppState;

const TICK: Duration = Duration::from_secs(15 * 60);
/// Messages in one transaction.
const BATCH: i64 = 200;

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    loop {
        if let Err(e) = all(&st).await {
            tracing::warn!(error = ?e, "cleaning up after rules failed");
        }
        tokio::select! {
            _ = tokio::time::sleep(TICK) => {}
            _ = shutdown.changed() => return,
        }
    }
}

async fn all(st: &AppState) -> anyhow::Result<()> {
    let mut tx = st.store.system_tx().await?;
    let users = rules::later_users(&mut tx).await?;
    tx.commit().await?;
    for user in users {
        while match batch(st, user).await {
            Ok(n) => n == BATCH,
            // The others still get their turn.
            Err(e) => {
                tracing::warn!(user = %user, error = ?e, "cleaning up after rules failed");
                false
            }
        } {}
    }
    Ok(())
}

async fn batch(st: &AppState, user: UserId) -> anyhow::Result<i64> {
    let mut tx = st.store.user_tx(user).await?;
    let taken = rules::take_later(&mut tx, BATCH).await?;
    let mut run = Run::default();
    for (then, op) in [(Then::Archive, ThreadOp::Archive), (Then::Trash, ThreadOp::Trash)] {
        let ids: Vec<MessageId> = taken.iter().filter(|t| t.1 == Some(then)).map(|t| MessageId(t.0)).collect();
        if !ids.is_empty() {
            run.op(&mut tx, user, op, None, &ids).await?;
            run.changed = true;
            tracing::info!(user = %user, count = ids.len(), ?then, "cleaned up after a rule");
        }
    }
    tx.commit().await?;
    run.finish(st, user);
    Ok(taken.len() as i64)
}
