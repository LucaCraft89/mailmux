//! Generic IMAP + SMTP provider for Mailmux, and POP3 + SMTP ([`pop3`]).
//!
//! [`ImapProvider`] implements [`mailmux_core::MailProvider`]:
//! - mailbox listing with RFC 6154 SPECIAL-USE roles and name heuristics;
//! - first-run import newest first in batches, checkpointed and resumable;
//! - incremental sync via CONDSTORE/QRESYNC where offered, UID diffing otherwise;
//! - IMAP IDLE for push; SMTP submission through `lettre` plus an APPEND to Sent;
//! - rustls with trust-on-first-use certificate pinning.
//!
//! The IMAP library (`async-imap`) is confined to the internal `client` module.

mod client;
pub mod config;
pub mod error;
mod folders;
pub mod pop3;
mod roles;
mod smtp;
mod sync;
pub mod tls;
mod uidset;

use std::time::{Duration, Instant};

use async_trait::async_trait;
use bytes::Bytes;
use mailmux_core::{
    Capabilities, Envelope, FolderChange, MailProvider, MailboxRole, ProviderError, ProviderKind, RemoteAction,
    RemoteMailbox, SyncCursor, SyncSink,
};
use tokio::sync::{Mutex, MutexGuard};

pub use client::{Caps, ImapSession};
pub use config::{ImapAuth, ImapConfig, Security, SmtpConfig};
pub use error::{untrusted_certificate, untrusted_certificate_fingerprint, ImapError};
pub use pop3::{Pop3Config, Pop3Provider};
pub use sync::{make_remote_id, parse_remote_id, REMOTE_ID_SEP};

use sync::{flag_changes, to_remote_mailboxes, CursorState, SyncRun};

/// Reused connections idle longer than this are NOOP-checked before use (servers
/// may drop them, or answer the next command with BYE, e.g. after the selected
/// mailbox was deleted elsewhere).
const STALE_AFTER: Duration = Duration::from_millis(500);
/// Re-issue IDLE well before the 29-minute server timeout (RFC 2177).
const IDLE_REISSUE: Duration = Duration::from_secs(25 * 60);

/// A generic IMAP + SMTP account.
pub struct ImapProvider {
    cfg: ImapConfig,
    conn: Mutex<Option<ImapSession>>,
    idle_conn: Mutex<Option<ImapSession>>,
    /// See [`ImapProvider::free`].
    extra_conn: Mutex<Option<ImapSession>>,
    caps: std::sync::Mutex<Option<Caps>>,
    live_interval: Duration,
}

impl std::fmt::Debug for ImapProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImapProvider")
            .field("host", &self.cfg.host)
            .field("user", &self.cfg.username)
            .finish()
    }
}

/// Minutes between attempts to put the copy of a sent message into Sent.
const COPY_AGAIN: [u64; 6] = [1, 5, 15, 60, 180, 720];

/// Drop the cached connection when an error leaves it in an unknown state.
fn settle<T>(slot: &mut Option<ImapSession>, r: Result<T, ImapError>) -> Result<T, ProviderError> {
    if let Err(e) = &r {
        if e.breaks_connection() {
            *slot = None;
        }
    }
    r.map_err(ProviderError::from)
}

impl ImapProvider {
    pub fn new(cfg: ImapConfig) -> Self {
        ImapProvider {
            cfg,
            conn: Mutex::new(None),
            idle_conn: Mutex::new(None),
            extra_conn: Mutex::new(None),
            caps: std::sync::Mutex::new(None),
            live_interval: mailmux_core::LIVE_INTERVAL,
        }
    }

    /// How often an import looks for new mail (tests).
    pub fn with_live_interval(mut self, every: Duration) -> Self {
        self.live_interval = every;
        self
    }

    pub fn config(&self) -> &ImapConfig {
        &self.cfg
    }

    async fn open(&self) -> Result<ImapSession, ImapError> {
        let s = ImapSession::connect(&self.cfg).await?;
        if let Ok(mut c) = self.caps.lock() {
            *c = Some(s.capabilities().clone());
        }
        Ok(s)
    }

