use chrono::{DateTime, Duration, TimeZone, Utc};
use mailmux_core::{AccountId, MessageId, ThreadId};
use mailmux_threading::{Engine, MessageInput, Override, ThreadingConfig};
use std::collections::{BTreeSet, HashSet};
use uuid::Uuid;

const ME: &str = "me@example.com";

fn acct(n: u128) -> AccountId {
    AccountId(Uuid::from_u128(0xACC0_0000 + n))
}

fn day(d: i64) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 1, 9, 0, 0).unwrap() + Duration::days(d)
}

/// Builder for test messages; internal ids are deterministic.
struct M(MessageInput);

impl M {
    fn new(n: u128) -> Self {
        let mut i = MessageInput::new(MessageId(Uuid::from_u128(n)), acct(1));
        i.message_id = Some(format!("m{n}@example.com"));
        i.participants = [ME.to_string(), "alice@example.com".to_string()].into();
        i.normalized_subject = "Project plan".into();
        i.date = Some(day(n as i64 % 30));
        M(i)
    }
    fn mid(mut self, s: Option<&str>) -> Self {
        self.0.message_id = s.map(str::to_string);
        self
    }
    fn reply_to(mut self, parent: &str) -> Self {
        self.0.in_reply_to = vec![parent.to_string()];
        self
    }
    fn refs(mut self, r: &[&str]) -> Self {
        self.0.references = r.iter().map(|s| s.to_string()).collect();
        self
    }
    fn subject(mut self, s: &str, reply: bool) -> Self {
        self.0.normalized_subject = s.into();
        self.0.subject_is_reply = reply;
        self
    }
    fn people(mut self, p: &[&str]) -> Self {
        self.0.participants = p.iter().map(|s| s.to_string()).collect();
        self
    }
    fn at(mut self, d: DateTime<Utc>) -> Self {
        self.0.date = Some(d);
        self
    }
    fn account(mut self, a: AccountId) -> Self {
        self.0.account = a;
        self
    }
    fn hint(mut self, h: &str) -> Self {
        self.0.provider_thread = Some(h.into());
        self
    }
}

fn cfg() -> ThreadingConfig {
    ThreadingConfig { own_addresses: [ME.to_string()].into(), ..Default::default() }
}

fn engine() -> Engine {
    Engine::new(cfg())
}

fn id(n: u128) -> MessageId {
    MessageId(Uuid::from_u128(n))
}

fn key(n: u128) -> String {
    format!("m{n}@example.com")
}

fn same(e: &Engine, a: u128, b: u128) -> bool {
    e.thread_of(id(a)).unwrap() == e.thread_of(id(b)).unwrap()
}

/// Thread partition as a set of sets, for comparing engines.
fn partition(e: &Engine) -> BTreeSet<BTreeSet<MessageId>> {
    e.threads().map(|t| e.thread_messages(t).into_iter().collect()).collect()
}

#[test]
fn simple_reply_chain() {
    let mut e = engine();
    let a = e.insert(M::new(1).0);
    let b = e.insert(M::new(2).reply_to("m1@example.com").refs(&["m1@example.com"]).0);
    let c = e.insert(M::new(3).reply_to("m2@example.com").refs(&["m1@example.com", "m2@example.com"]).0);
    assert_eq!(a.thread, b.thread);
    assert_eq!(b.thread, c.thread);
    assert_eq!(e.thread_count(), 1);
    assert_eq!(e.parent_of(id(2)), Some(id(1)));
    assert_eq!(e.parent_of(id(3)), Some(id(2)));
    assert_eq!(e.parent_of(id(1)), None);
    assert_eq!(e.thread_messages(a.thread), vec![id(1), id(2), id(3)]);
    // First thread id derives from the first message and stays.
    assert_eq!(a.thread, ThreadId(id(1).0));
    assert!(b.changes.created.is_empty());
}

