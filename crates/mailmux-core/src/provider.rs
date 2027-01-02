use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use serde::{Deserialize, Serialize};

use crate::mailbox::{Flags, RemoteMailbox};

/// An address an account may send from, and the name to send with (may be
/// empty).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendAddress {
    pub address: String,
    pub name: String,
}

/// Which built-in module handles an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Imap,
    Gmail,
    Graph,
    Pop3,
    Jmap,
    ProtonBridge,
    Ews,
}

impl ProviderKind {
    /// Tier 1 is maintainer-tested; everything else ships as experimental.
    pub fn tier(self) -> u8 {
        match self {
            ProviderKind::Imap | ProviderKind::Gmail | ProviderKind::Graph => 1,
            _ => 2,
        }
    }
}

/// What a provider can store natively. Drives the label write-back vs overlay decision.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Capabilities {
    /// One message can sit in several mailboxes at once (Gmail labels).
    pub multi_label: bool,
    /// Provider can hold a message and deliver it later (Outlook deferred delivery).
    pub native_scheduled_send: bool,
    /// Provider has folders at all (POP3 does not).
    pub folders: bool,
    /// Provider keeps its own Sent copy when we submit through it.
    pub saves_sent_copy: bool,
    /// Provider can push change notifications (IMAP IDLE, Graph webhooks, Pub/Sub).
    pub push: bool,
}

/// Opaque, provider-defined sync position, persisted after every batch so a
/// restart resumes exactly where it stopped (Gmail history id, Graph delta
/// token, IMAP UIDVALIDITY/UID/MODSEQ per folder).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SyncCursor(pub serde_json::Value);

/// A message as the provider identifies it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteMessageRef {
    /// Provider-stable id. IMAP: `"{mailbox}\u{1F}{uidvalidity}\u{1F}{uid}"`; Gmail/Graph: message id.
    pub remote_id: String,
    /// Mailboxes (remote ids) the message is a member of.
    pub mailboxes: Vec<String>,
    pub flags: Flags,
    /// Provider thread id, used only as a hint by the threading engine.
    pub thread_hint: Option<String>,
}

/// One unit of change reported by a provider during sync.
#[derive(Debug, Clone)]
pub enum SyncEvent {
    /// Mailbox list changed; the full current list.
    Mailboxes(Vec<RemoteMailbox>),
    /// New or updated message. `raw` is set when the body was fetched.
    Upsert { message: RemoteMessageRef, raw: Option<Bytes> },
    /// Flags or mailbox membership changed, body unchanged.
    Update(RemoteMessageRef),
    /// Message no longer exists at the provider (or left the given mailbox).
    Remove { remote_id: String },
    /// A mailbox was invalidated (IMAP UIDVALIDITY change). Stored messages for
    /// it must be matched back by Message-ID after the re-sync.
    MailboxReset { mailbox: String },
    /// Progress for the per-account import view.
    Progress { done: u64, total: Option<u64> },
    /// A full re-list of the account starts (its incremental state was lost).
    /// Every message still present will be reported again before `RescanEnd`.
    RescanStart,
    /// What follows, until the same with `false`, is mail that comes in while
    /// an import goes on: the user wants to know of it now.
    Live(bool),
    /// What the server lists but refuses to hand over, as of this sync: how
    /// many messages, and the names of folders. Providers that leave out the
    /// text of such a message (`raw: None`) do not count it.
    Missing { messages: u64, folders: Vec<String> },
    /// The re-list finished: stored copies not reported since `RescanStart`
    /// no longer exist at the provider. Both events must be idempotent.
    RescanEnd,
}

/// The folders that a sync goes on without: one that fails must not keep the
/// others from coming.
#[derive(Debug, Default)]
pub struct Skipped {
    pub names: Vec<String>,
    hiccup: bool,
}

impl Skipped {
    /// A folder failed: `for_good` by a refusal, or by what may pass. False
    /// if the sync should end, as two of those in a row are not about the
    /// folder.
    pub fn goes_on(&mut self, name: &str, for_good: bool) -> bool {
        if !for_good && std::mem::replace(&mut self.hiccup, true) {
            return false;
        }
        self.names.push(name.to_string());
        true
    }

    pub fn fine(&mut self) {
        self.hiccup = false;
    }
}

/// A change to the folders (or labels) at the provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderChange {
    /// `name` is one name, not a path.
    Create { name: String, parent: Option<String> },
    /// It stays where it is, with what is in it.
    Rename { remote_id: String, name: String },
    /// Only an empty folder. A label goes from its mail, which stays.
    Delete { remote_id: String },
}

