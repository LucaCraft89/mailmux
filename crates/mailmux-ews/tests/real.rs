//! With `MAILMUX_EWS_TEST_URL`, `…_USER` and `…_PASSWORD`, against a real
//! server and an account whose mail may be deleted:
//! `cargo test -p mailmux-ews -- --ignored`.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use bytes::Bytes;
use mailmux_core::{Envelope, Flags, FolderChange, MailProvider, MailboxRole, ProviderError, RemoteAction, RemoteMailbox, RemoteMessageRef, SyncCursor, SyncEvent, SyncSink};
use mailmux_ews::{EwsAuth, EwsConfig, EwsProvider};

#[derive(Default)]
struct Mirror {
    boxes: Vec<RemoteMailbox>,
    mail: BTreeMap<String, (RemoteMessageRef, Option<Bytes>)>,
    resets: usize,
    /// A message that comes into this Inbox while this other folder is read.
    arrives: Option<(EwsProvider, String, String)>,
    live: bool,
    /// Messages that came while `live`.
    news: Vec<String>,
}

#[async_trait::async_trait]
impl SyncSink for Mirror {
    async fn event(&mut self, e: SyncEvent) -> Result<(), ProviderError> {
        match e {
            SyncEvent::Mailboxes(l) => self.boxes = l,
            SyncEvent::Live(on) => self.live = on,
            SyncEvent::Upsert { message, raw } => {
                if let Some((p, inbox, _)) = self.arrives.take_if(|a| message.mailboxes.contains(&a.2)) {
                    let raw = "From: Zoe <zoe@out.example>\r\nSubject: just in\r\nMessage-ID: <just-in@out.example>\r\n\r\nHi\r\n";
                    p.import(&inbox, raw.as_bytes(), &Flags::default(), None).await?;
                }
                if self.live {
                    self.news.push(String::from_utf8_lossy(raw.as_deref().unwrap_or_default()).into_owned());
                }
                let old = self.mail.remove(&message.remote_id).and_then(|o| o.1);
                self.mail.insert(message.remote_id.clone(), (message, raw.or(old)));
            }
            SyncEvent::Remove { remote_id } => {
                self.mail.remove(&remote_id);
            }
            SyncEvent::MailboxReset { mailbox } => {
                self.resets += 1;
                self.mail.retain(|id, _| !id.starts_with(&format!("{mailbox}\u{1F}")));
            }
            _ => {}
        }
        Ok(())
    }
    async fn checkpoint(&mut self, _: &SyncCursor) -> Result<(), ProviderError> {
        Ok(())
    }
}

impl Mirror {
    fn at(&self, role: MailboxRole) -> String {
        self.boxes.iter().find(|b| b.role == role).unwrap_or_else(|| panic!("no {role:?}")).remote_id.clone()
    }
    fn with(&self, subject: &str) -> Vec<&(RemoteMessageRef, Option<Bytes>)> {
        self.mail.values().filter(|m| m.1.as_ref().is_some_and(|r| String::from_utf8_lossy(r).contains(subject))).collect()
    }
    fn one(&self, subject: &str) -> &RemoteMessageRef {
        let l = self.with(subject);
        assert_eq!(l.len(), 1, "{subject}");
        &l[0].0
    }
}

fn config(password: Option<&str>) -> EwsConfig {
    let var = |n: &str| std::env::var(format!("MAILMUX_EWS_TEST_{n}")).unwrap();
    let user = var("USER");
    let email = std::env::var("MAILMUX_EWS_TEST_EMAIL").unwrap_or(user.clone());
    EwsConfig { url: var("URL"), email, username: user, auth: EwsAuth::Password { password: password.map_or_else(|| var("PASSWORD"), str::to_string) } }
}

#[tokio::test]
#[ignore = "needs a server"]
async fn wrong_password() {
    let p = EwsProvider::new(config(Some("not this"))).unwrap();
    assert!(matches!(p.check().await, Err(ProviderError::Auth(_))));
}

