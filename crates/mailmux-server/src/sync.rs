//! Sync engine: one worker task per account.
//!
//! Each worker runs `provider.sync()` from the saved cursor, writes every
//! event into the store (encrypting raw mail with the user's data key and
//! threading new messages), waits for a change signal (IMAP IDLE or a poll
//! interval), and repeats. Errors follow the fault matrix: auth failures flip
//! the account to `needs_reauth` and stop the worker; throttling and
//! transient errors back off exponentially with jitter.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use futures::FutureExt;
use mailmux_core::{
    AccountId, MailProvider, ProviderError, ProviderKind, RemoteAction, SyncCursor, SyncEvent,
    SyncSink, UserId,
};
use mailmux_crypto::DataKey;
use mailmux_store::accounts::{self, Account, AccountStatus};
use mailmux_store::actions;
use mailmux_store::blob::hash_raw;
use mailmux_store::left_out;
use mailmux_store::messages::{self, NewMessage};
use rand::Rng;
use tokio::sync::{mpsc, oneshot, watch, Mutex};
use tracing::Instrument;

use crate::keys::{account_aad, blob_aad};
use crate::state::{AppState, Event};
use crate::threads::{self, Threader};

#[derive(Debug)]
enum Command {
    /// (Re)start workers for all syncable accounts, or for one user's accounts.
    Reload,
    /// And tells who asked whether it worked. No word: nothing is running.
    SyncNow(AccountId, Option<oneshot::Sender<bool>>),
    /// New rows in `pending_actions` for this account.
    Actions(AccountId),
    Stop(AccountId),
    /// A message sent from an account whose provider keeps no Sent copy (POP3).
    StoreSent(AccountId, Bytes),
}

#[derive(Debug)]
enum WorkerCmd {
    SyncNow(Option<oneshot::Sender<bool>>),
    StoreSent(Bytes),
}

use mailmux_imap::pop3::LOCAL_SENT_PREFIX;

/// Cheap handle the API uses to talk to the sync manager.
#[derive(Clone)]
pub struct SyncHandle {
    tx: mpsc::UnboundedSender<Command>,
}

impl SyncHandle {
    pub fn reload(&self) {
        let _ = self.tx.send(Command::Reload);
    }
    pub fn sync_now(&self, account: AccountId) {
        let _ = self.tx.send(Command::SyncNow(account, None));
    }
    /// The same, and whether it worked. The answer comes when the sync is
    /// done; an error means that the account is not being synced.
    pub fn look_now(&self, account: AccountId) -> oneshot::Receiver<bool> {
        let (tx, rx) = oneshot::channel();
        let _ = self.tx.send(Command::SyncNow(account, Some(tx)));
        rx
    }
    pub fn stop(&self, account: AccountId) {
        let _ = self.tx.send(Command::Stop(account));
    }
    /// Keep a copy of a sent message in the account's Sent mailbox, for
    /// providers that do not keep one (`saves_sent_copy` false).
    pub fn store_sent(&self, account: AccountId, raw: Bytes) {
        let _ = self.tx.send(Command::StoreSent(account, raw));
    }
    /// Wakes the account's action loop after `actions::enqueue` committed.
    pub fn actions_queued(&self, account: AccountId) {
        let _ = self.tx.send(Command::Actions(account));
    }
}

/// How soon a crashed sync starts again.
const RESTART_AFTER: Duration = Duration::from_secs(30);

/// How often an account that needs its user is tried all the same, and how
/// long after a refused sign-in before that. Few enough not to be locked out.
const LOOK_AGAIN: Duration = Duration::from_secs(6 * 3600);
const SIGN_IN_AGAIN: [Duration; 3] = [Duration::from_secs(2 * 60), Duration::from_secs(10 * 60), Duration::from_secs(20 * 60)];

struct WorkerHandle {
    account: Account,
    cmds: mpsc::UnboundedSender<WorkerCmd>,
    /// Actions get their own queue and task, so a long import does not hold
    /// back a user's star or move until it finishes.
    actions: mpsc::UnboundedSender<()>,
    task: tokio::task::JoinHandle<()>,
}

pub struct SyncManager {
    rx: mpsc::UnboundedReceiver<Command>,
}

pub fn channel() -> (SyncHandle, SyncManager) {
    let (tx, rx) = mpsc::unbounded_channel();
    (SyncHandle { tx }, SyncManager { rx })
}

impl SyncManager {
    pub async fn run(mut self, st: AppState, mut shutdown: watch::Receiver<bool>) {
        let threader = st.threads.clone();
        let mut workers: HashMap<AccountId, WorkerHandle> = HashMap::new();
        let mut look = tokio::time::interval(RESTART_AFTER);
        // The first tick comes at once and starts everything.
        let mut again = tokio::time::interval(LOOK_AGAIN);
        let mut refused = false;
        let mut crashed = false;
        loop {
            let cmd = tokio::select! {
                c = self.rx.recv() => match c { Some(c) => Some(c), None => break },
                _ = look.tick() => None,
                _ = again.tick() => {
                    refused = true;
                    Some(Command::Reload)
                }
                _ = shutdown.changed() => break,
            };
            let ended: Vec<AccountId> = workers.iter().filter(|(_, w)| w.task.is_finished()).map(|(id, _)| *id).collect();
            for id in ended {
                let Some(w) = workers.remove(&id) else { continue };
                if w.task.await.is_err_and(|e| e.is_panic()) {
                    // The panic itself is in the log already.
                    tracing::error!(account = %id, "the sync of an account crashed; it starts again soon");
                    set_status(&st, &w.account, AccountStatus::Degraded, Some("syncing crashed and starts again by itself")).await;
                    crashed = true;
                }
            }
            let cmd = match cmd {
                Some(c) => c,
                None if std::mem::take(&mut crashed) => Command::Reload,
                None => continue,
            };
            match cmd {
                Command::Reload => match load_accounts(&st, std::mem::take(&mut refused)).await {
                    Ok(list) => {
                        for acc in list {
                            if workers.contains_key(&acc.id) {
                                continue;
                            }
                            let (wtx, wrx) = mpsc::unbounded_channel();
                            let (atx, arx) = mpsc::unbounded_channel();
                            let work = worker(
                                st.clone(),
                                threader.clone(),
                                acc.clone(),
                                wrx,
                                arx,
                                shutdown.clone(),
                            );
                            // Entered inside the worker, it would mark what others log too.
                            let span = tracing::info_span!("sync", account = %acc.id, provider = ?acc.provider);
                            let task = tokio::spawn(work.instrument(span));
                            workers.insert(
                                acc.id,
                                WorkerHandle {
                                    account: acc,
                                    cmds: wtx,
                                    actions: atx,
                                    task,
                                },
                            );
                        }
                    }
                    Err(e) => tracing::error!(error = ?e, "could not load accounts for sync"),
                },
                Command::SyncNow(id, who) => {
                    if let Some(w) = workers.get(&id) {
                        let _ = w.cmds.send(WorkerCmd::SyncNow(who));
                    } else {
                        let _ = st.sync.tx.send(Command::Reload);
                    }
                }
                // Without a worker (account paused or needing sign-in) the
                // rows wait; a worker drains them when it starts.
                Command::Actions(account) => {
                    if let Some(w) = workers.get(&account) {
                        let _ = w.actions.send(());
                    }
                }
                Command::StoreSent(id, raw) => match workers.get(&id) {
                    Some(w) => {
                        let _ = w.cmds.send(WorkerCmd::StoreSent(raw));
                    }
                    None => {
                        tracing::warn!(account = %id, "no sync worker; the sent copy is not kept")
                    }
                },
                Command::Stop(id) => {
                    if let Some(w) = workers.remove(&id) {
                        w.task.abort();
                    }
                    threader.invalidate_all().await;
                }
            }
        }
        // Give workers a moment to finish their current checkpoint.
        for (_, w) in workers {
            let _ = tokio::time::timeout(Duration::from_secs(10), w.task).await;
        }
    }
}