/// Why a [`FolderChange`] cannot be, as [`ProviderError::Permanent`].
pub const FOLDER_EXISTS: &str = "folder_exists";
pub const FOLDER_NOT_EMPTY: &str = "folder_not_empty";
pub const FOLDER_BAD_NAME: &str = "folder_bad_name";

/// How often a long import looks for new mail.
pub const LIVE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// Receives sync events. The sync engine persists the cursor returned by
/// `checkpoint`-carrying events, so implementations must be transactional per call.
#[async_trait]
pub trait SyncSink: Send {
    async fn event(&mut self, event: SyncEvent) -> Result<(), ProviderError>;
    /// Called after a consistent batch; the engine should persist `cursor`.
    async fn checkpoint(&mut self, cursor: &SyncCursor) -> Result<(), ProviderError>;
}

/// A change we push back to the provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum RemoteAction {
    /// Read and starred as `flags` says; what else it has set is added, and
    /// nothing else taken away.
    SetFlags { remote_id: String, flags: Flags },
    Move { remote_id: String, to_mailbox: String },
    AddLabel { remote_id: String, mailbox: String },
    RemoveLabel { remote_id: String, mailbox: String },
    /// Move to Trash where the provider has one, expunge otherwise.
    Delete { remote_id: String },
    /// Delete for good, from Trash or Spam only. Providers check the folder.
    Destroy { remote_id: String },
}

impl RemoteAction {
    pub fn remote_id(&self) -> &str {
        match self {
            RemoteAction::SetFlags { remote_id, .. }
            | RemoteAction::Move { remote_id, .. }
            | RemoteAction::AddLabel { remote_id, .. }
            | RemoteAction::RemoveLabel { remote_id, .. }
            | RemoteAction::Delete { remote_id }
            | RemoteAction::Destroy { remote_id } => remote_id,
        }
    }

    /// The same action on another message.
    pub fn on(&self, id: impl Into<String>) -> RemoteAction {
        let mut a = self.clone();
        match &mut a {
            RemoteAction::SetFlags { remote_id, .. }
            | RemoteAction::Move { remote_id, .. }
            | RemoteAction::AddLabel { remote_id, .. }
            | RemoteAction::RemoveLabel { remote_id, .. }
            | RemoteAction::Delete { remote_id }
            | RemoteAction::Destroy { remote_id } => *remote_id = id.into(),
        }
        a
    }
}

/// Envelope for submission; the raw message already carries headers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Envelope {
    pub from: String,
    pub to: Vec<String>,
    /// What to keep under Sent in place of the message, where the provider
    /// takes the copy apart from sending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_copy: Option<Vec<u8>>,
}

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    /// Credentials rejected or revoked: flip account to "needs re-authentication".
    #[error("authentication failed: {0}")]
    Auth(String),
    /// Back off for at least the given duration.
    #[error("rate limited")]
    RateLimited { retry_after: Option<Duration> },
    /// Network or server hiccup: retry with backoff.
    #[error("transient error: {0}")]
    Transient(String),
    /// Bad data or unsupported operation: do not retry.
    #[error("permanent error: {0}")]
    Permanent(String),
    #[error("not supported by this provider: {0}")]
    Unsupported(&'static str),
    /// A message was handed over, but the answer never came: it may have been
    /// sent. Do not retry on its own.
    #[error("no answer after the message was handed over: {0}")]
    Unsure(String),
}

impl ProviderError {
    pub fn is_retryable(&self) -> bool {
        matches!(self, ProviderError::RateLimited { .. } | ProviderError::Transient(_))
    }
}

/// The contract every provider module implements.
/// Storage of an account at its provider, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Quota {
    pub used: u64,
    pub limit: u64,
}

#[async_trait]
pub trait MailProvider: Send + Sync {
    fn kind(&self) -> ProviderKind;
    fn capabilities(&self) -> Capabilities;

    /// Verify credentials and connectivity (used by the account setup wizard).
    async fn check(&self) -> Result<(), ProviderError>;

    async fn list_mailboxes(&self) -> Result<Vec<RemoteMailbox>, ProviderError>;

    /// Bring the mirror up to date from `cursor` (None = first-run import,
    /// newest first). Emits events into `sink`, checkpointing as it goes, and
    /// returns the final cursor.
    async fn sync(
        &self,
        cursor: Option<SyncCursor>,
        sink: &mut dyn SyncSink,
    ) -> Result<SyncCursor, ProviderError>;

    /// Block until the provider signals a change or `timeout` passes
    /// (IMAP IDLE, long-poll). Default: just sleep, i.e. poll.
    async fn wait_for_change(&self, _cursor: &SyncCursor, timeout: Duration) -> Result<(), ProviderError> {
        tokio::time::sleep(timeout).await;
        Ok(())
    }