#[test]
fn missing_parent_uses_phantom_container() {
    let mut e = engine();
    // Two replies to a root we never received.
    e.insert(M::new(2).subject("Other", true).refs(&["root@x"]).reply_to("root@x").0);
    e.insert(M::new(3).subject("Unrelated", true).refs(&["root@x"]).reply_to("root@x").0);
    assert!(same(&e, 2, 3));
    // Parent is a phantom: no real parent to show.
    assert_eq!(e.parent_of(id(2)), None);
    // Grandchild through a missing middle message.
    e.insert(M::new(4).subject("x y z", true).refs(&["root@x", "mid@x"]).reply_to("mid@x").0);
    assert!(same(&e, 2, 4));
    // The root arrives later and becomes the parent.
    let out = e.insert(M::new(1).mid(Some("root@x")).subject("zzz", false).0);
    assert_eq!(out.thread, e.thread_of(id(2)).unwrap());
    assert_eq!(e.parent_of(id(2)), Some(id(1)));
    assert_eq!(e.parent_of(id(4)), Some(id(1))); // mid@x still phantom
}

#[test]
fn out_of_order_arrival_merges_and_reports() {
    let mut e = engine();
    // Child and grandchild arrive first, in separate threads (no shared ids yet).
    let c = e.insert(M::new(3).subject("aa1", true).reply_to("m2@example.com").0);
    let d = e.insert(M::new(4).subject("bb2", true).reply_to("other@example.com").0);
    assert_ne!(c.thread, d.thread);
    // The message that links both arrives.
    let b = e.insert(
        M::new(2)
            .mid(Some("m2@example.com"))
            .subject("cc3", false)
            .refs(&["other@example.com"])
            .reply_to("other@example.com")
            .0,
    );
    assert!(same(&e, 2, 3) && same(&e, 3, 4));
    // Oldest id kept, the other reported as merged.
    let keep = c.thread.min(d.thread);
    let gone = c.thread.max(d.thread);
    assert_eq!(b.thread, keep);
    assert_eq!(b.changes.merged.len(), 1);
    assert_eq!(b.changes.merged[0].from, gone);
    assert_eq!(b.changes.merged[0].into, keep);
    assert_eq!(b.changes.retired, vec![gone]);
    assert!(b.changes.assignments.contains_key(&id(2)));
}

#[test]
fn order_independence_matches_rebuild() {
    let msgs: Vec<MessageInput> = vec![
        M::new(1).0,
        M::new(2).reply_to("m1@example.com").refs(&["m1@example.com"]).0,
        M::new(3).refs(&["m1@example.com", "m2@example.com"]).reply_to("m2@example.com").0,
        M::new(4).subject("Budget", false).people(&[ME, "bob@x.com"]).0,
        M::new(5).subject("Budget", true).people(&[ME, "bob@x.com"]).0,
        M::new(6).subject("Budget", false).people(&[ME, "carol@x.com"]).0,
        M::new(7).refs(&["ghost@x"]).subject("q", true).0,
        M::new(8).refs(&["ghost@x"]).subject("r", true).0,
        M::new(9).mid(None).subject("lonely subject", false).0,
    ];
    let mut forward = engine();
    for m in &msgs {
        forward.insert(m.clone());
    }
    let mut backward = engine();
    for m in msgs.iter().rev() {
        backward.insert(m.clone());
    }
    let mut shuffled = engine();
    for i in [4usize, 0, 8, 2, 6, 1, 5, 3, 7] {
        shuffled.insert(msgs[i].clone());
    }
    let p = partition(&forward);
    assert_eq!(p, partition(&backward));
    assert_eq!(p, partition(&shuffled));
    let before = partition(&forward);
    let changes = forward.rebuild();
    assert_eq!(before, partition(&forward));
    assert!(changes.is_empty(), "{changes:?}");
    // 1,2,3 | 4,5 | 6 | 7,8 | 9
    assert_eq!(p.len(), 5);
}

