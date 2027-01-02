//! Exchange Server provider for Mailmux, for servers of one's own (Exchange
//! 2010 SP1 and later, and others that speak EWS). Exchange Online turns EWS
//! off; mail there goes through Microsoft Graph.
//!
//! [`EwsProvider`] implements [`mailmux_core::MailProvider`] on Exchange Web
//! Services:
//! - signs in with NTLM or Basic, whichever the server offers, only over TLS
//!   or to this machine (see [`http`]);
//! - an item gets another id when it moves, so a `remote_id` is
//!   `{folder}\u{1F}{item}` and a move is a removal and a new message, as
//!   with IMAP;
//! - see [`sync`] for how changes are followed. A streaming subscription
//!   says when there are any;
//! - Exchange reads recipients from the headers of a message it sends and
//!   keeps the copy in Sent Items.

pub mod config;
pub mod error;
mod folders;
mod http;
mod ntlm;
mod soap;
pub mod sync;

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::Bytes;
use chrono::{DateTime, SecondsFormat, Utc};
use futures::StreamExt;
use mailmux_core::{
    Capabilities, Envelope, Flags, FolderChange, MailProvider, MailboxRole, ProviderError, ProviderKind, RemoteAction, RemoteMailbox, SyncCursor, SyncSink, FOLDER_NOT_EMPTY,
};

pub use config::{EwsAuth, EwsConfig};
pub use error::EwsError;
pub use sync::{EwsCursor, FolderState};

use folders::{mailboxes, Folder};
use soap::{answers, child, esc, id, parse, text, Api};
use sync::{item_id, FLAG};

/// Exchange allows at most 30 minutes.
const LISTEN_MINUTES: u64 = 29;
/// What tells of a change, as the end of a tag.
const NEWS: [&str; 6] = ["NewMailEvent>", "CreatedEvent>", "DeletedEvent>", "ModifiedEvent>", "MovedEvent>", "CopiedEvent>"];

#[derive(Default)]
struct Subscription {
    id: Option<String>,
    made: Option<Instant>,
}

pub struct EwsProvider {
    api: Api,
    /// The folders Exchange has names of its own for, by id.
    known: tokio::sync::OnceCell<HashMap<String, Option<MailboxRole>>>,
    /// The folders as last read.
    folders: Mutex<Vec<Folder>>,
    /// The list last given to the sink, which gets it when it changes.
    emitted: Mutex<Option<Vec<RemoteMailbox>>>,
    subscription: tokio::sync::Mutex<Subscription>,
    live_interval: Duration,
}

fn ids(actions: &[RemoteAction]) -> Result<String, EwsError> {
    actions.iter().map(|a| Ok(format!("<t:ItemId Id=\"{}\"/>", esc(item_id(a.remote_id())?.1)))).collect()
}

