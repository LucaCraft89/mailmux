//! Against a mock server, and with `MAILMUX_JMAP_TEST_URL`, `…_USER` and
//! `…_PASSWORD` against a real one (an account whose mail may be deleted):
//! `cargo test -p mailmux-jmap -- --ignored`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use mailmux_core::{
    Envelope, Flags, MailProvider, MailboxRole, ProviderError, RemoteAction, RemoteMailbox, RemoteMessageRef, SyncCursor, SyncEvent, SyncSink,
};
use mailmux_jmap::{JmapAuth, JmapConfig, JmapProvider};
use serde_json::{json, Value};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// What the store would hold.
#[derive(Default)]
struct Mirror {
    boxes: Vec<RemoteMailbox>,
    mail: BTreeMap<String, (RemoteMessageRef, Option<Bytes>)>,
    marked: Option<Vec<String>>,
    checkpoints: Vec<SyncCursor>,
    /// Fail at this many checkpoints, as a crash would.
    stop_after: Option<usize>,
}

#[async_trait::async_trait]
impl SyncSink for Mirror {
    async fn event(&mut self, e: SyncEvent) -> Result<(), ProviderError> {
        match e {
            SyncEvent::Mailboxes(l) => self.boxes = l,
            SyncEvent::Upsert { message, raw } => {
                if let Some(m) = &mut self.marked {
                    m.push(message.remote_id.clone());
                }
                let old = self.mail.remove(&message.remote_id).and_then(|o| o.1);
                self.mail.insert(message.remote_id.clone(), (message, raw.or(old)));
            }
            SyncEvent::Remove { remote_id } => {
                self.mail.remove(&remote_id);
            }
            SyncEvent::RescanStart => self.marked = Some(vec![]),
            SyncEvent::RescanEnd => {
                let seen = self.marked.take().unwrap();
                self.mail.retain(|id, _| seen.contains(id));
            }
            _ => {}
        }
        Ok(())
    }
    async fn checkpoint(&mut self, c: &SyncCursor) -> Result<(), ProviderError> {
        self.checkpoints.push(c.clone());
        match self.stop_after {
            Some(n) if self.checkpoints.len() >= n => Err(ProviderError::Transient("stopped".into())),
            _ => Ok(()),
        }
    }
}

fn config(url: &str, username: &str, password: &str) -> JmapConfig {
    JmapConfig { url: url.into(), email: "me@demo.example".into(), username: username.into(), auth: JmapAuth::Password { password: password.into() } }
}

/// A small JMAP server: messages newest first, each with a number as time.
#[derive(Default)]
struct Fake {
    mail: Vec<u32>,
    lose_state: bool,
    log: Vec<String>,
    /// Deleted right after this many queries.
    vanish: Option<(usize, u32)>,
    /// Said to be new, once.
    arrives: Option<u32>,
}

#[derive(Clone)]
struct Answer(Arc<Mutex<Fake>>);

fn at(n: u32) -> String {
    format!("2026-01-01T00:{:02}:{:02}Z", n / 60, n % 60)
}