impl Threader {
    pub async fn invalidate_all(&self) {
        // Engines reload lazily; dropping them all is cheap and always correct.
        for user in self.users().await {
            self.invalidate(user).await;
        }
    }
}

async fn load_accounts(st: &AppState, refused: bool) -> anyhow::Result<Vec<Account>> {
    let mut tx = st.store.system_tx().await?;
    let list = accounts::syncable_accounts(&mut tx, refused).await?;
    tx.commit().await?;
    Ok(list)
}

async fn set_status(st: &AppState, acc: &Account, status: AccountStatus, detail: Option<&str>) {
    let r: anyhow::Result<()> = async {
        let mut tx = st.store.user_tx(acc.user_id).await?;
        accounts::set_status(&mut tx, acc.id, status, detail).await?;
        tx.commit().await?;
        Ok(())
    }
    .await;
    if let Err(e) = r {
        tracing::error!(error = ?e, account = %acc.id, "could not save account status");
    }
    st.notify(
        acc.user_id,
        Event::AccountStatus {
            account_id: acc.id.0,
            status: status.as_str().into(),
        },
    );
}

/// Decrypt the stored account config and build the provider.
pub async fn provider_for(st: &AppState, acc: &Account) -> anyhow::Result<Arc<dyn MailProvider>> {
    let dek = st.keys.dek(&st.store, acc.user_id).await?;
    let cfg = dek.decrypt(&acc.config_enc, &account_aad(acc.user_id))?;
    let mut cfg: serde_json::Value = serde_json::from_slice(&cfg)?;
    if matches!(
        acc.provider,
        mailmux_core::ProviderKind::Gmail | mailmux_core::ProviderKind::Graph
    ) {
        // Only user-level fields come from the stored config. Endpoints and
        // tuning stay at their built-in defaults, so the admin's client secret
        // can only ever be sent to Google or Microsoft.
        let keep = |k: &str| cfg.get(k).cloned().unwrap_or(serde_json::Value::Null);
        let mut clean =
            serde_json::json!({ "email": keep("email"), "refresh_token": keep("refresh_token") });
        if let Some(v) = cfg.get("include_spam_trash").filter(|v| v.is_boolean()) {
            clean["include_spam_trash"] = v.clone();
        }
        cfg = clean;
    }
    if acc.provider == mailmux_core::ProviderKind::Gmail {
        // OAuth client credentials live in admin settings, not in each account,
        // so rotating the client secret does not break existing accounts.
        let client = crate::api::oauth::google_client(st)
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .ok_or_else(|| anyhow::anyhow!("Google OAuth client is not configured"))?;
        cfg["client_id"] = client.client_id.into();
        cfg["client_secret"] = client.client_secret.into();
    }
    if acc.provider == mailmux_core::ProviderKind::Graph {
        let client = crate::api::oauth::oauth_client(st, crate::api::oauth::Idp::Microsoft)
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .ok_or_else(|| anyhow::anyhow!("Microsoft OAuth client is not configured"))?;
        cfg["client_id"] = client.client_id.into();
        cfg["client_secret"] = client.client_secret.into();
        cfg["tenant"] = client.tenant.unwrap_or_else(|| "common".into()).into();
        let graph: mailmux_graph::GraphConfig = serde_json::from_value(cfg)?;
        // Microsoft rotates refresh tokens: store each new one, in order, or the
        // account stops working once the original is revoked.
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        tokio::spawn(persist_refresh_tokens(st.clone(), acc.clone(), rx));
        let provider =
            mailmux_graph::GraphProvider::new(graph)?.with_refresh_token_callback(move |t| {
                let _ = tx.send(t.to_string());
            });
        return Ok(Arc::new(provider));
    }
    crate::providers::build(acc.provider, &cfg)
}

/// Write rotated refresh tokens into the encrypted account config. Ends when
/// the provider (holding the sender) is dropped.
async fn persist_refresh_tokens(
    st: AppState,
    acc: Account,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<String>,
) {
    while let Some(mut token) = rx.recv().await {
        // Only the newest matters if several arrived meanwhile.
        while let Ok(t) = rx.try_recv() {
            token = t;
        }
        let r: anyhow::Result<()> = async {
            let dek = st.keys.dek(&st.store, acc.user_id).await?;
            let mut tx = st.store.user_tx(acc.user_id).await?;
            let current = accounts::get_account(&mut tx, acc.id).await?;
            let plain = dek.decrypt(&current.config_enc, &account_aad(acc.user_id))?;
            let mut cfg: serde_json::Value = serde_json::from_slice(&plain)?;
            cfg["refresh_token"] = token.into();
            let enc = dek.encrypt(&serde_json::to_vec(&cfg)?, &account_aad(acc.user_id))?;
            accounts::update_account_config(&mut tx, acc.id, &enc).await?;
            tx.commit().await?;
            Ok(())
        }
        .await;
        match r {
            Ok(()) => tracing::debug!(account = %acc.id, "stored rotated refresh token"),
            Err(e) => {
                tracing::error!(error = ?e, account = %acc.id, "could not store rotated refresh token")
            }
        }
    }
}