#[tokio::test]
#[ignore = "needs a server"]
async fn new_mail_does_not_wait_for_the_end_of_an_import() {
    let p = EwsProvider::new(config(None)).unwrap().with_live_interval(Duration::ZERO);
    let boxes = p.list_mailboxes().await.unwrap();
    let id = |r: MailboxRole| boxes.iter().find(|b| b.role == r).unwrap().remote_id.clone();
    let (inbox, sent) = (id(MailboxRole::Inbox), id(MailboxRole::Sent));
    // More than a page.
    for n in 0..60 {
        let raw = format!("From: ann@ex.example\r\nSubject: old {n}\r\nMessage-ID: <old{n}@ex.example>\r\n\r\nHi\r\n");
        p.import(&sent, raw.as_bytes(), &Flags::default(), None).await.unwrap();
    }
    let other = EwsProvider::new(config(None)).unwrap();
    let mut m = Mirror { arrives: Some((other, inbox, sent)), ..Default::default() };
    p.sync(None, &mut m).await.unwrap();
    assert!(m.news.iter().any(|r| r.contains("just in")), "{:?}", m.news.len());
}

#[tokio::test]
#[ignore = "needs a server"]
async fn everything() {
    let p = EwsProvider::new(config(None)).unwrap();
    p.check().await.unwrap();
    let mut m = Mirror::default();
    let mut c = p.sync(None, &mut m).await.unwrap();
    let (inbox, trash) = (m.at(MailboxRole::Inbox), m.at(MailboxRole::Trash));
    let run = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis();
    let raw = |n: usize| format!("From: Zoe <zoe@out.example>\r\nTo: ann@ex.example\r\nSubject: T{run}-{n}.\r\nMessage-ID: <{run}.{n}@out.example>\r\nDate: Fri, 25 Dec 2026 10:00:00 +0000\r\n\r\nHi\r\n");

    // More than a page.
    for n in 0..60 {
        let flags = Flags { seen: n % 2 == 0, flagged: n == 1, answered: n == 2, ..Default::default() };
        p.import(&inbox, raw(n).as_bytes(), &flags, Some("2026-12-24T10:00:00Z".parse().unwrap())).await.unwrap();
    }
    c = p.sync(Some(c), &mut m).await.unwrap();
    for n in 0..60 {
        let f = &m.one(&format!("T{run}-{n}.")).flags;
        assert_eq!((f.seen, f.flagged, f.answered, f.draft), (n % 2 == 0, n == 1, n == 2, false), "{n}");
    }

    // Flags, several at once.
    let id = |m: &Mirror, n: usize| m.one(&format!("T{run}-{n}.")).remote_id.clone();
    let on = Flags { seen: true, flagged: true, ..Default::default() };
    let set: Vec<_> = [3, 4, 5].iter().map(|n| RemoteAction::SetFlags { remote_id: id(&m, *n), flags: on.clone() }).collect();
    p.apply_batch(&set).await.unwrap();
    p.apply(&RemoteAction::SetFlags { remote_id: id(&m, 1), flags: Flags::default() }).await.unwrap();
    c = p.sync(Some(c), &mut m).await.unwrap();
    for (n, want) in [(1, false), (3, true), (4, true), (5, true)] {
        let f = &m.one(&format!("T{run}-{n}.")).flags;
        assert_eq!((f.seen, f.flagged), (want, want), "{n}");
    }

    // Moving gives a new id; the old one is no error.
    let old = id(&m, 3);
    p.apply(&RemoteAction::Delete { remote_id: old.clone() }).await.unwrap();
    p.apply(&RemoteAction::Delete { remote_id: old.clone() }).await.unwrap();
    assert!(p.apply(&RemoteAction::Destroy { remote_id: id(&m, 4) }).await.is_err(), "not in Trash");
    c = p.sync(Some(c), &mut m).await.unwrap();
    assert_eq!(m.one(&format!("T{run}-3.")).mailboxes, [trash.as_str()]);
    p.apply(&RemoteAction::Destroy { remote_id: id(&m, 3) }).await.unwrap();
    c = p.sync(Some(c), &mut m).await.unwrap();
    assert!(m.with(&format!("T{run}-3.")).is_empty());
    assert!(p.fetch_raw(&old).await.is_err());
    assert!(!p.fetch_raw(&id(&m, 5)).await.unwrap().is_empty());

    // Folders.
    let name = format!("Größe & <{run}>");
    let make = |parent: Option<String>| FolderChange::Create { name: name.clone(), parent };
    let f = p.change_folder(&make(None)).await.unwrap().unwrap();
    assert!(p.change_folder(&make(None)).await.unwrap_err().to_string().ends_with("folder_exists"));
    let inner = p.change_folder(&make(Some(f.clone()))).await.unwrap().unwrap();
    p.apply(&RemoteAction::Move { remote_id: id(&m, 5), to_mailbox: inner.clone() }).await.unwrap();
    c = p.sync(Some(c), &mut m).await.unwrap();
    assert!(m.boxes.iter().any(|b| b.remote_id == inner && b.name == format!("{name}/{name}")));
    assert_eq!(m.one(&format!("T{run}-5.")).mailboxes, [inner.as_str()]);
    let refused = |r: Result<Option<String>, ProviderError>| assert!(r.unwrap_err().to_string().ends_with("folder_not_empty"));
    refused(p.change_folder(&FolderChange::Delete { remote_id: f.clone() }).await);
    refused(p.change_folder(&FolderChange::Delete { remote_id: inner.clone() }).await);
    p.change_folder(&FolderChange::Rename { remote_id: f.clone(), name: format!("R{run}") }).await.unwrap();
    p.apply(&RemoteAction::Delete { remote_id: id(&m, 5) }).await.unwrap();
    p.change_folder(&FolderChange::Delete { remote_id: inner.clone() }).await.unwrap();
    c = p.sync(Some(c), &mut m).await.unwrap();
    assert!(m.boxes.iter().any(|b| b.remote_id == f && b.name == format!("R{run}")));
    assert!(m.resets > 0 && !m.boxes.iter().any(|b| b.remote_id == inner));
    p.change_folder(&FolderChange::Delete { remote_id: f }).await.unwrap();

    // Waiting for news.
    p.wait_for_change(&c, Duration::from_secs(5)).await.unwrap();
    let from = Instant::now();
    p.wait_for_change(&c, Duration::from_secs(3)).await.unwrap();
    assert!(from.elapsed() >= Duration::from_secs(3), "nothing changed");
    let add = async {
        tokio::time::sleep(Duration::from_secs(2)).await;
        p.import(&inbox, raw(99).as_bytes(), &Flags::default(), None).await.unwrap();
    };
    let from = Instant::now();
    tokio::join!(async { p.wait_for_change(&c, Duration::from_secs(60)).await.unwrap() }, add);
    assert!((2..40).contains(&from.elapsed().as_secs()), "{:?}", from.elapsed());

    // A state the server does not know lists the folder again.
    let n = m.mail.len();
    let mut v = c.0.clone();
    v["folders"][&inbox]["state"] = "AAAA".into();
    let resets = m.resets;
    c = p.sync(Some(SyncCursor(v)), &mut m).await.unwrap();
    assert_eq!(m.mail.len(), n + 1);
    println!("resets for a bad state: {}", m.resets - resets);

    if let Ok(to) = std::env::var("MAILMUX_EWS_TEST_SEND_TO") {
        let from = config(None).email;
        let mail = format!("From: {from}\r\nTo: {to}\r\nBcc: hidden@out.example\r\nSubject: S{run}\r\nMessage-ID: <s{run}@ex.example>\r\nDate: Fri, 25 Dec 2026 10:00:00 +0000\r\n\r\nHi\r\n");
        p.send(&Envelope { from, to: vec![to], sent_copy: None }, mail.as_bytes()).await.unwrap();
        c = p.sync(Some(c), &mut m).await.unwrap();
        let sent = m.at(MailboxRole::Sent);
        assert_eq!(m.one(&format!("S{run}")).mailboxes, [sent]);
    }
    // Clean up.
    let ours: Vec<_> = m.with(&format!("T{run}-")).iter().map(|x| x.0.remote_id.clone()).collect();
    let in_box: Vec<_> = ours.iter().filter(|i| i.starts_with(&inbox)).map(|i| RemoteAction::Delete { remote_id: i.clone() }).collect();
    p.apply_batch(&in_box).await.unwrap();
    p.sync(Some(c), &mut m).await.unwrap();
    assert!(m.with(&format!("T{run}-")).iter().all(|x| x.0.remote_id.starts_with(&trash)), "more than a page of changes");
    let ours: Vec<_> = m.with(&format!("T{run}-")).iter().map(|x| RemoteAction::Destroy { remote_id: x.0.remote_id.clone() }).collect();
    assert!(ours.len() > 55);
    p.apply_batch(&ours).await.unwrap();
}
