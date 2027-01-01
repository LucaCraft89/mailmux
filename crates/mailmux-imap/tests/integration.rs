//! Integration tests against real servers. They are `#[ignore]`d so a plain
//! `cargo test` stays offline. To run:
//!
//! ```sh
//! crates/mailmux-imap/tests/servers.sh start
//! cargo test -p mailmux-imap -- --ignored
//! crates/mailmux-imap/tests/servers.sh stop
//! ```
//!
//! Every test uses a fresh mailbox user, so tests can run in parallel.
//! `MAILMUX_IT_HOST` overrides the server address (default 127.0.0.1).

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use mailmux_core::{
    Envelope, Flags, MailProvider, MailboxRole, ProviderError, RemoteAction, SyncCursor, SyncEvent, SyncSink,
};
use mailmux_imap::{
    parse_remote_id, untrusted_certificate_fingerprint, ImapAuth, ImapConfig, ImapError, ImapProvider, ImapSession,
    Security, SmtpConfig,
};

// ---------- fixtures ----------

fn host() -> String {
    std::env::var("MAILMUX_IT_HOST").unwrap_or_else(|_| "127.0.0.1".into())
}

fn unique_user(prefix: &str) -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    format!("{prefix}{}x{}x{}", std::process::id(), nanos, N.fetch_add(1, Ordering::Relaxed))
}

#[derive(Clone, Copy, Debug)]
enum Server {
    GreenMail,
    Dovecot,
    /// Dovecot with QRESYNC ignored: exercises the CONDSTORE CHANGEDSINCE path.
    DovecotCondstore,
    /// Dovecot with CONDSTORE/QRESYNC ignored: exercises the flag-rescan + UID diff path.
    DovecotPlain,
}

fn smtp_greenmail() -> SmtpConfig {
    SmtpConfig { host: host(), port: 3025, security: Security::Plain, username: None, pinned_fingerprint: None }
}

fn config(server: Server, user: &str) -> ImapConfig {
    let auth = ImapAuth::Password { password: "pass".into() };
    let mut cfg = match server {
        Server::GreenMail => {
            ImapConfig::new(host(), 3143, Security::Plain, format!("{user}@localhost"), auth, smtp_greenmail())
        }
        _ => ImapConfig::new(host(), 31143, Security::Plain, user, auth, smtp_greenmail()),
    };
    cfg.batch_size = 10;
    cfg.flag_rescan_interval_secs = 0;
    cfg.io_timeout_secs = 20;
    cfg.connect_timeout_secs = 10;
    match server {
        Server::DovecotCondstore => cfg.disable_extensions = vec!["QRESYNC".into()],
        Server::DovecotPlain => cfg.disable_extensions = vec!["CONDSTORE".into(), "QRESYNC".into()],
        _ => {}
    }
    cfg
}

fn message(subject: &str, to: &str) -> Vec<u8> {
    format!(
        "From: Tester <tester@localhost>\r\nTo: {to}\r\nSubject: {subject}\r\nMessage-ID: <{subject}.{}@localhost>\r\nDate: Thu, 17 Dec 2026 10:00:00 +0000\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nBody of {subject}\r\n",
        unique_user("")
    )
    .into_bytes()
}

#[derive(Default)]
struct Rec {
    events: Vec<SyncEvent>,
    checkpoints: Vec<SyncCursor>,
    fail_after_checkpoints: Option<usize>,
    /// Arrives in the Inbox after the first import progress.
    arrives: Option<ImapConfig>,
}

#[async_trait]
impl SyncSink for Rec {
    async fn event(&mut self, event: SyncEvent) -> Result<(), ProviderError> {
        self.events.push(event);
        Ok(())
    }
    async fn checkpoint(&mut self, cursor: &SyncCursor) -> Result<(), ProviderError> {
        self.checkpoints.push(cursor.clone());
        if self.checkpoints.len() == 3 {
            if let Some(cfg) = self.arrives.take() {
                seed(&cfg, "INBOX", &["just-in".into()]).await;
            }
        }
        if self.fail_after_checkpoints.is_some_and(|n| self.checkpoints.len() >= n) {
            return Err(ProviderError::Transient("simulated crash".into()));
        }
        Ok(())
    }
}

