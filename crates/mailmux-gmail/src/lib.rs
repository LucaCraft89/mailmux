//! Gmail REST API provider for Mailmux.
//!
//! [`GmailProvider`] implements [`mailmux_core::MailProvider`] on the Gmail API
//! (not IMAP):
//! - OAuth refresh-token flow with an in-memory, single-flight access-token cache;
//!   helpers for the consent flow live in [`oauth`];
//! - labels as mailboxes (system labels mapped to roles, user labels as custom);
//! - first-run import newest first via `messages.list` + `format=raw`, checkpointed
//!   per page and resumable from the page token;
//! - incremental sync with `users.history.list`, falling back to a full re-list
//!   when the stored history id has expired (HTTP 404);
//! - change detection by polling the profile history id (Pub/Sub push is future work);
//! - label writes with `messages.modify`, deletes via `messages.trash`, sending
//!   via `messages.send` so Gmail keeps the Sent copy.

mod api;
pub mod config;
pub mod error;
pub mod labels;
pub mod oauth;
mod sync;

use std::sync::Mutex as StdMutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use bytes::Bytes;
use mailmux_core::{
    Capabilities, Envelope, FolderChange, MailProvider, ProviderError, ProviderKind, RemoteAction, RemoteMailbox,
    SyncCursor, SyncSink, FOLDER_EXISTS,
};
use serde_json::json;

pub use config::GmailConfig;
pub use error::GmailError;
pub use sync::{GmailCursor, ImportState};

use api::Api;
use labels::{INBOX, SPAM, STARRED, TRASH, UNREAD};

/// Default interval between profile history-id polls in [`MailProvider::wait_for_change`].
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(10);

struct LabelCache {
    mailboxes: Vec<RemoteMailbox>,
    fetched: Instant,
}

/// Gmail API implementation of [`MailProvider`].
pub struct GmailProvider {
    api: Api,
    labels: StdMutex<Option<LabelCache>>,
    poll_interval: Duration,
    live_interval: Duration,
}

impl GmailProvider {
    /// Build a provider. No network traffic happens until the first call.
    pub fn new(cfg: GmailConfig) -> Result<Self, ProviderError> {
        Ok(GmailProvider {
            api: Api::new(cfg)?,
            labels: StdMutex::new(None),
            poll_interval: DEFAULT_POLL_INTERVAL,
            live_interval: mailmux_core::LIVE_INTERVAL,
        })
    }

    /// Override the history-id poll interval used by `wait_for_change` (tests, tuning).
    pub fn with_poll_interval(mut self, every: Duration) -> Self {
        self.poll_interval = every.max(Duration::from_millis(10));
        self
    }

    /// How often an import looks for new mail (tests).
    pub fn with_live_interval(mut self, every: Duration) -> Self {
        self.live_interval = every;
        self
    }

    pub fn config(&self) -> &GmailConfig {
        self.api.config()
    }

    async fn modify(&self, ids: &[&str], add: &[&str], remove: &[&str]) -> Result<(), GmailError> {
        let mut body = json!({ "addLabelIds": add, "removeLabelIds": remove });
        let path = match ids {
            [id] => format!("messages/{}/modify", enc(id)),
            ids => {
                body["ids"] = json!(ids);
                "messages/batchModify".into()
            }
        };
        let _: serde_json::Value = self.api.post(&path, &body).await?;
        Ok(())
    }

    async fn trash(&self, id: &str) -> Result<(), GmailError> {
        let _: serde_json::Value = self
            .api
            .post(&format!("messages/{}/trash", enc(id)), &json!({}))
            .await?;
        Ok(())
    }

    async fn untrash(&self, id: &str) -> Result<(), GmailError> {
        let _: serde_json::Value = self
            .api
            .post(&format!("messages/{}/untrash", enc(id)), &json!({}))
            .await?;
        Ok(())
    }