impl Respond for Answer {
    fn respond(&self, r: &Request) -> ResponseTemplate {
        let mut f = self.0.lock().unwrap();
        let body: Value = r.body_json().unwrap();
        let mut out = vec![];
        for c in body["methodCalls"].as_array().unwrap() {
            let (name, a) = (c[0].as_str().unwrap(), &c[1]);
            f.log.push(name.to_string());
            let answer = match name {
                "Mailbox/get" => json!({ "list": [{ "id": "in", "name": "Inbox", "role": "inbox" }] }),
                "Email/get" => {
                    let ids: Vec<u32> = a["ids"].as_array().unwrap().iter().map(|i| i.as_str().unwrap()[1..].parse().unwrap()).collect();
                    // In the wrong order on purpose.
                    let l: Vec<Value> = ids.iter().rev().filter(|n| f.mail.contains(n))
                        .map(|n| json!({ "id": format!("m{n}"), "blobId": format!("b{n}"), "mailboxIds": { "in": true }, "keywords": {}, "receivedAt": at(*n) }))
                        .collect();
                    json!({ "state": "s1", "list": l })
                }
                "Email/query" => {
                    let l: Vec<u32> = f.mail.iter().copied().filter(|n| a["filter"]["before"].as_str().is_none_or(|b| at(*n).as_str() < b)).collect();
                    let from = match a["anchor"].as_str() {
                        Some(x) => match l.iter().position(|n| format!("m{n}") == x) {
                            Some(p) => p + 1,
                            None => {
                                out.push(json!(["error", { "type": "anchorNotFound" }, c[2]]));
                                continue;
                            }
                        },
                        None => 0,
                    };
                    let page: Vec<String> = l.iter().skip(from).take(a["limit"].as_u64().unwrap() as usize).map(|n| format!("m{n}")).collect();
                    let queries = f.log.iter().filter(|n| *n == "Email/query").count();
                    if let Some((after, gone)) = f.vanish {
                        if queries == after {
                            f.mail.retain(|n| *n != gone);
                        }
                    }
                    json!({ "ids": page, "total": l.len() })
                }
                "Email/changes" if f.lose_state => {
                    f.lose_state = false;
                    out.push(json!(["error", { "type": "cannotCalculateChanges" }, c[2]]));
                    continue;
                }
                "Email/changes" if f.arrives.is_some() => {
                    let n = f.arrives.take().unwrap();
                    f.mail.insert(0, n);
                    json!({ "newState": "s2", "created": [format!("m{n}")], "updated": [], "destroyed": [], "hasMoreChanges": false })
                }
                "Email/changes" => json!({ "newState": "s1", "created": [], "updated": [], "destroyed": [], "hasMoreChanges": false }),
                n => panic!("{n}"),
            };
            out.push(json!([name, answer, c[2]]));
        }
        ResponseTemplate::new(200).set_body_json(json!({ "methodResponses": out, "sessionState": "x" }))
    }
}

async fn fake(mail: Vec<u32>) -> (MockServer, Arc<Mutex<Fake>>) {
    let server = MockServer::start().await;
    let f = Arc::new(Mutex::new(Fake { mail, ..Default::default() }));
    let session = json!({
        "capabilities": { "urn:ietf:params:jmap:core": { "maxObjectsInGet": 20 } },
        "accounts": { "a": {} }, "primaryAccounts": { "urn:ietf:params:jmap:mail": "a" }, "state": "x",
        "apiUrl": "/api", "downloadUrl": "/raw/{accountId}/{blobId}/{name}?t={type}", "uploadUrl": "/up/{accountId}",
    });
    // Only with the token.
    let auth = || header("authorization", "Bearer tok");
    Mock::given(path("/.well-known/jmap")).and(auth()).respond_with(ResponseTemplate::new(302).insert_header("location", "/session")).mount(&server).await;
    Mock::given(path("/session")).and(auth()).respond_with(ResponseTemplate::new(200).set_body_json(session)).mount(&server).await;
    Mock::given(method("POST")).and(path("/api")).and(auth()).respond_with(Answer(f.clone())).mount(&server).await;
    Mock::given(method("GET")).and(auth()).respond_with(ResponseTemplate::new(200).set_body_string("Subject: x\r\n\r\ny")).mount(&server).await;
    (server, f)
}

#[tokio::test]
async fn imports_all_resumes_and_survives_a_vanished_anchor() {
    let (server, f) = fake((0..70).rev().collect()).await;
    let p = JmapProvider::new(config(&server.uri(), "", "tok")).unwrap();
    // Stops after the second page; the rest comes from the saved cursor.
    let mut m = Mirror { stop_after: Some(3), ..Default::default() };
    assert!(p.sync(None, &mut m).await.is_err());
    assert_eq!(m.mail.len(), 40);
    m.stop_after = None;
    // The message the next page would start after is deleted meanwhile.
    f.lock().unwrap().mail.retain(|n| *n != 30);
    let cur = m.checkpoints.last().cloned();
    let p = JmapProvider::new(config(&server.uri(), "", "tok")).unwrap();
    let cur = p.sync(cur, &mut m).await.unwrap();
    assert_eq!(m.mail.len(), 70, "none skipped (the deleted one goes with the changes)");
    assert!(m.mail.values().all(|(r, raw)| raw.is_some() && r.mailboxes == ["in"]));

    // The state is lost: what is gone is swept, nothing is fetched again.
    {
        let mut f = f.lock().unwrap();
        f.lose_state = true;
        f.mail.retain(|n| *n >= 10);
    }
    let raws = |r: &[Request]| r.iter().filter(|r| r.url.path().starts_with("/raw/")).count();
    let before = raws(&server.received_requests().await.unwrap());
    p.sync(Some(cur), &mut m).await.unwrap();
    assert_eq!(m.mail.len(), 59);
    assert_eq!(raws(&server.received_requests().await.unwrap()), before);
}