impl Rec {
    fn upserts(&self) -> Vec<(String, String)> {
        self.events
            .iter()
            .filter_map(|e| match e {
                SyncEvent::Upsert { message, raw } => {
                    let raw = String::from_utf8_lossy(raw.as_deref().expect("raw body")).to_string();
                    let subj = raw
                        .lines()
                        .find_map(|l| l.strip_prefix("Subject: "))
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    Some((message.remote_id.clone(), subj))
                }
                _ => None,
            })
            .collect()
    }
    fn removes(&self) -> Vec<String> {
        self.events
            .iter()
            .filter_map(|e| match e {
                SyncEvent::Remove { remote_id } => Some(remote_id.clone()),
                _ => None,
            })
            .collect()
    }
    fn updates(&self) -> Vec<(String, Flags)> {
        self.events
            .iter()
            .filter_map(|e| match e {
                SyncEvent::Update(m) => Some((m.remote_id.clone(), m.flags.clone())),
                _ => None,
            })
            .collect()
    }
}

async fn sync(p: &ImapProvider, cursor: Option<SyncCursor>) -> (Rec, SyncCursor) {
    let mut rec = Rec::default();
    let c = p.sync(cursor, &mut rec).await.expect("sync");
    (rec, c)
}

async fn seed(cfg: &ImapConfig, mailbox: &str, subjects: &[String]) {
    let mut s = ImapSession::connect(cfg).await.expect("connect");
    for subj in subjects {
        s.append(mailbox, None, &message(subj, "me@localhost")).await.expect("append");
    }
    s.logout().await;
}

async fn session(cfg: &ImapConfig) -> ImapSession {
    ImapSession::connect(cfg).await.expect("connect")
}

fn id_of<'a>(ups: &'a [(String, String)], subject: &str) -> &'a str {
    &ups.iter().find(|(_, s)| s == subject).unwrap_or_else(|| panic!("no upsert for {subject}")).0
}

fn uid(remote_id: &str) -> u32 {
    parse_remote_id(remote_id).unwrap().2
}

// ---------- scenarios ----------

async fn list_mailboxes(server: Server) {
    let cfg = config(server, &unique_user("list"));
    let mut s = session(&cfg).await;
    for m in ["Sent Items", "Posta indesiderata", "Archivio", "Work"] {
        s.create_mailbox(m).await.expect("create");
    }
    s.logout().await;
    let p = ImapProvider::new(cfg);
    let boxes = p.list_mailboxes().await.expect("list");
    let role = |n: &str| boxes.iter().find(|b| b.remote_id == n).unwrap_or_else(|| panic!("{n} missing: {boxes:?}")).role;
    assert_eq!(role("INBOX"), MailboxRole::Inbox);
    assert_eq!(role("Sent Items"), MailboxRole::Sent);
    assert_eq!(role("Posta indesiderata"), MailboxRole::Spam);
    assert_eq!(role("Archivio"), MailboxRole::Archive);
    assert_eq!(role("Work"), MailboxRole::Custom);
    if matches!(server, Server::Dovecot) {
        // Dovecot's default namespace advertises SPECIAL-USE folders.
        for r in [MailboxRole::Sent, MailboxRole::Drafts, MailboxRole::Trash, MailboxRole::Spam] {
            assert!(boxes.iter().any(|b| b.role == r), "{r:?} missing in {boxes:?}");
        }
    }
}

