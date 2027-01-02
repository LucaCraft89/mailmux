//! Per-folder delta sync.
//!
//! Cursor (JSON, persisted by the engine after every page):
//! ```json
//! { "folders": {
//!     "<folder id>": { "delta_link": "https://graph…/delta?$deltatoken=…" },
//!     "<folder id>": { "next_link": "https://graph…/delta?$skiptoken=…" },
//!     "<folder id>": {} },
//!   "import": { "done": false, "fetched": 200, "total": 5120 } }
//! ```
//! Each mirrored folder has its own delta query
//! (`/me/mailFolders/{id}/messages/delta`). `next_link` is set while a round
//! is being paged (a restart continues from it), `delta_link` once a round
//! completed; a folder with neither has not been listed yet. `import` exists
//! only for the first-run import: while it is not done, message bodies are
//! downloaded here, concurrently, and `Progress` events are emitted.
//!
//! After the import, delta entries are reported as `Upsert { raw: None }`:
//! Graph's delta does not say whether an entry is new or changed, and the
//! engine downloads the body (through [`MailProvider::fetch_raw`]) only for
//! messages it does not hold yet. A message moved between folders keeps its
//! immutable id, so it is never downloaded twice.
//!
//! `@removed` entries only mean "no longer in this folder": each is looked up
//! by id, and reported as `Upsert` in its new folder when that folder is
//! mirrored, `Remove` otherwise (deleted, or moved to Junk/Deleted Items).
//!
//! [`MailProvider::fetch_raw`]: mailmux_core::MailProvider::fetch_raw

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

use bytes::Bytes;
use futures::{StreamExt, TryStreamExt};
use std::time::Instant;

use mailmux_core::{MailboxRole, RemoteMailbox, Skipped, SyncCursor, SyncEvent, SyncSink};
use serde::{Deserialize, Serialize};

use crate::api::{seg, DeltaMessage, IdOnly, Page, MESSAGE_SELECT};
use crate::error::GraphError;
use crate::folders::{category_mailbox, to_ref, FolderList};
use crate::GraphProvider;

/// Persisted sync position. See the module docs for the JSON shape.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GraphCursor {
    /// Delta state per mirrored folder id.
    pub folders: BTreeMap<String, FolderState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import: Option<ImportState>,
    /// Outlook categories seen on messages, reported as label mailboxes.
    /// (Listing the mailbox's categories needs another permission.)
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub categories: BTreeSet<String>,
    /// Delta links carry the property list they were made with; links made
    /// before categories were selected are dropped once, re-listing every
    /// folder (without bodies) so existing messages get their categories.
    #[serde(default)]
    pub with_categories: bool,
}

/// Delta position of one folder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FolderState {
    /// Link that starts the next round (after a completed round).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta_link: Option<String>,
    /// Next page of the round in progress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_link: Option<String>,
}

/// Progress of the first-run import.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportState {
    #[serde(default)]
    pub done: bool,
    /// Messages emitted so far.
    #[serde(default)]
    pub fetched: u64,
    /// Sum of the mirrored folders' `totalItemCount` when the import started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
}

impl GraphCursor {
    /// Parse a stored cursor; `None` for an empty or unrecognisable value (→ fresh import).
    pub fn from_sync(c: &SyncCursor) -> Option<Self> {
        if c.0.is_null() {
            return None;
        }
        match serde_json::from_value::<GraphCursor>(c.0.clone()) {
            Ok(g) => Some(g),
            Err(_) => {
                tracing::warn!("unrecognised Graph sync cursor; starting a fresh import");
                None
            }
        }
    }

    pub fn to_sync(&self) -> SyncCursor {
        SyncCursor(serde_json::to_value(self).expect("cursor serialises"))
    }

    fn fresh_import() -> Self {
        GraphCursor {
            folders: BTreeMap::new(),
            import: Some(ImportState::default()),
            categories: BTreeSet::new(),
            with_categories: true,
        }
    }

    fn importing(&self) -> bool {
        self.import.as_ref().is_some_and(|i| !i.done)
    }
}

async fn emit(sink: &mut dyn SyncSink, e: SyncEvent) -> Result<(), GraphError> {
    sink.event(e).await.map_err(GraphError::Sink)
}