    async fn fetch_raw(&self, remote_id: &str) -> Result<Bytes, ProviderError>;

    async fn apply(&self, action: &RemoteAction) -> Result<(), ProviderError>;

    /// Actions with equal keys can go to [`MailProvider::apply_batch`]
    /// together; `None` goes alone.
    fn batch_key(&self, action: &RemoteAction) -> Option<RemoteAction> {
        let _ = action;
        None
    }

    /// Apply actions of one [`MailProvider::batch_key`] in one request. After
    /// an error some may have been applied; doing them again must be harmless.
    async fn apply_batch(&self, actions: &[RemoteAction]) -> Result<(), ProviderError> {
        for a in actions {
            self.apply(a).await?;
        }
        Ok(())
    }

    /// Submit a message through this account so the provider keeps its Sent copy.
    async fn send(&self, envelope: &Envelope, raw: &[u8]) -> Result<(), ProviderError>;

    /// Addresses the provider lets this sign-in send from, where it says so.
    async fn addresses(&self) -> Result<Vec<SendAddress>, ProviderError> {
        Ok(Vec::new())
    }

    /// How full the account is; None when the provider does not say or sets
    /// no limit.
    async fn quota(&self) -> Result<Option<Quota>, ProviderError> {
        Ok(None)
    }

    /// Returns the folder's id now; None when it was deleted.
    async fn change_folder(&self, change: &FolderChange) -> Result<Option<String>, ProviderError> {
        let _ = change;
        Err(ProviderError::Unsupported("changing folders"))
    }

    /// Files a message from elsewhere in a mailbox, without sending it.
    /// `raw` has CRLF line ends.
    async fn import(
        &self,
        mailbox: &str,
        raw: &[u8],
        flags: &Flags,
        date: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<(), ProviderError> {
        let _ = (mailbox, raw, flags, date);
        Err(ProviderError::Unsupported("adding mail"))
    }

    /// The provider takes recipients from the message headers rather than
    /// the envelope (Gmail and Graph APIs), so Bcc must be written as a
    /// header; the provider strips it before delivery.
    fn recipients_from_headers(&self) -> bool {
        false
    }

    /// Create a webhook subscription; `None` when the provider has no webhooks.
    async fn push_subscribe(&self, req: &PushRequest<'_>) -> Result<Option<PushSubscription>, ProviderError> {
        let _ = req;
        Ok(None)
    }

    /// Extend a subscription made by [`MailProvider::push_subscribe`].
    async fn push_renew(
        &self,
        id: &str,
        expires: chrono::DateTime<chrono::Utc>,
    ) -> Result<PushSubscription, ProviderError> {
        let _ = (id, expires);
        Err(ProviderError::Unsupported("webhook push"))
    }

    /// Delete a subscription; one that is already gone is not an error.
    async fn push_unsubscribe(&self, id: &str) -> Result<(), ProviderError> {
        let _ = id;
        Ok(())
    }

    /// Largest raw message [`MailProvider::send`] accepts, for providers with
    /// a lower cap than their message size limit (Microsoft Graph). Larger
    /// messages go through [`MailProvider::send_with_files`].
    fn max_send_size(&self) -> Option<usize> {
        None
    }

    /// Send `core`, the message without its files, and attach `files`
    /// separately. Only called when [`MailProvider::max_send_size`] is set.
    async fn send_with_files(
        &self,
        envelope: &Envelope,
        core: &[u8],
        files: &[OutgoingFile],
    ) -> Result<(), ProviderError> {
        let _ = (envelope, core, files);
        Err(ProviderError::Unsupported("sending files separately"))
    }
}

/// A webhook subscription to ask for (Graph change notifications).
#[derive(Debug, Clone)]
pub struct PushRequest<'a> {
    /// HTTPS URL the provider posts change notifications to.
    pub notification_url: &'a str,
    /// HTTPS URL for lifecycle events (renewal needed, subscription removed).
    pub lifecycle_url: &'a str,
    /// Secret the provider echoes in every notification.
    pub client_state: &'a str,
    pub expires: chrono::DateTime<chrono::Utc>,
}

/// A live webhook subscription.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushSubscription {
    pub id: String,
    pub expires: chrono::DateTime<chrono::Utc>,
}

/// An attachment or inline image sent apart from the message body.
#[derive(Debug, Clone)]
pub struct OutgoingFile {
    pub filename: String,
    pub content_type: String,
    pub data: Vec<u8>,
    /// Content-ID (no angle brackets) for an inline image the HTML refers to.
    pub content_id: Option<String>,
}
