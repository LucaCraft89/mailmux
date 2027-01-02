//! POP3 + SMTP provider.
//!
//! POP3 has one mailbox and no flags, so [`Pop3Provider`] reports an Inbox
//! (downloaded mail) and a Sent mailbox (filled by the server with copies of
//! what is sent, since POP3 has nowhere to keep them). Read, starred and the
//! like stay in Mailmux. Deleting a message deletes it from the server.
//!
//! Sync lists the maildrop with UIDL and downloads, newest first, the
//! messages whose unique id it has not seen. The cursor keeps every seen id
//! with the day it was first downloaded:
//! ```json
//! { "pop3": { "seen": { "<uid>": 20442 }, "import_done": true } }
//! ```
//! An id that is no longer listed was deleted elsewhere and is reported
//! removed (unless `mirror_deletions` is off). With `delete_after_days`,
//! messages downloaded that many days ago are deleted from the server and
//! kept in Mailmux.

mod client;
pub mod config;

use std::collections::{BTreeMap, HashMap, HashSet};

use async_trait::async_trait;
use bytes::Bytes;
use mailmux_core::{
    Capabilities, Envelope, Flags, MailProvider, MailboxRole, ProviderError, ProviderKind,
    RemoteAction, RemoteMailbox, RemoteMessageRef, SyncCursor, SyncEvent, SyncSink,
};
use serde::{Deserialize, Serialize};

pub use config::Pop3Config;

use crate::error::ImapError;
use client::Pop3Session;

/// Remote id of the Inbox mailbox.
pub const POP3_INBOX: &str = "INBOX";
/// Remote-id prefix of the Sent copies Mailmux keeps for a POP3 account.
pub const LOCAL_SENT_PREFIX: &str = "local-sent:";
/// Remote ids of the folders Mailmux keeps itself, since the server has none.
pub const POP3_SENT: &str = "Sent";
pub const POP3_ARCHIVE: &str = "Archive";
pub const POP3_SPAM: &str = "Spam";
pub const POP3_TRASH: &str = "Trash";
/// Messages downloaded between checkpoints.
const BATCH: usize = 20;

/// Persisted sync position.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Pop3Cursor {
    /// Unique id → day (days since the Unix epoch) it was first downloaded.
    #[serde(default)]
    seen: BTreeMap<String, i64>,
    /// Those the server could not hand over, and the day we last asked.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    missed: BTreeMap<String, i64>,
    #[serde(default)]
    import_done: bool,
}

impl Pop3Cursor {
    fn from_sync(c: &SyncCursor) -> Option<Self> {
        serde_json::from_value(c.0.get("pop3")?.clone()).ok()
    }

    fn to_sync(&self) -> SyncCursor {
        SyncCursor(serde_json::json!({ "pop3": self }))
    }
}

fn today() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_secs() / 86_400) as i64)
        .unwrap_or(0)
}

fn mailboxes() -> Vec<RemoteMailbox> {
    let mb = |id: &str, role| RemoteMailbox {
        remote_id: id.to_string(),
        name: id.to_string(),
        role,
        delimiter: None,
        selectable: true,
    };
    vec![
        mb(POP3_INBOX, MailboxRole::Inbox),
        mb(POP3_SENT, MailboxRole::Sent),
        mb(POP3_ARCHIVE, MailboxRole::Archive),
        mb(POP3_SPAM, MailboxRole::Spam),
        mb(POP3_TRASH, MailboxRole::Trash),
    ]
}

fn sink_err(e: ProviderError) -> ImapError {
    ImapError::Sink(e)
}

/// A POP3 + SMTP account.
pub struct Pop3Provider {
    cfg: Pop3Config,
}

impl std::fmt::Debug for Pop3Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pop3Provider")
            .field("host", &self.cfg.host)
            .field("user", &self.cfg.username)
            .finish()
    }
}

impl Pop3Provider {
    pub fn new(cfg: Pop3Config) -> Self {
        Pop3Provider { cfg }
    }

    pub fn config(&self) -> &Pop3Config {
        &self.cfg
    }

