//! Incremental threading engine.

use crate::partition::{ancestry, container_key, order_key, partition};
use crate::uf::UnionFind;
use crate::{MessageInput, Override, ThreadingConfig};
use mailmux_core::{MessageId, ThreadId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// An old thread that disappeared because all of its messages joined `into`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadMerge {
    pub from: ThreadId,
    pub into: ThreadId,
}

/// What changed after an engine operation, for updating stored rows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadChanges {
    /// Every message whose thread changed (including newly inserted ones).
    pub assignments: BTreeMap<MessageId, ThreadId>,
    /// Old threads absorbed entirely into another thread.
    pub merged: Vec<ThreadMerge>,
    /// Thread ids that came into existence.
    pub created: Vec<ThreadId>,
    /// Thread ids that no longer exist.
    pub retired: Vec<ThreadId>,
}

impl ThreadChanges {
    pub fn is_empty(&self) -> bool {
        self.assignments.is_empty() && self.created.is_empty() && self.retired.is_empty()
    }

    fn extend(&mut self, other: ThreadChanges) {
        self.assignments.extend(other.assignments);
        self.merged.extend(other.merged);
        self.created.extend(other.created);
        self.retired.extend(other.retired);
    }
}

/// Result of [`Engine::insert`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InsertOutcome {
    pub message: MessageId,
    pub thread: ThreadId,
    /// Other stored copies of the same logical message (same Message-ID,
    /// e.g. the same mail held in Gmail and Outlook).
    pub duplicate_of: Vec<MessageId>,
    pub changes: ThreadChanges,
}

#[derive(Debug, Clone)]
struct Entry {
    input: MessageInput,
    key: String,
    subject_key: Option<String>,
    thread: Option<ThreadId>,
    parent: Option<MessageId>,
}

/// In-memory threading state for all accounts of one user.
#[derive(Debug, Clone, Default)]
pub struct Engine {
    cfg: ThreadingConfig,
    overrides: Vec<Override>,
    entries: HashMap<MessageId, Entry>,
    // Clusters: a monotone union-find over container keys.
    key_nodes: HashMap<String, usize>,
    uf: UnionFind,
    cluster_members: HashMap<usize, Vec<MessageId>>,
    copies: HashMap<String, Vec<MessageId>>,
    subjects: HashMap<String, Vec<MessageId>>,
    threads: HashMap<ThreadId, BTreeSet<MessageId>>,
}

impl Engine {
    pub fn new(cfg: ThreadingConfig) -> Self {
        Self { cfg, ..Default::default() }
    }

    /// Restore from persisted state: messages with their stored thread ids
    /// (kept where still valid) and the user's overrides. Returns the
    /// changes needed to bring stored rows in line.
    pub fn load(
        cfg: ThreadingConfig,
        overrides: Vec<Override>,
        messages: impl IntoIterator<Item = (MessageInput, Option<ThreadId>)>,
    ) -> (Self, ThreadChanges) {
        let mut engine = Self { cfg, overrides, ..Default::default() };
        for (input, thread) in messages {
            let id = input.id;
            engine.entries.insert(id, engine.make_entry(input, thread));
            if let Some(t) = thread {
                engine.threads.entry(t).or_default().insert(id);
            }
        }
        let changes = engine.rebuild();
        (engine, changes)
    }

    pub fn config(&self) -> &ThreadingConfig {
        &self.cfg
    }

    pub fn overrides(&self) -> &[Override] {
        &self.overrides
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, id: MessageId) -> Option<&MessageInput> {
        self.entries.get(&id).map(|e| &e.input)
    }

    pub fn thread_of(&self, id: MessageId) -> Option<ThreadId> {
        self.entries.get(&id).and_then(|e| e.thread)
    }

    /// Nearest real ancestor of the message within its thread (JWZ tree,
    /// loop-safe), for display nesting.
    pub fn parent_of(&self, id: MessageId) -> Option<MessageId> {
        self.entries.get(&id).and_then(|e| e.parent)
    }

    /// Messages of a thread in canonical (date) order.
    pub fn thread_messages(&self, thread: ThreadId) -> Vec<MessageId> {
        let mut v: Vec<&MessageInput> = self
            .threads
            .get(&thread)
            .into_iter()
            .flatten()
            .filter_map(|id| self.get(*id))
            .collect();
        v.sort_by_key(|m| order_key(m));
        v.into_iter().map(|m| m.id).collect()
    }