async fn lifecycle(server: Server) {
    let cfg = config(server, &unique_user("life"));
    let subjects: Vec<String> = (1..=25).map(|i| format!("m{i}")).collect();
    seed(&cfg, "INBOX", &subjects).await;
    let p = ImapProvider::new(cfg.clone());

    // First-run import: newest first, batched, checkpointed, with progress.
    let (rec, cursor) = sync(&p, None).await;
    let ups = rec.upserts();
    assert_eq!(ups.len(), 25, "{ups:?}");
    assert_eq!(ups[0].1, "m25");
    assert_eq!(ups[24].1, "m1");
    let uids: Vec<u32> = ups.iter().map(|(id, _)| uid(id)).collect();
    assert!(uids.windows(2).all(|w| w[0] > w[1]), "not newest first: {uids:?}");
    let (mbox, _, _) = parse_remote_id(&ups[0].0).unwrap();
    assert_eq!(mbox, "INBOX");
    assert!(ups[0].0.contains('\u{1F}'));
    assert!(rec.checkpoints.len() >= 3, "checkpoints: {}", rec.checkpoints.len());
    assert!(matches!(rec.events.first(), Some(SyncEvent::Mailboxes(_))));
    let progress: Vec<(u64, Option<u64>)> = rec
        .events
        .iter()
        .filter_map(|e| match e {
            SyncEvent::Progress { done, total } => Some((*done, *total)),
            _ => None,
        })
        .collect();
    assert_eq!(progress.last(), Some(&(25, Some(25))), "{progress:?}");
    assert!(progress.len() >= 4);

    // Nothing changed: no upserts/removes.
    let (rec, cursor) = sync(&p, Some(cursor)).await;
    assert!(rec.upserts().is_empty() && rec.removes().is_empty());

    // Incremental: a new message.
    seed(&cfg, "INBOX", &["m26".into()]).await;
    let (rec, cursor) = sync(&p, Some(cursor)).await;
    let new = rec.upserts();
    assert_eq!(new.len(), 1);
    assert_eq!(new[0].1, "m26");
    assert!(rec.removes().is_empty());

    // Flag change made by another client.
    let m3 = id_of(&ups, "m3").to_string();
    let m5 = id_of(&ups, "m5").to_string();
    let mut s = session(&cfg).await;
    s.select_mailbox("INBOX").await.unwrap();
    s.command(&format!("UID STORE {} +FLAGS (\\Flagged)", uid(&m3))).await.unwrap();
    s.logout().await;
    let (rec, cursor) = sync(&p, Some(cursor)).await;
    let upd = rec.updates();
    let f = upd.iter().find(|(id, _)| *id == m3).unwrap_or_else(|| panic!("no update for m3: {upd:?}"));
    assert!(f.1.flagged);
    if !matches!(server, Server::DovecotPlain | Server::GreenMail) {
        assert_eq!(upd.len(), 1, "CONDSTORE should report only the changed message: {upd:?}");
    }

    // Deletion by another client.
    let mut s = session(&cfg).await;
    s.select_mailbox("INBOX").await.unwrap();
    s.command(&format!("UID STORE {} +FLAGS.SILENT (\\Deleted)", uid(&m5))).await.unwrap();
    s.command("EXPUNGE").await.unwrap();
    s.logout().await;
    let (rec, cursor) = sync(&p, Some(cursor)).await;
    assert_eq!(rec.removes(), vec![m5.clone()]);
    assert!(rec.upserts().is_empty());

    // And again: steady state.
    let (rec, _) = sync(&p, Some(cursor)).await;
    assert!(rec.removes().is_empty() && rec.upserts().is_empty());
}

async fn resume_import(server: Server) {
    let cfg = config(server, &unique_user("resume"));
    let subjects: Vec<String> = (1..=30).map(|i| format!("r{i}")).collect();
    seed(&cfg, "INBOX", &subjects).await;
    let p = ImapProvider::new(cfg);
    // Crash after the 3rd checkpoint (folder snapshot + 2 batches).
    let mut rec = Rec { fail_after_checkpoints: Some(3), ..Default::default() };
    let err = p.sync(None, &mut rec).await.unwrap_err();
    assert!(matches!(err, ProviderError::Transient(_)));
    let saved = rec.checkpoints.last().unwrap().clone();
    let first: Vec<String> = rec.upserts().into_iter().map(|(_, s)| s).collect();
    assert_eq!(first.len(), 20);
    let (rec2, _) = sync(&p, Some(saved)).await;
    let rest: Vec<String> = rec2.upserts().into_iter().map(|(_, s)| s).collect();
    assert_eq!(rest.len(), 10, "{rest:?}");
    let mut all: Vec<String> = first.into_iter().chain(rest).collect();
    all.sort();
    all.dedup();
    assert_eq!(all.len(), 30);
}

