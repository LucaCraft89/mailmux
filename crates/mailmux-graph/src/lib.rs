//! Microsoft Graph provider for Mailmux (Outlook.com and Microsoft 365).
//!
//! [`GraphProvider`] implements [`mailmux_core::MailProvider`] on Microsoft
//! Graph v1.0 (not IMAP/EWS):
//! - OAuth refresh-token flow (`client_secret_basic`) with an in-memory,
//!   single-flight access-token cache. **Microsoft rotates refresh tokens**:
//!   the newest one is used from then on and handed to the server through
//!   [`GraphProvider::take_rotated_refresh_token`] or the callback set with
//!   [`GraphProvider::with_refresh_token_callback`]; the server must persist
//!   it in the account config. Consent-flow helpers live in [`oauth`];
//! - every request carries `Prefer: IdType="ImmutableId"`, so a message id
//!   survives moves between folders; that id is the `remote_id`;
//! - mail folders (recursive) as mailboxes, well-known folders mapped to roles,
//!   Junk Email and Deleted Items only with `include_spam_trash`; Outlook keeps a
//!   message in exactly one folder (`multi_label = false`); Outlook categories
//!   seen on messages are label mailboxes too (`category:<name>`), set with
//!   `AddLabel`/`RemoveLabel`;
//! - per-folder delta queries, checkpointed per page, restarted when Graph
//!   expires the delta state (410 Gone / `syncStateNotFound`); see [`sync`] for
//!   the cursor format and event semantics;
//! - change detection by change notifications ([`push`]) when the server has
//!   a public HTTPS address, by polling otherwise;
//! - flags via `PATCH`, moves via `/move`, deletes to Deleted Items (and a
//!   real `DELETE` once there), sending raw MIME via `/me/sendMail` so
//!   Exchange keeps the Sent copy;
//! - client-side pacing (AIMD), a per-mailbox concurrency limit, and in-place
//!   retries of 429/503/504 honouring `Retry-After`.

mod api;
pub mod calendar;
pub mod config;
pub mod error;
pub mod folders;
pub mod oauth;
pub mod push;
pub mod sync;

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine;
use bytes::Bytes;
use mailmux_core::{
    Capabilities, Envelope, FolderChange, MailProvider, ProviderError, ProviderKind, RemoteAction, RemoteMailbox,
    SyncCursor, SyncSink, FOLDER_NOT_EMPTY,
};
use reqwest::Method;
use serde_json::json;

pub use config::{token_url_for_tenant, GraphConfig};
pub use calendar::CalendarClient;
pub use error::GraphError;
pub use sync::{FolderState, GraphCursor, ImportState};

use api::{seg, Api, Body, RAW_TIMEOUT, REQUEST_TIMEOUT};
use folders::{FolderList, DELETED_ITEMS};

/// Microsoft Graph implementation of [`MailProvider`].
pub struct GraphProvider {
    api: Api,
    /// Folder id → well-known name, resolved once.
    well_known: tokio::sync::Mutex<Option<HashMap<String, String>>>,
    /// Latest folder listing.
    folders: StdMutex<Option<FolderList>>,
    /// Mailbox list last reported to the sink (`Mailboxes` is emitted on change).
    emitted: StdMutex<Option<Vec<RemoteMailbox>>>,
    live_interval: Duration,
}

impl GraphProvider {
    /// Build a provider. No network traffic happens until the first call.
    pub fn new(cfg: GraphConfig) -> Result<Self, ProviderError> {
        Ok(GraphProvider {
            api: Api::new(cfg)?,
            well_known: tokio::sync::Mutex::new(None),
            folders: StdMutex::new(None),
            emitted: StdMutex::new(None),
            live_interval: mailmux_core::LIVE_INTERVAL,
        })
    }

    /// How often an import looks for new mail (tests).
    pub fn with_live_interval(mut self, every: Duration) -> Self {
        self.live_interval = every;
        self
    }