    pub fn threads(&self) -> impl Iterator<Item = ThreadId> + '_ {
        self.threads.keys().copied()
    }

    pub fn thread_count(&self) -> usize {
        self.threads.len()
    }

    /// Other stored copies of the same logical message (same Message-ID).
    pub fn logical_copies(&self, id: MessageId) -> Vec<MessageId> {
        let Some(e) = self.entries.get(&id) else { return Vec::new() };
        let mut v: Vec<MessageId> = self
            .copies
            .get(&e.key)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&m| m != id)
            .collect();
        v.sort();
        v
    }

    /// Insert (or update) a message and rethread its cluster.
    pub fn insert(&mut self, input: MessageInput) -> InsertOutcome {
        let id = input.id;
        let old_thread = self.entries.get(&id).and_then(|e| e.thread);
        let old_key = self.entries.get(&id).map(|e| e.key.clone());
        if self.entries.contains_key(&id) {
            self.unindex(id);
        }
        let entry = self.make_entry(input, old_thread);
        self.entries.insert(id, entry);
        if let Some(k) = old_key {
            // Keep the old cluster attached so it is rethreaded too.
            let (a, b) = (self.node(&k), self.node(&self.entries[&id].key.clone()));
            self.cluster_union(a, b);
        }
        let root = self.link(id);
        let changes = self.recompute(root);
        InsertOutcome {
            message: id,
            thread: self.entries[&id].thread.expect("assigned by recompute"),
            duplicate_of: self.logical_copies(id),
            changes,
        }
    }

    /// Remove a message (e.g. expunged everywhere) and rethread its cluster.
    pub fn remove(&mut self, id: MessageId) -> ThreadChanges {
        let Some(entry) = self.entries.get(&id) else { return ThreadChanges::default() };
        let (key, old_thread) = (entry.key.clone(), entry.thread);
        let node = self.node(&key);
        let root = self.uf.find(node);
        self.unindex(id);
        if let Some(m) = self.cluster_members.get_mut(&root) {
            m.retain(|x| *x != id);
        }
        self.entries.remove(&id);
        let mut retired_here = None;
        if let Some(t) = old_thread {
            if let Some(set) = self.threads.get_mut(&t) {
                set.remove(&id);
                if set.is_empty() {
                    self.threads.remove(&t);
                    retired_here = Some(t);
                }
            }
        }
        let mut changes = self.recompute(root);
        if let Some(t) = retired_here {
            changes.retired.push(t);
        }
        changes
    }

    /// Add a user override (replacing any earlier one on the same pair) and
    /// rethread the affected cluster.
    pub fn add_override(&mut self, o: Override) -> ThreadChanges {
        self.overrides.retain(|x| !x.same_pair(&o));
        self.overrides.push(o.clone());
        self.apply_override_change(&o)
    }

    /// Remove a user override and rethread the affected cluster.
    pub fn remove_override(&mut self, o: &Override) -> ThreadChanges {
        let before = self.overrides.len();
        self.overrides.retain(|x| x != o);
        if self.overrides.len() == before {
            return ThreadChanges::default();
        }
        self.apply_override_change(o)
    }

    /// Merge two threads by hand (persists as an [`Override::Together`]).
    pub fn merge_threads(&mut self, a: ThreadId, b: ThreadId) -> Option<ThreadChanges> {
        if a == b {
            return None;
        }
        let keys = |t| -> Vec<String> { self.thread_messages(t).iter().map(|m| self.entries[m].key.clone()).collect() };
        let (ka, kb) = (keys(a), keys(b));
        let o = Override::Together(ka.first()?.clone(), kb.first()?.clone());
        // An earlier split between the two would win over this.
        self.overrides.retain(|x| {
            let (p, q) = x.pair();
            let within = |k: &[String], m: &str| k.iter().any(|x| x == m);
            !matches!(x, Override::Apart(..))
                || !((within(&ka, p) && within(&kb, q)) || (within(&ka, q) && within(&kb, p)))
        });
        Some(self.add_override(o))
    }

    /// Split a message (and the replies hanging off it) out of its thread
    /// (persists as an [`Override::Apart`] against the thread's first
    /// message). `None` if the message is unknown or alone in its thread.
    pub fn split_off(&mut self, id: MessageId) -> Option<ThreadChanges> {
        let thread = self.thread_of(id)?;
        let key = self.entries[&id].key.clone();
        let anchor = self
            .thread_messages(thread)
            .into_iter()
            .map(|m| self.entries[&m].key.clone())
            .find(|k| *k != key)?;
        Some(self.add_override(Override::Apart(key, anchor)))
    }

    /// Replace every override, as an undo does with earlier
    /// [`Engine::overrides`].
    pub fn set_overrides(&mut self, overrides: Vec<Override>) -> ThreadChanges {
        let gone: Vec<Override> = self.overrides.iter().filter(|o| !overrides.contains(o)).cloned().collect();
        let new: Vec<Override> = overrides.iter().filter(|o| !self.overrides.contains(o)).cloned().collect();
        self.overrides = overrides;
        let mut changes = ThreadChanges::default();
        for o in gone.iter().chain(&new) {
            changes.extend(self.apply_override_change(o));
        }
        changes
    }

    /// The name an [`Override`] has for a message.
    pub fn key(&self, id: MessageId) -> Option<&str> {
        self.entries.get(&id).map(|e| e.key.as_str())
    }

    /// Recompute every thread from scratch (e.g. after a config change),
    /// keeping existing thread ids wherever possible.
    pub fn rebuild(&mut self) -> ThreadChanges {
        self.key_nodes.clear();
        self.uf = UnionFind::default();
        self.cluster_members.clear();
        self.copies.clear();
        self.subjects.clear();
        let mut ids: Vec<&MessageInput> = self.entries.values().map(|e| &e.input).collect();
        ids.sort_by_key(|m| order_key(m));
        let ids: Vec<MessageId> = ids.into_iter().map(|m| m.id).collect();
        for id in &ids {
            let e = self.entries.get_mut(id).expect("present");
            e.key = container_key(&e.input);
            e.subject_key = self.cfg.subject_key(&e.input.normalized_subject);
        }
        let mut roots = Vec::new();
        for id in &ids {
            roots.push(self.link(*id));
        }
        let mut seen = HashSet::new();
        let mut changes = ThreadChanges::default();
        for id in &ids {
            let node = self.node(&self.entries[id].key.clone());
            let root = self.uf.find(node);
            if seen.insert(root) {
                changes.extend(self.recompute(root));
            }
        }
        // Ids that belonged only to removed or regrouped messages.
        self.threads.retain(|_, s| !s.is_empty());
        changes
    }

    // ---- internals ----

    fn make_entry(&self, input: MessageInput, thread: Option<ThreadId>) -> Entry {
        Entry {
            key: container_key(&input),
            subject_key: self.cfg.subject_key(&input.normalized_subject),
            input,
            thread,
            parent: None,
        }
    }

    fn node(&mut self, key: &str) -> usize {
        if let Some(&n) = self.key_nodes.get(key) {
            return n;
        }
        let n = self.uf.push();
        self.key_nodes.insert(key.to_string(), n);
        n
    }

    fn cluster_union(&mut self, a: usize, b: usize) -> usize {
        match self.uf.union(a, b) {
            Some((keep, gone)) => {
                if let Some(moved) = self.cluster_members.remove(&gone) {
                    self.cluster_members.entry(keep).or_default().extend(moved);
                }
                keep
            }
            None => self.uf.find(a),
        }
    }

    fn unindex(&mut self, id: MessageId) {
        let e = &self.entries[&id];
        if let Some(v) = self.copies.get_mut(&e.key) {
            v.retain(|x| *x != id);
        }
        if let Some(sk) = &e.subject_key {
            if let Some(v) = self.subjects.get_mut(sk) {
                v.retain(|x| *x != id);
            }
        }
    }

    /// Add a message to the cluster structure; returns its cluster root.
    fn link(&mut self, id: MessageId) -> usize {
        let entry = self.entries[&id].clone();
        let me = self.node(&entry.key);
        let root = self.uf.find(me);
        let members = self.cluster_members.entry(root).or_default();
        if !members.contains(&id) {
            members.push(id);
        }
        let copies = self.copies.entry(entry.key.clone()).or_default();
        if !copies.contains(&id) {
            copies.push(id);
        }

        let (chain, parent) = ancestry(&entry.input, &self.cfg);
        for r in chain.iter().chain(parent.iter()) {
            let n = self.node(r);
            self.cluster_union(me, n);
        }

        if let Some(sk) = &entry.subject_key {
            let candidates: Vec<MessageId> = self.subjects.get(sk).cloned().unwrap_or_default();
            for o in candidates {
                if o == id {
                    continue;
                }
                let other = &self.entries[&o];
                if self.subject_candidate(&entry.input, &other.input) {
                    let n = self.node(&other.key.clone());
                    self.cluster_union(me, n);
                }
            }
            let v = self.subjects.entry(sk.clone()).or_default();
            if !v.contains(&id) {
                v.push(id);
            }
        }

        let partners: Vec<String> = self
            .overrides
            .iter()
            .filter(|o| matches!(o, Override::Together(..)))
            .filter_map(|o| match o.pair() {
                (a, b) if a == entry.key => Some(b.to_string()),
                (a, b) if b == entry.key => Some(a.to_string()),
                _ => None,
            })
            .collect();
        for p in partners {
            let n = self.node(&p);
            self.cluster_union(me, n);
        }
        self.uf.find(me)
    }

    /// Superset of the subject-join rule in `partition` (either side may be
    /// the reply), used to build clusters.
    fn subject_candidate(&self, a: &MessageInput, b: &MessageInput) -> bool {
        let (Some(da), Some(db)) = (a.date, b.date) else { return false };
        (a.has_reply_marker() || b.has_reply_marker())
            && (da - db).num_seconds().abs() <= self.cfg.subject_window.num_seconds()
            && self.cfg.participants_overlap(&a.participants, &b.participants)
    }

    fn apply_override_change(&mut self, o: &Override) -> ThreadChanges {
        let (a, b) = o.pair();
        let (na, nb) = (self.node(a), self.node(b));
        let mut changes = ThreadChanges::default();
        if matches!(o, Override::Together(..)) {
            let root = self.cluster_union(na, nb);
            return self.recompute(root);
        }
        // Apart (or removal of an override): rethread both clusters.
        let (ra, rb) = (self.uf.find(na), self.uf.find(nb));
        changes.extend(self.recompute(ra));
        if rb != ra {
            changes.extend(self.recompute(rb));
        }
        changes
    }

    /// Recompute the threads of one cluster and apply them.
    fn recompute(&mut self, root: usize) -> ThreadChanges {
        let members: Vec<MessageId> = self.cluster_members.get(&root).cloned().unwrap_or_default();
        let inputs: Vec<&MessageInput> = members.iter().map(|m| &self.entries[m].input).collect();
        let overrides: Vec<Override> = self
            .overrides
            .iter()
            .filter(|o| {
                let (a, b) = o.pair();
                let mut here = |k: &str| self.key_nodes.get(k).is_some_and(|&n| self.uf.find(n) == root);
                here(a) && here(b)
            })
            .cloned()
            .collect();
        let part = partition(&inputs, &overrides, &self.cfg);

        let before: HashMap<MessageId, Option<ThreadId>> =
            members.iter().map(|m| (*m, self.entries[m].thread)).collect();

        // Release this cluster's messages from their old threads.
        for (m, t) in &before {
            if let Some(t) = t {
                if let Some(set) = self.threads.get_mut(t) {
                    set.remove(m);
                    if set.is_empty() {
                        self.threads.remove(t);
                    }
                }
            }
        }

        let mut taken: HashSet<ThreadId> = HashSet::new();
        let mut after: HashMap<MessageId, ThreadId> = HashMap::new();
        for group in &part.groups {
            let mut olds: Vec<ThreadId> = group.iter().filter_map(|m| before[m]).collect();
            olds.sort();
            olds.dedup();
            let reuse = olds
                .into_iter()
                .find(|t| !taken.contains(t) && !self.threads.contains_key(t));
            let id = reuse.unwrap_or_else(|| {
                let derived = ThreadId(group[0].0);
                if !taken.contains(&derived) && !self.threads.contains_key(&derived) {
                    derived
                } else {
                    ThreadId::new()
                }
            });
            taken.insert(id);
            for m in group {
                after.insert(*m, id);
            }
        }

        for (m, t) in &after {
            self.threads.entry(*t).or_default().insert(*m);
            let e = self.entries.get_mut(m).expect("member");
            e.thread = Some(*t);
            e.parent = part.parents.get(m).copied();
        }

        diff(&before, &after, &self.threads)
    }
}

fn diff(
    before: &HashMap<MessageId, Option<ThreadId>>,
    after: &HashMap<MessageId, ThreadId>,
    live: &HashMap<ThreadId, BTreeSet<MessageId>>,
) -> ThreadChanges {
    let mut changes = ThreadChanges::default();
    let old_ids: BTreeSet<ThreadId> = before.values().flatten().copied().collect();
    let new_ids: BTreeSet<ThreadId> = after.values().copied().collect();
    for (m, t) in after {
        if before.get(m).copied().flatten() != Some(*t) {
            changes.assignments.insert(*m, *t);
        }
    }
    changes.created = new_ids.difference(&old_ids).copied().collect();
    changes.retired = old_ids
        .difference(&new_ids)
        .filter(|t| !live.contains_key(t))
        .copied()
        .collect();
    for r in &changes.retired {
        let targets: BTreeSet<ThreadId> = before
            .iter()
            .filter(|(_, t)| **t == Some(*r))
            .filter_map(|(m, _)| after.get(m).copied())
            .collect();
        if targets.len() == 1 {
            changes.merged.push(ThreadMerge { from: *r, into: *targets.iter().next().unwrap() });
        }
    }
    changes
}