    async fn ready<'a>(
        &self,
        slot: &'a Mutex<Option<ImapSession>>,
    ) -> Result<MutexGuard<'a, Option<ImapSession>>, ProviderError> {
        self.fresh(slot.lock().await).await
    }

    /// For changes: a sync can hold its connection for hours, when it imports.
    /// The end of an ordinary one is waited for, so that it does not report a
    /// message where it just was.
    async fn free(&self) -> Result<MutexGuard<'_, Option<ImapSession>>, ProviderError> {
        let wait = match self.extra_conn.try_lock().is_ok_and(|g| g.is_none()) {
            true => self.live_interval.min(Duration::from_secs(5)),
            false => Duration::ZERO,
        };
        match tokio::time::timeout(wait, self.conn.lock()).await {
            Ok(g) => {
                if let Ok(mut extra) = self.extra_conn.try_lock() {
                    *extra = None;
                }
                self.fresh(g).await
            }
            Err(_) => self.ready(&self.extra_conn).await,
        }
    }

    async fn fresh<'a>(&self, mut g: MutexGuard<'a, Option<ImapSession>>) -> Result<MutexGuard<'a, Option<ImapSession>>, ProviderError> {
        if let Some(s) = g.as_mut() {
            if s.last_used.elapsed() > STALE_AFTER && s.command("NOOP").await.is_err() {
                *g = None;
            }
        }
        if g.is_none() {
            *g = Some(self.open().await?);
        }
        Ok(g)
    }

    /// Like [`MailProvider::check`] but keeps the detailed error, e.g.
    /// [`ImapError::UntrustedCertificate`] with the fingerprint to show the user.
    pub async fn check_detailed(&self) -> Result<(), ImapError> {
        let mut s = self.open().await?;
        s.list().await?;
        s.logout().await;
        smtp::check(&(&self.cfg).into()).await
    }

    async fn keep_sent(&self, raw: &[u8]) -> Result<(), ProviderError> {
        let mut g = self.ready(&self.conn).await?;
        let conn = g.as_mut().expect("connected");
        let r = async {
            match Self::find_role(conn, MailboxRole::Sent).await? {
                Some(sent) => conn.append(&sent, Some("(\\Seen)"), raw).await,
                None => {
                    tracing::warn!(host = %self.cfg.host, "no Sent folder found; sent copy not stored");
                    Ok(())
                }
            }
        }
        .await;
        settle(&mut g, r)
    }

    async fn find_role(
        conn: &mut ImapSession,
        role: MailboxRole,
    ) -> Result<Option<String>, ImapError> {
        let boxes = to_remote_mailboxes(&conn.list().await?);
        Ok(boxes
            .into_iter()
            .find(|b| b.role == role && b.selectable)
            .map(|b| b.remote_id))
    }

    /// Select the message's mailbox read-write and verify UIDVALIDITY.
    async fn locate(
        conn: &mut ImapSession,
        remote_id: &str,
        read_only: bool,
    ) -> Result<(String, u32), ImapError> {
        let (mailbox, validity, uid) = parse_remote_id(remote_id)?;
        let current = conn.ensure_selected(&mailbox, read_only).await?;
        if current != validity {
            return Err(ImapError::NotFound(format!(
                "{mailbox}: UIDVALIDITY changed, message reference is stale"
            )));
        }
        Ok((mailbox, uid))
    }

    async fn expunge(conn: &mut ImapSession, uids: &str) -> Result<(), ImapError> {
        conn.uid_store(uids, "+FLAGS.SILENT (\\Deleted)").await?;
        conn.expunge_uids(uids).await
    }

    async fn move_uids(conn: &mut ImapSession, uids: &str, to: &str) -> Result<(), ImapError> {
        if conn.capabilities().move_ext() {
            conn.uid_move(uids, to).await
        } else {
            conn.uid_copy(uids, to).await?;
            Self::expunge(conn, uids).await
        }
    }

    /// `actions` are alike (see `batch_key`): the same thing to messages of one
    /// folder.
    async fn apply_inner(conn: &mut ImapSession, actions: &[RemoteAction]) -> Result<(), ImapError> {
        let Some(action) = actions.first() else { return Ok(()) };
        let uids = actions
            .iter()
            .map(|a| parse_remote_id(a.remote_id()).map(|(_, _, uid)| uid.to_string()))
            .collect::<Result<Vec<_>, _>>()?
            .join(",");
        match action {
            RemoteAction::SetFlags { remote_id, flags } => {
                Self::locate(conn, remote_id, false).await?;
                for change in flag_changes(flags)? {
                    conn.uid_store(&uids, &change).await?;
                }
                Ok(())
            }
            RemoteAction::Move {
                remote_id,
                to_mailbox,
            } => {
                let (mailbox, _) = Self::locate(conn, remote_id, false).await?;
                if &mailbox == to_mailbox {
                    return Ok(());
                }
                Self::move_uids(conn, &uids, to_mailbox).await
            }
            RemoteAction::AddLabel {
                remote_id,
                mailbox: label,
            } => {
                let (mailbox, _) = Self::locate(conn, remote_id, false).await?;
                if &mailbox == label {
                    return Ok(());
                }
                conn.uid_copy(&uids, label).await
            }
            RemoteAction::RemoveLabel {
                remote_id,
                mailbox: label,
            } => {
                let (mailbox, _, _) = parse_remote_id(remote_id)?;
                if &mailbox != label {
                    return Err(ImapError::Unsupported(
                        "plain IMAP can only remove a message from the mailbox its reference points to",
                    ));
                }
                Self::locate(conn, remote_id, false).await?;
                Self::expunge(conn, &uids).await
            }
            RemoteAction::Delete { remote_id } => {
                let trash = Self::find_role(conn, MailboxRole::Trash).await?;
                let (mailbox, _) = Self::locate(conn, remote_id, false).await?;
                match trash {
                    Some(t) if t != mailbox => Self::move_uids(conn, &uids, &t).await,
                    _ => Self::expunge(conn, &uids).await,
                }
            }
            RemoteAction::Destroy { remote_id } => {
                let (mailbox, _, _) = parse_remote_id(remote_id)?;
                let binned = to_remote_mailboxes(&conn.list().await?).iter().any(|b| {
                    b.remote_id == mailbox
                        && matches!(b.role, MailboxRole::Trash | MailboxRole::Spam)
                });
                if !binned {
                    return Err(ImapError::Unsupported(
                        "deleting for good works in Trash and Spam only",
                    ));
                }
                Self::locate(conn, remote_id, false).await?;
                Self::expunge(conn, &uids).await
            }
        }
    }
}