async fn checkpoint(sink: &mut dyn SyncSink, cur: &GraphCursor) -> Result<(), GraphError> {
    sink.checkpoint(&cur.to_sync())
        .await
        .map_err(GraphError::Sink)
}

/// State of one `sync` call.
#[derive(Default)]
struct Run {
    /// Mirrored folder ids as of the latest listing.
    synced: HashSet<String>,
    /// Folders re-listed mid-sync already (at most once per call).
    relisted: bool,
    /// Folders discovered by a mid-sync re-list, to be synced in this call too.
    discovered: Vec<String>,
    /// Folder mailboxes as of the latest listing (categories are added to them).
    folders: Vec<RemoteMailbox>,
    /// When an import last looked for new mail.
    looked: Option<Instant>,
}

impl GraphProvider {
    pub(crate) async fn sync_inner(
        &self,
        cursor: Option<SyncCursor>,
        sink: &mut dyn SyncSink,
    ) -> Result<SyncCursor, GraphError> {
        let mut cur = cursor
            .as_ref()
            .and_then(GraphCursor::from_sync)
            .unwrap_or_else(GraphCursor::fresh_import);
        let mut run = Run::default();
        if !cur.with_categories {
            tracing::info!("re-listing folders once to pick up Outlook categories");
            for st in cur.folders.values_mut() {
                *st = FolderState::default();
            }
            cur.categories.clear();
            cur.with_categories = true;
            checkpoint(sink, &cur).await?;
        }
        let list = self.refresh_folders(&mut cur, &mut run, sink, true).await?;
        run.discovered.clear(); // already in the listing's order below
        let mut queue: VecDeque<String> = list.sync_order().into();
        let mut visited = HashSet::new();
        let mut skipped = Skipped::default();

        while let Some(id) = queue.pop_front() {
            if !cur.folders.contains_key(&id) || !visited.insert(id.clone()) {
                continue;
            }
            // Bodies are downloaded here only during the first import; see module docs.
            let raw = cur.importing();
            match self.sync_folder(&mut cur, &id, raw, &mut run, sink).await {
                Err(GraphError::SyncStateGone(why)) => {
                    tracing::warn!(folder = %id, %why, "delta state expired; re-listing the folder");
                    cur.folders.insert(id.clone(), FolderState::default());
                    checkpoint(sink, &cur).await?;
                    // A full re-list reports what is there now; bodies only for unknown messages.
                    self.sync_folder(&mut cur, &id, false, &mut run, sink)
                        .await
                        .map_err(|e| match e {
                            GraphError::SyncStateGone(m) => {
                                GraphError::Transient(format!("fresh delta rejected: {m}"))
                            }
                            e => e,
                        })?;
                }
                // Folder deleted since the listing: the next sync retires it.
                Err(GraphError::NotFound(why)) => {
                    tracing::info!(folder = %id, %why, "folder vanished during sync; skipped");
                }
                Err(e @ (GraphError::Permanent(_) | GraphError::Transient(_) | GraphError::Lost(_))) => {
                    let f = run.folders.iter().find(|f| f.remote_id == id);
                    let name = f.map_or(id.as_str(), |f| &f.name);
                    let inbox = f.is_some_and(|f| f.role == MailboxRole::Inbox);
                    if inbox || !skipped.goes_on(name, matches!(e, GraphError::Permanent(_))) {
                        return Err(e);
                    }
                    tracing::warn!(folder = %id, error = %e, "the server refuses this folder; skipped");
                }
                r => {
                    r?;
                    skipped.fine();
                }
            }
            queue.extend(run.discovered.drain(..));
        }
        emit(sink, SyncEvent::Missing { messages: 0, folders: skipped.names }).await?;

        if let Some(imp) = cur.import.as_mut().filter(|i| !i.done) {
            imp.done = true;
            let fetched = imp.fetched;
            emit(
                sink,
                SyncEvent::Progress {
                    done: fetched,
                    total: Some(fetched),
                },
            )
            .await?;
            checkpoint(sink, &cur).await?;
        }
        Ok(cur.to_sync())
    }