async fn new_mail_during_import(server: Server) {
    let user = unique_user("live");
    let cfg = config(server, &user);
    let subjects = |p: &str| (0..35).map(|i| format!("{p}{i}")).collect::<Vec<_>>();
    seed(&cfg, "INBOX", &subjects("in")).await;
    let mut s = session(&cfg).await;
    s.create_mailbox("Old").await.unwrap();
    drop(s);
    seed(&cfg, "Old", &subjects("old")).await;
    let p = ImapProvider::new(cfg.clone()).with_live_interval(Duration::ZERO);
    let mut rec = Rec { arrives: Some(cfg), ..Default::default() };
    let c = p.sync(None, &mut rec).await.unwrap();
    let got: Vec<String> = rec.upserts().into_iter().map(|u| u.1).collect();
    assert_eq!(got.len(), 71, "{got:?}");
    let at = got.iter().position(|s| s == "just-in").unwrap();
    assert!(at < 35, "{server:?}: came at {at}");
    // It is said to be new.
    let live = |i: usize| rec.events[..i].iter().rev().find_map(|e| if let SyncEvent::Live(on) = e { Some(*on) } else { None });
    let i = rec.events.iter().position(|e| matches!(e, SyncEvent::Upsert { raw: Some(r), .. } if String::from_utf8_lossy(r).contains("Body of just-in"))).unwrap();
    assert_eq!(live(i), Some(true));
    let (again, _) = sync(&p, Some(c)).await;
    assert!(again.upserts().is_empty());
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn greenmail_new_mail_during_import() {
    new_mail_during_import(Server::GreenMail).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn dovecot_new_mail_during_import() {
    new_mail_during_import(Server::Dovecot).await;
    new_mail_during_import(Server::DovecotPlain).await;
}

async fn uidvalidity_reset(server: Server) {
    let cfg = config(server, &unique_user("uidv"));
    let mut s = session(&cfg).await;
    s.create_mailbox("Work").await.unwrap();
    s.logout().await;
    seed(&cfg, "Work", &["w1".into(), "w2".into(), "w3".into()]).await;
    let p = ImapProvider::new(cfg.clone());
    let (rec, cursor) = sync(&p, None).await;
    let before = rec.upserts();
    assert_eq!(before.len(), 3);
    let old_validity = parse_remote_id(&before[0].0).unwrap().1;

    tokio::time::sleep(Duration::from_millis(1100)).await;
    let mut s = session(&cfg).await;
    s.delete_mailbox("Work").await.unwrap();
    s.create_mailbox("Work").await.unwrap();
    s.logout().await;
    seed(&cfg, "Work", &["w4".into(), "w5".into()]).await;

    let (rec, _) = sync(&p, Some(cursor)).await;
    let reset_pos = rec
        .events
        .iter()
        .position(|e| matches!(e, SyncEvent::MailboxReset { mailbox } if mailbox == "Work"))
        .expect("MailboxReset for Work");
    let ups = rec.upserts();
    assert_eq!(ups.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>(), vec!["w5", "w4"]);
    let new_validity = parse_remote_id(&ups[0].0).unwrap().1;
    assert_ne!(old_validity, new_validity);
    let first_upsert = rec.events.iter().position(|e| matches!(e, SyncEvent::Upsert { .. })).unwrap();
    assert!(reset_pos < first_upsert);
}

async fn apply_actions(server: Server) {
    let mut cfg = config(server, &unique_user("apply"));
    cfg.include_spam_trash = true;
    let mut s = session(&cfg).await;
    for m in ["Work", "Trash"] {
        // Dovecot auto-creates Trash; ignore "already exists".
        let _ = s.create_mailbox(m).await;
    }
    s.logout().await;
    seed(&cfg, "INBOX", &["a1".into(), "a2".into(), "a3".into(), "a4".into()]).await;
    let p = ImapProvider::new(cfg.clone());
    let (rec, cursor) = sync(&p, None).await;
    let ups = rec.upserts();
    let (a1, a2, a3, a4) = (id_of(&ups, "a1"), id_of(&ups, "a2"), id_of(&ups, "a3"), id_of(&ups, "a4"));

    let raw = p.fetch_raw(a1).await.expect("fetch_raw");
    assert!(String::from_utf8_lossy(&raw).contains("Subject: a1"));

    let flags = Flags { seen: true, flagged: true, keywords: vec!["$Work".into()], ..Default::default() };
    p.apply(&RemoteAction::SetFlags { remote_id: a1.into(), flags: flags.clone() }).await.expect("set flags");
    // What is not named stays.
    let answered = Flags { seen: true, answered: true, ..Default::default() };
    p.apply(&RemoteAction::SetFlags { remote_id: a1.into(), flags: answered }).await.expect("set flags again");
    p.apply(&RemoteAction::Move { remote_id: a2.into(), to_mailbox: "Work".into() }).await.expect("move");
    p.apply(&RemoteAction::Delete { remote_id: a3.into() }).await.expect("delete");
    p.apply(&RemoteAction::AddLabel { remote_id: a4.into(), mailbox: "Work".into() }).await.expect("add label");
    let err = p
        .apply(&RemoteAction::RemoveLabel { remote_id: a4.into(), mailbox: "Work".into() })
        .await
        .unwrap_err();
    assert!(matches!(err, ProviderError::Unsupported(_)), "{err:?}");
    let err = p.fetch_raw("INBOX\u{1F}1\u{1F}999999").await.unwrap_err();
    assert!(matches!(err, ProviderError::Permanent(_)), "{err:?}");

    let (rec, cursor) = sync(&p, Some(cursor)).await;
    let upd = rec.updates();
    let f = &upd.iter().find(|(id, _)| id == a1).unwrap_or_else(|| panic!("no update for a1: {upd:?}")).1;
    assert!(f.seen && !f.flagged && f.answered, "{f:?}");
    assert_eq!(f.keywords, vec!["$Work".to_string()]);
    let mut removed = rec.removes();
    removed.sort();
    let mut expected = vec![a2.to_string(), a3.to_string()];
    expected.sort();
    assert_eq!(removed, expected);
    let new = rec.upserts();
    let in_box = |m: &str, subj: &str| new.iter().any(|(id, s)| s == subj && parse_remote_id(id).unwrap().0 == m);
    assert!(in_box("Work", "a2"), "{new:?}");
    assert!(in_box("Work", "a4"), "{new:?}");
    assert!(in_box("Trash", "a3"), "{new:?}");

    // RemoveLabel on the copy's own mailbox removes it there.
    let a4_work = new.iter().find(|(id, s)| s == "a4" && id.starts_with("Work")).unwrap().0.clone();
    p.apply(&RemoteAction::RemoveLabel { remote_id: a4_work.clone(), mailbox: "Work".into() }).await.unwrap();
    // Deleting from Trash expunges.
    let a3_trash = new.iter().find(|(_, s)| s == "a3").unwrap().0.clone();
    p.apply(&RemoteAction::Delete { remote_id: a3_trash.clone() }).await.unwrap();
    let (rec, _) = sync(&p, Some(cursor)).await;
    let mut removed = rec.removes();
    removed.sort();
    let mut expected = vec![a4_work, a3_trash];
    expected.sort();
    assert_eq!(removed, expected);
}

/// Several messages in one request, with and without MOVE on the server.
async fn apply_batches(server: Server) {
    let cfg = config(server, &unique_user("batch"));
    let mut s = session(&cfg).await;
    s.create_mailbox("Work").await.unwrap();
    s.logout().await;
    seed(&cfg, "INBOX", &["b1".into(), "b2".into(), "b3".into()]).await;
    let p = ImapProvider::new(cfg);
    let (rec, cursor) = sync(&p, None).await;
    let ups = rec.upserts();
    let go = |subject: &str| RemoteAction::Move { remote_id: id_of(&ups, subject).into(), to_mailbox: "Work".into() };
    let both = [go("b1"), go("b3")];
    assert_eq!(p.batch_key(&both[0]), p.batch_key(&both[1]));
    let elsewhere = RemoteAction::Move { remote_id: both[1].remote_id().into(), to_mailbox: "Other".into() };
    assert_ne!(p.batch_key(&both[0]), p.batch_key(&elsewhere));
    p.apply_batch(&both).await.expect("move two");
    let (rec, _) = sync(&p, Some(cursor)).await;
    let mut removed = rec.removes();
    removed.sort();
    let mut expected: Vec<_> = both.iter().map(|a| a.remote_id().to_string()).collect();
    expected.sort();
    assert_eq!(removed, expected);
    let mut moved: Vec<_> = rec.upserts().into_iter().filter(|(id, _)| id.starts_with("Work")).map(|(_, s)| s).collect();
    moved.sort();
    assert_eq!(moved, ["b1", "b3"]);
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn greenmail_apply_batches() {
    apply_batches(Server::GreenMail).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn dovecot_apply_batches() {
    apply_batches(Server::Dovecot).await;
}

async fn idle_wakeup(server: Server) {
    let cfg = config(server, &unique_user("idle"));
    seed(&cfg, "INBOX", &["i1".into()]).await;
    let p = ImapProvider::new(cfg.clone());
    let (_, cursor) = sync(&p, None).await;

    // No change: returns after the timeout.
    let t = Instant::now();
    p.wait_for_change(&cursor, Duration::from_secs(2)).await.unwrap();
    assert!(t.elapsed() >= Duration::from_millis(1900));

    let cfg2 = cfg.clone();
    let writer = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        seed(&cfg2, "INBOX", &["i2".into()]).await;
    });
    let t = Instant::now();
    p.wait_for_change(&cursor, Duration::from_secs(60)).await.unwrap();
    assert!(t.elapsed() < Duration::from_secs(20), "IDLE did not wake up: {:?}", t.elapsed());
    writer.await.unwrap();

    // Cursor is now behind: returns immediately.
    let t = Instant::now();
    p.wait_for_change(&cursor, Duration::from_secs(30)).await.unwrap();
    assert!(t.elapsed() < Duration::from_secs(5));
}

// ---------- GreenMail ----------

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn greenmail_list_mailboxes() {
    list_mailboxes(Server::GreenMail).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn greenmail_lifecycle() {
    lifecycle(Server::GreenMail).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn greenmail_resume_import() {
    resume_import(Server::GreenMail).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn greenmail_uidvalidity_reset() {
    uidvalidity_reset(Server::GreenMail).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn greenmail_apply() {
    apply_actions(Server::GreenMail).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn greenmail_idle() {
    idle_wakeup(Server::GreenMail).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn greenmail_send_smtp() {
    let alice_user = unique_user("alice");
    let bob_user = unique_user("bob");
    let alice = config(Server::GreenMail, &alice_user);
    let bob = config(Server::GreenMail, &bob_user);
    let mut s = session(&alice).await;
    s.create_mailbox("Sent").await.unwrap();
    s.logout().await;
    // Make sure bob's account exists before delivery.
    session(&bob).await.logout().await;

    let pa = ImapProvider::new(alice.clone());
    pa.check().await.expect("check imap+smtp");
    let raw = message("hello-bob", &format!("{bob_user}@localhost"));
    pa.send(
        &Envelope { from: format!("{alice_user}@localhost"), to: vec![format!("{bob_user}@localhost")], sent_copy: None },
        &raw,
    )
    .await
    .expect("send");

    let pb = ImapProvider::new(bob);
    let mut got = Vec::new();
    for _ in 0..20 {
        let (rec, _) = sync(&pb, None).await;
        got = rec.upserts();
        if !got.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].1, "hello-bob");
    assert!(got[0].0.starts_with("INBOX"));

    let (rec, _) = sync(&pa, None).await;
    let sent = rec.upserts();
    assert!(sent.iter().any(|(id, s)| s == "hello-bob" && id.starts_with("Sent")), "{sent:?}");
}

// ---------- Dovecot (CONDSTORE / QRESYNC / IDLE / TLS) ----------

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn dovecot_list_mailboxes() {
    list_mailboxes(Server::Dovecot).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn dovecot_lifecycle_qresync() {
    lifecycle(Server::Dovecot).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn dovecot_lifecycle_condstore() {
    lifecycle(Server::DovecotCondstore).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn dovecot_lifecycle_no_extensions() {
    lifecycle(Server::DovecotPlain).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn dovecot_resume_import() {
    resume_import(Server::Dovecot).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn dovecot_uidvalidity_reset() {
    uidvalidity_reset(Server::Dovecot).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn dovecot_uidvalidity_reset_plain() {
    uidvalidity_reset(Server::DovecotPlain).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn dovecot_apply() {
    apply_actions(Server::Dovecot).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn dovecot_apply_no_extensions() {
    apply_actions(Server::DovecotPlain).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn dovecot_idle() {
    idle_wakeup(Server::Dovecot).await;
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn dovecot_tls_trust_on_first_use() {
    let user = unique_user("tls");
    let mut cfg = config(Server::Dovecot, &user);
    cfg.security = Security::Tls;
    cfg.port = 31993;

    // Self-signed and not pinned: error carries the fingerprint.
    let fp = match ImapSession::connect(&cfg).await.unwrap_err() {
        ImapError::UntrustedCertificate { fingerprint, .. } => fingerprint,
        other => panic!("expected UntrustedCertificate, got {other:?}"),
    };
    assert_eq!(fp.len(), 64);
    let perr = ImapProvider::new(cfg.clone()).list_mailboxes().await.unwrap_err();
    assert_eq!(untrusted_certificate_fingerprint(&perr), Some(fp.clone()));

    // Wrong pin: still rejected.
    cfg.pinned_fingerprint = Some("00".repeat(32));
    assert!(matches!(ImapSession::connect(&cfg).await.unwrap_err(), ImapError::UntrustedCertificate { .. }));

    // Approved pin (colon form accepted): works over implicit TLS and STARTTLS.
    let colon: Vec<String> = fp.as_bytes().chunks(2).map(|c| String::from_utf8_lossy(c).to_uppercase()).collect();
    cfg.pinned_fingerprint = Some(colon.join(":"));
    let boxes = ImapProvider::new(cfg.clone()).list_mailboxes().await.expect("pinned TLS");
    assert!(boxes.iter().any(|b| b.remote_id == "INBOX"));
    cfg.security = Security::Starttls;
    cfg.port = 31143;
    let boxes = ImapProvider::new(cfg).list_mailboxes().await.expect("pinned STARTTLS");
    assert!(boxes.iter().any(|b| b.remote_id == "INBOX"));
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn dovecot_bad_password_is_auth_error() {
    let mut cfg = config(Server::Dovecot, &unique_user("auth"));
    cfg.auth = ImapAuth::Password { password: "wrong".into() };
    let err = ImapProvider::new(cfg).list_mailboxes().await.unwrap_err();
    assert!(matches!(err, ProviderError::Auth(_)), "{err:?}");
}

#[tokio::test]
#[ignore = "needs tests/servers.sh start"]
async fn connection_refused_is_transient() {
    let mut cfg = config(Server::Dovecot, "nobody");
    cfg.port = 1;
    let err = ImapProvider::new(cfg).list_mailboxes().await.unwrap_err();
    assert!(err.is_retryable(), "{err:?}");
}
