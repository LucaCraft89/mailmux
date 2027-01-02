//! Import, incremental history sync and full re-list.
//!
//! Cursor (JSON, persisted by the engine after every page):
//! ```json
//! { "history_id": "123456",
//!   "import": { "page_token": "0987", "done": false, "fetched": 200, "total": 5120, "rescan": false } }
//! ```
//! `history_id` is captured from `users.getProfile` *before* listing starts, so
//! every change made during a long import is replayed by the first history sync.
//! A long import also runs one every now and then, so new mail does not wait
//! for its end.
//! While `import.done` is false a restart continues `messages.list` from
//! `page_token`. `rescan` marks a re-list after the history id expired.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use futures::{StreamExt, TryStreamExt};
use mailmux_core::{RemoteMessageRef, SyncCursor, SyncEvent, SyncSink};
use serde::{Deserialize, Serialize};

use crate::api::{decode_b64url, History, Message};
use crate::error::GmailError;
use crate::labels::{self, SPAM, TRASH};
use crate::{history_num, GmailProvider, LabelCache};

/// Re-list labels at least this often during incremental sync, so renamed or
/// deleted labels show up even without a message referencing them.
const LABEL_TTL: Duration = Duration::from_secs(600);

/// Persisted sync position. See the module docs for the JSON shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GmailCursor {
    pub history_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import: Option<ImportState>,
    /// Google said the mailbox is at this history id, but showed no change up
    /// to it. Its lists can lag behind, so `history_id` follows only later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ahead: Option<Ahead>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ahead {
    pub history_id: String,
    /// When it was first seen, in seconds since 1970.
    pub since: u64,
}

/// Messages in one step of an import. Google allows about 100 a minute, and
/// what a step has fetched is lost if it fails.
const STEP: u32 = 25;

/// By then a change shows in Google's lists.
const LAG_SECS: u64 = 600;

/// Progress of a first-run import or a full re-list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportState {
    /// `messages.list` page to fetch next; `None` with `done == false` means the first page.
    #[serde(default)]
    pub page_token: Option<String>,
    #[serde(default)]
    pub done: bool,
    /// Messages emitted so far (for progress).
    #[serde(default)]
    pub fetched: u64,
    /// How many the mailbox has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    /// Full re-list after the history id expired: emits `Upsert { raw: None }`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rescan: bool,
}

impl GmailCursor {
    /// Parse a stored cursor; `None` for an empty or unrecognisable value (→ fresh import).
    pub fn from_sync(c: &SyncCursor) -> Option<Self> {
        if c.0.is_null() {
            return None;
        }
        match serde_json::from_value::<GmailCursor>(c.0.clone()) {
            Ok(g) if !g.history_id.is_empty() => Some(g),
            _ => {
                tracing::warn!("unrecognised Gmail sync cursor; starting a fresh import");
                None
            }
        }
    }

    pub fn to_sync(&self) -> SyncCursor {
        SyncCursor(serde_json::to_value(self).expect("cursor serialises"))
    }

    fn importing(&self) -> bool {
        self.import.as_ref().is_some_and(|i| !i.done)
    }

    /// The newest history id known.
    pub(crate) fn reached(&self) -> &str {
        self.ahead.as_ref().map_or(&self.history_id, |a| &a.history_id)
    }

    fn advance(&mut self, h: &str) {
        if history_num(h) > history_num(&self.history_id) {
            self.history_id = h.to_string();
        }
    }

