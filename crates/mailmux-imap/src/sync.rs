//! The IMAP sync state machine: first-run import (newest first, resumable) and
//! incremental sync (new UIDs, flag changes, deletions, UIDVALIDITY resets).

use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mailmux_core::{Flags, MailboxRole, RemoteMailbox, RemoteMessageRef, SyncCursor, SyncEvent, SyncSink};
use serde::{Deserialize, Serialize};

use crate::client::{FetchItem, ImapSession, ListItem};
use crate::config::ImapConfig;
use crate::error::ImapError;
use crate::roles::{detect_role, display_name};
use crate::uidset::{seq_set, UidSet};

/// Separator inside IMAP remote ids: `"{mailbox}\u{1F}{uidvalidity}\u{1F}{uid}"`.
pub const REMOTE_ID_SEP: char = '\u{1F}';

pub fn make_remote_id(mailbox: &str, uidvalidity: u32, uid: u32) -> String {
    format!("{mailbox}{REMOTE_ID_SEP}{uidvalidity}{REMOTE_ID_SEP}{uid}")
}

/// Split a remote id into `(mailbox, uidvalidity, uid)`.
pub fn parse_remote_id(id: &str) -> Result<(String, u32, u32), ImapError> {
    let mut it = id.rsplitn(3, REMOTE_ID_SEP);
    let uid = it.next().and_then(|u| u.parse().ok());
    let validity = it.next().and_then(|v| v.parse().ok());
    let mailbox = it.next();
    match (mailbox, validity, uid) {
        (Some(m), Some(v), Some(u)) if !m.is_empty() => Ok((m.to_string(), v, u)),
        _ => Err(ImapError::Invalid(format!("not an IMAP remote id: {id:?}"))),
    }
}