/// Takes over the addresses that the provider lets the account send from,
/// such as Gmail's "Send mail as", now and then again.
async fn adopt_aliases(st: AppState, acc: Account, provider: Arc<dyn MailProvider>) {
    loop {
        let r: anyhow::Result<bool> = async {
            let mut named = provider.addresses().await?;
            named.iter_mut().for_each(|a| a.address = a.address.trim().to_lowercase());
            named.retain(|a| crate::api::send::valid_addr(&a.address));
            if named.is_empty() {
                return Ok(false);
            }
            let mut tx = st.store.user_tx(acc.user_id).await?;
            let new = accounts::adopt_aliases(&mut tx, acc.id, &named).await?;
            tx.commit().await?;
            Ok(new)
        }
        .await;
        match r {
            Ok(true) => {
                st.threads.invalidate(acc.user_id).await;
                st.notify(acc.user_id, Event::Changed { seq_hint: None });
            }
            Ok(false) => {}
            Err(e) => tracing::warn!(account = %acc.id, error = %e, "the provider's list of addresses could not be read"),
        }
        tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
    }
}

fn backoff(failures: u32) -> Duration {
    let base = 5u64.saturating_mul(1 << failures.min(8)).min(30 * 60);
    let jitter = rand::thread_rng().gen_range(0..=base / 4 + 1);
    Duration::from_secs(base + jitter)
}