#[test]
fn cross_account_merge_and_dedupe() {
    let gmail = acct(1);
    let outlook = acct(2);
    let mut e = engine();
    // Original lands in Gmail.
    e.insert(M::new(1).account(gmail).hint("g-thread-1").0);
    // A reply only in Outlook.
    e.insert(M::new(2).account(outlook).reply_to("m1@example.com").hint("AAQk-conv").0);
    assert!(same(&e, 1, 2));
    // The same original also synced from Outlook: same logical message.
    let dup = e.insert(M::new(100).mid(Some("m1@example.com")).account(outlook).at(day(1)).0);
    assert_eq!(dup.duplicate_of, vec![id(1)]);
    assert_eq!(e.logical_copies(id(1)), vec![id(100)]);
    assert!(same(&e, 1, 100));
    assert_eq!(e.thread_count(), 1);
    assert!(dup.changes.created.is_empty());
}

#[test]
fn subject_fallback_positive() {
    let mut e = engine();
    // Reply from a client that dropped References entirely.
    e.insert(M::new(1).subject("Contratto fornitura", false).people(&[ME, "luca@fornitore.it"]).at(day(0)).0);
    e.insert(
        M::new(2)
            .subject("Contratto fornitura", true)
            .people(&[ME, "luca@fornitore.it"])
            .at(day(2))
            .0,
    );
    assert!(same(&e, 1, 2));
    // Case and whitespace insensitive.
    e.insert(
        M::new(3)
            .subject("contratto   FORNITURA", true)
            .people(&["luca@fornitore.it", "anna@fornitore.it"])
            .at(day(3))
            .0,
    );
    assert!(same(&e, 1, 3));
}

#[test]
fn subject_fallback_negative_different_people() {
    let mut e = engine();
    // Same subject "Invoice" from different senders: must NOT merge, even
    // though both are addressed to me and both look like replies.
    e.insert(M::new(1).subject("Invoice", false).people(&[ME, "billing@vendor-a.com"]).at(day(0)).0);
    e.insert(M::new(2).subject("Invoice", true).people(&[ME, "billing@vendor-b.com"]).at(day(1)).0);
    assert!(!same(&e, 1, 2));
}

#[test]
fn subject_fallback_negative_cases() {
    let mut e = engine();
    let people = [ME, "bob@example.org"];
    // Outside the window.
    e.insert(M::new(1).subject("Quarterly numbers", false).people(&people).at(day(0)).0);
    e.insert(M::new(2).subject("Quarterly numbers", true).people(&people).at(day(9)).0);
    assert!(!same(&e, 1, 2));
    // Two fresh conversations (no reply marker on either) never merge.
    e.insert(M::new(3).subject("Weekly report", false).people(&people).at(day(0)).0);
    e.insert(M::new(4).subject("Weekly report", false).people(&people).at(day(1)).0);
    assert!(!same(&e, 3, 4));
    // Generic and empty subjects never merge.
    e.insert(M::new(5).subject("Hello", false).people(&people).at(day(0)).0);
    e.insert(M::new(6).subject("Hello", true).people(&people).at(day(1)).0);
    assert!(!same(&e, 5, 6));
    e.insert(M::new(7).subject("", false).people(&people).at(day(0)).0);
    e.insert(M::new(8).subject("", true).people(&people).at(day(1)).0);
    assert!(!same(&e, 7, 8));
    // Missing dates never merge on subject.
    let mut u = M::new(10).subject("Undated thing", true).people(&people);
    u.0.date = None;
    e.insert(M::new(9).subject("Undated thing", false).people(&people).0);
    e.insert(u.0);
    assert!(!same(&e, 9, 10));
    // Only the user in common.
    e.insert(M::new(11).subject("Your order", false).people(&[ME, "shop@a.com"]).at(day(0)).0);
    e.insert(M::new(12).subject("Your order", true).people(&[ME, "shop@b.com"]).at(day(0)).0);
    assert!(!same(&e, 11, 12));
}

#[test]
fn subject_fallback_window_is_configurable() {
    let people = [ME, "bob@example.org"];
    let mut e = Engine::new(ThreadingConfig { subject_window: Duration::days(30), ..cfg() });
    e.insert(M::new(1).subject("Quarterly numbers", false).people(&people).at(day(0)).0);
    e.insert(M::new(2).subject("Quarterly numbers", true).people(&people).at(day(9)).0);
    assert!(same(&e, 1, 2));
}