/// Every part must be done; what is gone needs no change.
fn all_done(xml: &str) -> Result<(), EwsError> {
    for a in answers(&parse(xml)?)? {
        match a {
            Ok(_) | Err(EwsError::NotFound(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// The first part, whose error is that of the request.
fn done(xml: &str) -> Result<(), EwsError> {
    answers(&parse(xml)?)?.into_iter().next().ok_or_else(|| EwsError::Permanent("the server gave no answer".into()))?.map(|_| ())
}

fn number(tag: &str, value: i32) -> String {
    format!("<t:ExtendedProperty><t:ExtendedFieldURI PropertyTag=\"{tag}\" PropertyType=\"Integer\"/><t:Value>{value}</t:Value></t:ExtendedProperty>")
}

impl EwsProvider {
    /// No network traffic happens until the first call.
    pub fn new(cfg: EwsConfig) -> Result<Self, ProviderError> {
        Ok(EwsProvider {
            api: Api::new(cfg)?,
            known: Default::default(),
            folders: Default::default(),
            emitted: Default::default(),
            subscription: Default::default(),
            live_interval: mailmux_core::LIVE_INTERVAL,
        })
    }

    /// How often an import looks for new mail (tests).
    pub fn with_live_interval(mut self, every: Duration) -> Self {
        self.live_interval = every;
        self
    }

    pub(crate) async fn fetch_folders(&self) -> Result<Vec<Folder>, EwsError> {
        let known = self.known.get_or_try_init(|| self.api.known_folders()).await?;
        let l = self.api.folders(known).await?;
        *self.folders.lock().unwrap() = l.clone();
        Ok(l)
    }

    async fn role(&self, role: MailboxRole) -> Result<Option<String>, EwsError> {
        let find = |l: &[Folder]| l.iter().find(|f| f.role == role).map(|f| f.id.clone());
        let have = find(&self.folders.lock().unwrap());
        match have {
            Some(id) => Ok(Some(id)),
            None => Ok(find(&self.fetch_folders().await?)),
        }
    }

    async fn move_to(&self, actions: &[RemoteAction], to: &str) -> Result<(), EwsError> {
        let ids = ids(actions)?;
        let to = esc(to);
        all_done(&self.api.call(|_| format!("<m:MoveItem><m:ToFolderId><t:FolderId Id=\"{to}\"/></m:ToFolderId><m:ItemIds>{ids}</m:ItemIds></m:MoveItem>")).await?)
    }

    /// Actions that differ only in the message.
    async fn apply_all(&self, actions: &[RemoteAction]) -> Result<(), EwsError> {
        let Some(first) = actions.first() else { return Ok(()) };
        match first {
            RemoteAction::SetFlags { flags, .. } => {
                let set = |uri: &str, value: &str| format!("<t:SetItemField>{uri}<t:Message>{value}</t:Message></t:SetItemField>");
                let read = set("<t:FieldURI FieldURI=\"message:IsRead\"/>", &format!("<t:IsRead>{}</t:IsRead>", flags.seen));
                let flag = set(FLAG, &number("0x1090", if flags.flagged { 2 } else { 0 }));
                let items = actions.iter().map(|a| Ok(item_id(a.remote_id())?.1.to_string())).collect::<Result<Vec<_>, EwsError>>()?;
                // Outlook has a third state, "completed", which must stay
                // when a message is only marked read.
                let flagged = if flags.flagged { Vec::new() } else { self.api.items(&items, false).await? };
                let mut changes = String::new();
                for i in &items {
                    let flag = if flags.flagged || flagged.iter().any(|f| f.id == *i && f.flags.flagged) { &flag } else { "" };
                    changes += &format!("<t:ItemChange><t:ItemId Id=\"{}\"/><t:Updates>{read}{flag}</t:Updates></t:ItemChange>", esc(i));
                }
                let body = |old: bool| {
                    // Marking a message read must not tell its sender.
                    let quiet = if old { "" } else { " SuppressReadReceipts=\"true\"" };
                    format!("<m:UpdateItem ConflictResolution=\"AlwaysOverwrite\" MessageDisposition=\"SaveOnly\"{quiet}><m:ItemChanges>{changes}</m:ItemChanges></m:UpdateItem>")
                };
                all_done(&self.api.call(body).await?)
            }
            RemoteAction::Move { to_mailbox, .. } => self.move_to(actions, to_mailbox).await,
            RemoteAction::Delete { .. } => {
                let trash = self.role(MailboxRole::Trash).await?.ok_or_else(|| EwsError::Permanent("the account has no Deleted Items".into()))?;
                self.move_to(actions, &trash).await
            }
            RemoteAction::Destroy { .. } => {
                let bins = [self.role(MailboxRole::Trash).await?, self.role(MailboxRole::Spam).await?];
                for a in actions {
                    let (folder, _) = item_id(a.remote_id())?;
                    if !bins.iter().flatten().any(|b| b == folder) {
                        return Err(EwsError::Permanent("the message is not in Deleted Items or Junk Email".into()));
                    }
                }
                let ids = ids(actions)?;
                all_done(&self.api.call(|_| format!("<m:DeleteItem DeleteType=\"HardDelete\"><m:ItemIds>{ids}</m:ItemIds></m:DeleteItem>")).await?)
            }
            RemoteAction::AddLabel { .. } | RemoteAction::RemoveLabel { .. } => Err(EwsError::Permanent("Exchange has folders, not labels".into())),
        }
    }

    async fn subscribe(&self) -> Result<String, EwsError> {
        let events: String = ["CopiedEvent", "CreatedEvent", "DeletedEvent", "ModifiedEvent", "MovedEvent", "NewMailEvent"]
            .iter()
            .map(|e| format!("<t:EventType>{e}</t:EventType>"))
            .collect();
        let body = format!(
            "<m:Subscribe><m:StreamingSubscriptionRequest SubscribeToAllFolders=\"true\"><t:EventTypes>{events}</t:EventTypes>\
             </m:StreamingSubscriptionRequest></m:Subscribe>"
        );
        let xml = self.api.call(|_| body.clone()).await?;
        let d = parse(&xml)?;
        let n = answers(&d)?.into_iter().next().ok_or_else(|| EwsError::Permanent("the server gave no subscription".into()))??;
        text(n, "SubscriptionId").map(str::to_string).ok_or_else(|| EwsError::Permanent("the server gave no subscription".into()))
    }

    /// Returns when the server says that something changed.
    async fn listen(&self) -> Result<(), EwsError> {
        let mut s = self.subscription.lock().await;
        let sub = match &s.id {
            Some(id) => id.clone(),
            None => {
                let id = self.subscribe().await?;
                let fresh = s.made.is_none_or(|t| t.elapsed() > Duration::from_secs(60));
                *s = Subscription { id: Some(id.clone()), made: Some(Instant::now()) };
                if fresh {
                    // What changed before is not announced: look once more.
                    return Ok(());
                }
                id
            }
        };
        let r = self.news(&sub).await;
        if r.is_err() {
            s.id = None;
        }
        r
    }

    async fn news(&self, subscription: &str) -> Result<(), EwsError> {
        let body = format!(
            "<m:GetStreamingEvents><m:SubscriptionIds><t:SubscriptionId>{}</t:SubscriptionId></m:SubscriptionIds>\
             <m:ConnectionTimeout>{LISTEN_MINUTES}</m:ConnectionTimeout></m:GetStreamingEvents>",
            esc(subscription)
        );
        let s = self.api.stream(&body, Duration::from_secs((LISTEN_MINUTES + 1) * 60)).await?;
        let (response, _lane) = s.split();
        let mut parts = response.bytes_stream();
        let mut buf = String::new();
        while let Some(p) = parts.next().await {
            buf.push_str(&String::from_utf8_lossy(&p?));
            if NEWS.iter().any(|n| buf.contains(n)) {
                return Ok(());
            }
            if let Some(at) = buf.find("ResponseCode>Error") {
                let code: String = buf[at + 13..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
                return Err(error::code(&code, "", None));
            }
            // Only the end can hold part of a tag to look for.
            let mut cut = buf.len().saturating_sub(100);
            while !buf.is_char_boundary(cut) {
                cut += 1;
            }
            buf.drain(..cut);
        }
        // The time is up; the subscription lives on.
        Ok(())
    }

    async fn create_item(&self, attributes: &str, folder: &str, item: &str) -> Result<(), EwsError> {
        let body = format!(
            "<m:CreateItem{attributes}><m:SavedItemFolderId>{folder}</m:SavedItemFolderId><m:Items><t:Message>{item}</t:Message></m:Items></m:CreateItem>"
        );
        done(&self.api.call(|_| body.clone()).await?)
    }

    async fn folder_change(&self, change: &FolderChange) -> Result<Option<String>, EwsError> {
        match change {
            FolderChange::Create { name, parent } => {
                let parent = match parent {
                    Some(p) => format!("<t:FolderId Id=\"{}\"/>", esc(p)),
                    None => "<t:DistinguishedFolderId Id=\"msgfolderroot\"/>".to_string(),
                };
                let body = format!(
                    "<m:CreateFolder><m:ParentFolderId>{parent}</m:ParentFolderId><m:Folders><t:Folder><t:FolderClass>IPF.Note</t:FolderClass>\
                     <t:DisplayName>{}</t:DisplayName></t:Folder></m:Folders></m:CreateFolder>",
                    esc(name)
                );
                let xml = self.api.call(|_| body.clone()).await?;
                let d = parse(&xml)?;
                let n = answers(&d)?.into_iter().next().ok_or_else(|| EwsError::Permanent("the server gave no answer".into()))??;
                let new = child(n, "Folders").and_then(|f| f.first_element_child()).and_then(|f| id(f, "FolderId"));
                Ok(Some(new.ok_or_else(|| EwsError::Permanent("the server did not name the new folder".into()))?.to_string()))
            }
            FolderChange::Rename { remote_id, name } => {
                let body = format!(
                    "<m:UpdateFolder><m:FolderChanges><t:FolderChange><t:FolderId Id=\"{}\"/><t:Updates><t:SetFolderField>\
                     <t:FieldURI FieldURI=\"folder:DisplayName\"/><t:Folder><t:DisplayName>{}</t:DisplayName></t:Folder>\
                     </t:SetFolderField></t:Updates></t:FolderChange></m:FolderChanges></m:UpdateFolder>",
                    esc(remote_id),
                    esc(name)
                );
                done(&self.api.call(|_| body.clone()).await?)?;
                Ok(Some(remote_id.clone()))
            }
            FolderChange::Delete { remote_id } => {
                let of = format!("<m:FolderIds><t:FolderId Id=\"{}\"/></m:FolderIds>", esc(remote_id));
                let xml = self
                    .api
                    .call(|_| {
                        format!(
                            "<m:GetFolder><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties>\
                             <t:FieldURI FieldURI=\"folder:TotalCount\"/><t:FieldURI FieldURI=\"folder:ChildFolderCount\"/>\
                             </t:AdditionalProperties></m:FolderShape>{of}</m:GetFolder>"
                        )
                    })
                    .await?;
                {
                    let d = parse(&xml)?;
                    let n = match answers(&d)?.into_iter().next() {
                        Some(Err(EwsError::NotFound(_))) => return Ok(None),
                        Some(n) => n?,
                        None => return Err(EwsError::Permanent("the server gave no answer".into())),
                    };
                    let f = child(n, "Folders").and_then(|f| f.first_element_child());
                    let none = |name: &str| f.and_then(|f| text(f, name)) == Some("0");
                    if !none("TotalCount") || !none("ChildFolderCount") {
                        return Err(EwsError::Permanent(FOLDER_NOT_EMPTY.into()));
                    }
                }
                all_done(&self.api.call(|_| format!("<m:DeleteFolder DeleteType=\"HardDelete\">{of}</m:DeleteFolder>")).await?)?;
                Ok(None)
            }
        }
    }
}

#[async_trait]
impl MailProvider for EwsProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Ews
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { multi_label: false, native_scheduled_send: false, folders: true, saves_sent_copy: true, push: true }
    }

    async fn check(&self) -> Result<(), ProviderError> {
        self.fetch_folders().await?;
        Ok(())
    }

    async fn list_mailboxes(&self) -> Result<Vec<RemoteMailbox>, ProviderError> {
        Ok(mailboxes(&self.fetch_folders().await?))
    }

    async fn sync(&self, cursor: Option<SyncCursor>, sink: &mut dyn SyncSink) -> Result<SyncCursor, ProviderError> {
        Ok(self.sync_inner(cursor, sink).await?)
    }

    async fn wait_for_change(&self, _cursor: &SyncCursor, timeout: Duration) -> Result<(), ProviderError> {
        let wait = async {
            if let Err(e) = self.listen().await {
                tracing::debug!(error = %e, "no Exchange events; waiting for the next poll");
                std::future::pending::<()>().await;
            }
        };
        let _ = tokio::time::timeout(timeout, wait).await;
        Ok(())
    }

    async fn fetch_raw(&self, remote_id: &str) -> Result<Bytes, ProviderError> {
        let item = item_id(remote_id)?.1.to_string();
        let raw = self.api.items(&[item], true).await?.pop().and_then(|i| i.into_raw());
        raw.ok_or_else(|| ProviderError::Permanent("the message is gone".into()))
    }

    async fn apply(&self, action: &RemoteAction) -> Result<(), ProviderError> {
        Ok(self.apply_all(std::slice::from_ref(action)).await?)
    }

    fn batch_key(&self, action: &RemoteAction) -> Option<RemoteAction> {
        Some(action.on(""))
    }

    async fn apply_batch(&self, actions: &[RemoteAction]) -> Result<(), ProviderError> {
        Ok(self.apply_all(actions).await?)
    }

    async fn send(&self, _envelope: &Envelope, raw: &[u8]) -> Result<(), ProviderError> {
        let item = format!("<t:MimeContent CharacterSet=\"UTF-8\">{}</t:MimeContent>", STANDARD.encode(raw));
        let sent = "<t:DistinguishedFolderId Id=\"sentitems\"/>";
        self.create_item(" MessageDisposition=\"SendAndSaveCopy\"", sent, &item).await.map_err(EwsError::of_sending)
    }

    /// Exchange takes them out of the headers, Bcc too.
    fn recipients_from_headers(&self) -> bool {
        true
    }

    async fn change_folder(&self, change: &FolderChange) -> Result<Option<String>, ProviderError> {
        Ok(self.folder_change(change).await?)
    }

    async fn import(&self, mailbox: &str, raw: &[u8], flags: &Flags, date: Option<DateTime<Utc>>) -> Result<(), ProviderError> {
        // Without PR_MESSAGE_FLAGS it would be a draft: 1 is read, 8 unsent.
        let mut item = format!("<t:MimeContent CharacterSet=\"UTF-8\">{}</t:MimeContent>", STANDARD.encode(raw));
        item += &number("0x0E07", i32::from(flags.seen) | if flags.draft { 8 } else { 0 });
        if let Some(d) = date {
            item += &format!(
                "<t:ExtendedProperty><t:ExtendedFieldURI PropertyTag=\"0x0E06\" PropertyType=\"SystemTime\"/><t:Value>{}</t:Value></t:ExtendedProperty>",
                d.to_rfc3339_opts(SecondsFormat::Secs, true)
            );
        }
        if flags.flagged {
            item += &number("0x1090", 2);
        }
        if flags.answered {
            item += &number("0x1081", 102);
        }
        item += &format!("<t:IsRead>{}</t:IsRead>", flags.seen);
        let folder = format!("<t:FolderId Id=\"{}\"/>", esc(mailbox));
        Ok(self.create_item(" MessageDisposition=\"SaveOnly\"", &folder, &item).await?)
    }
}
