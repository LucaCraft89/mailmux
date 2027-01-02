//! Import, changes since a state, and re-listing when that state is lost.
//!
//! Cursor:
//! ```json
//! { "state": "s12", "import": { "anchor": "M7", "at": "2026-01-02T03:04:05Z", "done": false, "fetched": 200, "total": 5120, "rescan": false } }
//! ```
//! `state` is taken before listing starts, so what changes during a long
//! import is replayed by the first `Email/changes`.

use bytes::Bytes;
use futures::{StreamExt, TryStreamExt};
use std::time::Instant;

use mailmux_core::{RemoteMailbox, SyncCursor, SyncEvent, SyncSink};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::JmapError;
use crate::mailboxes::{emails, mailboxes, Email, PROPERTIES};
use crate::JmapProvider;

/// Messages per page.
const PAGE: usize = 50;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JmapCursor {
    /// `Email` state.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import: Option<ImportState>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportState {
    /// The last message taken; the next page starts after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    /// When it arrived, to go on from if it is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// List only mail that arrived before this: set after `anchor` was lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub fetched: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rescan: bool,
}

impl JmapCursor {
    pub fn from_sync(c: &SyncCursor) -> Option<Self> {
        serde_json::from_value::<JmapCursor>(c.0.clone()).ok().filter(|c| !c.state.is_empty())
    }

    pub fn to_sync(&self) -> SyncCursor {
        SyncCursor(serde_json::to_value(self).expect("cursor serialises"))
    }

    fn importing(&self) -> bool {
        self.import.as_ref().is_some_and(|i| !i.done)
    }
}

async fn emit(sink: &mut dyn SyncSink, e: SyncEvent) -> Result<(), JmapError> {
    sink.event(e).await.map_err(JmapError::Sink)
}

