//! Import and changes, folder by folder.
//!
//! Cursor:
//! ```json
//! { "folders": { "AAA=": { "state": "H4sI…", "done": true } }, "fetched": 200, "total": 5120 }
//! ```
//! `state` is what `SyncFolderItems` gave last. The first pass over a folder
//! goes the same way as later ones, only that everything in it is new.

use std::collections::BTreeMap;

use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::Bytes;
use std::time::{Duration, Instant};

use mailmux_core::{Flags, MailboxRole, RemoteMessageRef, Skipped, SyncCursor, SyncEvent, SyncSink};
use roxmltree::Node;
use serde::{Deserialize, Serialize};

use crate::error::EwsError;
use crate::folders::{mailboxes, Folder};
use crate::http::LANES;
use crate::soap::{answers, child, esc, id, parse, text, Api};
use crate::EwsProvider;

/// Changes per page.
const PAGE: usize = 50;
/// Messages asked for at once: so many bytes, unless one is larger.
const BATCH_BYTES: u64 = 8 << 20;

/// Outlook's flag, and what the message was answered with.
pub(crate) const FLAG: &str = "<t:ExtendedFieldURI PropertyTag=\"0x1090\" PropertyType=\"Integer\"/>";
const VERB: &str = "<t:ExtendedFieldURI PropertyTag=\"0x1081\" PropertyType=\"Integer\"/>";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EwsCursor {
    pub folders: BTreeMap<String, FolderState>,
    #[serde(default)]
    pub fetched: u64,
    /// Messages there were at the start; None once all are here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FolderState {
    pub state: String,
    /// All that was in it at first is here.
    #[serde(default)]
    pub done: bool,
}

impl EwsCursor {
    pub fn from_sync(c: &SyncCursor) -> Option<Self> {
        serde_json::from_value(c.0.clone()).ok()
    }

    pub fn to_sync(&self) -> SyncCursor {
        SyncCursor(serde_json::to_value(self).expect("cursor serialises"))
    }
}

/// An item's id changes when it moves, so ours starts with its folder.
pub(crate) fn remote_id(folder: &str, item: &str) -> String {
    format!("{folder}\u{1F}{item}")
}

pub(crate) fn item_id(remote_id: &str) -> Result<(&str, &str), EwsError> {
    remote_id.split_once('\u{1F}').ok_or_else(|| EwsError::Permanent("not a message of this account".into()))
}

/// One page of `SyncFolderItems`.
#[derive(Debug, Default)]
struct Page {
    state: String,
    more: bool,
    created: Vec<(String, u64)>,
    changed: Vec<String>,
    gone: Vec<String>,
}

/// Contacts and appointments that ended up in a mail folder.
fn is_mail(n: &Node<'_, '_>) -> bool {
    !matches!(n.tag_name().name(), "CalendarItem" | "Contact" | "DistributionList" | "Task")
}

pub(crate) struct Item {
    pub id: String,
    pub flags: Flags,
    raw: Option<Bytes>,
}

impl Item {
    pub fn into_raw(self) -> Option<Bytes> {
        self.raw
    }

    fn to_ref(&self, folder: &str) -> RemoteMessageRef {
        RemoteMessageRef { remote_id: remote_id(folder, &self.id), mailboxes: vec![folder.to_string()], flags: self.flags.clone(), thread_hint: None }
    }
}

fn read_item(n: Node<'_, '_>) -> Result<Option<Item>, EwsError> {
    let Some(id) = id(n, "ItemId") else { return Ok(None) };
    let is = |name: &str| text(n, name) == Some("true");
    let extended = |tag: u32| {
        let of = |p: &Node<'_, '_>| {
            let t = child(*p, "ExtendedFieldURI").and_then(|f| f.attribute("PropertyTag")).unwrap_or_default();
            p.tag_name().name() == "ExtendedProperty" && u32::from_str_radix(t.trim_start_matches("0x"), 16) == Ok(tag)
        };
        n.children().find(of).and_then(|p| text(p, "Value")?.parse::<i64>().ok())
    };
    let raw = match text(n, "MimeContent") {
        Some(t) => {
            let t: String = t.split_ascii_whitespace().collect();
            Some(STANDARD.decode(t).map_err(|_| EwsError::Permanent("the server gave a damaged message".into()))?.into())
        }
        None => None,
    };
    let flags = Flags {
        // Only messages can be unread.
        seen: text(n, "IsRead") != Some("false"),
        flagged: extended(0x1090) == Some(2),
        // Replied to the sender, or to all.
        answered: matches!(extended(0x1081), Some(102 | 103)),
        draft: is("IsDraft"),
        keywords: Vec::new(),
    };
    Ok(Some(Item { id: id.to_string(), flags, raw }))
}

