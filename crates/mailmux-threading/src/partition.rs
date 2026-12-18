//! Canonical thread partition of one cluster.
//!
//! Given the messages of a cluster and the overrides that touch it, this
//! computes the threads and the display parents. The result depends only on
//! the *set* of inputs, never on insertion order.

use crate::uf::UnionFind;
use crate::{MessageInput, Override, ThreadingConfig};
use chrono::{DateTime, Utc};
use mailmux_core::MessageId;
use std::collections::{BTreeMap, HashMap};

/// Total, deterministic order of messages: dated messages by date, undated
/// last, ties broken by internal id.
pub(crate) type OrderKey = (bool, Option<DateTime<Utc>>, MessageId);

pub(crate) fn order_key(m: &MessageInput) -> OrderKey {
    (m.date.is_none(), m.date, m.id)
}

/// Container key: the Message-ID, or a synthetic per-copy key when absent.
pub(crate) fn container_key(m: &MessageInput) -> String {
    match m.message_id.as_deref().map(normalize_id) {
        Some(id) if !id.is_empty() => id,
        _ => format!("\0synthetic:{}", m.id),
    }
}

pub(crate) fn normalize_id(id: &str) -> String {
    id.trim().trim_start_matches('<').trim_end_matches('>').trim().to_string()
}

/// Ancestor chain (oldest first, deduplicated, without the message itself)
/// and direct parent.
pub(crate) fn ancestry(m: &MessageInput, cfg: &ThreadingConfig) -> (Vec<String>, Option<String>) {
    let own = container_key(m);
    // Walk from the nearest ancestor backwards; a repeated id inside
    // References is a loop, so keep only its last position.
    let mut seen = std::collections::HashSet::new();
    let mut chain: Vec<String> = Vec::new();
    for r in m.references.iter().rev() {
        if chain.len() >= cfg.max_references {
            break;
        }
        let r = normalize_id(r);
        if r.is_empty() || r == own || !seen.insert(r.clone()) {
            continue;
        }
        chain.push(r);
    }
    chain.reverse();
    let parent = m
        .in_reply_to
        .iter()
        .map(|s| normalize_id(s))
        .find(|s| !s.is_empty() && *s != own)
        .or_else(|| chain.last().cloned());
    (chain, parent)
}

pub(crate) struct Partition {
    /// Threads: members in canonical order; threads ordered by first member.
    pub groups: Vec<Vec<MessageId>>,
    /// Nearest real ancestor in the same thread.
    pub parents: HashMap<MessageId, MessageId>,
}

struct Nodes {
    ids: HashMap<String, usize>,
}

impl Nodes {
    fn get(&mut self, key: &str) -> usize {
        let n = self.ids.len();
        *self.ids.entry(key.to_string()).or_insert(n)
    }
}