    /// The end of the history as Google gave it at `now`.
    fn reach(&mut self, h: &str, now: u64) {
        if let Some(a) = self.ahead.take_if(|a| now.saturating_sub(a.since) >= LAG_SECS) {
            self.advance(&a.history_id);
        }
        if history_num(h) <= history_num(&self.history_id) {
            self.ahead = None;
        } else if history_num(h) > history_num(self.reached()) {
            self.ahead = Some(Ahead { history_id: h.to_string(), since: now });
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Labels,
    Added,
    Deleted,
}

/// Collapse a history page to one change per message id, in first-seen order.
/// Deleted wins over everything; Added (full fetch) wins over label changes.
fn coalesce(history: &[History]) -> Vec<(String, Change)> {
    let mut order = Vec::new();
    let mut state: HashMap<String, Change> = HashMap::new();
    let mut mark = |id: &str, c: Change, order: &mut Vec<String>| {
        let e = state.entry(id.to_string()).or_insert_with(|| {
            order.push(id.to_string());
            c
        });
        let rank = |c: Change| match c {
            Change::Labels => 0,
            Change::Added => 1,
            Change::Deleted => 2,
        };
        if rank(c) > rank(*e) {
            *e = c;
        }
    };
    for h in history {
        for m in &h.messages_added {
            mark(&m.message.id, Change::Added, &mut order);
        }
        for m in h.labels_added.iter().chain(&h.labels_removed) {
            mark(&m.message.id, Change::Labels, &mut order);
        }
        for m in &h.messages_deleted {
            mark(&m.message.id, Change::Deleted, &mut order);
        }
    }
    order
        .into_iter()
        .map(|id| {
            let c = state[&id];
            (id, c)
        })
        .collect()
}

async fn emit(sink: &mut dyn SyncSink, e: SyncEvent) -> Result<(), GmailError> {
    sink.event(e).await.map_err(GmailError::Sink)
}

async fn checkpoint(sink: &mut dyn SyncSink, cur: &GmailCursor) -> Result<(), GmailError> {
    sink.checkpoint(&cur.to_sync())
        .await
        .map_err(GmailError::Sink)
}

impl GmailProvider {
    pub(crate) async fn fetch_labels(
        &self,
    ) -> Result<Vec<mailmux_core::RemoteMailbox>, GmailError> {
        let list = labels::to_mailboxes(&self.api.labels().await?);
        *self.labels.lock().unwrap() = Some(LabelCache {
            mailboxes: list.clone(),
            fetched: Instant::now(),
        });
        Ok(list)
    }

    /// Re-list labels; emit `Mailboxes` when forced or when the list changed.
    async fn refresh_labels(&self, sink: &mut dyn SyncSink, force: bool) -> Result<(), GmailError> {
        let old = self
            .labels
            .lock()
            .unwrap()
            .as_ref()
            .map(|c| c.mailboxes.clone());
        let new = self.fetch_labels().await?;
        if force || old.as_ref() != Some(&new) {
            emit(sink, SyncEvent::Mailboxes(new)).await?;
        }
        Ok(())
    }

    /// Make sure the store has a current mailbox list (after a restart, or when stale).
    async fn ensure_labels(&self, sink: &mut dyn SyncSink) -> Result<(), GmailError> {
        let state = self
            .labels
            .lock()
            .unwrap()
            .as_ref()
            .map(|c| c.fetched.elapsed() < LABEL_TTL);
        match state {
            None => self.refresh_labels(sink, true).await,
            Some(false) => self.refresh_labels(sink, false).await,
            Some(true) => Ok(()),
        }
    }

    /// Re-list labels when a message references a mailbox label we have not reported yet.
    async fn check_unknown_labels(
        &self,
        refs: &[&RemoteMessageRef],
        sink: &mut dyn SyncSink,
    ) -> Result<(), GmailError> {
        let unknown = {
            let guard = self.labels.lock().unwrap();
            let known: HashSet<&str> = guard
                .as_ref()
                .map(|c| c.mailboxes.iter().map(|m| m.remote_id.as_str()).collect())
                .unwrap_or_default();
            refs.iter()
                .flat_map(|r| r.mailboxes.iter())
                .any(|m| !known.contains(m.as_str()))
        };
        if unknown {
            tracing::debug!("message references an unknown label; re-listing labels");
            self.refresh_labels(sink, false).await?;
        }
        Ok(())
    }

    fn excluded(&self, m: &Message) -> bool {
        !self.config().include_spam_trash && m.label_ids.iter().any(|l| l == SPAM || l == TRASH)
    }

    /// Fetch messages with bounded concurrency, preserving order; deleted ones map to `None`.
    async fn fetch_many(
        &self,
        ids: Vec<String>,
        format: &'static str,
    ) -> Result<Vec<(String, Option<Message>)>, GmailError> {
        futures::stream::iter(ids)
            .map(|id| async move {
                match self.api.message(&crate::enc(&id), format).await {
                    Ok(m) => Ok((id, Some(m))),
                    Err(GmailError::NotFound(_)) => Ok((id, None)),
                    // An error of its own with this one: without the text,
                    // for which the engine asks again.
                    Err(GmailError::Transient(_) | GmailError::Lost(_)) if format == "raw" => {
                        let m = self.api.message(&crate::enc(&id), "minimal").await?;
                        Ok((id, Some(m)))
                    }
                    Err(e) => Err(e),
                }
            })
            .buffered(self.config().concurrency())
            .try_collect()
            .await
    }

    fn raw_of(m: &Message) -> Result<Option<Bytes>, GmailError> {
        Ok(match m.raw.as_deref() {
            Some(raw) => Some(Bytes::from(decode_b64url(raw)?)),
            None => None,
        })
    }

    pub(crate) async fn sync_inner(
        &self,
        cursor: Option<SyncCursor>,
        sink: &mut dyn SyncSink,
    ) -> Result<SyncCursor, GmailError> {
        let mut cur = match cursor.as_ref().and_then(GmailCursor::from_sync) {
            Some(c) => c,
            None => self.start_listing(sink, false).await?,
        };
        if cur.importing() {
            self.run_listing(&mut cur, sink).await?;
        }
        match self.incremental(&mut cur, sink).await {
            Err(GmailError::NotFound(why)) => {
                tracing::warn!(history_id = %cur.history_id, %why, "Gmail history id expired; doing a full re-list");
                cur = self.start_listing(sink, true).await?;
                self.run_listing(&mut cur, sink).await?;
                self.incremental(&mut cur, sink)
                    .await
                    .map_err(|e| match e {
                        GmailError::NotFound(m) => {
                            GmailError::Transient(format!("fresh history id rejected: {m}"))
                        }
                        e => e,
                    })?;
            }
            r => r?,
        }
        Ok(cur.to_sync())
    }

    /// Capture the history id first, report mailboxes, and checkpoint the empty listing state.
    async fn start_listing(
        &self,
        sink: &mut dyn SyncSink,
        rescan: bool,
    ) -> Result<GmailCursor, GmailError> {
        let profile = self.api.profile().await?;
        self.refresh_labels(sink, true).await?;
        if rescan {
            // Messages deleted while history was unavailable are found by
            // mark-and-sweep: everything still there is reported again below.
            emit(sink, SyncEvent::RescanStart).await?;
        }
        let cur = GmailCursor {
            history_id: profile.history_id,
            ahead: None,
            import: Some(ImportState {
                rescan,
                ..Default::default()
            }),
        };
        checkpoint(sink, &cur).await?;
        Ok(cur)
    }

    /// Page through `messages.list` (newest first), checkpointing after each page.
    async fn run_listing(
        &self,
        cur: &mut GmailCursor,
        sink: &mut dyn SyncSink,
    ) -> Result<(), GmailError> {
        // The first look for new mail comes right away where an import goes on:
        // it may have been stopped for a while, and stop again soon.
        let mut looked = cur.import.as_ref().is_some_and(|i| i.page_token.is_none()).then(Instant::now);
        // Google's estimate with a list is far off.
        if let (Ok(p), Some(imp)) = (self.api.profile().await, cur.import.as_mut()) {
            imp.total = p.messages_total.or(imp.total);
        }
        while cur.importing() {
            if looked.is_none_or(|t| t.elapsed() >= self.live_interval) {
                emit(sink, SyncEvent::Live(true)).await?;
                match self.incremental(cur, sink).await {
                    // The history id expired: the end of the import sees to it.
                    Ok(()) | Err(GmailError::NotFound(_)) => {}
                    Err(e) => return Err(e),
                }
                emit(sink, SyncEvent::Live(false)).await?;
                looked = Some(Instant::now());
            }
            let imp = cur.import.as_mut().expect("importing");
            let step = if imp.rescan { u32::MAX } else { STEP };
            let page = self.api.list_messages(imp.page_token.as_deref(), step).await?;
            if imp.total.is_none() {
                imp.total = page.result_size_estimate;
            }
            let rescan = imp.rescan;
            let ids = page.messages.iter().map(|m| m.id.clone()).collect();
            let fetched = self
                .fetch_many(ids, if rescan { "minimal" } else { "raw" })
                .await?;
            let msgs: Vec<Message> = fetched.into_iter().filter_map(|(_, m)| m).collect();
            let refs: Vec<RemoteMessageRef> = msgs.iter().map(labels::to_ref).collect();
            self.check_unknown_labels(&refs.iter().collect::<Vec<_>>(), sink)
                .await?;
            for (m, r) in msgs.iter().zip(refs) {
                let raw = if rescan { None } else { Self::raw_of(m)? };
                emit(sink, SyncEvent::Upsert { message: r, raw }).await?;
            }

            let imp = cur.import.as_mut().expect("importing");
            imp.fetched += msgs.len() as u64;
            imp.page_token = page.next_page_token;
            imp.done = imp.page_token.is_none();
            // The engine marks the import complete once done >= total, and the
            // estimate is only an estimate: never let it finish early.
            let total = if imp.done {
                imp.fetched
            } else {
                imp.total.unwrap_or(0).max(imp.fetched + 1)
            };
            emit(
                sink,
                SyncEvent::Progress {
                    done: imp.fetched,
                    total: Some(total),
                },
            )
            .await?;
            if imp.done && rescan {
                emit(sink, SyncEvent::RescanEnd).await?;
            }
            checkpoint(sink, cur).await?;
        }
        Ok(())
    }

    /// Replay `users.history.list` from the cursor's history id.
    async fn incremental(
        &self,
        cur: &mut GmailCursor,
        sink: &mut dyn SyncSink,
    ) -> Result<(), GmailError> {
        self.ensure_labels(sink).await?;
        let mut page_token: Option<String> = None;
        loop {
            let page = self
                .api
                .history(&cur.history_id, page_token.as_deref())
                .await?;
            let changes = coalesce(&page.history);

            let mut want_raw = Vec::new();
            let mut want_min = Vec::new();
            for (id, c) in &changes {
                match c {
                    Change::Added => want_raw.push(id.clone()),
                    Change::Labels => want_min.push(id.clone()),
                    Change::Deleted => {}
                }
            }
            let mut got: HashMap<String, Option<Message>> = self
                .fetch_many(want_raw, "raw")
                .await?
                .into_iter()
                .collect();
            got.extend(self.fetch_many(want_min, "minimal").await?);

            let mut events = Vec::new();
            for (id, c) in changes {
                let ev = match (c, got.remove(&id).flatten()) {
                    (Change::Deleted, _) | (_, None) => Some(SyncEvent::Remove { remote_id: id }),
                    // New mail straight into Spam/Trash is not mirrored unless configured.
                    (Change::Added, Some(m)) if self.excluded(&m) => None,
                    (Change::Added, Some(m)) => Some(SyncEvent::Upsert {
                        message: labels::to_ref(&m),
                        raw: Self::raw_of(&m)?,
                    }),
                    (Change::Labels, Some(m)) if self.excluded(&m) => {
                        Some(SyncEvent::Remove { remote_id: id })
                    }
                    // Upsert without body rather than Update: identical for known copies
                    // (the store just updates memberships/flags), and a message we never
                    // stored (e.g. restored from Trash/Spam) gets fetched instead of dropped.
                    (Change::Labels, Some(m)) => Some(SyncEvent::Upsert {
                        message: labels::to_ref(&m),
                        raw: None,
                    }),
                };
                events.extend(ev);
            }
            let refs: Vec<&RemoteMessageRef> = events
                .iter()
                .filter_map(|e| match e {
                    SyncEvent::Upsert { message, .. } => Some(message),
                    _ => None,
                })
                .collect();
            self.check_unknown_labels(&refs, sink).await?;
            for e in events {
                emit(sink, e).await?;
            }

            if let Some(last) = page.history.last() {
                cur.advance(&last.id);
            }
            page_token = page.next_page_token;
            if page_token.is_none() {
                if let Some(h) = page.history_id.as_deref() {
                    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
                    cur.reach(h, now.as_secs());
                }
                checkpoint(sink, cur).await?;
                return Ok(());
            }
            checkpoint(sink, cur).await?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{HistoryMessage, MessageId};

    fn hm(id: &str) -> HistoryMessage {
        HistoryMessage {
            message: MessageId { id: id.into() },
        }
    }

    #[test]
    fn coalescing() {
        let h = vec![
            History {
                id: "1".into(),
                messages_added: vec![hm("a"), hm("b")],
                messages_deleted: vec![],
                labels_added: vec![],
                labels_removed: vec![],
            },
            History {
                id: "2".into(),
                messages_added: vec![],
                messages_deleted: vec![],
                labels_added: vec![hm("a"), hm("c")],
                labels_removed: vec![],
            },
            History {
                id: "3".into(),
                messages_added: vec![],
                messages_deleted: vec![hm("b")],
                labels_added: vec![],
                labels_removed: vec![hm("c")],
            },
        ];
        let out = coalesce(&h);
        let kinds: Vec<(&str, u8)> = out
            .iter()
            .map(|(id, c)| {
                (
                    id.as_str(),
                    match c {
                        Change::Labels => 0,
                        Change::Added => 1,
                        Change::Deleted => 2,
                    },
                )
            })
            .collect();
        assert_eq!(kinds, vec![("a", 1), ("b", 2), ("c", 0)]);
    }

    #[test]
    fn follows_google_only_after_a_while() {
        let mut c = GmailCursor { history_id: "10".into(), import: None, ahead: None };
        c.reach("10", 0);
        assert_eq!((c.history_id.as_str(), c.reached()), ("10", "10"));
        c.reach("15", 0);
        c.reach("15", LAG_SECS - 1);
        assert_eq!((c.history_id.as_str(), c.reached()), ("10", "15"));
        c.reach("17", LAG_SECS);
        assert_eq!((c.history_id.as_str(), c.reached()), ("15", "17"));
        // The change came after all.
        c.advance("17");
        c.reach("17", LAG_SECS + 1);
        assert_eq!((c.history_id.as_str(), &c.ahead), ("17", &None));
    }

    #[test]
    fn cursor_roundtrip() {
        let c = GmailCursor {
            ahead: None,
            history_id: "42".into(),
            import: Some(ImportState {
                page_token: Some("p2".into()),
                done: false,
                fetched: 3,
                total: Some(9),
                rescan: false,
            }),
        };
        let s = c.to_sync();
        assert_eq!(s.0["history_id"], "42");
        assert_eq!(s.0["import"]["page_token"], "p2");
        assert_eq!(s.0["import"]["done"], false);
        assert!(s.0["import"].get("rescan").is_none());
        assert_eq!(GmailCursor::from_sync(&s), Some(c));
        assert_eq!(GmailCursor::from_sync(&SyncCursor::default()), None);
        assert_eq!(
            GmailCursor::from_sync(&SyncCursor(serde_json::json!({"imap": 1}))),
            None
        );
    }
}