    /// Call `f` with the new refresh token each time Microsoft rotates it, so
    /// the server can persist it in the (encrypted) account config right away.
    ///
    /// `f` runs inside the token refresh, which other requests wait on: keep
    /// it short and non-blocking (e.g. send the token over a channel to a
    /// task that writes it). The token must never be logged.
    pub fn with_refresh_token_callback(mut self, f: impl Fn(&str) + Send + Sync + 'static) -> Self {
        self.api.set_rotation_callback(Arc::new(f));
        self
    }

    /// The refresh token Microsoft issued since the provider was built (or
    /// since the last call), if it differs from the one in use before.
    ///
    /// Microsoft returns a new refresh token on most refreshes. The provider
    /// switches to it immediately; the server should persist it, otherwise the
    /// account keeps working only as long as the original token stays valid
    /// (up to 90 days of inactivity, but Microsoft may revoke superseded
    /// tokens earlier). Polling this after each `sync()` is enough when no
    /// callback is installed.
    pub fn take_rotated_refresh_token(&self) -> Option<String> {
        self.api.take_rotated()
    }

    /// The refresh token currently in use (the configured one until rotated).
    pub fn current_refresh_token(&self) -> String {
        self.api.current_refresh_token()
    }

    /// The configuration as built; `refresh_token` there is the original one.
    pub fn config(&self) -> &GraphConfig {
        self.api.config()
    }

    async fn move_to(&self, id: &str, destination: &str) -> Result<(), GraphError> {
        // With immutable ids the moved message keeps its id, so the store's copy stays valid.
        let _: serde_json::Value = self
            .api
            .send_json(
                Method::POST,
                &format!("me/messages/{}/move", seg(id)?),
                Body::Json(json!({ "destinationId": destination })),
                REQUEST_TIMEOUT,
            )
            .await?;
        Ok(())
    }