    /// Like [`MailProvider::check`] but keeps the detailed error, e.g.
    /// [`ImapError::UntrustedCertificate`] with the fingerprint to show the user.
    pub async fn check_detailed(&self) -> Result<(), ImapError> {
        let mut s = Pop3Session::connect(&self.cfg).await?;
        s.uidl().await?;
        s.quit().await?;
        crate::smtp::check(&self.cfg.smtp_params()).await
    }

    async fn sync_inner(
        &self,
        cursor: Option<SyncCursor>,
        sink: &mut dyn SyncSink,
    ) -> Result<SyncCursor, ImapError> {
        let mut cur = cursor
            .as_ref()
            .and_then(Pop3Cursor::from_sync)
            .unwrap_or_default();
        sink.event(SyncEvent::Mailboxes(mailboxes()))
            .await
            .map_err(sink_err)?;
        let mut s = Pop3Session::connect(&self.cfg).await?;
        let listed = s.uidl().await?;
        let present: HashSet<&str> = listed.iter().map(|l| l.uid.as_str()).collect();

        let gone: Vec<String> = cur
            .seen
            .keys()
            .filter(|u| !present.contains(u.as_str()))
            .cloned()
            .collect();
        for uid in gone {
            if self.cfg.mirror_deletions {
                sink.event(SyncEvent::Remove {
                    remote_id: uid.clone(),
                })
                .await
                .map_err(sink_err)?;
            }
            cur.seen.remove(&uid);
        }

        cur.missed.retain(|u, _| present.contains(u.as_str()));

        // Newest (highest number) first, so a first import fills the inbox top down.
        let mut new: Vec<&client::Listed> = listed
            .iter()
            .filter(|l| !cur.seen.contains_key(&l.uid) && cur.missed.get(&l.uid) != Some(&today()))
            .collect();
        new.sort_by_key(|m| std::cmp::Reverse(m.number));
        let total = new.len() as u64;
        // They can change with a new connection.
        let mut numbers: HashMap<String, u32> = listed.iter().map(|l| (l.uid.clone(), l.number)).collect();
        let importing = !cur.import_done;
        let mut done = 0u64;
        for batch in new.chunks(BATCH) {
            for l in batch {
                let mut tries = 0;
                let raw = loop {
                    let Some(n) = numbers.get(&l.uid) else { break None };
                    tries += 1;
                    match s.retr(*n).await {
                        Ok(raw) => break Some(raw),
                        // A message that the server cannot read must not keep
                        // the others from coming. Some say so, others hang up.
                        Err(
                            e @ (ImapError::No(_) | ImapError::ConnectionLost | ImapError::Io(_) | ImapError::Protocol(_)),
                        ) => {
                            s = Pop3Session::connect(&self.cfg).await?;
                            numbers = s.uidl().await?.into_iter().map(|l| (l.uid, l.number)).collect();
                            if tries == 2 {
                                tracing::warn!(uid = %l.uid, error = %e, "the server cannot hand over this message; left out for now");
                                cur.missed.insert(l.uid.clone(), today());
                                break None;
                            }
                        }
                        Err(e) => return Err(e),
                    }
                };
                done += 1;
                let Some(raw) = raw else { continue };
                let message = RemoteMessageRef {
                    remote_id: l.uid.clone(),
                    mailboxes: vec![POP3_INBOX.to_string()],
                    flags: Flags::default(),
                    thread_hint: None,
                };
                sink.event(SyncEvent::Upsert {
                    message,
                    raw: Some(Bytes::from(raw)),
                })
                .await
                .map_err(sink_err)?;
                cur.missed.remove(&l.uid);
                cur.seen.insert(l.uid.clone(), today());
            }
            if importing {
                sink.event(SyncEvent::Progress {
                    done,
                    total: Some(total),
                })
                .await
                .map_err(sink_err)?;
            }
            sink.checkpoint(&cur.to_sync()).await.map_err(sink_err)?;
        }
        cur.import_done = true;
        sink.event(SyncEvent::Missing { messages: cur.missed.len() as u64, folders: Vec::new() }).await.map_err(sink_err)?;

        if let Some(days) = self.cfg.delete_after_days {
            let cutoff = today() - i64::from(days);
            let old: Vec<&client::Listed> = listed
                .iter()
                .filter(|l| cur.seen.get(&l.uid).is_some_and(|d| *d <= cutoff))
                .collect();
            for n in old.iter().filter_map(|l| numbers.get(&l.uid)) {
                s.dele(*n).await?;
            }
            if !old.is_empty() {
                // Deletions happen at QUIT; only then are the ids forgotten,
                // so their disappearance is not taken for a remote delete.
                s.quit().await?;
                for l in old {
                    cur.seen.remove(&l.uid);
                }
                let c = cur.to_sync();
                sink.checkpoint(&c).await.map_err(sink_err)?;
                return Ok(c);
            }
        }
        let _ = s.quit().await;
        let c = cur.to_sync();
        sink.checkpoint(&c).await.map_err(sink_err)?;
        Ok(c)
    }