#[test]
fn threaded_replies_do_not_merge_by_subject() {
    // Two separate "Lunch" conversations with the same person, each properly
    // referenced: subject fallback must not glue them together.
    let people = [ME, "bob@example.org"];
    let mut e = engine();
    e.insert(M::new(1).subject("Lunch", false).people(&people).at(day(0)).0);
    e.insert(M::new(2).subject("Lunch", true).people(&people).at(day(0)).reply_to("m1@example.com").0);
    e.insert(M::new(3).subject("Lunch", false).people(&people).at(day(2)).0);
    e.insert(M::new(4).subject("Lunch", true).people(&people).at(day(2)).reply_to("m3@example.com").0);
    assert!(same(&e, 1, 2));
    assert!(same(&e, 3, 4));
    assert!(!same(&e, 1, 3));
}

#[test]
fn provider_hint_breaks_ties_but_never_merges() {
    let people = [ME, "bob@example.org"];
    let mut e = engine();
    // Two candidate conversations with the same subject.
    e.insert(M::new(1).subject("Offer", false).people(&people).at(day(0)).hint("t-A").0);
    e.insert(M::new(2).subject("Offer", false).people(&people).at(day(1)).hint("t-B").0);
    // Orphan reply: nearer to #2 in time, but provider says thread t-A.
    e.insert(M::new(3).subject("Offer", true).people(&people).at(day(1)).hint("t-A").0);
    assert!(same(&e, 1, 3));
    assert!(!same(&e, 2, 3));
    // Without a hint, the nearest in time wins.
    e.insert(M::new(4).subject("Offer", true).people(&people).at(day(1)).0);
    assert!(same(&e, 2, 4));
    // A shared hint alone never merges unrelated messages.
    e.insert(M::new(5).subject("Completely different", false).people(&[ME, "x@y.z"]).hint("t-A").0);
    assert!(!same(&e, 1, 5));
}

#[test]
fn reference_loops_terminate() {
    let mut e = engine();
    // a -> b -> c -> a through References / In-Reply-To.
    e.insert(M::new(1).mid(Some("a@x")).reply_to("c@x").refs(&["b@x", "c@x"]).subject("l1", true).0);
    e.insert(M::new(2).mid(Some("b@x")).reply_to("a@x").refs(&["c@x", "a@x"]).subject("l2", true).0);
    e.insert(M::new(3).mid(Some("c@x")).reply_to("b@x").refs(&["a@x", "b@x", "a@x"]).subject("l3", true).0);
    // Self reference.
    e.insert(M::new(4).mid(Some("d@x")).reply_to("d@x").refs(&["d@x"]).subject("l4", true).0);
    assert!(same(&e, 1, 2) && same(&e, 2, 3));
    assert!(!same(&e, 1, 4));
    assert_eq!(e.parent_of(id(4)), None);
    // Parents must be acyclic.
    for start in [1u128, 2, 3] {
        let mut seen = HashSet::new();
        let mut cur = Some(id(start));
        while let Some(m) = cur {
            assert!(seen.insert(m), "cycle in parents");
            cur = e.parent_of(m);
        }
    }
}