    async fn delete(&self, id: &str) -> Result<(), GraphError> {
        let state = match self.api.message_state(id).await {
            Ok(s) => s,
            Err(GraphError::NotFound(_)) => return Ok(()), // already gone
            Err(e) => return Err(e),
        };
        let trash = self.well_known_id(DELETED_ITEMS).await?;
        let in_trash = trash.is_some() && state.parent_folder_id == trash;
        if !in_trash {
            return self.move_to(id, DELETED_ITEMS).await;
        }
        // Already in Deleted Items: DELETE moves it to Recoverable Items, which
        // is what deleting from Deleted Items does in Outlook.
        let r: Result<serde_json::Value, GraphError> = self
            .api
            .send_json(
                Method::DELETE,
                &format!("me/messages/{}", seg(id)?),
                Body::None,
                REQUEST_TIMEOUT,
            )
            .await;
        match r {
            Ok(_) | Err(GraphError::NotFound(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Out of Deleted Items or Junk Email for good.
    async fn destroy(&self, id: &str) -> Result<(), GraphError> {
        let state = match self.api.message_state(id).await {
            Ok(s) => s,
            Err(GraphError::NotFound(_)) => return Ok(()),
            Err(e) => return Err(e),
        };
        let bins = [self.well_known_id(DELETED_ITEMS).await?, self.well_known_id(folders::JUNK).await?];
        if state.parent_folder_id.is_none() || !bins.contains(&state.parent_folder_id) {
            return Err(GraphError::Permanent("the message is no longer in Deleted Items or Junk Email".into()));
        }
        let path = format!("me/messages/{}/permanentDelete", seg(id)?);
        match self.api.send_json::<serde_json::Value>(Method::POST, &path, Body::None, REQUEST_TIMEOUT).await {
            Ok(_) | Err(GraphError::NotFound(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    async fn change_folder_inner(&self, change: &FolderChange) -> Result<Option<String>, GraphError> {
        if let FolderChange::Rename { remote_id, .. } | FolderChange::Delete { remote_id } = change {
            if folders::category_name(remote_id).is_some() {
                return Err(GraphError::Sink(ProviderError::Unsupported("changing categories")));
            }
        }
        let named = |name: &str| Body::Json(json!({ "displayName": name }));
        let (method, path, body) = match change {
            FolderChange::Create { name, parent: None } => (Method::POST, "me/mailFolders".to_string(), named(name)),
            FolderChange::Create { name, parent: Some(p) } => (Method::POST, format!("me/mailFolders/{}/childFolders", seg(p)?), named(name)),
            FolderChange::Rename { remote_id, name } => (Method::PATCH, format!("me/mailFolders/{}", seg(remote_id)?), named(name)),
            FolderChange::Delete { remote_id } => {
                let path = format!("me/mailFolders/{}", seg(remote_id)?);
                // Graph deletes what is in it, too.
                let f: api::Folder = match self.api.get(&path, &[("$select", folders::FOLDER_SELECT.into())], None).await {
                    Err(GraphError::NotFound(_)) => return Ok(None),
                    r => r?,
                };
                if f.total_item_count != Some(0) || f.child_folder_count != Some(0) {
                    return Err(GraphError::Permanent(FOLDER_NOT_EMPTY.into()));
                }
                (Method::DELETE, path, Body::None)
            }
        };
        let r = self.api.send_json::<serde_json::Value>(method, &path, body, REQUEST_TIMEOUT).await;
        match change {
            FolderChange::Delete { .. } => match r {
                Ok(_) | Err(GraphError::NotFound(_)) => Ok(None),
                Err(e) => Err(e),
            },
            _ => match r?["id"].as_str() {
                Some(id) => Ok(Some(id.to_string())),
                None => Err(GraphError::Permanent("Microsoft Graph did not name the folder".into())),
            },
        }
    }

    /// Add or remove one category: Graph replaces the whole list, so it is
    /// read first and written back only when it changes.
    async fn set_category(&self, remote_id: &str, mailbox: &str, on: bool) -> Result<(), GraphError> {
        let name = folders::category_name(mailbox)
            .ok_or_else(|| GraphError::Permanent(format!("{mailbox} is not a category")))?;
        let path = format!("me/messages/{}", seg(remote_id)?);
        let current: serde_json::Value = self
            .api
            .get(&path, &[("$select", "categories".into())], None)
            .await?;
        let mut cats: Vec<String> = current["categories"]
            .as_array()
            .map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        let had = cats.iter().any(|c| c == name);
        match (on, had) {
            (true, false) => cats.push(name.to_string()),
            (false, true) => cats.retain(|c| c != name),
            _ => return Ok(()),
        }
        let _: serde_json::Value = self
            .api
            .send_json(Method::PATCH, &path, Body::Json(json!({ "categories": cats })), REQUEST_TIMEOUT)
            .await?;
        Ok(())
    }

    async fn apply_inner(&self, action: &RemoteAction) -> Result<(), GraphError> {
        match action {
            RemoteAction::SetFlags { remote_id, flags } => {
                let body = json!({
                    "isRead": flags.seen,
                    "flag": { "flagStatus": if flags.flagged { "flagged" } else { "notFlagged" } },
                });
                let _: serde_json::Value = self
                    .api
                    .send_json(
                        Method::PATCH,
                        &format!("me/messages/{}", seg(remote_id)?),
                        Body::Json(body),
                        REQUEST_TIMEOUT,
                    )
                    .await?;
                Ok(())
            }
            RemoteAction::Move {
                remote_id,
                to_mailbox,
            } => self.move_to(remote_id, to_mailbox).await,
            RemoteAction::Delete { remote_id } => self.delete(remote_id).await,
            RemoteAction::Destroy { remote_id } => self.destroy(remote_id).await,
            RemoteAction::AddLabel { remote_id, mailbox } => {
                self.set_category(remote_id, mailbox, true).await
            }
            RemoteAction::RemoveLabel { remote_id, mailbox } => {
                self.set_category(remote_id, mailbox, false).await
            }
        }
    }
}

#[async_trait]
impl MailProvider for GraphProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Graph
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            multi_label: false,
            // Outlook can defer delivery, but this provider does not implement it yet.
            native_scheduled_send: false,
            folders: true,
            saves_sent_copy: true,
            // Change notifications, when the server has a public HTTPS address.
            push: true,
        }
    }

    /// Checks the token, that the signed-in account is the configured one, and
    /// that the mailbox is reachable through Graph (Exchange Online).
    async fn check(&self) -> Result<(), ProviderError> {
        let me = self.api.me().await?;
        let want = self.config().email.trim();
        let candidates = [me.mail.as_deref(), me.user_principal_name.as_deref()];
        if !want.is_empty()
            && candidates.iter().any(Option::is_some)
            && !candidates
                .iter()
                .flatten()
                .any(|c| c.eq_ignore_ascii_case(want))
        {
            let got = candidates
                .iter()
                .flatten()
                .next()
                .copied()
                .unwrap_or_default();
            return Err(ProviderError::Permanent(format!(
                "the Microsoft sign-in belongs to {got}, but this account is configured for {want}"
            )));
        }
        let _: api::IdOnly = self
            .api
            .get("me/mailFolders/inbox", &[("$select", "id".into())], None)
            .await?;
        Ok(())
    }

    async fn list_mailboxes(&self) -> Result<Vec<RemoteMailbox>, ProviderError> {
        Ok(self.list_folders().await?.mailboxes())
    }

    async fn sync(
        &self,
        cursor: Option<SyncCursor>,
        sink: &mut dyn SyncSink,
    ) -> Result<SyncCursor, ProviderError> {
        Ok(self.sync_inner(cursor, sink).await?)
    }

    async fn fetch_raw(&self, remote_id: &str) -> Result<Bytes, ProviderError> {
        Ok(self.api.mime(remote_id).await?)
    }

    /// `AddLabel`/`RemoveLabel` work on categories only: Outlook folders are
    /// exclusive (use `Move`).
    async fn apply(&self, action: &RemoteAction) -> Result<(), ProviderError> {
        if let RemoteAction::AddLabel { mailbox, .. } | RemoteAction::RemoveLabel { mailbox, .. } = action {
            if folders::category_name(mailbox).is_none() {
                return Err(ProviderError::Unsupported(
                    "Outlook keeps a message in one folder; use Move instead of labels",
                ));
            }
        }
        Ok(self.apply_inner(action).await?)
    }

    async fn change_folder(&self, change: &FolderChange) -> Result<Option<String>, ProviderError> {
        Ok(self.change_folder_inner(change).await?)
    }

    /// Graph's MIME send: the raw message, base64-encoded, as a `text/plain`
    /// body of `/me/sendMail`; Exchange saves it to Sent Items. Recipients come
    /// from the To/Cc/Bcc headers of `raw`; the envelope cannot add others.
    /// Graph caps request bodies at about 4 MB, so larger messages fail (413)
    /// until upload sessions are implemented.
    async fn send(&self, envelope: &Envelope, raw: &[u8]) -> Result<(), ProviderError> {
        tracing::debug!(from = %envelope.from, recipients = envelope.to.len(), bytes = raw.len(), "sending via Microsoft Graph");
        let b64 = base64::engine::general_purpose::STANDARD.encode(raw);
        let _: serde_json::Value = self
            .api
            .send_json(Method::POST, "me/sendMail", Body::Text(b64), RAW_TIMEOUT)
            .await
            .map_err(GraphError::of_sending)?;
        Ok(())
    }

    fn recipients_from_headers(&self) -> bool {
        true
    }

    async fn push_subscribe(
        &self,
        req: &mailmux_core::PushRequest<'_>,
    ) -> Result<Option<mailmux_core::PushSubscription>, ProviderError> {
        Ok(Some(self.subscribe(req).await?))
    }

    async fn push_renew(
        &self,
        id: &str,
        expires: chrono::DateTime<chrono::Utc>,
    ) -> Result<mailmux_core::PushSubscription, ProviderError> {
        Ok(self.renew(id, expires).await?)
    }

    async fn push_unsubscribe(&self, id: &str) -> Result<(), ProviderError> {
        Ok(self.unsubscribe(id).await?)
    }

    fn max_send_size(&self) -> Option<usize> {
        Some(MAX_MIME_SEND)
    }

    /// Larger messages: a draft made from `core` (the MIME without its files,
    /// so threading headers survive), its files attached (small ones inline
    /// in the request, the rest through upload sessions), then sent. The
    /// draft is deleted if any step fails.
    async fn send_with_files(
        &self,
        envelope: &Envelope,
        core: &[u8],
        files: &[mailmux_core::OutgoingFile],
    ) -> Result<(), ProviderError> {
        tracing::debug!(from = %envelope.from, files = files.len(), "sending a large message via a Graph draft");
        let b64 = base64::engine::general_purpose::STANDARD.encode(core);
        let draft: serde_json::Value = self
            .api
            .send_json(Method::POST, "me/messages", Body::Text(b64), RAW_TIMEOUT)
            .await
            .map_err(ProviderError::from)?;
        let id = draft["id"]
            .as_str()
            .ok_or_else(|| ProviderError::Permanent("Graph returned a draft without an id".into()))?
            .to_string();
        let sent = match self.attach(&id, files).await {
            Ok(()) => self.send_draft(&id).await.map_err(GraphError::of_sending),
            Err(e) => Err(e.into()),
        };
        // If it may have gone out, it may be the copy in Sent by now.
        if sent.as_ref().is_err_and(|e| !matches!(e, ProviderError::Unsure(_))) {
            if let Ok(path) = seg(&id).map(|s| format!("me/messages/{s}")) {
                let _ = self
                    .api
                    .send_json::<serde_json::Value>(Method::DELETE, &path, Body::None, REQUEST_TIMEOUT)
                    .await;
            }
        }
        sent
    }
}

/// Graph caps a request at 4 MB and `sendMail` takes the message base64
/// encoded (a third larger), so about 3 MB of MIME; a little is kept spare.
const MAX_MIME_SEND: usize = 2_900_000;
/// Files up to this size are attached in one request (base64 in JSON).
const INLINE_ATTACHMENT_MAX: usize = 2_000_000;
/// Upload session chunk: a multiple of 320 KiB, as Graph requires.
const UPLOAD_CHUNK: usize = 320 * 1024 * 10;

impl GraphProvider {
    async fn attach(&self, id: &str, files: &[mailmux_core::OutgoingFile]) -> Result<(), GraphError> {
        let msg = format!("me/messages/{}", seg(id)?);
        for f in files {
            let inline = f.content_id.is_some();
            if f.data.len() <= INLINE_ATTACHMENT_MAX {
                let mut att = json!({
                    "@odata.type": "#microsoft.graph.fileAttachment",
                    "name": f.filename,
                    "contentType": f.content_type,
                    "contentBytes": base64::engine::general_purpose::STANDARD.encode(&f.data),
                    "isInline": inline,
                });
                if let Some(cid) = &f.content_id {
                    att["contentId"] = cid.clone().into();
                }
                let _: serde_json::Value = self
                    .api
                    .send_json(Method::POST, &format!("{msg}/attachments"), Body::Json(att), RAW_TIMEOUT)
                    .await?;
                continue;
            }
            let mut item = json!({
                "attachmentType": "file",
                "name": f.filename,
                "size": f.data.len(),
                "contentType": f.content_type,
                "isInline": inline,
            });
            if let Some(cid) = &f.content_id {
                item["contentId"] = cid.clone().into();
            }
            let session: serde_json::Value = self
                .api
                .send_json(
                    Method::POST,
                    &format!("{msg}/attachments/createUploadSession"),
                    Body::Json(json!({ "AttachmentItem": item })),
                    REQUEST_TIMEOUT,
                )
                .await?;
            let url = session["uploadUrl"]
                .as_str()
                .ok_or_else(|| GraphError::Permanent("Graph returned no upload URL".into()))?;
            for (i, chunk) in f.data.chunks(UPLOAD_CHUNK).enumerate() {
                self.api.upload_chunk(url, i * UPLOAD_CHUNK, chunk, f.data.len()).await?;
            }
        }
        Ok(())
    }

    async fn send_draft(&self, id: &str) -> Result<(), GraphError> {
        let path = format!("me/messages/{}/send", seg(id)?);
        let _: serde_json::Value = self.api.send_json(Method::POST, &path, Body::None, REQUEST_TIMEOUT).await?;
        Ok(())
    }
}