    /// `actions` do the same to each message; more than one only where that
    /// is a change of labels (see `batch_key`).
    async fn apply_inner(&self, actions: &[RemoteAction]) -> Result<(), GmailError> {
        let Some(action) = actions.first() else { return Ok(()) };
        let ids: Vec<&str> = actions.iter().map(|a| a.remote_id()).collect();
        match action {
            RemoteAction::SetFlags { flags, .. } => {
                let (mut add, mut remove) = (Vec::new(), Vec::new());
                if flags.seen {
                    remove.push(UNREAD)
                } else {
                    add.push(UNREAD)
                }
                if flags.flagged {
                    add.push(STARRED)
                } else {
                    remove.push(STARRED)
                }
                self.modify(&ids, &add, &remove).await
            }
            // Archive semantics: the target label is added and the message leaves the
            // inbox. Moving to Trash uses the trash endpoint; moving back to the inbox
            // takes it out of Trash and Spam.
            RemoteAction::Move {
                remote_id,
                to_mailbox,
            } => match to_mailbox.as_str() {
                TRASH => self.trash(remote_id).await,
                INBOX => self.modify(&ids, &[INBOX], &[TRASH, SPAM]).await,
                SPAM => self.modify(&ids, &[SPAM], &[INBOX]).await,
                target => self.modify(&ids, &[target], &[INBOX, TRASH, SPAM]).await,
            },
            RemoteAction::AddLabel { remote_id, mailbox } => match mailbox.as_str() {
                TRASH => self.trash(remote_id).await,
                label => self.modify(&ids, &[label], &[]).await,
            },
            RemoteAction::RemoveLabel { remote_id, mailbox } => match mailbox.as_str() {
                TRASH => self.untrash(remote_id).await,
                label => self.modify(&ids, &[], &[label]).await,
            },
            RemoteAction::Delete { remote_id } => self.trash(remote_id).await,
            // Needs full access to the mailbox, which Mailmux does not ask for.
            RemoteAction::Destroy { .. } => Err(GmailError::Sink(ProviderError::Unsupported("deleting for good"))),
        }
    }
}

/// Message ids are hex, but never let an id alter the request path.
fn enc(id: &str) -> String {
    id.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}

fn history_num(h: &str) -> u64 {
    h.parse().unwrap_or(0)
}

