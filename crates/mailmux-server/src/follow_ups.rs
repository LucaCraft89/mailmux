//! Brings up sent messages nobody answered in the time the user gave.

use std::collections::BTreeMap;
use std::time::Duration;

use chrono::{TimeDelta, Utc};
use mailmux_core::{AccountId, BlobHash, UserId};
use mailmux_store::follow_ups as store;
use tokio::sync::watch;
use uuid::Uuid;

use crate::api::send::{parse_recipient, SendRequest};
use crate::push::PushEvent;
use crate::state::{AppState, Event};

const TICK: Duration = Duration::from_secs(60);
const BATCH: i64 = 200;

pub async fn add(st: &AppState, user: UserId, account: AccountId, message_id: &str, req: &SendRequest, days: u16) -> anyhow::Result<()> {
    // Hidden recipients stay out of it, unless there is nobody else.
    let open: Vec<&String> = req.to.iter().chain(&req.cc).collect();
    let named = if open.is_empty() { req.bcc.iter().collect() } else { open };
    let recipients: Vec<String> = named.into_iter().filter_map(|a| parse_recipient(a)).map(|(n, a)| n.unwrap_or(a)).take(10).collect();
    let subject = if req.encrypt { "..." } else { &req.subject };
    let new = store::New { message_id_hdr: message_id, subject, recipients: &recipients, due: Utc::now() + TimeDelta::days(days.into()) };
    let mut tx = st.store.user_tx(user).await?;
    store::add(&mut tx, user, account, &new).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    loop {
        if let Err(e) = batch(&st).await {
            tracing::warn!(error = ?e, "looking for unanswered messages failed");
        }
        tokio::select! {
            _ = tokio::time::sleep(TICK) => {}
            _ = shutdown.changed() => return,
        }
    }
}

async fn batch(st: &AppState) -> anyhow::Result<()> {
    let mut tx = st.store.system_tx().await?;
    store::prune(&mut tx).await?;
    let due = store::due(&mut tx, BATCH).await?;
    tx.commit().await?;
    let mut raised: BTreeMap<UserId, u64> = BTreeMap::new();
    for (user, id) in due {
        match one(st, user, id).await {
            Ok(true) => *raised.entry(user).or_default() += 1,
            Ok(false) => {}
            Err(e) => tracing::warn!(follow_up = %id, error = ?e, "cannot tell whether a message was answered; trying again later"),
        }
    }
    for (user, count) in raised {
        st.notify(user, Event::Changed { seq_hint: None });
        st.push.send(user, PushEvent::NoAnswer { count });
    }
    Ok(())
}

/// Whether it came up; otherwise it is settled.
async fn one(st: &AppState, user: UserId, id: Uuid) -> anyhow::Result<bool> {
    let mut tx = st.store.user_tx(user).await?;
    let answers = store::answers(&mut tx, id).await?;
    tx.commit().await?;
    let settled = match answers {
        None => true,
        Some(l) => answered(st, user, l).await?,
    };
    let mut tx = st.store.user_tx(user).await?;
    if settled {
        store::remove(&mut tx, id).await?;
    } else {
        store::raise(&mut tx, id).await?;
    }
    tx.commit().await?;
    Ok(!settled)
}

/// A person wrote one of them: an out-of-office reply is no answer.
async fn answered(st: &AppState, user: UserId, blobs: Vec<String>) -> anyhow::Result<bool> {
    for hash in blobs {
        let raw = crate::refetch::stored(st, user, &BlobHash(hash)).await.map_err(|e| anyhow::anyhow!("{e}"))?;
        // Its file is lost. Most answers are by people, and waiting for the
        // file would be forever.
        let Some(raw) = raw else { return Ok(true) };
        let person = tokio::task::spawn_blocking(move || !mailmux_mime::is_automatic(&mailmux_mime::parse(&raw), &raw)).await?;
        if person {
            return Ok(true);
        }
    }
    Ok(false)
}