#[test]
fn manual_split_persists() {
    let mut e = engine();
    e.insert(M::new(1).0);
    e.insert(M::new(2).reply_to("m1@example.com").0);
    e.insert(M::new(3).reply_to("m2@example.com").refs(&["m1@example.com", "m2@example.com"]).0);
    e.insert(M::new(4).reply_to("m1@example.com").0);
    let t = e.thread_of(id(1)).unwrap();

    // Split message 2: its reply (3) follows it, 4 stays.
    let ch = e.split_off(id(2)).unwrap();
    assert_eq!(e.thread_of(id(1)), Some(t));
    assert!(same(&e, 1, 4));
    assert!(same(&e, 2, 3));
    assert!(!same(&e, 1, 2));
    assert_eq!(ch.created.len(), 1);
    assert!(ch.merged.is_empty());

    // New replies keep respecting the split.
    e.insert(M::new(5).reply_to("m3@example.com").refs(&["m1@example.com", "m2@example.com", "m3@example.com"]).0);
    assert!(same(&e, 2, 5));
    assert!(!same(&e, 1, 5));

    // Survives a rebuild and a reload from persisted state.
    e.rebuild();
    assert!(!same(&e, 1, 2) && same(&e, 2, 5));
    let persisted: Vec<_> = [1u128, 2, 3, 4, 5]
        .iter()
        .map(|n| (e.get(id(*n)).unwrap().clone(), e.thread_of(id(*n))))
        .collect();
    let (reloaded, changes) = Engine::load(cfg(), e.overrides().to_vec(), persisted);
    assert!(changes.is_empty(), "{changes:?}");
    assert_eq!(partition(&reloaded), partition(&e));
    assert_eq!(reloaded.thread_of(id(1)), Some(t));

    // Undo the split.
    let o = e.overrides()[0].clone();
    let ch = e.remove_override(&o);
    assert!(same(&e, 1, 5));
    assert_eq!(ch.merged.len(), 1);
    assert_eq!(e.thread_of(id(1)), Some(t));
}

#[test]
fn manual_merge_persists_and_later_split_wins() {
    let mut e = engine();
    e.insert(M::new(1).subject("Trip to Rome", false).people(&[ME, "a@x.com"]).0);
    e.insert(M::new(2).subject("Flights", false).people(&[ME, "b@x.com"]).0);
    let (t1, t2) = (e.thread_of(id(1)).unwrap(), e.thread_of(id(2)).unwrap());
    let ch = e.merge_threads(t1, t2).unwrap();
    assert!(same(&e, 1, 2));
    let keep = t1.min(t2);
    assert_eq!(e.thread_of(id(1)), Some(keep));
    assert_eq!(ch.merged.len(), 1);
    assert_eq!(ch.merged[0].into, keep);

    // A reply to #2 joins the merged thread.
    e.insert(M::new(3).reply_to("m2@example.com").subject("Flights", true).0);
    assert!(same(&e, 1, 3));

    // Later decision on the same pair replaces the earlier one.
    e.add_override(Override::Apart(key(1), key(2)));
    assert_eq!(e.overrides().len(), 1);
    assert!(!same(&e, 1, 2));
    assert!(same(&e, 2, 3));
}

#[test]
fn a_merge_undoes_a_split_and_outlives_its_messages() {
    let mut e = engine();
    e.insert(M::new(1).0);
    e.insert(M::new(2).reply_to("m1@example.com").0);
    e.insert(M::new(3).reply_to("m2@example.com").0);
    e.split_off(id(3)).unwrap();
    assert!(same(&e, 1, 2) && !same(&e, 1, 3));
    let split = e.overrides().to_vec();
    // By way of another message than the one it was split from.
    e.remove(id(1));
    assert!(!same(&e, 2, 3));
    e.insert(M::new(1).0);
    e.merge_threads(e.thread_of(id(2)).unwrap(), e.thread_of(id(3)).unwrap()).unwrap();
    assert!(same(&e, 1, 3));

    // Undo puts the split back.
    e.set_overrides(split);
    assert!(same(&e, 1, 2) && !same(&e, 1, 3));
    e.set_overrides(Vec::new());
    assert!(same(&e, 1, 3));

    // A message gone and back (a new row) is where it was put.
    e.insert(M::new(8).subject("Other", false).0);
    e.merge_threads(e.thread_of(id(1)).unwrap(), e.thread_of(id(8)).unwrap()).unwrap();
    e.remove(id(8));
    let mut again = M::new(9).subject("Other", false).0;
    again.message_id = Some(key(8));
    e.insert(again);
    assert!(same(&e, 1, 9));

    // The decisions alone are enough to get the same threads from scratch.
    let (mut f, _) = Engine::load(ThreadingConfig::default(), e.overrides().to_vec(), Vec::new());
    f.insert(M::new(8).subject("Other", false).0);
    f.insert(M::new(1).0);
    assert!(same(&f, 1, 8));
}