#[async_trait]
impl MailProvider for GmailProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Gmail
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            multi_label: true,
            native_scheduled_send: false,
            folders: true,
            saves_sent_copy: true,
            push: false,
        }
    }

    async fn check(&self) -> Result<(), ProviderError> {
        let p = self.api.profile().await?;
        let want = self.config().email.trim();
        if let Some(got) = p.email_address.as_deref() {
            if !want.is_empty() && !got.eq_ignore_ascii_case(want) {
                return Err(ProviderError::Permanent(format!(
                    "the Google sign-in belongs to {got}, but this account is configured for {want}"
                )));
            }
        }
        Ok(())
    }

    async fn list_mailboxes(&self) -> Result<Vec<RemoteMailbox>, ProviderError> {
        Ok(self.fetch_labels().await?)
    }

    async fn sync(
        &self,
        cursor: Option<SyncCursor>,
        sink: &mut dyn SyncSink,
    ) -> Result<SyncCursor, ProviderError> {
        Ok(self.sync_inner(cursor, sink).await?)
    }

    async fn wait_for_change(
        &self,
        cursor: &SyncCursor,
        timeout: Duration,
    ) -> Result<(), ProviderError> {
        let deadline = tokio::time::Instant::now() + timeout;
        let Some(known) = GmailCursor::from_sync(cursor).map(|c| c.reached().to_string()) else {
            tokio::time::sleep_until(deadline).await;
            return Ok(());
        };
        loop {
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Ok(());
            }
            tokio::time::sleep_until((now + self.poll_interval).min(deadline)).await;
            if tokio::time::Instant::now() >= deadline {
                return Ok(());
            }
            match self.api.profile().await {
                Ok(p) if history_num(&p.history_id) > history_num(&known) => return Ok(()),
                Ok(_) => {}
                Err(e) => {
                    tracing::debug!(error = %e, "profile poll failed; sleeping until timeout");
                    tokio::time::sleep_until(deadline).await;
                    return Ok(());
                }
            }
        }
    }

    async fn fetch_raw(&self, remote_id: &str) -> Result<Bytes, ProviderError> {
        let m = self.api.message(&enc(remote_id), "raw").await?;
        let raw = m.raw.ok_or_else(|| {
            ProviderError::Permanent(format!("message {remote_id} returned no raw body"))
        })?;
        Ok(Bytes::from(api::decode_b64url(&raw)?))
    }

    async fn apply(&self, action: &RemoteAction) -> Result<(), ProviderError> {
        Ok(self.apply_inner(std::slice::from_ref(action)).await?)
    }

    fn batch_key(&self, action: &RemoteAction) -> Option<RemoteAction> {
        // Trash has its own endpoints, one message at a time.
        let alone = match action {
            RemoteAction::Delete { .. } | RemoteAction::Destroy { .. } => true,
            RemoteAction::Move { to_mailbox: m, .. }
            | RemoteAction::AddLabel { mailbox: m, .. }
            | RemoteAction::RemoveLabel { mailbox: m, .. } => m == TRASH,
            RemoteAction::SetFlags { .. } => false,
        };
        (!alone).then(|| action.on(""))
    }

    async fn apply_batch(&self, actions: &[RemoteAction]) -> Result<(), ProviderError> {
        Ok(self.apply_inner(actions).await?)
    }

    /// Gmail derives recipients from the To/Cc/Bcc headers of `raw` (it strips Bcc
    /// before delivery); the envelope cannot add recipients that are not in the headers.
    fn recipients_from_headers(&self) -> bool {
        true
    }

    async fn addresses(&self) -> Result<Vec<mailmux_core::SendAddress>, ProviderError> {
        let r: serde_json::Value =
            self.api.json(reqwest::Method::GET, "settings/sendAs", &[], None, api::REQUEST_TIMEOUT).await.map_err(ProviderError::from)?;
        // One waiting for its confirmation cannot be used yet.
        let usable = |a: &&serde_json::Value| a["isPrimary"] == true || a["verificationStatus"] == "accepted";
        let list = r["sendAs"].as_array().map(Vec::as_slice).unwrap_or_default();
        Ok(list.iter().filter(usable)
            .filter_map(|a| {
                let name = a["displayName"].as_str().unwrap_or_default().trim().to_string();
                Some(mailmux_core::SendAddress { address: a["sendAsEmail"].as_str()?.to_string(), name })
            })
            .collect())
    }

    /// Gmail has labels; one called `A/B` is shown inside `A`.
    async fn change_folder(&self, change: &FolderChange) -> Result<Option<String>, ProviderError> {
        let all = self.fetch_labels().await?;
        let name_of = |id: &str| {
            let l = all.iter().find(|l| l.remote_id == id && l.role == mailmux_core::MailboxRole::Custom);
            l.map(|l| l.name.clone()).ok_or_else(|| ProviderError::Permanent("no such label".into()))
        };
        let free = |name: &str| match all.iter().any(|l| l.name.eq_ignore_ascii_case(name)) {
            true => Err(ProviderError::Permanent(FOLDER_EXISTS.into())),
            false => Ok(()),
        };
        let id = match change {
            FolderChange::Create { name, parent } => {
                let name = match parent {
                    Some(p) => format!("{}/{name}", name_of(p)?),
                    None => name.clone(),
                };
                free(&name)?;
                let r: serde_json::Value = self.api.post("labels", &json!({ "name": name })).await?;
                r["id"].as_str().map(str::to_string)
            }
            FolderChange::Rename { remote_id, name } => {
                let old = name_of(remote_id)?;
                let new = match old.rsplit_once('/') {
                    Some((parent, _)) => format!("{parent}/{name}"),
                    None => name.clone(),
                };
                if !new.eq_ignore_ascii_case(&old) {
                    free(&new)?;
                }
                // Those inside carry its name too.
                let inside = all.iter().filter_map(|l| Some((&l.remote_id, format!("{new}{}", l.name.strip_prefix(&old).filter(|r| r.starts_with('/'))?))));
                for (id, name) in std::iter::once((remote_id, new.clone())).chain(inside) {
                    let _: serde_json::Value =
                        self.api.json(reqwest::Method::PATCH, &format!("labels/{}", enc(id)), &[], Some(&json!({ "name": name })), api::REQUEST_TIMEOUT).await?;
                }
                Some(remote_id.clone())
            }
            FolderChange::Delete { remote_id } => {
                name_of(remote_id)?;
                let _: serde_json::Value =
                    self.api.json(reqwest::Method::DELETE, &format!("labels/{}", enc(remote_id)), &[], None, api::REQUEST_TIMEOUT).await?;
                None
            }
        };
        self.fetch_labels().await?;
        Ok(id)
    }

    async fn import(
        &self,
        mailbox: &str,
        raw: &[u8],
        flags: &mailmux_core::Flags,
        date: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<(), ProviderError> {
        // Gmail takes the time from the Date header.
        let _ = date;
        let mut labels = vec![mailbox];
        if !flags.seen {
            labels.push("UNREAD");
        }
        if flags.flagged {
            labels.push("STARRED");
        }
        let body = json!({ "raw": api::encode_b64url(raw), "labelIds": labels });
        let query = [("internalDateSource", "dateHeader".to_string())];
        let _: serde_json::Value =
            self.api.json(reqwest::Method::POST, "messages", &query, Some(&body), api::RAW_TIMEOUT).await.map_err(ProviderError::from)?;
        Ok(())
    }

    async fn send(&self, envelope: &Envelope, raw: &[u8]) -> Result<(), ProviderError> {
        tracing::debug!(from = %envelope.from, recipients = envelope.to.len(), bytes = raw.len(), "sending via Gmail API");
        let body = json!({ "raw": api::encode_b64url(raw) });
        let _: serde_json::Value = self
            .api
            .json(
                reqwest::Method::POST,
                "messages/send",
                &[],
                Some(&body),
                api::RAW_TIMEOUT,
            )
            .await
            .map_err(GmailError::of_sending)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_sanitising() {
        assert_eq!(enc("18c2f0a1b2"), "18c2f0a1b2");
        assert_eq!(enc("../x?y"), "xy");
    }
}
