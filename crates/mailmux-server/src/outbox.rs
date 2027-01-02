//! Delayed ("undo send") and scheduled sends: queued encrypted in `outbox`
//! and sent by one background task when due.

use std::collections::HashMap;
use std::time::Duration;

use chrono::{DateTime, Utc};
use mailmux_core::{AccountId, UserId};
use mailmux_store::outbox::{self, OutboxRow};
use tokio::sync::watch;
use tokio::task::JoinSet;
use uuid::Uuid;

use crate::api::send::{send_mail, SendRequest};
use crate::error::{ApiError, ApiResult};
use crate::keys::outbox_aad;
use crate::push::PushEvent;
use crate::state::{AppState, Event};

/// Provider errors are retried this many times before the message is
/// marked failed for the user to look at.
const MAX_ATTEMPTS: i32 = 5;
/// Messages on their way at once, each from another account: a mail server
/// that does not answer must not hold up the mail of the others.
const AT_ONCE: usize = 16;
/// A message this much overdue asks before it goes.
const GRACE: chrono::Duration = chrono::Duration::hours(1);

/// `client` is the client's own id for the message: a second one with the same
/// id is not queued, and gets the id of the first.
pub async fn queue(st: &AppState, user: UserId, req: &SendRequest, at: DateTime<Utc>, client: Option<Uuid>) -> ApiResult<Uuid> {
    let id = Uuid::now_v7();
    let dek = st.keys.dek(&st.store, user).await?;
    let mut tx = st.store.user_tx(user).await?;
    let mut req = req.clone();
    if req.answers.is_none() {
        req.answers = crate::api::send::answers(&mut tx, req.in_reply_to_message).await?;
    }
    let plain = serde_json::to_vec(&req).map_err(anyhow::Error::from)?;
    let enc = dek.encrypt(&plain, &outbox_aad(user, id)).map_err(anyhow::Error::from)?;
    // Fails (404) for an account that is not the user's.
    mailmux_store::accounts::get_account(&mut tx, AccountId(req.account_id)).await?;
    if let Some(c) = client {
        if !outbox::note_sent(&mut tx, user, c, id).await? {
            return Ok(outbox::sent_as(&mut tx, &[c]).await?.unwrap_or(id));
        }
    }
    let uploads: Vec<Uuid> = req.attachments.iter().map(|a| a.upload_id).collect();
    outbox::insert(&mut tx, id, user, AccountId(req.account_id), &enc, at, &uploads).await?;
    tx.commit().await?;
    st.notify(user, Event::Changed { seq_hint: None });
    Ok(id)
}

pub async fn open(st: &AppState, row: &OutboxRow) -> ApiResult<SendRequest> {
    let dek = st.keys.dek(&st.store, row.user_id).await?;
    let plain = dek.decrypt(&row.content_enc, &outbox_aad(row.user_id, row.id)).map_err(anyhow::Error::from)?;
    Ok(serde_json::from_slice(&plain).map_err(anyhow::Error::from)?)
}

fn retry_delay(attempts: i32) -> chrono::Duration {
    chrono::Duration::seconds(match attempts {
        ..=1 => 30,
        2 => 120,
        3 => 600,
        _ => 1800,
    })
}