impl Api {
    async fn page(&self, folder: &str, state: &str) -> Result<Page, EwsError> {
        let xml = self
            .call(|_| {
                let state = if state.is_empty() { String::new() } else { format!("<m:SyncState>{}</m:SyncState>", esc(state)) };
                format!(
                    "<m:SyncFolderItems><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties>\
                     <t:FieldURI FieldURI=\"item:Size\"/></t:AdditionalProperties></m:ItemShape>\
                     <m:SyncFolderId><t:FolderId Id=\"{}\"/></m:SyncFolderId>{state}\
                     <m:MaxChangesReturned>{PAGE}</m:MaxChangesReturned></m:SyncFolderItems>",
                    esc(folder)
                )
            })
            .await?;
        let d = parse(&xml)?;
        let n = answers(&d)?.into_iter().next().ok_or_else(|| EwsError::Permanent("the server gave no changes".into()))??;
        let state = text(n, "SyncState").filter(|s| !s.is_empty()).ok_or_else(|| EwsError::Permanent("the server gave no sync state".into()))?;
        let mut p = Page { state: state.to_string(), more: text(n, "IncludesLastItemInRange") == Some("false"), ..Default::default() };
        for c in child(n, "Changes").into_iter().flat_map(|c| c.children()).filter(Node::is_element) {
            let kind = c.tag_name().name();
            if matches!(kind, "Delete" | "ReadFlagChange") {
                let of = id(c, "ItemId").map(str::to_string);
                if kind == "Delete" { p.gone.extend(of) } else { p.changed.extend(of) }
                continue;
            }
            let Some(item) = c.first_element_child().filter(is_mail) else { continue };
            let Some(id) = id(item, "ItemId").map(str::to_string) else { continue };
            match kind {
                "Create" => p.created.push((id, text(item, "Size").and_then(|s| s.parse().ok()).unwrap_or(0))),
                _ => p.changed.push(id),
            }
        }
        Ok(p)
    }

    /// Items by id, with their source if `mime`. Those that are gone are
    /// left out.
    pub(crate) async fn items(&self, ids: &[String], mime: bool) -> Result<Vec<Item>, EwsError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let xml = self
            .call(|_| {
                let ids: String = ids.iter().map(|i| format!("<t:ItemId Id=\"{}\"/>", esc(i))).collect();
                let mime = if mime { "<t:IncludeMimeContent>true</t:IncludeMimeContent>" } else { "" };
                format!(
                    "<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape>{mime}<t:AdditionalProperties>\
                     <t:FieldURI FieldURI=\"item:IsDraft\"/><t:FieldURI FieldURI=\"message:IsRead\"/>{FLAG}{VERB}\
                     </t:AdditionalProperties></m:ItemShape><m:ItemIds>{ids}</m:ItemIds></m:GetItem>"
                )
            })
            .await?;
        let mut out = Vec::with_capacity(ids.len());
        for a in answers(&parse(&xml)?)? {
            match a {
                Ok(n) => {
                    if let Some(i) = child(n, "Items").and_then(|i| i.first_element_child()).filter(is_mail) {
                        out.extend(read_item(i)?);
                    }
                }
                Err(EwsError::NotFound(_)) => {}
                Err(e @ (EwsError::RateLimited(_) | EwsError::Transient(_) | EwsError::Lost(_))) => return Err(e),
                // One message the server cannot give must not stop the rest.
                Err(e) if ids.len() > 1 => tracing::warn!(error = %e, "Exchange could not give a message"),
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }
}

/// One message the server cannot give must not stop the rest.
fn without_refused(r: Result<Vec<Item>, EwsError>) -> Result<Vec<Item>, EwsError> {
    match r {
        Err(EwsError::Permanent(error)) => {
            tracing::warn!(%error, "Exchange could not give a message");
            Ok(Vec::new())
        }
        r => r,
    }
}

impl Api {
    /// Items with their source; without it where the server has an error of
    /// its own with one: the engine asks for that one again.
    async fn sources(&self, ids: &[String]) -> Result<Vec<Item>, EwsError> {
        match self.items(ids, true).await {
            Err(EwsError::Transient(_) | EwsError::Lost(_)) => {}
            r if ids.len() == 1 => return without_refused(r),
            r => return r,
        }
        let mut out = Vec::new();
        for id in ids {
            let id = std::slice::from_ref(id);
            out.extend(match self.items(id, true).await {
                Err(EwsError::Transient(_) | EwsError::Lost(_)) => self.states(id).await?,
                r => without_refused(r)?,
            });
        }
        Ok(out)
    }