const CURSOR_VERSION: u32 = 1;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct CursorState {
    #[serde(default)]
    pub v: u32,
    #[serde(default)]
    pub folders: BTreeMap<String, FolderState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct FolderState {
    pub uidvalidity: u32,
    /// Highest UID covered (UIDNEXT-1 snapshot at first sight, then max fetched).
    pub highest_uid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highestmodseq: Option<u64>,
    /// First-run import still pending for UIDs below this value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import_floor: Option<u32>,
    /// UIDs we have reported and not removed (range-compressed).
    #[serde(default)]
    pub known: UidSet,
    /// Unix time of the last full flag re-read (servers without CONDSTORE).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_flag_scan: Option<u64>,
    /// UIDs of messages the server would not hand over, asked for again
    /// every `MISSED_AGAIN_SECS`.
    #[serde(default, skip_serializing_if = "UidSet::is_empty")]
    pub missed: UidSet,
    /// Unix time when they were last asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missed_at: Option<u64>,
}

impl FolderState {
    fn add_missed(&mut self, missed: UidSet) {
        if !missed.is_empty() {
            self.missed_at.get_or_insert_with(now_secs);
            self.missed.insert_all(missed.iter());
        }
    }
}

impl CursorState {
    pub fn from_cursor(c: Option<&SyncCursor>) -> Result<Self, ImapError> {
        match c {
            None => Ok(CursorState { v: CURSOR_VERSION, ..Default::default() }),
            Some(c) if c.0.is_null() => Ok(CursorState { v: CURSOR_VERSION, ..Default::default() }),
            Some(c) => serde_json::from_value(c.0.clone()).map_err(|e| ImapError::Invalid(format!("corrupt IMAP sync cursor: {e}"))),
        }
    }
    pub fn to_cursor(&self) -> SyncCursor {
        SyncCursor(serde_json::to_value(self).unwrap_or_default())
    }
}

pub(crate) fn to_flags(raw: &[String]) -> Flags {
    let mut f = Flags::default();
    for s in raw {
        match s.to_ascii_lowercase().as_str() {
            "\\seen" => f.seen = true,
            "\\flagged" => f.flagged = true,
            "\\answered" => f.answered = true,
            "\\draft" => f.draft = true,
            other if other.starts_with('\\') => {}
            _ => f.keywords.push(s.clone()),
        }
    }
    f
}

/// What to STORE so that a message is as read and starred as `f` says. The
/// rest is only ever added: other programs keep marks of their own there.
pub(crate) fn flag_changes(f: &Flags) -> Result<Vec<String>, ImapError> {
    let (mut on, mut off): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
    for (set, flag) in [(f.seen, "\\Seen"), (f.flagged, "\\Flagged")] {
        if set { on.push(flag) } else { off.push(flag) }
    }
    if f.answered {
        on.push("\\Answered");
    }
    for k in &f.keywords {
        let ok = !k.is_empty()
            && !k.starts_with('\\')
            && k.bytes().all(|b| b > 0x20 && b < 0x7f && !b"(){%*\"\\]".contains(&b));
        if !ok {
            return Err(ImapError::Invalid(format!("keyword {k:?} is not a valid IMAP atom")));
        }
        on.push(k);
    }
    let changes = [("+", on), ("-", off)].into_iter().filter(|(_, flags)| !flags.is_empty());
    Ok(changes.map(|(sign, flags)| format!("{sign}FLAGS.SILENT ({})", flags.join(" "))).collect())
}

pub(crate) fn to_remote_mailboxes(list: &[ListItem]) -> Vec<RemoteMailbox> {
    list.iter()
        .map(|l| RemoteMailbox {
            remote_id: l.name.clone(),
            name: display_name(&l.name, l.delimiter.as_deref()),
            role: detect_role(&l.name, l.delimiter.as_deref(), &l.attrs),
            delimiter: l.delimiter.clone(),
            selectable: !l.attrs.iter().any(|a| a == "\\noselect" || a == "\\nonexistent"),
        })
        .collect()
}

fn role_rank(r: MailboxRole) -> u8 {
    match r {
        MailboxRole::Inbox => 0,
        MailboxRole::Sent => 1,
        MailboxRole::Drafts => 2,
        MailboxRole::Archive => 3,
        MailboxRole::Custom => 4,
        MailboxRole::Starred | MailboxRole::Important => 5,
        MailboxRole::All => 6,
        MailboxRole::Spam => 7,
        MailboxRole::Trash => 8,
    }
}

/// Folders to sync, in import order.
pub(crate) fn sync_targets(cfg: &ImapConfig, boxes: &[RemoteMailbox]) -> Vec<String> {
    let mut t: Vec<&RemoteMailbox> = boxes
        .iter()
        .filter(|b| b.selectable)
        .filter(|b| cfg.folder_selected(&b.remote_id))
        .filter(|b| cfg.include_spam_trash || !matches!(b.role, MailboxRole::Spam | MailboxRole::Trash))
        .collect();
    t.sort_by(|a, b| role_rank(a.role).cmp(&role_rank(b.role)).then_with(|| a.remote_id.cmp(&b.remote_id)));
    t.into_iter().map(|b| b.remote_id.clone()).collect()
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

const BODY_ITEMS: &str = "(UID FLAGS BODY.PEEK[])";
const FLAG_ITEMS: &str = "(UID FLAGS)";
const FLAG_SCAN_CHUNK: usize = 1000;
const MISSED_AGAIN_SECS: u64 = 6 * 3600;
/// Asking for each of them can cost two connections.
const MISSED_AT_ONCE: usize = 20;

pub(crate) struct SyncRun<'a> {
    pub cfg: &'a ImapConfig,
    pub conn: &'a mut ImapSession,
    pub sink: &'a mut dyn SyncSink,
    pub state: CursorState,
    done: u64,
    total: Option<u64>,
    /// The Inbox, where an import looks for new mail every `live_interval`.
    inbox: Option<String>,
    live_interval: Duration,
    looked: Instant,
}

impl<'a> SyncRun<'a> {
    pub fn new(cfg: &'a ImapConfig, conn: &'a mut ImapSession, sink: &'a mut dyn SyncSink, state: CursorState, live_interval: Duration) -> Self {
        SyncRun { cfg, conn, sink, state, done: 0, total: None, inbox: None, live_interval, looked: Instant::now() }
    }

    async fn emit(&mut self, ev: SyncEvent) -> Result<(), ImapError> {
        self.sink.event(ev).await.map_err(ImapError::Sink)
    }

    async fn checkpoint(&mut self) -> Result<(), ImapError> {
        self.state.v = CURSOR_VERSION;
        let c = self.state.to_cursor();
        self.sink.checkpoint(&c).await.map_err(ImapError::Sink)
    }

    fn msg_ref(mailbox: &str, uidvalidity: u32, item: &FetchItem) -> RemoteMessageRef {
        RemoteMessageRef {
            remote_id: make_remote_id(mailbox, uidvalidity, item.uid),
            mailboxes: vec![mailbox.to_string()],
            flags: to_flags(&item.flags),
            thread_hint: None,
        }
    }

    pub async fn run(&mut self) -> Result<(), ImapError> {
        let list = self.conn.list().await?;
        let boxes = to_remote_mailboxes(&list);
        self.emit(SyncEvent::Mailboxes(boxes.clone())).await?;
        let targets = sync_targets(self.cfg, &boxes);
        self.inbox = boxes.iter().find(|b| b.role == MailboxRole::Inbox).map(|b| b.remote_id.clone());

        // Folders that disappeared (deleted remotely or now filtered out).
        let gone: Vec<String> = self.state.folders.keys().filter(|k| !targets.contains(k)).cloned().collect();
        for name in &gone {
            if let Some(fs) = self.state.folders.remove(name) {
                for uid in fs.known.iter() {
                    self.emit(SyncEvent::Remove { remote_id: make_remote_id(name, fs.uidvalidity, uid) }).await?;
                }
            }
        }
        if !gone.is_empty() {
            self.checkpoint().await?;
        }

        // Size the import for the progress view.
        let mut total = 0u64;
        let mut importing = false;
        for t in &targets {
            let pending = match self.state.folders.get(t) {
                None => Some(0),
                Some(fs) if fs.import_floor.is_some() => Some(fs.known.len()),
                _ => None,
            };
            if let Some(already) = pending {
                importing = true;
                match self.conn.status(t).await {
                    Ok(st) => total += u64::from(st.messages.unwrap_or(0)).saturating_sub(already),
                    Err(e) if self.refused(&e) => tracing::debug!(mailbox = %t, error = %e, "no STATUS"),
                    Err(e) => return Err(e),
                }
            }
        }
        if importing {
            self.total = Some(total);
            self.emit(SyncEvent::Progress { done: 0, total: self.total }).await?;
        }

        let mut shut = Vec::new();
        for t in &targets {
            let done = match self.sync_folder(t).await {
                Ok(()) => self.import_backlog(t).await,
                e => e,
            };
            match done {
                // One folder that cannot be opened (no permission, damaged on
                // the server) must not keep the others from syncing. The next
                // sync tries it again.
                Err(e) if self.refused(&e) && self.inbox.as_ref() != Some(t) => {
                    tracing::warn!(mailbox = %t, error = %e, "the server refuses this folder; skipped");
                    shut.push(boxes.iter().find(|b| b.remote_id == *t).map_or(t, |b| &b.name).clone());
                }
                d => d?,
            }
        }
        if importing {
            self.emit(SyncEvent::Progress { done: self.done, total: self.total }).await?;
        }
        let messages = self.state.folders.values().map(|f| f.missed.len()).sum();
        self.emit(SyncEvent::Missing { messages, folders: shut }).await?;
        self.checkpoint().await
    }

    /// The server answered "no", and the connection is still good.
    fn refused(&self, e: &ImapError) -> bool {
        match e {
            ImapError::No(_) | ImapError::Bad(_) | ImapError::NotFound(_) => true,
            // `[UNAVAILABLE]`, `[SERVERBUG]` and the like; also what a failed
            // connection is, which leaves none open.
            ImapError::Connect(_) => self.conn.is_open(),
            _ => false,
        }
    }

    /// The messages `uids` of the selected folder, with their text. Those that
    /// the server cannot read go to `missed`: some servers say so, others
    /// (Dovecot) close the connection, at each new try.
    async fn fetch_bodies(&mut self, name: &str, uidvalidity: u32, uids: &[u32], missed: &mut UidSet) -> Result<Vec<FetchItem>, ImapError> {
        let lost = |e: &ImapError| matches!(e, ImapError::ConnectionLost | ImapError::Io(_));
        match self.conn.uid_fetch(&seq_set(uids), BODY_ITEMS, None).await {
            Ok((items, _)) => return Ok(items),
            Err(e) if lost(&e) => self.conn.drop_session(),
            Err(e) if self.refused(&e) => {}
            Err(e) => return Err(e),
        }
        let mut out = Vec::new();
        let mut left_out = Vec::new();
        let mut unavailable = None;
        for &uid in uids {
            let mut tries = 0;
            loop {
                if !self.conn.is_open() {
                    *self.conn = ImapSession::connect(self.cfg).await?;
                    if self.conn.select(name, true, None).await?.uidvalidity != uidvalidity {
                        return Err(ImapError::ConnectionLost);
                    }
                }
                tries += 1;
                let e = match self.conn.uid_fetch(&uid.to_string(), BODY_ITEMS, None).await {
                    Ok((items, _)) => {
                        out.extend(items);
                        break;
                    }
                    Err(e) => e,
                };
                if lost(&e) {
                    self.conn.drop_session();
                    // Once can be the network.
                    if tries < 2 {
                        continue;
                    }
                } else if !self.refused(&e) {
                    return Err(e);
                }
                tracing::warn!(mailbox = name, uid, error = %e, "the server cannot hand over this message; left out for now");
                left_out.push(uid);
                unavailable = matches!(e, ImapError::Connect(_)).then_some(e);
                break;
            }
        }
        if !self.conn.is_open() {
            *self.conn = ImapSession::connect(self.cfg).await?;
            self.conn.select(name, true, None).await?;
        }
        // Not one of many: that is the server having a bad time.
        if left_out.len() >= 5 && left_out.len() == uids.len() {
            if let Some(e) = unavailable {
                return Err(e);
            }
        }
        missed.insert_all(left_out);
        Ok(out)
    }

    /// Asks again for what the server could not hand over.
    async fn retry_missed(&mut self, name: &str, fs: &mut FolderState) -> Result<(), ImapError> {
        let now = now_secs();
        if fs.missed.is_empty() || fs.missed_at.is_some_and(|t| now.saturating_sub(t) < MISSED_AGAIN_SECS) {
            return Ok(());
        }
        fs.missed_at = Some(now);
        let all: Vec<u32> = fs.missed.iter().collect();
        let from = (now / MISSED_AGAIN_SECS) as usize * MISSED_AT_ONCE % all.len();
        let uids: Vec<u32> = all.iter().cycle().skip(from).take(all.len().min(MISSED_AT_ONCE)).copied().collect();
        let mut still = UidSet::default();
        let mut items = self.fetch_bodies(name, fs.uidvalidity, &uids, &mut still).await?;
        for item in items.iter_mut() {
            let raw = item.body.take();
            self.emit(SyncEvent::Upsert { message: Self::msg_ref(name, fs.uidvalidity, item), raw }).await?;
        }
        fs.known.insert_all(items.iter().map(|i| i.uid));
        fs.missed = fs.missed.difference(&UidSet::from_uids(uids));
        fs.missed.insert_all(still.iter());
        Ok(())
    }

    /// Everything but the import. Leaves the folder selected.
    async fn sync_folder(&mut self, name: &str) -> Result<(), ImapError> {
        let prev = self.state.folders.get(name).cloned();
        let qparam = prev
            .as_ref()
            .filter(|_| self.conn.qresync_enabled())
            .and_then(|p| p.highestmodseq.map(|m| (p.uidvalidity, m)));
        let sel = self.conn.select(name, true, qparam).await?;

        let mut fs = match prev {
            Some(p) if p.uidvalidity == sel.uidvalidity => p,
            other => {
                if other.is_some() {
                    tracing::info!(mailbox = name, "UIDVALIDITY changed; re-syncing folder");
                    self.emit(SyncEvent::MailboxReset { mailbox: name.to_string() }).await?;
                    *self.total.get_or_insert(0) += u64::from(sel.exists);
                }
                let top = match sel.uidnext {
                    Some(n) if n > 0 => n - 1,
                    _ => self.conn.uid_search("ALL").await?.last().copied().unwrap_or(0),
                };
                let fs = FolderState {
                    uidvalidity: sel.uidvalidity,
                    highest_uid: top,
                    highestmodseq: sel.highestmodseq,
                    import_floor: (top > 0).then_some(top + 1),
                    known: UidSet::default(),
                    last_flag_scan: Some(now_secs()),
                    missed: UidSet::default(),
                    missed_at: None,
                };
                self.state.folders.insert(name.to_string(), fs);
                self.checkpoint().await?;
                return Ok(());
            }
        };

        let uidvalidity = fs.uidvalidity;
        let old_top = fs.highest_uid;
        let qresync_used = qparam.is_some();

        if qresync_used {
            let vanished = fs.known.intersect(&UidSet::from_inclusive(&sel.vanished));
            for uid in vanished.iter() {
                self.emit(SyncEvent::Remove { remote_id: make_remote_id(name, uidvalidity, uid) }).await?;
            }
            fs.known = fs.known.difference(&vanished);
            for item in &sel.changed {
                if fs.known.contains(item.uid) {
                    self.emit(SyncEvent::Update(Self::msg_ref(name, uidvalidity, item))).await?;
                }
            }
        }

        // New messages, oldest first so highest_uid can advance per batch.
        let new: Vec<u32> = self
            .conn
            .uid_search(&format!("UID {}:*", old_top + 1))
            .await?
            .into_iter()
            .filter(|u| *u > old_top)
            .collect();
        for chunk in new.chunks(self.cfg.batch_size.max(1) as usize) {
            let mut missed = UidSet::default();
            let mut items = self.fetch_bodies(name, uidvalidity, chunk, &mut missed).await?;
            fs.add_missed(missed);
            items.sort_by_key(|i| i.uid);
            for item in items.iter_mut() {
                let raw = item.body.take();
                self.emit(SyncEvent::Upsert { message: Self::msg_ref(name, uidvalidity, item), raw }).await?;
            }
            fs.known.insert_all(items.iter().map(|i| i.uid));
            fs.highest_uid = fs.highest_uid.max(chunk.iter().copied().max().unwrap_or(0));
            self.state.folders.insert(name.to_string(), fs.clone());
            self.checkpoint().await?;
        }

        if !qresync_used && !fs.known.is_empty() && old_top > 0 {
            // Flag changes.
            match (self.conn.capabilities().condstore(), fs.highestmodseq) {
                (true, Some(m)) => {
                    let (items, _) = self
                        .conn
                        .uid_fetch(&format!("1:{old_top}"), FLAG_ITEMS, Some(&format!("CHANGEDSINCE {m}")))
                        .await?;
                    for item in &items {
                        if fs.known.contains(item.uid) {
                            self.emit(SyncEvent::Update(Self::msg_ref(name, uidvalidity, item))).await?;
                        }
                    }
                }
                _ => {
                    let due = fs
                        .last_flag_scan
                        .is_none_or(|t| now_secs().saturating_sub(t) >= self.cfg.flag_rescan_interval_secs);
                    if due {
                        let known: Vec<u32> = fs.known.iter().filter(|u| *u <= old_top).collect();
                        for chunk in known.chunks(FLAG_SCAN_CHUNK) {
                            let (items, _) = self.conn.uid_fetch(&seq_set(chunk), FLAG_ITEMS, None).await?;
                            for item in &items {
                                self.emit(SyncEvent::Update(Self::msg_ref(name, uidvalidity, item))).await?;
                            }
                        }
                        fs.last_flag_scan = Some(now_secs());
                    }
                }
            }
            // Deletions: diff of known UIDs against the server's current set.
            let current = UidSet::from_uids(self.conn.uid_search(&format!("UID 1:{old_top}")).await?);
            let below = UidSet::from_inclusive(std::slice::from_ref(&(1..=old_top)));
            let removed = fs.known.intersect(&below).difference(&current);
            for uid in removed.iter() {
                self.emit(SyncEvent::Remove { remote_id: make_remote_id(name, uidvalidity, uid) }).await?;
            }
            fs.known = fs.known.difference(&removed);
        }

        self.retry_missed(name, &mut fs).await?;
        if self.conn.capabilities().condstore() {
            fs.highestmodseq = sel.highestmodseq.or(fs.highestmodseq);
        }
        self.state.folders.insert(name.to_string(), fs);
        self.checkpoint().await
    }

    /// During an import, new mail does not wait for the end. False if the
    /// folder `name`, selected again, is no longer the one it was.
    async fn look_for_new(&mut self, name: &str, uidvalidity: u32) -> Result<bool, ImapError> {
        self.looked = Instant::now();
        // Not before its own import has begun.
        let Some(inbox) = self.inbox.clone().filter(|i| self.state.folders.contains_key(i)) else { return Ok(true) };
        self.emit(SyncEvent::Live(true)).await?;
        let r = self.sync_folder(&inbox).await;
        self.emit(SyncEvent::Live(false)).await?;
        r?;
        if inbox == name {
            return Ok(self.state.folders.get(name).is_some_and(|f| f.uidvalidity == uidvalidity));
        }
        Ok(self.conn.select(name, true, None).await?.uidvalidity == uidvalidity)
    }

    /// Continue (or start) the newest-first import below `import_floor`.
    async fn import_backlog(&mut self, name: &str) -> Result<(), ImapError> {
        let Some(mut fs) = self.state.folders.get(name).cloned() else { return Ok(()) };
        let Some(floor) = fs.import_floor else { return Ok(()) };
        if floor > 1 {
            let mut uids: Vec<u32> = self
                .conn
                .uid_search(&format!("UID 1:{}", floor - 1))
                .await?
                .into_iter()
                .filter(|u| *u < floor)
                .collect();
            uids.reverse();
            for chunk in uids.chunks(self.cfg.batch_size.max(1) as usize) {
                let mut missed = UidSet::default();
                let mut items = self.fetch_bodies(name, fs.uidvalidity, chunk, &mut missed).await?;
                fs.add_missed(missed);
                items.sort_by_key(|i| std::cmp::Reverse(i.uid));
                for item in items.iter_mut() {
                    let raw = item.body.take();
                    self.emit(SyncEvent::Upsert { message: Self::msg_ref(name, fs.uidvalidity, item), raw }).await?;
                }
                fs.known.insert_all(items.iter().map(|i| i.uid));
                fs.import_floor = chunk.iter().copied().min();
                self.done += chunk.len() as u64;
                self.state.folders.insert(name.to_string(), fs.clone());
                self.emit(SyncEvent::Progress { done: self.done, total: self.total }).await?;
                self.checkpoint().await?;
                if self.looked.elapsed() >= self.live_interval {
                    if !self.look_for_new(name, fs.uidvalidity).await? {
                        return Ok(()); // The next sync goes on.
                    }
                    if let Some(now) = self.state.folders.get(name) {
                        fs = now.clone();
                    }
                }
            }
        }
        fs.import_floor = None;
        self.state.folders.insert(name.to_string(), fs);
        self.checkpoint().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_ids() {
        let id = make_remote_id("Archive/2020", 42, 7);
        assert_eq!(id, "Archive/2020\u{1F}42\u{1F}7");
        assert_eq!(parse_remote_id(&id).unwrap(), ("Archive/2020".into(), 42, 7));
        assert!(parse_remote_id("nope").is_err());
        assert!(parse_remote_id("\u{1F}1\u{1F}2").is_err());
    }

    #[test]
    fn flag_mapping() {
        let f = to_flags(&["\\Seen".into(), "\\Recent".into(), "$Forwarded".into(), "\\Deleted".into()]);
        assert!(f.seen && !f.flagged);
        assert_eq!(f.keywords, vec!["$Forwarded".to_string()]);
        let c = |f: Flags| flag_changes(&f);
        assert_eq!(c(Flags { seen: true, flagged: true, keywords: vec!["$Work".into()], ..Default::default() }).unwrap(), ["+FLAGS.SILENT (\\Seen \\Flagged $Work)"]);
        assert_eq!(c(Flags { seen: true, answered: true, ..Default::default() }).unwrap(), ["+FLAGS.SILENT (\\Seen \\Answered)", "-FLAGS.SILENT (\\Flagged)"]);
        assert_eq!(c(Flags::default()).unwrap(), ["-FLAGS.SILENT (\\Seen \\Flagged)"]);
        assert!(c(Flags { keywords: vec!["bad word".into()], ..Default::default() }).is_err());
    }

    #[test]
    fn cursor_roundtrip() {
        let mut st = CursorState::from_cursor(None).unwrap();
        st.folders.insert(
            "INBOX".into(),
            FolderState {
                uidvalidity: 1,
                highest_uid: 10,
                highestmodseq: Some(5),
                import_floor: None,
                known: UidSet::from_uids(vec![1, 2, 3, 9]),
                last_flag_scan: None,
                missed: UidSet::default(),
                missed_at: None,
            },
        );
        let c = st.to_cursor();
        assert_eq!(c.0["folders"]["INBOX"]["known"], "1:3,9");
        let back = CursorState::from_cursor(Some(&c)).unwrap();
        assert_eq!(back.folders["INBOX"].highestmodseq, Some(5));
        assert!(CursorState::from_cursor(Some(&SyncCursor(serde_json::json!({"folders": 3})))).is_err());
    }

    #[test]
    fn targets_filtering() {
        let mk = |n: &str, role| RemoteMailbox { remote_id: n.into(), name: n.into(), role, delimiter: Some("/".into()), selectable: true };
        let boxes = vec![
            mk("Trash", MailboxRole::Trash),
            mk("Work", MailboxRole::Custom),
            mk("INBOX", MailboxRole::Inbox),
            mk("Junk", MailboxRole::Spam),
            mk("Sent", MailboxRole::Sent),
            RemoteMailbox { selectable: false, ..mk("Parent", MailboxRole::Custom) },
        ];
        let mut cfg = crate::ImapConfig::new(
            "h",
            1,
            crate::Security::Tls,
            "u",
            crate::ImapAuth::Password { password: "p".into() },
            crate::SmtpConfig { host: "h".into(), port: 1, security: crate::Security::Tls, username: None, pinned_fingerprint: None },
        );
        assert_eq!(sync_targets(&cfg, &boxes), vec!["INBOX", "Sent", "Work", "Junk", "Trash"]);
        cfg.include_spam_trash = false;
        assert_eq!(sync_targets(&cfg, &boxes), vec!["INBOX", "Sent", "Work"]);
        cfg.include_spam_trash = true;
        cfg.exclude_folders = vec!["Wo*".into()];
        assert_eq!(sync_targets(&cfg, &boxes), vec!["INBOX", "Sent", "Junk", "Trash"]);
    }
}