#[tokio::test]
async fn new_mail_does_not_wait_for_the_end_of_an_import() {
    let (server, f) = fake((0..45).rev().collect()).await;
    f.lock().unwrap().arrives = Some(99);
    // Start and first page only.
    let mut m = Mirror { stop_after: Some(2), ..Default::default() };
    let p = JmapProvider::new(config(&server.uri(), "", "tok")).unwrap().with_live_interval(Duration::ZERO);
    assert!(p.sync(None, &mut m).await.is_err());
    assert!(m.mail.contains_key("m99"));
    m.stop_after = None;
    p.sync(m.checkpoints.last().cloned(), &mut m).await.unwrap();
    assert_eq!(m.mail.len(), 46);
}

#[tokio::test]
async fn a_message_deleted_during_the_import_skips_no_other() {
    let (server, f) = fake((0..45).rev().collect()).await;
    f.lock().unwrap().vanish = Some((1, 25)); // the last of the first page
    let mut m = Mirror::default();
    JmapProvider::new(config(&server.uri(), "", "tok")).unwrap().sync(None, &mut m).await.unwrap();
    assert_eq!(m.mail.len(), 44);
}

#[tokio::test]
async fn names_the_addresses_it_may_send_from() {
    let server = MockServer::start().await;
    let (mail, submission) = ("urn:ietf:params:jmap:mail", "urn:ietf:params:jmap:submission");
    let session = json!({
        "capabilities": { "urn:ietf:params:jmap:core": {}, mail: {}, submission: {} },
        "accounts": { "a": { "accountCapabilities": { mail: {}, submission: {} } } }, "primaryAccounts": { mail: "a", submission: "a" },
        "state": "x", "apiUrl": "/api", "downloadUrl": "/raw/{accountId}/{blobId}/{name}?t={type}", "uploadUrl": "/up/{accountId}",
    });
    Mock::given(path("/.well-known/jmap")).respond_with(ResponseTemplate::new(200).set_body_json(session)).mount(&server).await;
    let list = json!([{ "id": "1", "email": "me@demo.example" }, { "id": "2", "email": "shop@demo.example" }, { "id": "3", "email": "*@demo.example" }]);
    let answer = move |r: &Request| {
        let id = r.body_json::<Value>().unwrap()["methodCalls"][0][2].clone();
        ResponseTemplate::new(200).set_body_json(json!({ "methodResponses": [["Identity/get", { "list": list }, id]], "sessionState": "x" }))
    };
    Mock::given(path("/api")).respond_with(answer).mount(&server).await;
    let p = JmapProvider::new(config(&server.uri(), "", "tok")).unwrap();
    let got: Vec<_> = p.addresses().await.unwrap().into_iter().map(|a| a.address).collect();
    assert_eq!(got, ["me@demo.example", "shop@demo.example"]);
}

#[tokio::test]
async fn refuses_wrong_sign_ins_and_strange_servers() {
    let (server, _) = fake(vec![]).await;
    let check = |url: String, pw: &'static str| async move { JmapProvider::new(config(&url, "", pw)).unwrap().check().await.unwrap_err() };
    // No submission in this session.
    assert!(check(server.uri(), "tok").await.to_string().contains("may not send mail"));

    let other = MockServer::start().await;
    Mock::given(path("/elsewhere")).respond_with(ResponseTemplate::new(302).insert_header("location", "https://evil.example/jmap")).mount(&other).await;
    Mock::given(path("/plain")).respond_with(ResponseTemplate::new(302).insert_header("location", "http://mail.example.com/jmap")).mount(&other).await;
    Mock::given(path("/denied")).respond_with(ResponseTemplate::new(401)).mount(&other).await;
    Mock::given(path("/page")).respond_with(ResponseTemplate::new(200).set_body_string("<html>")).mount(&other).await;
    let u = other.uri();
    assert!(check(format!("{u}/elsewhere"), "tok").await.to_string().contains("evil.example"));
    assert!(check(format!("{u}/plain"), "tok").await.to_string().contains("https://"));
    assert!(matches!(check(format!("{u}/denied"), "tok").await, ProviderError::Auth(_)));
    assert!(check(format!("{u}/page"), "tok").await.to_string().contains("does not look like"));
    assert!(check(format!("{u}/none"), "tok").await.to_string().contains("no JMAP server"));
}