pub(crate) fn partition(
    msgs: &[&MessageInput],
    overrides: &[Override],
    cfg: &ThreadingConfig,
) -> Partition {
    let mut msgs: Vec<&MessageInput> = msgs.to_vec();
    msgs.sort_by_key(|m| order_key(m));

    let mut nodes = Nodes { ids: HashMap::new() };
    let node_of: Vec<usize> = msgs.iter().map(|m| nodes.get(&container_key(m))).collect();
    let idx_of: HashMap<MessageId, usize> = msgs.iter().enumerate().map(|(i, m)| (m.id, i)).collect();

    // Edges by priority; emitted in canonical message order.
    let mut together = Vec::new(); // p0
    let mut direct = Vec::new(); // p1: message -> direct parent
    let mut chain_edges = Vec::new(); // p2: ancestor chain links
    let mut other_refs = Vec::new(); // p3: message -> any other reference
    // JWZ tree links, computed alongside.
    let mut tree_parent: Vec<Option<usize>> = Vec::new();

    let mut ancestries = Vec::with_capacity(msgs.len());
    for (i, m) in msgs.iter().enumerate() {
        let (chain, parent) = ancestry(m, cfg);
        let chain_n: Vec<usize> = chain.iter().map(|k| nodes.get(k)).collect();
        let parent_n = parent.map(|p| nodes.get(&p));
        ancestries.push((node_of[i], chain_n, parent_n));
    }
    tree_parent.resize(nodes.ids.len(), None);

    for (c, chain, parent) in &ancestries {
        if let Some(p) = *parent {
            direct.push((*c, p));
        }
        for w in chain.windows(2) {
            chain_edges.push((w[1], w[0]));
            if tree_parent[w[1]].is_none() && !is_ancestor(&tree_parent, w[1], w[0]) {
                tree_parent[w[1]] = Some(w[0]);
            }
        }
        if let Some(p) = *parent {
            // JWZ: the message's own parent claim overrides earlier guesses.
            if p != *c && !is_ancestor(&tree_parent, *c, p) {
                tree_parent[*c] = Some(p);
            }
        }
        for &r in chain {
            other_refs.push((*c, r));
        }
    }

    let mut apart = Vec::new();
    for o in overrides {
        let (a, b) = o.pair();
        let (Some(&ia), Some(&ib)) = (idx_of.get(&a), idx_of.get(&b)) else { continue };
        let (na, nb) = (node_of[ia], node_of[ib]);
        if na == nb {
            continue;
        }
        match o {
            Override::Together(..) => together.push((na, nb)),
            Override::Apart(..) => apart.push((na, nb)),
        }
    }

    let mut uf = UnionFind::new(nodes.ids.len());
    for (a, b) in together.into_iter().chain(direct).chain(chain_edges).chain(other_refs) {
        guarded_union(&mut uf, &apart, a, b);
    }

    // Subject fallback between reference groups.
    let ref_group: Vec<usize> = node_of.iter().map(|&n| uf.find(n)).collect();
    let mut group_first: HashMap<usize, usize> = HashMap::new(); // group -> earliest msg idx
    for (i, &g) in ref_group.iter().enumerate() {
        group_first.entry(g).or_insert(i); // msgs are sorted
    }
    let keys: Vec<Option<String>> = msgs.iter().map(|m| cfg.subject_key(&m.normalized_subject)).collect();

    let mut orphans: Vec<usize> = group_first
        .values()
        .copied()
        .filter(|&e| msgs[e].has_reply_marker() && msgs[e].date.is_some() && keys[e].is_some())
        .collect();
    orphans.sort_unstable();

    for e in orphans {
        let me = msgs[e];
        let (Some(ed), Some(ek)) = (me.date, keys[e].as_ref()) else { continue };
        let eg = ref_group[e];
        // candidate group -> (no hint match, gap seconds, earliest idx)
        let mut best: BTreeMap<usize, (bool, i64, usize)> = BTreeMap::new();
        for (j, m1) in msgs.iter().enumerate() {
            let g1 = ref_group[j];
            if g1 == eg || group_first[&g1] >= e || keys[j].as_ref() != Some(ek) {
                continue;
            }
            let Some(d1) = m1.date else { continue };
            let gap = (d1 - ed).num_seconds().abs();
            if gap > cfg.subject_window.num_seconds()
                || !cfg.participants_overlap(&m1.participants, &me.participants)
            {
                continue;
            }
            let entry = best.entry(g1).or_insert((true, i64::MAX, group_first[&g1]));
            entry.1 = entry.1.min(gap);
        }
        if best.is_empty() {
            continue;
        }
        // Provider thread hints: tie-breaker only.
        for (g1, score) in best.iter_mut() {
            score.0 = !hint_match(&msgs, &ref_group, *g1, eg);
        }
        let mut ranked: Vec<(bool, i64, usize, usize)> =
            best.into_iter().map(|(g, (h, gap, f))| (h, gap, f, g)).collect();
        ranked.sort_unstable();
        for (_, _, _, g1) in ranked {
            if guarded_union(&mut uf, &apart, eg, g1) {
                break;
            }
        }
    }

    // Collect threads.
    let mut by_root: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, &n) in node_of.iter().enumerate() {
        by_root.entry(uf.find(n)).or_default().push(i);
    }
    let mut groups: Vec<Vec<usize>> = by_root.into_values().collect();
    groups.sort_unstable_by_key(|g| g[0]);

    // Display parents: nearest real ancestor in the same thread.
    let mut first_copy: HashMap<usize, usize> = HashMap::new();
    for (i, &n) in node_of.iter().enumerate() {
        first_copy.entry(n).or_insert(i);
    }
    let mut parents = HashMap::new();
    for (i, &c) in node_of.iter().enumerate() {
        let root = uf.find(c);
        let mut cur = tree_parent[c];
        let mut steps = 0;
        while let Some(p) = cur {
            steps += 1;
            if steps > tree_parent.len() || uf.find(p) != root {
                break;
            }
            if let Some(&pi) = first_copy.get(&p) {
                parents.insert(msgs[i].id, msgs[pi].id);
                break;
            }
            cur = tree_parent[p];
        }
    }

    Partition {
        groups: groups.into_iter().map(|g| g.into_iter().map(|i| msgs[i].id).collect()).collect(),
        parents,
    }
}

fn hint_match(msgs: &[&MessageInput], ref_group: &[usize], g1: usize, g2: usize) -> bool {
    let hints = |g: usize| {
        msgs.iter()
            .zip(ref_group)
            .filter(move |(_, &rg)| rg == g)
            .filter_map(|(m, _)| m.provider_thread.as_ref().map(|h| (m.account, h)))
    };
    hints(g1).any(|a| hints(g2).any(|b| a == b))
}

/// Is `a` an ancestor of (or equal to) `b` in the tree?
fn is_ancestor(tree: &[Option<usize>], a: usize, b: usize) -> bool {
    let mut cur = Some(b);
    let mut steps = 0;
    while let Some(x) = cur {
        if x == a {
            return true;
        }
        steps += 1;
        if steps > tree.len() {
            return true; // existing cycle: refuse to add more links
        }
        cur = tree[x];
    }
    false
}

/// Union unless it would put an `Apart` pair into one set. Returns true if
/// the two nodes end up together.
fn guarded_union(uf: &mut UnionFind, apart: &[(usize, usize)], a: usize, b: usize) -> bool {
    let (ra, rb) = (uf.find(a), uf.find(b));
    if ra == rb {
        return true;
    }
    for &(p, q) in apart {
        let (fp, fq) = (uf.find(p), uf.find(q));
        if (fp == ra && fq == rb) || (fp == rb && fq == ra) {
            return false;
        }
    }
    uf.union(ra, rb);
    true
}