    /// Open a session and find a message's number by its unique id.
    async fn locate(&self, uid: &str) -> Result<(Pop3Session, Option<u32>), ImapError> {
        let mut s = Pop3Session::connect(&self.cfg).await?;
        let n = s
            .uidl()
            .await?
            .into_iter()
            .find(|l| l.uid == uid)
            .map(|l| l.number);
        Ok((s, n))
    }
}

#[async_trait]
impl MailProvider for Pop3Provider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Pop3
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            multi_label: false,
            native_scheduled_send: false,
            folders: false,
            saves_sent_copy: false,
            push: false,
        }
    }

    async fn check(&self) -> Result<(), ProviderError> {
        Ok(self.check_detailed().await?)
    }

    async fn list_mailboxes(&self) -> Result<Vec<RemoteMailbox>, ProviderError> {
        Ok(mailboxes())
    }

    async fn sync(
        &self,
        cursor: Option<SyncCursor>,
        sink: &mut dyn SyncSink,
    ) -> Result<SyncCursor, ProviderError> {
        Ok(self.sync_inner(cursor, sink).await?)
    }

    async fn fetch_raw(&self, remote_id: &str) -> Result<Bytes, ProviderError> {
        let (mut s, n) = self.locate(remote_id).await?;
        let Some(n) = n else {
            let _ = s.quit().await;
            return Err(ImapError::NotFound(format!(
                "message {remote_id} is no longer on the server"
            ))
            .into());
        };
        let raw = s.retr(n).await?;
        let _ = s.quit().await;
        Ok(Bytes::from(raw))
    }

    /// Flags and folders are kept in Mailmux; `Delete` deletes from the server.
    async fn apply(&self, action: &RemoteAction) -> Result<(), ProviderError> {
        match action {
            RemoteAction::SetFlags { .. } => Ok(()),
            // Mailmux's own Sent copies were never on the server.
            RemoteAction::Delete { remote_id } | RemoteAction::Destroy { remote_id }
                if remote_id.starts_with(LOCAL_SENT_PREFIX) =>
            {
                Ok(())
            }
            RemoteAction::Delete { remote_id } | RemoteAction::Destroy { remote_id } => {
                let (mut s, n) = self.locate(remote_id).await?;
                if let Some(n) = n {
                    s.dele(n).await?;
                }
                s.quit().await?;
                Ok(())
            }
            RemoteAction::Move { .. }
            | RemoteAction::AddLabel { .. }
            | RemoteAction::RemoveLabel { .. } => {
                Err(ProviderError::Unsupported("POP3 has no folders"))
            }
        }
    }

    async fn send(&self, envelope: &Envelope, raw: &[u8]) -> Result<(), ProviderError> {
        crate::smtp::send(&self.cfg.smtp_params(), envelope, raw).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_roundtrip() {
        let mut c = Pop3Cursor::default();
        c.seen.insert("abc".into(), 20_000);
        c.import_done = true;
        let s = c.to_sync();
        assert_eq!(s.0["pop3"]["seen"]["abc"], 20_000);
        assert_eq!(Pop3Cursor::from_sync(&s), Some(c));
        assert_eq!(
            Pop3Cursor::from_sync(&SyncCursor(serde_json::json!({"folders": {}}))),
            None
        );
    }
}