/// Sends due messages until shutdown.
pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    match async {
        let mut tx = st.store.system_tx().await?;
        let users = outbox::recover_interrupted(&mut tx).await?;
        tx.commit().await?;
        anyhow::Ok(users)
    }
    .await
    {
        Ok(users) => {
            for (u, id) in users {
                tracing::warn!(user = %u, outbox = %id, "outbox message was interrupted while sending");
                not_sent(&st, u, id, outbox::INTERRUPTED);
            }
        }
        Err(e) => tracing::error!(error = ?e, "outbox recovery failed"),
    }
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut busy: HashMap<tokio::task::Id, (Uuid, UserId, Uuid)> = HashMap::new();
    let mut sending = JoinSet::new();
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            Some(done) = sending.join_next_with_id() => {
                let crashed = done.as_ref().is_err();
                let row = busy.remove(&done.map_or_else(|e| e.id(), |(id, ())| id));
                if let Some((_, user, id)) = row.filter(|_| crashed) {
                    tracing::error!(%user, outbox = %id, "sending a queued message crashed");
                    if let Err(e) = give_up(&st, user, id).await {
                        tracing::error!(error = ?e, outbox = %id, "cannot update outbox row");
                    }
                }
            }
            _ = shutdown.changed() => break,
        }
        if busy.len() >= AT_ONCE {
            continue;
        }
        let accounts: Vec<Uuid> = busy.values().map(|b| b.0).collect();
        let due = async {
            let mut tx = st.store.system_tx().await?;
            let late = outbox::hold_late(&mut tx, GRACE).await?;
            let rows = outbox::claim_due(&mut tx, (AT_ONCE - accounts.len()) as i64, &accounts).await?;
            tx.commit().await?;
            for (u, id) in late {
                tracing::warn!(user = %u, outbox = %id, "queued message long overdue; asking the user");
                not_sent(&st, u, id, outbox::LATE);
            }
            anyhow::Ok(rows)
        }
        .await;
        let rows = match due {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(error = ?e, "cannot read the outbox");
                continue;
            }
        };
        for row in rows {
            let (st, what) = (st.clone(), (row.account_id.0, row.user_id, row.id));
            let task = sending.spawn(async move { deliver(&st, row).await });
            busy.insert(task.id(), what);
        }
    }
    // What is on its way gets there.
    while sending.join_next().await.is_some() {}
}

/// It may have been sent or not: the user decides.
async fn give_up(st: &AppState, user: UserId, id: Uuid) -> anyhow::Result<()> {
    let mut tx = st.store.user_tx(user).await?;
    outbox::failed(&mut tx, id, outbox::INTERRUPTED, None).await?;
    tx.commit().await?;
    not_sent(st, user, id, outbox::INTERRUPTED);
    Ok(())
}

/// Tells the user, wherever they are, that a message needs them.
fn not_sent(st: &AppState, user: UserId, id: Uuid, why: &str) {
    st.notify(user, Event::OutboxStatus { outbox_id: id, status: "failed", error: Some(why.into()) });
    st.notify(user, Event::Changed { seq_hint: None });
    st.push.send(user, PushEvent::NotSent);
}

async fn deliver(st: &AppState, row: OutboxRow) {
    let result = match open(st, &row).await {
        Ok(req) => send_mail(st, row.user_id, &req).await,
        Err(e) => Err(e),
    };
    let next = match &result {
        Ok(()) => None,
        // The provider refused or was unreachable: worth another try.
        Err(ApiError::Upstream(_)) if row.attempts < MAX_ATTEMPTS => Some(Some(Utc::now() + retry_delay(row.attempts))),
        Err(_) => Some(None),
    };
    let saved = async {
        let mut tx = st.store.user_tx(row.user_id).await?;
        match (&result, next) {
            (Ok(()), _) => outbox::delete(&mut tx, row.id).await?,
            (Err(e), Some(retry_at)) => outbox::failed(&mut tx, row.id, &e.to_string(), retry_at).await?,
            (Err(_), None) => unreachable!(),
        }
        tx.commit().await?;
        anyhow::Ok(())
    }
    .await;
    match (&result, saved) {
        (_, Err(e)) => tracing::error!(error = ?e, outbox = %row.id, "cannot update outbox row"),
        (Ok(()), Ok(())) => tracing::info!(outbox = %row.id, "queued message sent"),
        (Err(e), Ok(())) => tracing::warn!(error = %e, outbox = %row.id, attempts = row.attempts, "queued message not sent"),
    }
    if let (Err(e), Some(None)) = (&result, next) {
        return not_sent(st, row.user_id, row.id, &e.to_string());
    }
    let (status, error) = match (&result, next) {
        (Ok(()), _) => ("sent", None),
        (Err(e), _) => ("retrying", Some(e.to_string())),
    };
    st.notify(row.user_id, Event::OutboxStatus { outbox_id: row.id, status, error });
    st.notify(row.user_id, Event::Changed { seq_hint: None });
}