    /// Re-list folders, report the mailbox list when it changed, add state for
    /// new folders and (with `retire`) drop departed ones.
    async fn refresh_folders(
        &self,
        cur: &mut GraphCursor,
        run: &mut Run,
        sink: &mut dyn SyncSink,
        retire: bool,
    ) -> Result<FolderList, GraphError> {
        let list = self.list_folders().await?;
        run.folders = list.mailboxes();
        self.emit_mailboxes(cur, run, sink).await?;
        run.synced = list.ids();

        if retire {
            let departed: Vec<String> = cur
                .folders
                .keys()
                .filter(|id| !run.synced.contains(*id))
                .cloned()
                .collect();
            for id in departed {
                self.retire_folder(&id, sink).await?;
                cur.folders.remove(&id);
                checkpoint(sink, cur).await?;
            }
        }

        for f in &list.synced {
            if !cur.folders.contains_key(&f.id) {
                cur.folders.insert(f.id.clone(), FolderState::default());
                run.discovered.push(f.id.clone());
            }
        }
        if let Some(imp) = cur.import.as_mut().filter(|i| !i.done && i.total.is_none()) {
            imp.total = Some(list.synced.iter().map(|f| f.total).sum());
        }
        Ok(list)
    }

    /// A folder stopped being mirrored (deleted, moved into Deleted Items, or
    /// spam/trash mirroring was turned off): report its messages as removed.
    /// A folder that no longer exists at all took its messages with it, but
    /// they cannot be enumerated any more; that is logged.
    async fn retire_folder(&self, id: &str, sink: &mut dyn SyncSink) -> Result<(), GraphError> {
        let top = self.config().page().to_string();
        let first: Result<Page<IdOnly>, GraphError> = self
            .api
            .get(
                &format!("me/mailFolders/{}/messages", seg(id)?),
                &[("$select", "id".into()), ("$top", top)],
                None,
            )
            .await;
        let mut page = match first {
            Ok(p) => p,
            Err(GraphError::NotFound(_)) => {
                tracing::warn!(folder = %id, "mirrored folder was permanently deleted; its stored messages cannot be enumerated");
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        let mut n = 0u64;
        loop {
            for m in page.value.drain(..) {
                emit(sink, SyncEvent::Remove { remote_id: m.id }).await?;
                n += 1;
            }
            match page.next_link.take() {
                Some(l) => page = self.api.get_link(&l, None).await?,
                None => break,
            }
        }
        tracing::info!(folder = %id, removed = n, "folder no longer mirrored");
        Ok(())
    }

    /// Download bodies with bounded concurrency, preserving order; vanished messages map to `None`.
    /// The text of each message; `None` for those deleted meanwhile, and
    /// `Some(None)` where the server has an error of its own: the engine asks
    /// for that one again.
    async fn fetch_bodies(&self, ids: Vec<String>) -> Result<Vec<Option<Option<Bytes>>>, GraphError> {
        futures::stream::iter(ids)
            .map(|id| async move {
                match self.api.mime(&id).await {
                    Ok(b) => Ok(Some(Some(b))),
                    Err(GraphError::NotFound(_)) => Ok(None),
                    Err(GraphError::Transient(_) | GraphError::Lost(_)) => Ok(Some(None)),
                    Err(e) => Err(e),
                }
            })
            .buffered(self.config().concurrency())
            .try_collect()
            .await
    }

    /// Current state of messages reported `@removed`; `None` when deleted.
    async fn lookup(
        &self,
        ids: Vec<String>,
    ) -> Result<Vec<(String, Option<DeltaMessage>)>, GraphError> {
        futures::stream::iter(ids)
            .map(|id| async move {
                match self.api.message_state(&id).await {
                    Ok(m) => Ok((id, Some(m))),
                    Err(GraphError::NotFound(_)) => Ok((id, None)),
                    Err(e) => Err(e),
                }
            })
            .buffered(self.config().concurrency())
            .try_collect()
            .await
    }

    /// Page through one folder's delta until a new delta link, checkpointing per page.
    async fn sync_folder(
        &self,
        cur: &mut GraphCursor,
        folder: &str,
        raw: bool,
        run: &mut Run,
        sink: &mut dyn SyncSink,
    ) -> Result<(), GraphError> {
        let page_size = Some(self.config().page());
        loop {
            let st = cur.folders.get(folder).cloned().unwrap_or_default();
            let page: Page<DeltaMessage> =
                match st.next_link.as_deref().or(st.delta_link.as_deref()) {
                    Some(link) => self.api.get_link(link, page_size).await?,
                    None => {
                        self.api
                            .get(
                                &format!("me/mailFolders/{}/messages/delta", seg(folder)?),
                                &[("$select", MESSAGE_SELECT.into())],
                                page_size,
                            )
                            .await?
                    }
                };

            let (removed, present): (Vec<DeltaMessage>, Vec<DeltaMessage>) =
                page.value.into_iter().partition(|m| m.removed.is_some());

            // Present entries: the message is in `folder` (or was just moved on;
            // then its @removed shows up in a later round and is resolved there).
            let present: Vec<(DeltaMessage, String)> = present
                .into_iter()
                .filter(DeltaMessage::is_mail)
                .filter_map(|m| {
                    let mailbox = match m.parent_folder_id.as_deref() {
                        None => folder.to_string(),
                        Some(p) if p == folder || run.synced.contains(p) => p.to_string(),
                        Some(_) => return None,
                    };
                    Some((m, mailbox))
                })
                .collect();
            self.note_categories(cur, run, sink, present.iter().map(|(m, _)| m))
                .await?;
            let bodies = if raw {
                self.fetch_bodies(present.iter().map(|(m, _)| m.id.clone()).collect())
                    .await?
            } else {
                vec![Some(None); present.len()]
            };
            let mut events = Vec::with_capacity(present.len() + removed.len());
            let mut upserts = 0u64;
            for ((m, mailbox), body) in present.iter().zip(bodies) {
                let Some(body) = body else { continue }; // deleted between listing and download
                upserts += 1;
                events.push(SyncEvent::Upsert {
                    message: to_ref(m, mailbox),
                    raw: body,
                });
            }
            events.extend(
                self.resolve_removed(cur, run, sink, removed.into_iter().map(|m| m.id).collect())
                    .await?,
            );
            for e in events {
                emit(sink, e).await?;
            }

            let done = page.next_link.is_none();
            let st = cur.folders.entry(folder.to_string()).or_default();
            match (page.next_link, page.delta_link) {
                (Some(next), _) => st.next_link = Some(next),
                (None, Some(delta)) => {
                    st.next_link = None;
                    st.delta_link = Some(delta);
                }
                (None, None) => {
                    return Err(GraphError::Permanent(
                        "Graph delta page had neither a next nor a delta link".into(),
                    ))
                }
            }
            if let Some(imp) = cur.import.as_mut().filter(|i| !i.done) {
                imp.fetched += upserts;
                // The engine marks the import complete once done >= total, and the
                // estimate is only an estimate: never let it finish early.
                let total = imp.total.unwrap_or(0).max(imp.fetched + 1);
                let fetched = imp.fetched;
                emit(
                    sink,
                    SyncEvent::Progress {
                        done: fetched,
                        total: Some(total),
                    },
                )
                .await?;
            }
            checkpoint(sink, cur).await?;
            self.look_for_new(cur, folder, run, sink).await?;
            if done {
                return Ok(());
            }
        }
    }

    /// During an import, new mail in the Inbox does not wait for the end.
    async fn look_for_new(
        &self,
        cur: &mut GraphCursor,
        folder: &str,
        run: &mut Run,
        sink: &mut dyn SyncSink,
    ) -> Result<(), GraphError> {
        if !cur.importing() || run.looked.get_or_insert_with(Instant::now).elapsed() < self.live_interval {
            return Ok(());
        }
        let inbox = run.folders.iter().find(|f| f.role == MailboxRole::Inbox).map(|f| f.remote_id.clone());
        // Its own import first.
        let Some(inbox) = inbox.filter(|id| {
            id != folder && cur.folders.get(id).is_some_and(|s| s.next_link.is_none() && s.delta_link.is_some())
        }) else {
            return Ok(());
        };
        run.looked = Some(Instant::now());
        emit(sink, SyncEvent::Live(true)).await?;
        match Box::pin(self.sync_folder(cur, &inbox, true, run, sink)).await {
            // The next sync sees to it.
            Ok(()) | Err(GraphError::SyncStateGone(_) | GraphError::NotFound(_)) => {}
            Err(e) => return Err(e),
        }
        emit(sink, SyncEvent::Live(false)).await
    }

    /// Report folders and categories when they differ from the last report.
    async fn emit_mailboxes(
        &self,
        cur: &GraphCursor,
        run: &Run,
        sink: &mut dyn SyncSink,
    ) -> Result<(), GraphError> {
        let mut mailboxes = run.folders.clone();
        mailboxes.extend(cur.categories.iter().map(|c| category_mailbox(c)));
        let changed = self.emitted.lock().expect("emitted lock").as_ref() != Some(&mailboxes);
        if changed {
            emit(sink, SyncEvent::Mailboxes(mailboxes.clone())).await?;
            *self.emitted.lock().expect("emitted lock") = Some(mailboxes);
        }
        Ok(())
    }

    /// Categories must exist as mailboxes before messages refer to them.
    async fn note_categories<'a>(
        &self,
        cur: &mut GraphCursor,
        run: &Run,
        sink: &mut dyn SyncSink,
        messages: impl Iterator<Item = &'a DeltaMessage>,
    ) -> Result<(), GraphError> {
        let mut new = false;
        for c in messages.filter_map(|m| m.categories.as_ref()).flatten() {
            if !c.trim().is_empty() && !cur.categories.contains(c) {
                cur.categories.insert(c.clone());
                new = true;
            }
        }
        if new {
            self.emit_mailboxes(cur, run, sink).await?;
        }
        Ok(())
    }

    /// Turn `@removed` ids into events: `Upsert` (no body) in the message's
    /// current folder when that folder is mirrored, `Remove` otherwise.
    async fn resolve_removed(
        &self,
        cur: &mut GraphCursor,
        run: &mut Run,
        sink: &mut dyn SyncSink,
        ids: Vec<String>,
    ) -> Result<Vec<SyncEvent>, GraphError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let found: Vec<(String, Option<DeltaMessage>)> = self
            .lookup(ids)
            .await?
            .into_iter()
            .map(|(id, m)| (id, m.filter(DeltaMessage::is_mail)))
            .collect();
        let unknown_folder = found.iter().any(|(_, m)| {
            m.as_ref()
                .and_then(|m| m.parent_folder_id.as_deref())
                .is_some_and(|p| !run.synced.contains(p))
        });
        if unknown_folder && !run.relisted {
            // Possibly moved into a folder created since the listing: re-list once,
            // so it is reported in its new folder instead of removed and re-fetched.
            // Departed folders are retired by the next sync, not mid-folder.
            run.relisted = true;
            self.refresh_folders(cur, run, sink, false).await?;
        }
        self.note_categories(cur, run, sink, found.iter().filter_map(|(_, m)| m.as_ref()))
            .await?;
        Ok(found
            .into_iter()
            .map(|(id, m)| match m {
                Some(m) => match m.parent_folder_id.as_deref() {
                    Some(p) if run.synced.contains(p) => SyncEvent::Upsert {
                        message: to_ref(&m, p),
                        raw: None,
                    },
                    _ => SyncEvent::Remove { remote_id: id },
                },
                None => SyncEvent::Remove { remote_id: id },
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_roundtrip() {
        let mut c = GraphCursor::fresh_import();
        c.folders.insert(
            "f1".into(),
            FolderState {
                delta_link: Some("https://g/d1".into()),
                next_link: None,
            },
        );
        c.folders.insert("f2".into(), FolderState::default());
        let s = c.to_sync();
        assert_eq!(s.0["folders"]["f1"]["delta_link"], "https://g/d1");
        assert!(s.0["folders"]["f1"].get("next_link").is_none());
        assert_eq!(s.0["folders"]["f2"], serde_json::json!({}));
        assert_eq!(s.0["import"]["done"], false);
        assert_eq!(GraphCursor::from_sync(&s), Some(c));
        assert_eq!(GraphCursor::from_sync(&SyncCursor::default()), None);
        // A Gmail cursor is not mistaken for a Graph one.
        assert_eq!(
            GraphCursor::from_sync(&SyncCursor(serde_json::json!({"history_id": "1"}))),
            None
        );
    }
}