async fn worker(
    st: AppState,
    threader: Threader,
    mut acc: Account,
    mut cmds: mpsc::UnboundedReceiver<WorkerCmd>,
    actions: mpsc::UnboundedReceiver<()>,
    mut shutdown: watch::Receiver<bool>,
) {
    let provider = match provider_for(&st, &acc).await {
        Ok(p) => p,
        Err(e) => {
            tracing::error!(error = ?e, "cannot build provider");
            set_status(
                &st,
                &acc,
                AccountStatus::Degraded,
                Some(&format!("configuration error: {e}")),
            )
            .await;
            return;
        }
    };
    let dek = match st.keys.dek(&st.store, acc.user_id).await {
        Ok(k) => k,
        Err(e) => {
            tracing::error!(error = ?e, "cannot unwrap user key");
            return;
        }
    };
    // Ends when the manager drops the sender, i.e. when this worker goes away.
    let start = {
        let (st, acc, provider) = (st.clone(), acc.clone(), provider.clone());
        move |actions| AbortOnDrop(tokio::spawn(action_loop(st.clone(), acc.clone(), provider.clone(), actions)))
    };
    // The user knows already that the account does not work: this is another
    // look, and what is queued waits until it does.
    let mut known = acc.status == AccountStatus::NeedsReauth;
    let (mut _running, mut actions) = if known { (None, Some(actions)) } else { (Some(start(actions)), None) };
    let _aliases = AbortOnDrop(tokio::spawn(adopt_aliases(st.clone(), acc.clone(), provider.clone())));
    let mut cursor = acc.sync_cursor.clone();
    let mut failures: u32 = 0;
    let mut refused = 0;
    let mut imported = acc.import_done;
    let poll = Duration::from_secs(st.config.poll_interval_secs.max(10));
    let mut pushing;
    let mut pending_sent: Vec<Bytes> = Vec::new();
    // Who asked for the sync that comes next.
    let mut waiting: Vec<oneshot::Sender<bool>> = Vec::new();

    loop {
        if *shutdown.borrow() {
            return;
        }
        let engine = match threader.engine(&st.store, acc.user_id).await {
            Ok(e) => e,
            Err(e) => {
                tracing::error!(error = ?e, "cannot load threading engine");
                tokio::time::sleep(backoff(failures)).await;
                failures += 1;
                continue;
            }
        };
        let mut sink = StoreSink {
            st: st.clone(),
            user: acc.user_id,
            account: acc.id,
            // Gmail (labels) and Graph (immutable ids) report a copy's full mailbox list.
            authoritative: provider.capabilities().multi_label
                || provider.kind() == mailmux_core::ProviderKind::Graph,
            provider: provider.clone(),
            dek: dek.clone(),
            engine,
            needs_gc: false,
            new_messages: 0,
            to_notify: 0,
            to_notify_loud: 0,
            // Rules act on mail that arrives after the first import (also
            // what came in while the server was down).
            run_rules: acc.import_done || imported,
            rule_queue: Vec::new(),
            last_cursor: None,
            recover: (failures > 0 || acc.status != AccountStatus::Active).then(|| acc.clone()),
            no_room: false,
            live: false,
            news: false,
        };
        // Several who ask at once get one sync.
        while let Ok(cmd) = cmds.try_recv() {
            match cmd {
                WorkerCmd::SyncNow(who) => waiting.extend(who),
                WorkerCmd::StoreSent(raw) => pending_sent.push(raw),
            }
        }
        let res = provider.sync(cursor.clone(), &mut sink).await;
        if res.is_err() {
            for who in waiting.drain(..) {
                let _ = who.send(false);
            }
        }
        match res {
            Ok(c) => {
                if let Err(e) = sink.ask_again().await {
                    tracing::debug!(error = ?e, "still not handed over");
                }
                if let Err(e) = sink.checkpoint(&c).await {
                    tracing::error!(error = ?e, "final checkpoint failed");
                }
                // Sent copies kept here, once the mailboxes exist.
                for raw in pending_sent.drain(..) {
                    let sent_box = provider
                        .list_mailboxes()
                        .await
                        .ok()
                        .and_then(|b| {
                            b.into_iter()
                                .find(|m| m.role == mailmux_core::MailboxRole::Sent)
                        })
                        .map(|m| m.remote_id);
                    let Some(sent_box) = sent_box else { continue };
                    let message = mailmux_core::RemoteMessageRef {
                        remote_id: format!("{LOCAL_SENT_PREFIX}{}", uuid::Uuid::now_v7()),
                        mailboxes: vec![sent_box],
                        flags: mailmux_core::Flags {
                            seen: true,
                            ..Default::default()
                        },
                        thread_hint: None,
                    };
                    if let Err(e) = sink
                        .event(SyncEvent::Upsert {
                            message,
                            raw: Some(raw),
                        })
                        .await
                    {
                        tracing::error!(error = %e, "could not keep the sent copy");
                    }
                }
                if sink.needs_gc {
                    if let Err(e) = sink.gc().await {
                        tracing::error!(error = ?e, "orphan cleanup failed");
                    }
                }
                if acc.provider == ProviderKind::Pop3 {
                    match sink.empty_trash().await {
                        Ok(0) => {}
                        Ok(_) => st.sync.actions_queued(acc.id),
                        Err(e) => tracing::error!(error = ?e, "could not empty the trash"),
                    }
                }
                cursor = Some(c);
                if sink.recover.is_some() {
                    set_status(&st, &acc, AccountStatus::Active, None).await;
                }
                acc.status = AccountStatus::Active;
                failures = 0;
                refused = 0;
                known = false;
                if let Some(a) = actions.take() {
                    _running = Some(start(a));
                }
                pushing = crate::graph_push::ensure(&st, &acc, provider.as_ref()).await;
                // Push only for mail that arrives after the first import.
                if imported {
                    st.push.new_mail(acc.user_id, sink.to_notify, sink.to_notify_loud);
                }
                imported = true;
                if sink.new_messages > 0 {
                    st.notify(acc.user_id, Event::Changed { seq_hint: None });
                }
                for who in waiting.drain(..) {
                    let _ = who.send(true);
                }
            }
            Err(e) if mailmux_imap::untrusted_certificate(&e).is_some() => {
                // A pinned certificate changed (or a CA-signed one lapsed):
                // retrying cannot help, the user has to look at the new one.
                let msg = e.to_string();
                tracing::warn!(%msg, "server certificate not trusted; account needs attention");
                set_status(&st, &acc, AccountStatus::NeedsReauth, Some(&msg)).await;
                if known {
                    return;
                }
                st.push.send(
                    acc.user_id,
                    crate::push::PushEvent::AccountNeedsReauth {
                        account_id: acc.id.0,
                    },
                );
                let _ = st
                    .store
                    .audit(
                        Some(acc.user_id),
                        "system",
                        "account.untrusted_certificate",
                        serde_json::json!({ "account": acc.id }),
                        None,
                    )
                    .await;
                return;
            }
            // Servers refuse the right password too, while they are being
            // updated or have no connection left: the user is only asked when
            // it goes on.
            Err(ProviderError::Auth(msg))
                if !known && refused < SIGN_IN_AGAIN.len() && !matches!(acc.provider, ProviderKind::Gmail | ProviderKind::Graph) =>
            {
                let wait = SIGN_IN_AGAIN[refused];
                refused += 1;
                tracing::warn!(%msg, refused, wait_secs = wait.as_secs(), "sign-in refused; trying again");
                cursor = sink.last_cursor.take().or(cursor);
                if acc.status != AccountStatus::Degraded {
                    set_status(&st, &acc, AccountStatus::Degraded, Some(&msg)).await;
                    acc.status = AccountStatus::Degraded;
                }
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    cmd = cmds.recv() => match cmd {
                        Some(WorkerCmd::SyncNow(who)) => waiting.extend(who),
                        Some(WorkerCmd::StoreSent(raw)) => pending_sent.push(raw),
                        None => return,
                    },
                    _ = shutdown.changed() => return,
                }
                continue;
            }
            Err(ProviderError::Auth(msg)) => {
                tracing::warn!(%msg, "authentication failed; account needs re-authentication");
                set_status(&st, &acc, AccountStatus::NeedsReauth, Some(&msg)).await;
                if known {
                    return;
                }
                st.push.send(
                    acc.user_id,
                    crate::push::PushEvent::AccountNeedsReauth {
                        account_id: acc.id.0,
                    },
                );
                let _ = st
                    .store
                    .audit(
                        Some(acc.user_id),
                        "system",
                        "account.needs_reauth",
                        serde_json::json!({ "account": acc.id }),
                        None,
                    )
                    .await;
                return;
            }
            Err(_) if sink.no_room => {
                cursor = sink.last_cursor.take().or(cursor);
                tracing::warn!("disk full: no new mail until there is room");
                loop {
                    tokio::select! {
                        _ = st.disk.room() => break,
                        cmd = cmds.recv() => match cmd {
                            Some(WorkerCmd::SyncNow(who)) => waiting.extend(who),
                            Some(WorkerCmd::StoreSent(raw)) => pending_sent.push(raw),
                            None => return,
                        },
                        _ = shutdown.changed() => return,
                    }
                }
                continue;
            }
            Err(e) => {
                // Resume from the last checkpoint, not from where this attempt started:
                // otherwise a failure late in an import re-fetches everything before it.
                // An attempt that checkpointed made progress: start the failure count
                // over, so a long rate-limited import keeps short backoffs.
                if let Some(c) = sink.last_cursor.take() {
                    cursor = Some(c);
                    failures = 0;
                    acc.status = AccountStatus::Active;
                }
                failures += 1;
                let wait = match &e {
                    ProviderError::RateLimited {
                        retry_after: Some(d),
                    } => (*d).max(backoff(failures)),
                    _ => backoff(failures),
                };
                tracing::warn!(error = %e, failures, wait_secs = wait.as_secs(), "sync failed, backing off");
                // Rate limits are expected during a big import: only flag them if they persist.
                let threshold = if matches!(e, ProviderError::RateLimited { .. }) {
                    8
                } else {
                    3
                };
                if failures >= threshold && acc.status != AccountStatus::Degraded {
                    set_status(&st, &acc, AccountStatus::Degraded, Some(&e.to_string())).await;
                    acc.status = AccountStatus::Degraded;
                }
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    // The user asked: try right away, unless the provider said when.
                    cmd = cmds.recv(), if !matches!(e, ProviderError::RateLimited { .. }) => match cmd {
                        Some(WorkerCmd::SyncNow(who)) => waiting.extend(who),
                        Some(WorkerCmd::StoreSent(raw)) => pending_sent.push(raw),
                        None => return,
                    },
                    _ = shutdown.changed() => return,
                }
                continue;
            }
        }

        // Wait for a change signal, a command or shutdown.
        let c = cursor.clone().unwrap_or_default();
        tokio::select! {
            // With push, notifications wake the worker; polling is a fallback.
            r = provider.wait_for_change(&c, if pushing { poll.max(crate::graph_push::SAFETY_POLL) } else { poll }) => {
                if let Err(e) = r { tracing::debug!(error = %e, "wait_for_change ended with error"); }
            }
            cmd = cmds.recv() => match cmd {
                Some(WorkerCmd::SyncNow(who)) => waiting.extend(who),
                Some(WorkerCmd::StoreSent(raw)) => pending_sent.push(raw),
                None => return,
            },
            _ = shutdown.changed() => return,
        }
    }
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Give up on an action after this many transient failures (with backoff,
/// several hours): the provider never took it, and the next sync shows that.
/// Days mail stays in the Trash of a POP3 account, as at the big providers.
const TRASH_DAYS: i32 = 30;
const MAX_ACTION_ATTEMPTS: i32 = 16;
/// Longest wait before the next one, unless the server asks for time.
const ACTION_WAIT: Duration = Duration::from_secs(5 * 60);
/// Most actions in one request (an IMAP command line stays under 8 KB).
const ACTION_BATCH: i64 = 200;

/// Apply queued actions (`pending_actions`) at the provider, oldest first,
/// concurrently with sync. Drains on start and whenever woken.
/// The local state was already updated; the next sync reconciles either way.
async fn action_loop(
    st: AppState,
    acc: Account,
    provider: Arc<dyn MailProvider>,
    mut wake: mpsc::UnboundedReceiver<()>,
) {
    let st = &st;
    let acc = &acc;
    // IMAP message references name the folder and UID, so a move makes the
    // stored reference stale until the next sync: run one as soon as the
    // queue drains, so follow-up actions (undo, a second move) can resolve.
    let mut refs_moved = false;
    // After a refused batch: how many of its actions still go one by one.
    let mut alone = 0usize;
    // Changes taken back since the queue was last empty, and why the last was.
    let mut refused: Option<(u64, String)> = None;
    // Messages that the server has an error with, and until when theirs wait:
    // the others' go on.
    let mut later: HashMap<String, tokio::time::Instant> = HashMap::new();
    loop {
        loop {
            later.retain(|_, until| *until > tokio::time::Instant::now());
            let not: Vec<String> = later.keys().cloned().collect();
            let next = async {
                let mut tx = st.store.user_tx(acc.user_id).await?;
                let mut batch = Vec::new();
                if let Some(p) = actions::next(&mut tx, acc.id, &not).await? {
                    let key = if alone == 0 { provider.batch_key(&p.action) } else { None };
                    let (id, more) = (p.id, key.is_some());
                    batch.push(p);
                    if more {
                        let rest = actions::following(&mut tx, acc.id, id, ACTION_BATCH - 1, &not).await?;
                        batch.extend(rest.into_iter().take_while(|p| provider.batch_key(&p.action) == key));
                    }
                }
                tx.commit().await?;
                anyhow::Ok(batch)
            }
            .await;
            let batch = match next {
                Ok(b) if b.is_empty() => break,
                Ok(b) => b,
                Err(e) => {
                    tracing::warn!(error = ?e, "cannot read pending actions");
                    tokio::time::sleep(backoff(2)).await;
                    continue;
                }
            };
            let p = &batch[0];
            let outcome = if batch.len() > 1 {
                let list: Vec<RemoteAction> = batch.iter().map(|p| p.action.clone()).collect();
                provider.apply_batch(&list).await
            } else {
                provider.apply(&p.action).await
            };
            // A refused sign-in says nothing about the action, which must not get
            // lost. (Graph also says so of single messages.)
            let signed_out = matches!(&outcome, Err(ProviderError::Auth(_))) && acc.provider != ProviderKind::Graph;
            if let Err(e) = &outcome {
                if batch.len() > 1 && !e.is_retryable() && !signed_out {
                    tracing::debug!(error = %e, n = batch.len(), "batch refused, trying one by one");
                    alone = batch.len();
                    continue;
                }
            }
            // Nor does a server that is away or overloaded: what was done
            // during an outage waits for its end, however long.
            let away = match &outcome {
                _ if signed_out => true,
                Err(ProviderError::RateLimited { .. }) => true,
                Err(e) if e.is_retryable() => provider.list_mailboxes().await.is_err(),
                _ => false,
            };
            if batch.len() > 1 && !away && outcome.is_err() {
                // An error of its own with one of them.
                alone = batch.len();
                continue;
            }
            let res = async {
                let mut tx = st.store.user_tx(acc.user_id).await?;
                let retry = match &outcome {
                    Ok(()) => {
                        tracing::debug!(action = ?p.action, n = batch.len(), "provider action applied");
                        if matches!(acc.provider, ProviderKind::Imap | ProviderKind::Ews)
                            && !matches!(p.action, RemoteAction::SetFlags { .. })
                        {
                            refs_moved = true;
                        }
                        actions::all_done(&mut tx, &batch.iter().map(|p| p.id).collect::<Vec<_>>()).await?;
                        None
                    }
                    Err(e) if e.is_retryable() || signed_out => {
                        let n = actions::failed(&mut tx, p.id, &e.to_string()).await?;
                        if n >= MAX_ACTION_ATTEMPTS && !away {
                            actions::done(&mut tx, p.id).await?;
                            take_back(&mut tx, acc, &p.action).await?;
                            Some(Err(e))
                        } else {
                            Some(Ok(n))
                        }
                    }
                    Err(e) => {
                        actions::done(&mut tx, p.id).await?;
                        take_back(&mut tx, acc, &p.action).await?;
                        Some(Err(e))
                    }
                };
                tx.commit().await?;
                anyhow::Ok(retry)
            }
            .await;
            if !(away && matches!(res, Ok(Some(Ok(_))))) && res.is_ok() {
                alone = alone.saturating_sub(1);
            }
            match res {
                Ok(None) => {}
                Ok(Some(Ok(n))) if !away => {
                    let until = tokio::time::Instant::now() + backoff(n as u32).min(ACTION_WAIT);
                    later.insert(p.action.remote_id().to_string(), until);
                }
                Ok(Some(Ok(n))) => {
                    let wait = backoff(n as u32);
                    tokio::time::sleep(match &outcome {
                        _ if signed_out => wait.max(SIGN_IN_AGAIN[1]),
                        Err(ProviderError::RateLimited { .. }) => wait,
                        _ => wait.min(ACTION_WAIT),
                    })
                    .await;
                }
                Ok(Some(Err(e))) => {
                    tracing::warn!(error = %e, action = ?p.action, "provider action failed");
                    if !matches!(p.action, RemoteAction::SetFlags { .. }) {
                        refused = Some((refused.map_or(1, |(n, _)| n + 1), e.to_string()));
                    }
                    st.notify(acc.user_id, Event::Changed { seq_hint: None });
                    let _ = st
                        .store
                        .audit(
                            Some(acc.user_id),
                            "system",
                            "provider.action_failed",
                            serde_json::json!({ "account": acc.id, "error": e.to_string() }),
                            None,
                        )
                        .await;
                }
                Err(e) => {
                    tracing::warn!(error = ?e, "cannot update pending action");
                    tokio::time::sleep(backoff(2)).await;
                }
            }
        }
        if let Some((messages, error)) = refused.take() {
            st.notify(acc.user_id, Event::ChangesRefused { account_id: acc.id.0, messages, error });
        }
        if refs_moved {
            refs_moved = false;
            st.sync.sync_now(acc.id);
        }
        let next = later.values().min().copied();
        tokio::select! {
            w = wake.recv() => if w.is_none() {
                return;
            },
            _ = tokio::time::sleep_until(next.unwrap_or_else(tokio::time::Instant::now)), if next.is_some() => {}
        }
        while wake.try_recv().is_ok() {}
    }
}

/// The provider will not do `action`: show the message where it still is.
async fn take_back(tx: &mut mailmux_store::Tx, acc: &Account, action: &RemoteAction) -> mailmux_store::Result<()> {
    if matches!(action, RemoteAction::SetFlags { .. }) {
        return Ok(());
    }
    messages::as_reported(tx, acc.user_id, acc.id, action.remote_id()).await
}

/// Writes provider events into the store.
struct StoreSink {
    st: AppState,
    user: UserId,
    account: AccountId,
    authoritative: bool,
    provider: Arc<dyn MailProvider>,
    dek: Arc<DataKey>,
    engine: Arc<Mutex<mailmux_threading::Engine>>,
    needs_gc: bool,
    new_messages: u64,
    run_rules: bool,
    rule_queue: Vec<mailmux_core::MessageId>,
    /// New messages to notify about.
    to_notify: u64,
    /// Those of them a rule always notifies about.
    to_notify_loud: u64,
    /// Last cursor successfully saved during this sync call.
    last_cursor: Option<SyncCursor>,
    /// Set when the account is flagged degraded/erroring: the first successful
    /// checkpoint shows sync is moving again and flips it back to active.
    recover: Option<Account>,
    /// Stopped at a new message: no room on the disk.
    no_room: bool,
    /// See [`SyncEvent::Live`].
    live: bool,
    /// The message at hand has just arrived.
    news: bool,
}

fn store_err(e: impl std::fmt::Display) -> ProviderError {
    // Local storage problems are retryable from the provider's point of view:
    // nothing was checkpointed, so the batch is fetched again.
    ProviderError::Transient(format!("local storage: {e}"))
}

/// The database refuses this value and always will: a data error (class 22)
/// or a size limit (54), as opposed to being down or busy.
fn refused_for_its_data(e: &anyhow::Error) -> bool {
    e.chain()
        .filter_map(|c| c.downcast_ref::<sqlx::Error>())
        .filter_map(|e| e.as_database_error()?.code())
        .any(|c| c.starts_with("22") || c.starts_with("54"))
}

/// `mailmux_mime::parse`; only the headers, or nothing, if that panics.
fn parse_any(raw: &[u8]) -> mailmux_mime::ParsedMessage {
    let head = raw.windows(4).position(|w| w == b"\r\n\r\n").map_or(raw, |i| &raw[..i + 4]);
    let mut p = [raw, head]
        .into_iter()
        .find_map(|b| std::panic::catch_unwind(|| mailmux_mime::parse(b)).ok())
        .unwrap_or_default();
    p.size = raw.len() as _;
    p
}

/// What is left of a message the database refuses.
fn bare(p: &mailmux_mime::ParsedMessage) -> mailmux_mime::ParsedMessage {
    let short = |s: &str| s.chars().filter(|c| !c.is_control()).take(200).collect::<String>();
    mailmux_mime::ParsedMessage {
        subject: p.subject.as_deref().map(short),
        from: p.from.as_ref().map(|f| mailmux_mime::EmailAddress { address: short(&f.address), ..Default::default() }),
        date: p.date,
        size: p.size,
        ..Default::default()
    }
}

impl StoreSink {
    async fn upsert(
        &mut self,
        message: mailmux_core::RemoteMessageRef,
        raw: Option<Bytes>,
    ) -> anyhow::Result<()> {
        let mut tx = self.st.store.user_tx(self.user).await?;
        if raw.is_none() && messages::copy_exists(&mut tx, self.account, &message.remote_id).await?
        {
            messages::update_copy(
                &mut tx,
                self.user,
                self.account,
                &message.remote_id,
                &message.mailboxes,
                &message.flags,
                self.authoritative,
            )
            .await?;
            tx.commit().await?;
            return Ok(());
        }
        // During an import, a message without its text is an old one whose
        // labels changed before its turn.
        self.news = self.run_rules || self.live && raw.is_some();
        // A sent message kept only here goes in: there is no other copy.
        if self.st.disk.full() && !message.remote_id.starts_with(LOCAL_SENT_PREFIX) {
            self.no_room = true;
            anyhow::bail!("the disk is full");
        }
        let raw = match raw {
            Some(r) => r,
            None => match self.provider.fetch_raw(&message.remote_id).await {
                Ok(r) => {
                    left_out::settled(&mut tx, self.account, &message.remote_id).await?;
                    r
                }
                // Deleted at the provider between listing and fetching: skip it
                // rather than failing the whole sync; the next listing drops it.
                Err(ProviderError::Permanent(e)) => {
                    tracing::info!(remote_id = %message.remote_id, error = %e, "message vanished before fetch; skipped");
                    left_out::settled(&mut tx, self.account, &message.remote_id).await?;
                    tx.commit().await?;
                    return Ok(());
                }
                // A message that the server trips over each time must not
                // keep all others from coming.
                Err(ProviderError::Transient(e)) => {
                    let tries = left_out::failed(&mut tx, self.user, self.account, &message).await?;
                    tx.commit().await?;
                    if tries < 3 {
                        return Err(ProviderError::Transient(e).into());
                    }
                    tracing::warn!(remote_id = %message.remote_id, error = %e, tries, "the server cannot hand over this message; left out for now");
                    return Ok(());
                }
                Err(e) => return Err(e.into()),
            },
        };
        let raw2 = raw.clone();
        let parsed = tokio::task::spawn_blocking(move || parse_any(&raw2)).await?;
        tx.commit().await?;
        // One odd message must not stop the account's sync for good: it
        // is kept with little more than its subject to find it by.
        match self.try_store(&message, &raw, &parsed).await {
            Some(Err(e)) if refused_for_its_data(&e) => {
                tracing::warn!(remote_id = %message.remote_id, error = ?e, "message stored without its text");
            }
            Some(r) => return r,
            None => tracing::error!(remote_id = %message.remote_id, "this message crashed Mailmux; stored without its text"),
        }
        match self.try_store(&message, &raw, &bare(&parsed)).await {
            Some(r) => r,
            None => {
                tracing::error!(remote_id = %message.remote_id, "this message crashed Mailmux again; left out");
                Ok(())
            }
        }
    }

    /// `store`; None if it panicked, which leaves nothing behind.
    async fn try_store(
        &mut self,
        message: &mailmux_core::RemoteMessageRef,
        raw: &Bytes,
        parsed: &mailmux_mime::ParsedMessage,
    ) -> Option<anyhow::Result<()>> {
        let r = std::panic::AssertUnwindSafe(self.store(message, raw, parsed)).catch_unwind().await;
        if let Ok(r) = r {
            return Some(r);
        }
        self.st.threads.invalidate(self.user).await;
        match self.st.threads.engine(&self.st.store, self.user).await {
            Ok(e) => self.engine = e,
            Err(e) => return Some(Err(e)),
        }
        None
    }

    async fn store(
        &mut self,
        message: &mailmux_core::RemoteMessageRef,
        raw: &Bytes,
        parsed: &mailmux_mime::ParsedMessage,
    ) -> anyhow::Result<()> {
        let mut tx = self.st.store.user_tx(self.user).await?;
        // Before the blob lock: DNS lookups may take a while. A first import
        // leaves its mail to the background job instead of waiting on DNS.
        let mut auth = crate::trust::AuthFacts::load(&mut tx, self.account, parsed, None).await?.vouched(parsed, raw, &self.st.smime_roots);
        let check_later = auth.needs_own_check(parsed) && !self.news;
        if auth.needs_own_check(parsed) && !check_later {
            let from = parsed.from.as_ref().map(|f| f.address.as_str()).unwrap_or_default();
            auth.dkim_domain = self.st.dkim.aligned_pass(raw, from).await;
        }
        let hash = hash_raw(raw);
        let ct = self.dek.encrypt(raw, &blob_aad(self.user, &hash))?;
        // Kept until `tx` commits the message row (see `lock_blob_write`).
        mailmux_store::uploads::lock_blob_write(&mut tx).await?;
        self.st.blobs.put(self.user, &hash, Bytes::from(ct)).await?;

        let addr = |a: &mailmux_mime::EmailAddress| a.address.clone();
        let subject = parsed.subject.clone().unwrap_or_default();
        let new = NewMessage {
            blob_hash: hash.0.clone(),
            size: raw.len() as i64,
            message_id_hdr: parsed.message_id.clone(),
            in_reply_to: parsed.in_reply_to.clone(),
            references: parsed.references.clone(),
            subject: subject.clone(),
            normalized_subject: parsed.normalized_subject.clone(),
            from_addr: parsed.from.as_ref().map(addr).unwrap_or_default(),
            from_name: parsed
                .from
                .as_ref()
                .and_then(|a| a.name.clone())
                .unwrap_or_default(),
            to_addrs: parsed.to.iter().map(addr).collect(),
            cc_addrs: parsed.cc.iter().map(addr).collect(),
            bcc_addrs: parsed.bcc.iter().map(addr).collect(),
            // No Date header: fall back to arrival time so the thread sorts and pages normally.
            date: parsed.date.or_else(|| Some(chrono::Utc::now())),
            snippet: parsed.snippet.clone(),
            body_text: parsed.text_body.clone(),
            has_attachments: crate::files::any(parsed),
            code: mailmux_mime::login_code(parsed),
            sender_verified: auth.sender_verified(parsed),
            category: Some(mailmux_mime::classify(parsed).as_str().to_string()),
            automatic: parsed.auto_submitted.as_deref().is_some_and(|v| v != "no"),
            attachment_names: crate::files::names(parsed),
            files: Some(crate::files::of(parsed)),
            recipient_names: parsed
                .to
                .iter()
                .chain(&parsed.cc)
                .chain(&parsed.bcc)
                .filter_map(|a| a.name.clone().map(|n| (a.address.clone(), n)))
                .collect(),
        };
        let out = messages::ingest(
            &mut tx,
            self.user,
            self.account,
            &message.remote_id,
            &message.mailboxes,
            &message.flags,
            &new,
        )
        .await?;
        if out.created || out.replaced {
            if let Some(r) = mailmux_mime::read_receipt(raw) {
                let reader = r.reader.unwrap_or_else(|| new.from_addr.trim().to_lowercase());
                let at = new.date.unwrap_or_else(chrono::Utc::now).min(chrono::Utc::now());
                mailmux_store::receipts::add(&mut tx, self.user, &r.message_id, &reader, at).await?;
            }
            if !check_later {
                // Before the rules run, so `trust:` can match.
                let trust = crate::trust::assess(&mut tx, parsed, &auth).await?;
                messages::set_auth(
                    &mut tx,
                    out.message_id,
                    crate::trust::level_str(&trust),
                    auth.sender_verified(parsed),
                    auth.dkim_domain.as_deref(),
                )
                .await?;
            }
            let mut input = mailmux_threading::MessageInput::new(out.message_id, self.account);
            input.message_id = parsed.message_id.clone().filter(|_| !out.id_taken);
            input.in_reply_to = parsed.in_reply_to.clone();
            input.references = parsed.references.clone();
            input.normalized_subject = parsed.normalized_subject.clone();
            input.subject_is_reply = !subject
                .trim()
                .eq_ignore_ascii_case(parsed.normalized_subject.trim());
            input.participants = parsed.participants();
            input.date = new.date;
            input.provider_thread = message.thread_hint.clone();
            threads::thread_new_message(&mut tx, &self.engine, self.user, input).await?;
        }
        if out.created && parsed.has_calendar {
            if let Some(v) = mailmux_mime::event_version(raw) {
                let event = mailmux_store::calendar::EventMail {
                    uid: &v.uid,
                    occurrence: &v.occurrence,
                    sequence: v.sequence,
                    stamp: v.stamp,
                    cancels: v.cancels,
                };
                mailmux_store::calendar::set_event(&mut tx, self.user, out.message_id, &event).await?;
            }
        }
        if out.created {
            mailmux_store::tabs::assign(&mut tx, self.user, out.message_id).await?;
            self.new_messages += 1;
            // Mail the user added from a file is not news.
            if self.news && !self.st.imports.has(self.account, parsed) {
                self.rule_queue.push(out.message_id);
                if mailmux_mime::may_auto_reply(parsed, raw) {
                    mailmux_store::away::enqueue(&mut tx, self.user, out.message_id).await?;
                }
                if parsed.has_calendar || parsed.html_body.as_deref().is_some_and(|h| h.contains("schema.org")) {
                    mailmux_store::calendar::enqueue(&mut tx, self.user, out.message_id).await?;
                }
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// Delete for good, on the server too, what the user deleted for good in
    /// a POP3 account and what has been in its Trash for `TRASH_DAYS`.
    async fn empty_trash(&mut self) -> anyhow::Result<usize> {
        let mut tx = self.st.store.user_tx(self.user).await?;
        let old = messages::local_to_destroy(&mut tx, self.account, TRASH_DAYS).await?;
        for remote_id in &old {
            let o = messages::remove_copy(&mut tx, self.user, self.account, remote_id, false).await?;
            if let Some(id) = o.deleted {
                threads::unthread_message(&mut tx, &self.engine, self.user, id).await?;
            }
            if let Some(t) = o.thread {
                messages::refresh_thread(&mut tx, self.user, t).await?;
            }
            let action = RemoteAction::Delete {
                remote_id: remote_id.clone(),
            };
            actions::enqueue(&mut tx, self.user, self.account, &action).await?;
        }
        tx.commit().await?;
        if !old.is_empty() {
            tracing::info!(messages = old.len(), "deleted mail for good");
        }
        Ok(old.len())
    }

    /// Asks again for messages that the server could not hand over.
    async fn ask_again(&mut self) -> anyhow::Result<()> {
        let mut tx = self.st.store.user_tx(self.user).await?;
        let due = left_out::due(&mut tx, self.account).await?;
        for m in &due {
            if messages::copy_exists(&mut tx, self.account, &m.remote_id).await? {
                left_out::settled(&mut tx, self.account, &m.remote_id).await?;
            }
        }
        tx.commit().await?;
        for m in due {
            self.handle(SyncEvent::Upsert { message: m, raw: None }).await?;
        }
        Ok(())
    }

    async fn gc(&mut self) -> anyhow::Result<()> {
        let mut tx = self.st.store.user_tx(self.user).await?;
        for o in messages::gc_orphans(&mut tx, self.user, self.account).await? {
            if let Some(id) = o.deleted {
                threads::unthread_message(&mut tx, &self.engine, self.user, id).await?;
            }
            if let Some(t) = o.thread {
                messages::refresh_thread(&mut tx, self.user, t).await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }

    async fn handle(&mut self, event: SyncEvent) -> anyhow::Result<()> {
        // Another one after an account went.
        self.engine = self.st.threads.engine(&self.st.store, self.user).await?;
        match event {
            SyncEvent::Mailboxes(list) => {
                let mut tx = self.st.store.user_tx(self.user).await?;
                let prefs = accounts::sync_mailboxes(&mut tx, self.user, self.account, &list).await?;
                tx.commit().await?;
                if let Some(revision) = prefs {
                    self.st.notify(self.user, Event::PrefsChanged { revision });
                }
            }
            SyncEvent::Upsert { message, raw } => self.upsert(message, raw).await?,
            SyncEvent::Update(m) => {
                let mut tx = self.st.store.user_tx(self.user).await?;
                messages::update_copy(
                    &mut tx,
                    self.user,
                    self.account,
                    &m.remote_id,
                    &m.mailboxes,
                    &m.flags,
                    self.authoritative,
                )
                .await?;
                tx.commit().await?;
            }
            SyncEvent::Remove { remote_id } => {
                let mut tx = self.st.store.user_tx(self.user).await?;
                // IMAP (non-authoritative copies): a removal may be half of a move.
                let defer = !self.authoritative;
                let o = messages::remove_copy(&mut tx, self.user, self.account, &remote_id, defer)
                    .await?;
                if defer {
                    self.needs_gc = true;
                }
                if let Some(id) = o.deleted {
                    threads::unthread_message(&mut tx, &self.engine, self.user, id).await?;
                }
                if let Some(t) = o.thread {
                    messages::refresh_thread(&mut tx, self.user, t).await?;
                }
                tx.commit().await?;
            }
            SyncEvent::MailboxReset { mailbox } => {
                let mut tx = self.st.store.user_tx(self.user).await?;
                let n = messages::reset_mailbox(&mut tx, self.account, &mailbox).await?;
                tx.commit().await?;
                tracing::info!(%mailbox, copies = n, "mailbox reset (UIDVALIDITY changed); re-matching by Message-ID");
                self.needs_gc = true;
            }
            SyncEvent::RescanStart => {
                let mut tx = self.st.store.user_tx(self.user).await?;
                let n = messages::begin_rescan(&mut tx, self.account).await?;
                tx.commit().await?;
                tracing::info!(
                    copies = n,
                    "full re-list started; unseen copies are removed at the end"
                );
            }
            SyncEvent::Live(on) => self.live = on,
            SyncEvent::Missing { messages, folders } => {
                let mut tx = self.st.store.user_tx(self.user).await?;
                accounts::set_missing(&mut tx, self.account, &accounts::Missing { messages, folders }).await?;
                tx.commit().await?;
            }
            SyncEvent::RescanEnd => {
                let mut tx = self.st.store.user_tx(self.user).await?;
                let gone = messages::unseen_after_rescan(&mut tx, self.account).await?;
                tx.commit().await?;
                tracing::info!(removed = gone.len(), "full re-list finished");
                for remote_id in gone {
                    Box::pin(self.handle(SyncEvent::Remove { remote_id })).await?;
                }
            }
            SyncEvent::Progress { done, total } => {
                let mut tx = self.st.store.user_tx(self.user).await?;
                let complete = total.is_some_and(|t| done >= t);
                accounts::set_import_progress(
                    &mut tx,
                    self.account,
                    serde_json::json!({ "done": done, "total": total }),
                    complete,
                )
                .await?;
                tx.commit().await?;
                self.st.notify(
                    self.user,
                    Event::ImportProgress {
                        account_id: self.account.0,
                        done,
                        total,
                    },
                );
            }
        }
        Ok(())
    }
}

#[async_trait]
impl SyncSink for StoreSink {
    async fn event(&mut self, event: SyncEvent) -> Result<(), ProviderError> {
        // Provider errors raised while handling (e.g. fetch_raw) keep their kind,
        // so an auth failure still flips the account to needs_reauth.
        self.handle(event)
            .await
            .map_err(|e| match e.downcast::<ProviderError>() {
                Ok(pe) => pe,
                Err(e) => store_err(e),
            })
    }

    async fn checkpoint(&mut self, cursor: &SyncCursor) -> Result<(), ProviderError> {
        let r: anyhow::Result<()> = async {
            let mut tx = self.st.store.user_tx(self.user).await?;
            accounts::save_cursor(&mut tx, self.account, cursor).await?;
            tx.commit().await?;
            Ok(())
        }
        .await;
        r.map_err(store_err)?;
        self.last_cursor = Some(cursor.clone());
        if let Some(acc) = self.recover.take() {
            set_status(&self.st, &acc, AccountStatus::Active, None).await;
        }
        if self.new_messages > 0 {
            self.st.notify(self.user, Event::Changed { seq_hint: None });
        }
        let due = std::mem::take(&mut self.rule_queue);
        match crate::api::rules::run_on_new(&self.st, self.user, &due).await {
            Ok((n, loud)) => {
                self.to_notify += n;
                self.to_notify_loud += loud;
            }
            Err(e) => {
                tracing::warn!(error = %e, "running rules failed");
                self.to_notify += due.len() as u64;
                let raw: Vec<_> = due.iter().map(|m| m.0).collect();
                let kept = async {
                    let mut tx = self.st.store.user_tx(self.user).await?;
                    mailmux_store::notices::add(&mut tx, self.user, &raw, &[]).await?;
                    tx.commit().await?;
                    anyhow::Ok(())
                };
                if let Err(e) = kept.await {
                    tracing::warn!(error = %e, "could not keep what to notify about");
                }
            }
        }
        if self.live {
            // The import may take hours yet.
            let (n, loud) = (std::mem::take(&mut self.to_notify), std::mem::take(&mut self.to_notify_loud));
            self.st.push.new_mail(self.user, n, loud);
        }
        Ok(())
    }
}