#[async_trait]
impl MailProvider for ImapProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Imap
    }

    fn capabilities(&self) -> Capabilities {
        let push = self
            .caps
            .lock()
            .ok()
            .and_then(|c| c.as_ref().map(|c| c.idle()))
            .unwrap_or(true);
        Capabilities {
            multi_label: false,
            native_scheduled_send: false,
            folders: true,
            // Either the server files it, or `send` APPENDs a copy to Sent.
            saves_sent_copy: true,
            push,
        }
    }

    async fn check(&self) -> Result<(), ProviderError> {
        self.check_detailed().await.map_err(ProviderError::from)
    }

    async fn list_mailboxes(&self) -> Result<Vec<RemoteMailbox>, ProviderError> {
        let mut g = self.free().await?;
        let conn = g.as_mut().expect("connected");
        let r = conn.list().await.map(|l| to_remote_mailboxes(&l));
        settle(&mut g, r)
    }

    async fn sync(
        &self,
        cursor: Option<SyncCursor>,
        sink: &mut dyn SyncSink,
    ) -> Result<SyncCursor, ProviderError> {
        let state = CursorState::from_cursor(cursor.as_ref())?;
        let mut g = self.ready(&self.conn).await?;
        let conn = g.as_mut().expect("connected");
        let mut run = SyncRun::new(&self.cfg, conn, sink, state, self.live_interval);
        let r = run.run().await.map(|_| run.state.to_cursor());
        settle(&mut g, r)
    }

    async fn wait_for_change(
        &self,
        cursor: &SyncCursor,
        timeout: Duration,
    ) -> Result<(), ProviderError> {
        let deadline = Instant::now() + timeout;
        let mut g = self.ready(&self.idle_conn).await?;
        let conn = g.as_mut().expect("connected");
        if !conn.capabilities().idle() {
            drop(g);
            tokio::time::sleep(timeout).await;
            return Ok(());
        }
        let state = CursorState::from_cursor(Some(cursor)).unwrap_or_default();
        let r = async {
            let sel = conn.select("INBOX", true, None).await?;
            if let Some(fs) = state.folders.get("INBOX") {
                let moved_on = fs.uidvalidity != sel.uidvalidity
                    || sel.uidnext.is_some_and(|n| n > fs.highest_uid + 1)
                    || matches!((sel.highestmodseq, fs.highestmodseq), (Some(a), Some(b)) if a > b);
                if moved_on {
                    return Ok(());
                }
            }
            loop {
                let remain = deadline.saturating_duration_since(Instant::now());
                if remain.is_zero() {
                    return Ok(());
                }
                if conn.idle(remain.min(IDLE_REISSUE)).await? {
                    return Ok(());
                }
            }
        }
        .await;
        settle(&mut g, r)
    }

    async fn fetch_raw(&self, remote_id: &str) -> Result<Bytes, ProviderError> {
        let mut g = self.ready(&self.conn).await?;
        let conn = g.as_mut().expect("connected");
        let r = async {
            let (mailbox, uid) = Self::locate(conn, remote_id, true).await?;
            let (items, _) = conn
                .uid_fetch(&uid.to_string(), "(UID BODY.PEEK[])", None)
                .await?;
            items
                .into_iter()
                .find(|i| i.uid == uid)
                .and_then(|i| i.body)
                .ok_or_else(|| ImapError::NotFound(format!("{mailbox} UID {uid}")))
        }
        .await;
        settle(&mut g, r)
    }

    async fn apply(&self, action: &RemoteAction) -> Result<(), ProviderError> {
        self.apply_batch(std::slice::from_ref(action)).await
    }

    fn batch_key(&self, action: &RemoteAction) -> Option<RemoteAction> {
        let (mailbox, validity, _) = parse_remote_id(action.remote_id()).ok()?;
        Some(action.on(make_remote_id(&mailbox, validity, 0)))
    }

    async fn apply_batch(&self, actions: &[RemoteAction]) -> Result<(), ProviderError> {
        let mut g = self.free().await?;
        let conn = g.as_mut().expect("connected");
        let r = Self::apply_inner(conn, actions).await;
        settle(&mut g, r)
    }

    async fn quota(&self) -> Result<Option<mailmux_core::Quota>, ProviderError> {
        let mut g = self.free().await?;
        let r = g.as_mut().expect("connected").quota().await;
        settle(&mut g, r)
    }

    async fn change_folder(&self, change: &FolderChange) -> Result<Option<String>, ProviderError> {
        let mut g = self.free().await?;
        let conn = g.as_mut().expect("connected");
        let r = folders::change(conn, change).await;
        settle(&mut g, r)
    }

    async fn import(
        &self,
        mailbox: &str,
        raw: &[u8],
        flags: &mailmux_core::Flags,
        date: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<(), ProviderError> {
        let marks = [(flags.seen, "\\Seen"), (flags.flagged, "\\Flagged"), (flags.answered, "\\Answered")];
        let marks: Vec<&str> = marks.iter().filter(|m| m.0).map(|m| m.1).collect();
        // RFC 3501: the day is padded with a space.
        let at = date.map(|d| d.format("\"%e-%b-%Y %H:%M:%S +0000\"").to_string());
        let mut g = self.ready(&self.conn).await?;
        let conn = g.as_mut().expect("connected");
        let r = conn.append_at(mailbox, Some(&format!("({})", marks.join(" "))), at.as_deref(), raw).await;
        settle(&mut g, r)
    }

    async fn send(&self, envelope: &Envelope, raw: &[u8]) -> Result<(), ProviderError> {
        smtp::send(&(&self.cfg).into(), envelope, raw).await?;
        if self.cfg.smtp_saves_sent {
            return Ok(());
        }
        // The message is submitted: whatever happens to the copy, it must not
        // be sent again.
        let copy = envelope.sent_copy.as_deref().unwrap_or(raw);
        if let Err(e) = self.keep_sent(copy).await {
            tracing::warn!(error = %e, "message sent, but not its copy in Sent yet");
            let (later, copy) = (ImapProvider::new(self.cfg.clone()), copy.to_vec());
            tokio::spawn(async move {
                for minutes in COPY_AGAIN {
                    tokio::time::sleep(Duration::from_secs(minutes * 60)).await;
                    match later.keep_sent(&copy).await {
                        Ok(()) => return tracing::info!("the copy in Sent is there now"),
                        Err(e) => tracing::warn!(error = %e, "still no copy in Sent"),
                    }
                }
            });
        }
        Ok(())
    }
}