#[test]
fn override_for_message_not_yet_seen_applies_on_insert() {
    let mut e = engine();
    e.add_override(Override::Together(key(1), key(2)));
    e.insert(M::new(1).subject("Alpha topic", false).0);
    e.insert(M::new(2).subject("Beta topic", false).people(&[ME, "zz@x.com"]).0);
    assert!(same(&e, 1, 2));
}

#[test]
fn messages_without_message_id_stay_separate() {
    let mut e = engine();
    e.insert(M::new(1).mid(None).subject("Alert one", false).0);
    e.insert(M::new(2).mid(None).subject("Alert two", false).0);
    assert!(!same(&e, 1, 2));
    assert!(e.logical_copies(id(1)).is_empty());
}

#[test]
fn angle_brackets_and_whitespace_in_ids() {
    let mut e = engine();
    e.insert(M::new(1).mid(Some(" <m1@example.com> ")).0);
    e.insert(M::new(2).reply_to("<m1@example.com>").0);
    assert!(same(&e, 1, 2));
}

#[test]
fn remove_rethreads_cluster() {
    let mut e = engine();
    // 1 and 3 are only connected through 2.
    e.insert(M::new(1).subject("one", false).0);
    e.insert(M::new(2).reply_to("m1@example.com").subject("two", true).0);
    e.insert(M::new(3).reply_to("m2@example.com").subject("three", true).0);
    let t = e.thread_of(id(1)).unwrap();
    // Removing the middle message keeps the phantom link (3 references m2,
    // 2 referenced m1, but 2's own references are gone with it), so 3 splits.
    let ch = e.remove(id(2));
    assert_eq!(e.thread_of(id(2)), None);
    assert_eq!(e.thread_of(id(1)), Some(t));
    assert!(!same(&e, 1, 3));
    assert_eq!(ch.created.len(), 1);
    e.remove(id(3));
    e.remove(id(1));
    assert_eq!(e.thread_count(), 0);
    assert!(e.is_empty());
}

#[test]
fn update_existing_message() {
    let mut e = engine();
    e.insert(M::new(1).0);
    e.insert(M::new(2).subject("Separate", false).people(&[ME, "q@q.com"]).0);
    assert!(!same(&e, 1, 2));
    // Headers fetched later reveal 2 is a reply to 1.
    let out = e.insert(M::new(2).subject("Separate", true).reply_to("m1@example.com").0);
    assert!(same(&e, 1, 2));
    assert_eq!(e.len(), 2);
    assert_eq!(out.changes.merged.len(), 1);
}

#[test]
fn hostile_reference_lists() {
    let mut e = engine();
    let refs: Vec<String> = (0..10_000).map(|i| format!("r{i}@spam")).collect();
    let refs_s: Vec<&str> = refs.iter().map(String::as_str).collect();
    e.insert(M::new(1).refs(&refs_s).subject("spam", true).0);
    e.insert(M::new(2).reply_to("r9999@spam").subject("spam2", true).0);
    assert!(same(&e, 1, 2));
    // Truncated to the nearest ancestors, so very old ids do not link.
    e.insert(M::new(3).reply_to("r0@spam").subject("spam3", true).0);
    assert!(!same(&e, 1, 3));
}

#[test]
fn many_messages_scale() {
    let mut e = engine();
    // 2000 messages in 200 conversations of 10, inserted interleaved.
    for i in 0..10u128 {
        for c in 0..200u128 {
            let n = 1 + c * 100 + i;
            let mut m = M::new(n)
                .mid(Some(&format!("c{c}-{i}@x")))
                .subject(&format!("conv {c}"), i > 0)
                .people(&[ME, &format!("p{c}@x.com")]);
            if i > 0 {
                m = m.reply_to(&format!("c{c}-{}@x", i - 1));
            }
            e.insert(m.0);
        }
    }
    assert_eq!(e.thread_count(), 200);
    assert_eq!(e.len(), 2000);
}