async fn checkpoint(sink: &mut dyn SyncSink, cur: &JmapCursor) -> Result<(), JmapError> {
    sink.checkpoint(&cur.to_sync()).await.map_err(JmapError::Sink)
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|l| l.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn state_of(v: &Value, key: &str) -> Result<String, JmapError> {
    v[key].as_str().map(str::to_string).ok_or_else(|| JmapError::Permanent("the server gave no state".into()))
}

impl JmapProvider {
    /// The mailbox list, remembered for [`JmapProvider::role`].
    pub(crate) async fn fetch_mailboxes(&self) -> Result<Vec<RemoteMailbox>, JmapError> {
        let s = self.api.session().await?;
        let r = self.api.call(vec![("Mailbox/get", json!({ "accountId": s.account, "ids": null }))]).await?;
        let l = mailboxes(&r[0])?;
        *self.boxes.lock().unwrap() = Some(l.clone());
        Ok(l)
    }

    async fn refresh_mailboxes(&self, sink: &mut dyn SyncSink) -> Result<(), JmapError> {
        let l = self.fetch_mailboxes().await?;
        if self.emitted.lock().unwrap().as_ref() != Some(&l) {
            emit(sink, SyncEvent::Mailboxes(l.clone())).await?;
            *self.emitted.lock().unwrap() = Some(l);
        }
        Ok(())
    }

    /// A message can be in a mailbox made after the list was read.
    async fn check_mailboxes(&self, l: &[Email], sink: &mut dyn SyncSink) -> Result<(), JmapError> {
        let new = {
            let known = self.emitted.lock().unwrap();
            let known = known.as_deref().unwrap_or_default();
            l.iter().flat_map(|e| e.mailbox_ids.keys()).any(|id| !known.iter().any(|m| m.remote_id == *id))
        };
        if new {
            self.refresh_mailboxes(sink).await?;
        }
        Ok(())
    }

    pub(crate) async fn get(&self, ids: &[String]) -> Result<Vec<Email>, JmapError> {
        let s = self.api.session().await?;
        let mut out = Vec::with_capacity(ids.len());
        for part in ids.chunks(s.max_get) {
            let r = self.api.call(vec![("Email/get", json!({ "accountId": s.account, "ids": part, "properties": PROPERTIES }))]).await?;
            out.extend(emails(&r[0])?);
        }
        Ok(out)
    }

    /// The source of each; `None` for those gone meanwhile, and `Some(None)`
    /// where the server has an error of its own: the engine asks for that one
    /// again.
    async fn raws(&self, l: &[&Email]) -> Result<Vec<Option<Option<Bytes>>>, JmapError> {
        let n = self.api.session().await?.concurrency;
        futures::stream::iter(l.iter().map(|e| e.blob_id.clone()).collect::<Vec<_>>())
            .map(|blob| async move {
                match self.api.download(&blob).await {
                    Ok(b) => Ok(Some(Some(b))),
                    Err(JmapError::NotFound(_)) => Ok(None),
                    Err(JmapError::Transient(_) | JmapError::Lost(_)) => Ok(Some(None)),
                    Err(e) => Err(e),
                }
            })
            .buffered(n)
            .try_collect()
            .await
    }

    pub(crate) async fn sync_inner(&self, cursor: Option<SyncCursor>, sink: &mut dyn SyncSink) -> Result<SyncCursor, JmapError> {
        let mut cur = match cursor.as_ref().and_then(JmapCursor::from_sync) {
            Some(c) => {
                self.refresh_mailboxes(sink).await?;
                c
            }
            None => self.start(sink, false).await?,
        };
        self.list(&mut cur, sink).await?;
        match self.changes(&mut cur, sink).await {
            Err(JmapError::StateLost) => {
                tracing::warn!("the JMAP server lost our state; listing everything again");
                cur = self.start(sink, true).await?;
                self.list(&mut cur, sink).await?;
                self.changes(&mut cur, sink).await?;
            }
            r => r?,
        }
        Ok(cur.to_sync())
    }

    async fn start(&self, sink: &mut dyn SyncSink, rescan: bool) -> Result<JmapCursor, JmapError> {
        let s = self.api.session().await?;
        let r = self.api.call(vec![("Email/get", json!({ "accountId": s.account, "ids": [] }))]).await?;
        let state = state_of(&r[0], "state")?;
        self.refresh_mailboxes(sink).await?;
        if rescan {
            emit(sink, SyncEvent::RescanStart).await?;
        }
        let cur = JmapCursor { state, import: Some(ImportState { rescan, ..Default::default() }) };
        checkpoint(sink, &cur).await?;
        Ok(cur)
    }

    /// Goes through all messages, newest first, with a checkpoint per page.
    async fn list(&self, cur: &mut JmapCursor, sink: &mut dyn SyncSink) -> Result<(), JmapError> {
        let s = self.api.session().await?;
        let mut looked = Instant::now();
        while cur.importing() {
            if looked.elapsed() >= self.live_interval {
                emit(sink, SyncEvent::Live(true)).await?;
                match self.changes(cur, sink).await {
                    // The end of the import sees to a lost state.
                    Ok(()) | Err(JmapError::StateLost) => {}
                    Err(e) => return Err(e),
                }
                emit(sink, SyncEvent::Live(false)).await?;
                looked = Instant::now();
            }
            let imp = cur.import.as_mut().expect("importing");
            let limit = PAGE.min(s.max_get);
            let mut q = json!({
                "accountId": s.account, "sort": [{ "property": "receivedAt", "isAscending": false }],
                "limit": limit, "calculateTotal": imp.total.is_none(),
            });
            if let Some(b) = &imp.before {
                q["filter"] = json!({ "before": b });
            }
            if let Some(a) = &imp.anchor {
                q["anchor"] = a.clone().into();
                q["anchorOffset"] = 1.into();
            }
            let page = match self.api.call(vec![("Email/query", q)]).await {
                Ok(mut r) => r.remove(0),
                // Deleted meanwhile: go on from the second it arrived in, or
                // from the start if that is not known.
                Err(JmapError::NotFound(_)) if imp.anchor.is_some() => {
                    imp.anchor = None;
                    imp.before = imp.at.as_deref().and_then(a_second_later);
                    if imp.before.is_none() {
                        imp.fetched = 0;
                    }
                    continue;
                }
                Err(e) => return Err(e),
            };
            let ids = strings(&page["ids"]);
            if imp.total.is_none() {
                imp.total = page["total"].as_u64();
            }
            let rescan = imp.rescan;
            let mut l = self.get(&ids).await?;
            // `Email/get` may answer in any order.
            let at = |id: &str| ids.iter().position(|i| i == id);
            l.sort_by_key(|e| at(&e.id));
            self.check_mailboxes(&l, sink).await?;
            let raws = if rescan { vec![Some(None); l.len()] } else { self.raws(&l.iter().collect::<Vec<_>>()).await? };
            for (e, raw) in l.iter().zip(raws) {
                if let Some(raw) = raw {
                    emit(sink, SyncEvent::Upsert { message: e.to_ref(), raw }).await?;
                }
            }
            let imp = cur.import.as_mut().expect("importing");
            imp.fetched += ids.len() as u64;
            // A server may give fewer than asked for; only none is the end.
            imp.done = ids.is_empty();
            if let Some(last) = ids.last() {
                imp.anchor = Some(last.clone());
                imp.at = l.iter().rev().find_map(|e| e.received_at.clone()).or(imp.at.take());
            }
            // The engine takes done >= total as the end.
            let total = if imp.done { imp.fetched } else { imp.total.unwrap_or(0).max(imp.fetched + 1) };
            emit(sink, SyncEvent::Progress { done: imp.fetched, total: Some(total) }).await?;
            if imp.done && rescan {
                emit(sink, SyncEvent::RescanEnd).await?;
            }
            checkpoint(sink, cur).await?;
        }
        Ok(())
    }

    async fn changes(&self, cur: &mut JmapCursor, sink: &mut dyn SyncSink) -> Result<(), JmapError> {
        let s = self.api.session().await?;
        loop {
            let args = json!({ "accountId": s.account, "sinceState": cur.state, "maxChanges": s.max_get });
            let r = match self.api.call(vec![("Email/changes", args)]).await {
                Ok(mut r) => r.remove(0),
                // How Stalwart refuses a state it did not make itself, as
                // after a move to another server.
                Err(JmapError::Permanent(e)) if e.starts_with("invalidArguments") => return Err(JmapError::StateLost),
                Err(e) => return Err(e),
            };
            let (created, updated) = (strings(&r["created"]), strings(&r["updated"]));
            let mut gone = strings(&r["destroyed"]);
            let asked: Vec<String> = created.iter().chain(&updated).cloned().collect();
            let l = self.get(&asked).await?;
            gone.extend(asked.iter().filter(|id| !l.iter().any(|e| e.id == **id)).cloned());
            self.check_mailboxes(&l, sink).await?;
            let new: Vec<&Email> = l.iter().filter(|e| created.contains(&e.id)).collect();
            let raws = self.raws(&new).await?;
            for (e, raw) in new.into_iter().zip(raws) {
                if let Some(raw) = raw {
                    emit(sink, SyncEvent::Upsert { message: e.to_ref(), raw }).await?;
                }
            }
            // Without the source: known ones are updated, others fetched.
            for e in l.iter().filter(|e| !created.contains(&e.id)) {
                emit(sink, SyncEvent::Upsert { message: e.to_ref(), raw: None }).await?;
            }
            for remote_id in gone {
                emit(sink, SyncEvent::Remove { remote_id }).await?;
            }
            let state = state_of(&r, "newState")?;
            let more = r["hasMoreChanges"] == true && state != cur.state;
            if state != cur.state {
                cur.state = state;
                checkpoint(sink, cur).await?;
            }
            if !more {
                return Ok(());
            }
        }
    }
}

/// One second after a JMAP date, to list what arrived up to that second.
fn a_second_later(at: &str) -> Option<String> {
    let t = chrono::DateTime::parse_from_rfc3339(at).ok()?.to_utc() + chrono::Duration::seconds(1);
    Some(t.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_cursors() {
        assert_eq!(a_second_later("2026-12-31T23:59:59Z").unwrap(), "2027-01-01T00:00:00Z");
        assert_eq!(a_second_later("2026-12-31T23:59:59.5+01:00").unwrap(), "2026-12-31T23:00:00Z");
        assert!(a_second_later("yesterday").is_none());
        let c = JmapCursor { state: "s1".into(), import: Some(ImportState { anchor: Some("M1".into()), fetched: 3, ..Default::default() }) };
        assert_eq!(JmapCursor::from_sync(&c.to_sync()), Some(c));
        assert_eq!(JmapCursor::from_sync(&SyncCursor::default()), None);
        assert_eq!(JmapCursor::from_sync(&SyncCursor(json!({ "history_id": "1" }))), None);
    }
}