    async fn states(&self, ids: &[String]) -> Result<Vec<Item>, EwsError> {
        match ids.len() {
            1 => without_refused(self.items(ids, false).await),
            _ => self.items(ids, false).await,
        }
    }
}

/// What came of a folder's sync; none if the sync goes on without it. The
/// Inbox is worth an error.
fn without<T>(f: &Folder, r: Result<T, EwsError>, skipped: &mut Skipped) -> Result<Option<T>, EwsError> {
    match r {
        Ok(t) => {
            skipped.fine();
            Ok(Some(t))
        }
        Err(e @ (EwsError::Permanent(_) | EwsError::Transient(_) | EwsError::Lost(_)))
            if f.role != MailboxRole::Inbox && skipped.goes_on(&f.name, matches!(e, EwsError::Permanent(_))) =>
        {
            tracing::warn!(folder = f.name, error = %e, "the server refuses this folder; skipped");
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

async fn emit(sink: &mut dyn SyncSink, e: SyncEvent) -> Result<(), EwsError> {
    sink.event(e).await.map_err(EwsError::Sink)
}

impl EwsProvider {
    pub(crate) async fn sync_inner(&self, cursor: Option<SyncCursor>, sink: &mut dyn SyncSink) -> Result<SyncCursor, EwsError> {
        let mut cur = cursor.as_ref().and_then(EwsCursor::from_sync).unwrap_or_default();
        let folders = self.fetch_folders().await?;
        let lost: Vec<String> = cur.folders.keys().filter(|id| !folders.iter().any(|f| f.id == **id)).cloned().collect();
        for mailbox in lost {
            cur.folders.remove(&mailbox);
            emit(sink, SyncEvent::MailboxReset { mailbox }).await?;
        }
        let list = mailboxes(&folders);
        if self.emitted.lock().unwrap().as_ref() != Some(&list) {
            emit(sink, SyncEvent::Mailboxes(list.clone())).await?;
            *self.emitted.lock().unwrap() = Some(list);
        }
        if cur.folders.is_empty() {
            cur.total = Some(folders.iter().map(|f| f.total).sum());
        }

        let (known, new): (Vec<_>, Vec<_>) = folders.iter().partition(|f| cur.folders.get(&f.id).is_some_and(|s| s.done));
        let mut skipped = Skipped::default();
        for part in known.chunks(LANES) {
            let pages = part.iter().map(|f| self.api.page(&f.id, &cur.folders[&f.id].state)).collect::<Vec<_>>();
            for (f, page) in part.iter().zip(futures::future::join_all(pages).await) {
                let r = self.folder(f, Some(page), &mut cur, sink).await;
                without(f, r, &mut skipped)?;
            }
        }
        let inbox = folders.iter().find(|f| f.role == MailboxRole::Inbox);
        let mut looked = Instant::now();
        for f in new {
            loop {
                let r = self.pages(f, None, &mut cur, sink, looked + self.live_interval).await;
                if without(f, r, &mut skipped)?.unwrap_or(true) {
                    break;
                }
                // New mail does not wait for the end of a long import.
                if let Some(i) = inbox.filter(|i| cur.folders.get(&i.id).is_some_and(|s| s.done)) {
                    emit(sink, SyncEvent::Live(true)).await?;
                    self.folder(i, None, &mut cur, sink).await?;
                    emit(sink, SyncEvent::Live(false)).await?;
                }
                looked = Instant::now();
            }
        }
        emit(sink, SyncEvent::Missing { messages: 0, folders: skipped.names }).await?;
        if cur.total.take().is_some() {
            let done = cur.fetched;
            // The engine takes done >= total as the end.
            emit(sink, SyncEvent::Progress { done, total: Some(done) }).await?;
            sink.checkpoint(&cur.to_sync()).await.map_err(EwsError::Sink)?;
        }
        Ok(cur.to_sync())
    }

    /// Follows one folder to its end, from `page` if that was asked for.
    async fn folder(&self, f: &Folder, page: Option<Result<Page, EwsError>>, cur: &mut EwsCursor, sink: &mut dyn SyncSink) -> Result<(), EwsError> {
        self.pages(f, page, cur, sink, Instant::now() + Duration::from_secs(365 * 86400)).await.map(|_| ())
    }

    /// The same, but stops between two pages after `until`; false if it did.
    async fn pages(
        &self,
        f: &Folder,
        mut page: Option<Result<Page, EwsError>>,
        cur: &mut EwsCursor,
        sink: &mut dyn SyncSink,
        until: Instant,
    ) -> Result<bool, EwsError> {
        loop {
            let old = cur.folders.get(&f.id).cloned().unwrap_or_default();
            let asked = match page.take() {
                Some(p) => p,
                None => self.api.page(&f.id, &old.state).await,
            };
            let p = match asked {
                Ok(p) => p,
                Err(EwsError::StateLost) if !old.state.is_empty() => {
                    tracing::warn!(folder = f.name, "Exchange lost our state; listing the folder again");
                    emit(sink, SyncEvent::MailboxReset { mailbox: f.id.clone() }).await?;
                    cur.folders.insert(f.id.clone(), FolderState::default());
                    continue;
                }
                // Deleted since the folders were listed; the next sync sees it.
                Err(EwsError::NotFound(_)) => return Ok(true),
                Err(e) => return Err(e),
            };
            for ids in batches(&p.created) {
                for i in self.api.sources(&ids).await? {
                    let message = i.to_ref(&f.id);
                    emit(sink, SyncEvent::Upsert { message, raw: i.raw }).await?;
                }
            }
            // Without the source: known ones are updated, others fetched.
            for i in self.api.states(&p.changed).await? {
                emit(sink, SyncEvent::Upsert { message: i.to_ref(&f.id), raw: None }).await?;
            }
            for i in &p.gone {
                emit(sink, SyncEvent::Remove { remote_id: remote_id(&f.id, i) }).await?;
            }
            // Some servers do not say that a full page was not all. One that
            // brings nothing on must not go on for ever.
            let full = p.created.len() + p.changed.len() + p.gone.len() >= PAGE;
            let more = (p.more || full) && p.state != old.state;
            if let Some(total) = cur.total {
                cur.fetched += p.created.len() as u64;
                let done = cur.fetched;
                emit(sink, SyncEvent::Progress { done, total: Some(total.max(done + 1)) }).await?;
            }
            let new = FolderState { done: old.done || !more, state: p.state };
            if new != old {
                cur.folders.insert(f.id.clone(), new);
                sink.checkpoint(&cur.to_sync()).await.map_err(EwsError::Sink)?;
            }
            if !more {
                return Ok(true);
            }
            if Instant::now() >= until {
                return Ok(false);
            }
        }
    }
}

fn batches(l: &[(String, u64)]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut size = u64::MAX;
    for (id, s) in l {
        if size.saturating_add(*s) > BATCH_BYTES {
            out.push(Vec::new());
            size = 0;
        }
        size += s;
        out.last_mut().expect("just made").push(id.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_folder_is_skipped_an_outage_is_not() {
        let f = |name: &str, role| Folder { id: name.into(), name: name.into(), role, total: 0 };
        let (a, b, inbox) = (f("a", MailboxRole::Custom), f("b", MailboxRole::Custom), f("in", MailboxRole::Inbox));
        let (no, down) = (|| Err::<(), _>(EwsError::Permanent("x".into())), || Err::<(), _>(EwsError::Transient("x".into())));
        let mut s = Skipped::default();
        assert!(without(&inbox, no(), &mut s).is_err());
        assert!(without(&a, no(), &mut s).unwrap().is_none() && without(&b, no(), &mut s).unwrap().is_none());
        assert!(without(&a, down(), &mut s).unwrap().is_none() && without(&b, Ok(()), &mut s).unwrap().is_some());
        assert!(without(&a, down(), &mut s).unwrap().is_none() && without(&b, down(), &mut s).is_err());
        assert_eq!(s.names, ["a", "b", "a", "a"]);
    }

    #[test]
    fn batches_by_size() {
        let l: Vec<_> = [1, 2, BATCH_BYTES, 9 * BATCH_BYTES, 1, 1].iter().enumerate().map(|(n, s)| (n.to_string(), *s)).collect();
        assert_eq!(batches(&l), [vec!["0", "1"], vec!["2"], vec!["3"], vec!["4", "5"]]);
        assert!(batches(&[]).is_empty());
    }

    #[test]
    fn cursors_and_ids() {
        let mut c = EwsCursor { fetched: 3, total: Some(5), ..Default::default() };
        c.folders.insert("f=".into(), FolderState { state: "s".into(), done: true });
        assert_eq!(EwsCursor::from_sync(&c.to_sync()), Some(c));
        assert_eq!(EwsCursor::from_sync(&SyncCursor::default()), None);
        assert_eq!(item_id(&remote_id("f=", "i=")).unwrap(), ("f=", "i="));
        assert!(item_id("i=").is_err());
    }
}
