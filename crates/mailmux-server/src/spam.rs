//! The spam filter that learns from the user's mail (`mailmux_store::spam`):
//! keeps what it learned up to date. New mail meets it in
//! `api::rules::run_on_new`.

use std::time::Duration;

use mailmux_core::UserId;
use mailmux_store::spam;
use tokio::sync::watch;

use crate::state::AppState;

/// How soon a report counts; looking for one is cheap.
const TICK: Duration = Duration::from_secs(300);

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    loop {
        if let Err(e) = tick(&st).await {
            tracing::warn!(error = ?e, "spam filter: learning failed");
        }
        tokio::select! {
            _ = tokio::time::sleep(TICK) => {}
            _ = shutdown.changed() => return,
        }
    }
}

async fn tick(st: &AppState) -> anyhow::Result<()> {
    let mut tx = st.store.system_tx().await?;
    let users = spam::users(&mut tx).await?;
    tx.commit().await?;
    for user in users {
        learn(st, user).await?;
    }
    Ok(())
}

pub async fn learn(st: &AppState, user: UserId) -> anyhow::Result<()> {
    let mut tx = st.store.user_tx(user).await?;
    if spam::learn(&mut tx, user).await? {
        tracing::debug!(user = %user.0, "spam filter: learned from the mail again");
    }
    tx.commit().await?;
    Ok(())
}