fn mail(id: &str, subject: &str) -> Vec<u8> {
    format!("From: me@demo.example\r\nTo: me@demo.example\r\nSubject: {subject}\r\nMessage-ID: <{id}@demo.example>\r\nDate: Thu, 24 Dec 2026 05:00:00 +0000\r\n\r\nHello {id}\r\n").into_bytes()
}

#[tokio::test]
#[ignore = "needs a JMAP server"]
async fn real_server() {
    let var = |k: &str| std::env::var(format!("MAILMUX_JMAP_TEST_{k}")).unwrap();
    let cfg = config(&var("URL"), &var("USER"), &var("PASSWORD"));
    let me = cfg.email.clone();
    let p = Arc::new(JmapProvider::new(cfg.clone()).unwrap());
    p.check().await.unwrap();
    let wrong = JmapProvider::new(JmapConfig { auth: JmapAuth::Password { password: "nope".into() }, ..cfg.clone() }).unwrap();
    assert!(matches!(wrong.check().await, Err(ProviderError::Auth(_))));

    let mut m = Mirror::default();
    let mut cur = p.sync(None, &mut m).await.unwrap();
    let id_of = |m: &Mirror, r: MailboxRole| m.boxes.iter().find(|b| b.role == r).map(|b| b.remote_id.clone()).unwrap();
    let (inbox, sent, trash, spam) = (id_of(&m, MailboxRole::Inbox), id_of(&m, MailboxRole::Sent), id_of(&m, MailboxRole::Trash), id_of(&m, MailboxRole::Spam));

    // Sending: filed in Sent, delivered to the Inbox, noticed at once.
    let waiter = { let (p, c) = (p.clone(), cur.clone()); tokio::spawn(async move { let t = Instant::now(); p.wait_for_change(&c, Duration::from_secs(40)).await.unwrap(); t.elapsed() }) };
    tokio::time::sleep(Duration::from_secs(1)).await;
    let tag = format!("t{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis());
    let env = Envelope { from: me.clone(), to: vec![me.clone()], sent_copy: None };
    p.send(&env, &mail(&tag, "Ciao è")).await.unwrap();
    let took = waiter.await.unwrap();
    assert!(took < Duration::from_secs(10), "events: {took:?}");
    let ours = |m: &Mirror| m.mail.values().filter(|(_, r)| r.as_ref().is_some_and(|r| String::from_utf8_lossy(r).contains(&tag))).map(|(r, _)| r.clone()).collect::<Vec<_>>();
    for _ in 0..20 {
        cur = p.sync(Some(cur), &mut m).await.unwrap();
        if ours(&m).iter().any(|r| r.mailboxes == [inbox.clone()]) { break; }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let l = ours(&m);
    let got = l.iter().find(|r| r.mailboxes == [inbox.clone()]).expect("delivered").clone();
    let copy = l.iter().find(|r| r.mailboxes == [sent.clone()]).expect("in Sent").clone();
    assert!(copy.flags.seen && !copy.flags.draft && !got.flags.seen);
    assert_eq!(l.len(), 2);

    // A refused recipient leaves nothing behind.
    let bad = Envelope { from: me.clone(), to: vec!["not an address".into()], sent_copy: None };
    let e = p.send(&bad, &mail(&format!("{tag}-bad"), "no")).await.unwrap_err();
    assert!(matches!(e, ProviderError::Permanent(_)), "{e}");

    // Changes to it.
    let id = got.remote_id.clone();
    let state = |m: &Mirror| m.mail.get(&id).map(|(r, _)| r.clone());
    macro_rules! act { ($a:expr) => {{ p.apply(&$a).await.unwrap(); cur = p.sync(Some(cur), &mut m).await.unwrap(); state(&m) }}; }
    let r = act!(RemoteAction::SetFlags { remote_id: id.clone(), flags: Flags { seen: true, flagged: true, ..Default::default() } }).unwrap();
    assert!(r.flags.seen && r.flags.flagged);
    let r = act!(RemoteAction::SetFlags { remote_id: id.clone(), flags: Flags::default() }).unwrap();
    assert!(!r.flags.seen && !r.flags.flagged);
    assert_eq!(act!(RemoteAction::Move { remote_id: id.clone(), to_mailbox: spam.clone() }).unwrap().mailboxes, std::slice::from_ref(&spam));
    assert_eq!(act!(RemoteAction::Move { remote_id: id.clone(), to_mailbox: inbox.clone() }).unwrap().mailboxes, std::slice::from_ref(&inbox));
    assert_eq!(act!(RemoteAction::AddLabel { remote_id: id.clone(), mailbox: sent.clone() }).unwrap().mailboxes.len(), 2);
    assert_eq!(act!(RemoteAction::RemoveLabel { remote_id: id.clone(), mailbox: sent.clone() }).unwrap().mailboxes, std::slice::from_ref(&inbox));
    assert!(p.apply(&RemoteAction::Destroy { remote_id: id.clone() }).await.is_err(), "not from the Inbox");
    assert_eq!(act!(RemoteAction::Delete { remote_id: id.clone() }).unwrap().mailboxes, std::slice::from_ref(&trash));
    assert!(String::from_utf8_lossy(&p.fetch_raw(&id).await.unwrap()).contains(&tag));
    assert!(act!(RemoteAction::Destroy { remote_id: id.clone() }).is_none());
    // Gone already: nothing to do, no error.
    p.apply(&RemoteAction::Destroy { remote_id: id.clone() }).await.unwrap();
    p.apply(&RemoteAction::Delete { remote_id: id.clone() }).await.unwrap();

    // A message from a file.
    let at = "2019-03-05T09:00:00Z".parse().unwrap();
    let flags = Flags { flagged: true, ..Default::default() };
    p.import(&spam, &mail(&format!("{tag}-file"), "old"), &flags, Some(at)).await.unwrap();
    cur = p.sync(Some(cur), &mut m).await.unwrap();
    let l = ours(&m);
    let l: Vec<_> = l.iter().filter(|r| r.mailboxes == [spam.clone()]).collect();
    assert_eq!(l.len(), 1);
    assert!(l[0].flags.flagged && !l[0].flags.seen && !l[0].flags.draft);

    if let Some(q) = p.quota().await.unwrap() {
        assert!(q.used > 0 && q.limit > 0, "{q:?}");
    }

    // Folders.
    use mailmux_core::{FolderChange as F, FOLDER_EXISTS, FOLDER_NOT_EMPTY};
    let why = |r: Result<Option<String>, ProviderError>| r.unwrap_err().to_string();
    let top = p.change_folder(&F::Create { name: tag.clone(), parent: None }).await.unwrap().unwrap();
    let sub = p.change_folder(&F::Create { name: "Città".into(), parent: Some(top.clone()) }).await.unwrap().unwrap();
    assert!(why(p.change_folder(&F::Create { name: "Città".into(), parent: Some(top.clone()) }).await).contains(FOLDER_EXISTS));
    assert_eq!(p.change_folder(&F::Rename { remote_id: sub.clone(), name: "B".into() }).await.unwrap(), Some(sub.clone()));
    let l = p.list_mailboxes().await.unwrap();
    assert_eq!(l.iter().find(|b| b.remote_id == sub).unwrap().name, format!("{tag}/B"));
    assert!(why(p.change_folder(&F::Delete { remote_id: top.clone() }).await).contains(FOLDER_NOT_EMPTY));
    p.import(&sub, &mail(&format!("{tag}-in"), "in"), &Flags::default(), None).await.unwrap();
    assert!(why(p.change_folder(&F::Delete { remote_id: sub.clone() }).await).contains(FOLDER_NOT_EMPTY));
    let empty = p.change_folder(&F::Create { name: "C".into(), parent: Some(top) }).await.unwrap().unwrap();
    assert_eq!(p.change_folder(&F::Delete { remote_id: empty }).await.unwrap(), None);
    cur = p.sync(Some(cur), &mut m).await.unwrap();

    // Quiet: waits for the whole time.
    let t = Instant::now();
    p.wait_for_change(&cur, Duration::from_secs(3)).await.unwrap();
    assert!(t.elapsed() >= Duration::from_secs(3));

    // A fresh import and a lost state both end up with the same mail.
    let mut again = Mirror::default();
    p.sync(None, &mut again).await.unwrap();
    assert_eq!(again.mail.keys().collect::<Vec<_>>(), m.mail.keys().collect::<Vec<_>>());
    assert!(!again.mail.values().any(|(_, r)| String::from_utf8_lossy(r.as_ref().unwrap()).contains(&format!("{tag}-bad"))));
    p.sync(Some(SyncCursor(json!({ "state": "zzzz" }))), &mut again).await.unwrap();
    assert_eq!(again.mail.len(), m.mail.len());
}
