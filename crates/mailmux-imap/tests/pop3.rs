//! POP3 integration tests against GreenMail and Dovecot (see `servers.sh`).
//! `#[ignore]`d like the IMAP ones: `cargo test -p mailmux-imap -- --ignored`.
//! Messages are put in place over IMAP (both servers serve one maildrop over
//! both protocols), then read over POP3.

use std::sync::atomic::{AtomicU32, Ordering};

use async_trait::async_trait;
use mailmux_core::{
    Envelope, MailProvider, ProviderError, RemoteAction, SyncCursor, SyncEvent, SyncSink,
};
use mailmux_imap::{
    untrusted_certificate_fingerprint, ImapAuth, ImapConfig, ImapSession, Pop3Config, Pop3Provider,
    Security, SmtpConfig,
};

fn host() -> String {
    std::env::var("MAILMUX_IT_HOST").unwrap_or_else(|_| "127.0.0.1".into())
}

fn unique_user(prefix: &str) -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    format!(
        "{prefix}{}x{}x{}",
        std::process::id(),
        nanos,
        N.fetch_add(1, Ordering::Relaxed)
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Server {
    GreenMail,
    Dovecot,
}

fn smtp() -> SmtpConfig {
    SmtpConfig {
        host: host(),
        port: 3025,
        security: Security::Plain,
        username: None,
        pinned_fingerprint: None,
    }
}

fn auth() -> ImapAuth {
    ImapAuth::Password {
        password: "pass".into(),
    }
}

fn login(server: Server, user: &str) -> String {
    match server {
        Server::GreenMail => format!("{user}@localhost"),
        Server::Dovecot => user.to_string(),
    }
}

fn pop3(server: Server, user: &str) -> Pop3Config {
    let port = if server == Server::GreenMail {
        3110
    } else {
        31110
    };
    let mut c = Pop3Config::new(
        host(),
        port,
        Security::Plain,
        login(server, user),
        auth(),
        smtp(),
    );
    c.io_timeout_secs = 20;
    c.connect_timeout_secs = 10;
    c
}

async fn seed(server: Server, user: &str, subjects: &[String]) {
    let port = if server == Server::GreenMail {
        3143
    } else {
        31143
    };
    let cfg = ImapConfig::new(
        host(),
        port,
        Security::Plain,
        login(server, user),
        auth(),
        smtp(),
    );
    let mut s = ImapSession::connect(&cfg).await.expect("imap connect");
    for subj in subjects {
        let raw = format!(
            "From: Tester <tester@localhost>\r\nTo: me@localhost\r\nSubject: {subj}\r\nMessage-ID: <{subj}.{}@localhost>\r\n\
             Date: Thu, 17 Dec 2026 10:00:00 +0000\r\n\r\nBody of {subj}\r\n.leading dot line\r\n",
            unique_user("")
        );
        s.append("INBOX", None, raw.as_bytes())
            .await
            .expect("append");
    }
    s.logout().await;
}

#[derive(Default)]
struct Rec {
    events: Vec<SyncEvent>,
    checkpoints: usize,
}

#[async_trait]
impl SyncSink for Rec {
    async fn event(&mut self, event: SyncEvent) -> Result<(), ProviderError> {
        self.events.push(event);
        Ok(())
    }
    async fn checkpoint(&mut self, _cursor: &SyncCursor) -> Result<(), ProviderError> {
        self.checkpoints += 1;
        Ok(())
    }
}

impl Rec {
    /// (remote id, subject) of each download, in order.
    fn upserts(&self) -> Vec<(String, String)> {
        self.events
            .iter()
            .filter_map(|e| match e {
                SyncEvent::Upsert { message, raw } => {
                    assert_eq!(message.mailboxes, vec!["INBOX"]);
                    let raw = String::from_utf8_lossy(raw.as_deref().expect("raw")).to_string();
                    assert!(
                        raw.contains("\r\n.leading dot line\r\n"),
                        "dot-unstuffed: {raw}"
                    );
                    let subj = raw
                        .lines()
                        .find_map(|l| l.strip_prefix("Subject: "))
                        .unwrap_or_default()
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
    fn progress(&self) -> Vec<(u64, Option<u64>)> {
        self.events
            .iter()
            .filter_map(|e| match e {
                SyncEvent::Progress { done, total } => Some((*done, *total)),
                _ => None,
            })
            .collect()
    }
}

async fn sync(p: &Pop3Provider, c: Option<SyncCursor>) -> (Rec, SyncCursor) {
    let mut rec = Rec::default();
    let c = p.sync(c, &mut rec).await.expect("sync");
    (rec, c)
}

async fn lifecycle(server: Server) {
    let user = unique_user("pop");
    let subjects: Vec<String> = (1..=25).map(|i| format!("m{i}")).collect();
    seed(server, &user, &subjects).await;
    let p = Pop3Provider::new(pop3(server, &user));
    p.check_detailed().await.expect("check");

    // Import: newest first, in batches with progress and checkpoints.
    let (rec, c) = sync(&p, None).await;
    let ups = rec.upserts();
    assert_eq!(ups.len(), 25);
    assert_eq!(ups[0].1, "m25");
    assert_eq!(ups[24].1, "m1");
    assert_eq!(rec.progress(), vec![(20, Some(25)), (25, Some(25))]);
    assert!(rec.checkpoints >= 3);

    // Nothing new: nothing downloaded; new mail: only it.
    let (rec, c) = sync(&p, Some(c)).await;
    assert!(rec.upserts().is_empty() && rec.removes().is_empty());
    seed(server, &user, &["n1".to_string()]).await;
    let (rec, c) = sync(&p, Some(c)).await;
    assert_eq!(
        rec.upserts()
            .iter()
            .map(|u| u.1.as_str())
            .collect::<Vec<_>>(),
        vec!["n1"]
    );
    assert!(rec.progress().is_empty(), "no progress after the import");

    // Deleting deletes on the server; the next sync reports it gone.
    let victim = ups.iter().find(|u| u.1 == "m7").unwrap().0.clone();
    assert_eq!(
        &*p.fetch_raw(&victim).await.unwrap(),
        &*p.fetch_raw(&victim).await.unwrap()
    );
    p.apply(&RemoteAction::Delete {
        remote_id: victim.clone(),
    })
    .await
    .unwrap();
    p.apply(&RemoteAction::SetFlags {
        remote_id: ups[0].0.clone(),
        flags: Default::default(),
    })
    .await
    .unwrap();
    assert!(matches!(
        p.apply(&RemoteAction::Move {
            remote_id: ups[0].0.clone(),
            to_mailbox: "Sent".into()
        })
        .await,
        Err(ProviderError::Unsupported(_))
    ));
    let (rec, _) = sync(&p, Some(c)).await;
    assert_eq!(rec.removes(), vec![victim.clone()]);
    assert!(p.fetch_raw(&victim).await.is_err());
}

async fn delete_after_download(server: Server) {
    let user = unique_user("ret");
    seed(server, &user, &["r1".into(), "r2".into()]).await;
    let mut cfg = pop3(server, &user);
    cfg.delete_after_days = Some(0);
    let p = Pop3Provider::new(cfg);
    let (rec, c) = sync(&p, None).await;
    assert_eq!(rec.upserts().len(), 2);
    // Deleted from the server, not reported removed, not downloaded again.
    let (rec, _) = sync(&p, Some(c)).await;
    assert!(
        rec.upserts().is_empty() && rec.removes().is_empty(),
        "{:?}",
        rec.events
    );
    let keep = Pop3Provider::new(pop3(server, &user));
    let (rec, _) = sync(&keep, None).await;
    assert!(rec.upserts().is_empty(), "maildrop should be empty");
}

#[tokio::test]
#[ignore]
async fn greenmail_lifecycle() {
    lifecycle(Server::GreenMail).await;
}

#[tokio::test]
#[ignore]
async fn dovecot_lifecycle() {
    lifecycle(Server::Dovecot).await;
}

#[tokio::test]
#[ignore]
async fn greenmail_delete_after_download() {
    delete_after_download(Server::GreenMail).await;
}

#[tokio::test]
#[ignore]
async fn dovecot_delete_after_download() {
    delete_after_download(Server::Dovecot).await;
}

#[tokio::test]
#[ignore]
async fn greenmail_send_through_smtp_then_download() {
    let user = unique_user("snd");
    let p = Pop3Provider::new(pop3(Server::GreenMail, &user));
    let me = format!("{user}@localhost");
    let raw =
        format!("From: {me}\r\nTo: {me}\r\nSubject: hello pop\r\n\r\nhi\r\n.leading dot line\r\n");
    p.send(
        &Envelope {
            from: me.clone(),
            to: vec![me],
            sent_copy: None,
        },
        raw.as_bytes(),
    )
    .await
    .unwrap();
    let (rec, _) = sync(&p, None).await;
    assert_eq!(
        rec.upserts()
            .iter()
            .map(|u| u.1.as_str())
            .collect::<Vec<_>>(),
        vec!["hello pop"]
    );
}

#[tokio::test]
#[ignore]
async fn dovecot_tls_needs_an_approved_certificate() {
    let user = unique_user("tls");
    seed(Server::Dovecot, &user, &["t1".into()]).await;
    for (port, security) in [(31995, Security::Tls), (31110, Security::Starttls)] {
        let mut cfg = pop3(Server::Dovecot, &user);
        cfg.port = port;
        cfg.security = security;
        // `localhost` so the name check fails the same way as the chain check.
        cfg.host = "localhost".into();
        let err = Pop3Provider::new(cfg.clone()).check().await.unwrap_err();
        let fp = untrusted_certificate_fingerprint(&err)
            .unwrap_or_else(|| panic!("{security:?}: {err:?}"));
        cfg.pinned_fingerprint = Some(fp);
        let p = Pop3Provider::new(cfg);
        let (rec, _) = sync(&p, None).await;
        assert_eq!(rec.upserts().len(), 1, "{security:?}");
    }
}

#[tokio::test]
#[ignore]
async fn dovecot_wrong_password_is_auth() {
    let mut cfg = pop3(Server::Dovecot, &unique_user("bad"));
    cfg.auth = ImapAuth::Password {
        password: "nope".into(),
    };
    let err = Pop3Provider::new(cfg)
        .sync(None, &mut Rec::default())
        .await
        .unwrap_err();
    assert!(matches!(err, ProviderError::Auth(_)), "{err:?}");
}
