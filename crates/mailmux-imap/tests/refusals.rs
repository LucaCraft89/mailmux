//! Servers that refuse one folder or cannot read one message. Needs no real
//! server: a small scripted one answers.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use mailmux_core::{MailProvider, ProviderError, SyncCursor, SyncEvent, SyncSink};
use mailmux_imap::{parse_remote_id, ImapAuth, ImapConfig, ImapProvider, Pop3Config, Pop3Provider, Security, SmtpConfig};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

#[derive(Default)]
struct Mood {
    /// UIDs of the Inbox at which the connection closes, as with Dovecot.
    closes: Vec<u32>,
    /// UIDs of Sent answered with NO, as with Exchange.
    says_no: Vec<u32>,
    locked: bool,
    no_inbox: bool,
    connections: u32,
}

fn uids(set: &str) -> Vec<u32> {
    set.split(',')
        .flat_map(|p| {
            let (a, b) = p.split_once(':').unwrap_or((p, p));
            let a: u32 = a.parse().unwrap();
            let b = if b == "*" { 12 } else { b.parse().unwrap() };
            a.min(b)..=b.max(a)
        })
        .filter(|u| (1..=12).contains(u))
        .collect()
}

async fn server(mood: Arc<Mutex<Mood>>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = l.accept().await {
            let mood = mood.clone();
            mood.lock().unwrap().connections += 1;
            tokio::spawn(async move {
                let (r, mut w) = tcp.into_split();
                let mut lines = BufReader::new(r).lines();
                w.write_all(b"* OK [CAPABILITY IMAP4rev1] hello\r\n").await.unwrap();
                let mut folder = String::new();
                while let Ok(Some(line)) = lines.next_line().await {
                    let (tag, cmd) = line.split_once(' ').unwrap();
                    let words: Vec<&str> = cmd.split(' ').collect();
                    let mut out = String::new();
                    let mut end = "OK done".to_string();
                    let mut bye = false;
                    let refuse = {
                        let m = mood.lock().unwrap();
                        cmd.contains("\"Locked\"") && m.locked || cmd.contains("\"INBOX\"") && m.no_inbox
                    };
                    match words[0] {
                        _ if refuse => end = "NO [SERVERBUG] Internal error occurred".into(),
                        "CAPABILITY" => out += "* CAPABILITY IMAP4rev1\r\n",
                        "LIST" => {
                            for f in ["INBOX", "Locked", "Sent"] {
                                out += &format!("* LIST () \"/\" \"{f}\"\r\n");
                            }
                        }
                        "STATUS" => out += &format!("* STATUS {} (MESSAGES 12 UIDNEXT 13 UIDVALIDITY 1)\r\n", words[1]),
                        "EXAMINE" | "SELECT" => {
                            folder = words[1].trim_matches('"').to_string();
                            out += "* 12 EXISTS\r\n* OK [UIDVALIDITY 1] ok\r\n* OK [UIDNEXT 13] ok\r\n";
                        }
                        "UID" if words[1] == "SEARCH" => {
                            let found = if words[2] == "ALL" { uids("1:12") } else { uids(words[3]) };
                            out += &format!("* SEARCH {}\r\n", found.iter().map(u32::to_string).collect::<Vec<_>>().join(" "));
                        }
                        "UID" => {
                            for u in uids(words[2]) {
                                let text = format!("Subject: {folder} {u}\r\n\r\nhello\r\n");
                                let m = mood.lock().unwrap();
                                if folder == "INBOX" && m.closes.contains(&u) && cmd.contains("BODY") {
                                    out += &format!("* {u} FETCH (UID {u} FLAGS ())\r\n* BYE FETCH failed\r\n");
                                    bye = true;
                                    break;
                                }
                                if folder == "Sent" && m.says_no.contains(&u) && cmd.contains("BODY") {
                                    end = "NO some messages could not be fetched".into();
                                    continue;
                                }
                                out += &format!("* {u} FETCH (UID {u} FLAGS () BODY[] {{{}}}\r\n{text})\r\n", text.len());
                            }
                        }
                        _ => {}
                    }
                    if !bye {
                        out += &format!("{tag} {end}\r\n");
                    }
                    if w.write_all(out.as_bytes()).await.is_err() || bye {
                        return;
                    }
                }
            });
        }
    });
    port
}

#[derive(Default)]
struct Got(Vec<(String, u32)>, Option<(u64, Vec<String>)>);

#[async_trait]
impl SyncSink for Got {
    async fn event(&mut self, event: SyncEvent) -> Result<(), ProviderError> {
        if let SyncEvent::Upsert { message, raw } = event {
            let (folder, _, uid) = parse_remote_id(&message.remote_id).unwrap();
            assert!(String::from_utf8(raw.unwrap().to_vec()).unwrap().starts_with(&format!("Subject: {folder} {uid}\r\n")));
            self.0.push((folder, uid));
        } else if let SyncEvent::Missing { messages, folders } = event {
            self.1 = Some((messages, folders));
        }
        Ok(())
    }
    async fn checkpoint(&mut self, _: &SyncCursor) -> Result<(), ProviderError> {
        Ok(())
    }
}

impl Got {
    fn of(&self, folder: &str) -> Vec<u32> {
        let mut v: Vec<u32> = self.0.iter().filter(|(f, _)| f == folder).map(|(_, u)| *u).collect();
        v.sort_unstable();
        v
    }
}

fn provider(port: u16) -> ImapProvider {
    let smtp = SmtpConfig { host: "127.0.0.1".into(), port: 1, security: Security::Plain, username: None, pinned_fingerprint: None };
    let mut cfg = ImapConfig::new("127.0.0.1", port, Security::Plain, "u", ImapAuth::Password { password: "p".into() }, smtp);
    cfg.batch_size = 5;
    ImapProvider::new(cfg)
}

fn all_but(without: &[u32]) -> Vec<u32> {
    (1..=12).filter(|u| !without.contains(u)).collect()
}

#[tokio::test]
async fn one_bad_folder_or_message_does_not_stop_the_rest() {
    let mood = Arc::new(Mutex::new(Mood { closes: vec![4, 9], says_no: vec![12], locked: true, ..Default::default() }));
    let p = provider(server(mood.clone()).await);
    let mut got = Got::default();
    let c = p.sync(None, &mut got).await.unwrap();
    assert_eq!(got.of("INBOX"), all_but(&[4, 9]));
    assert_eq!(got.of("Sent"), all_but(&[12]));
    assert!(got.of("Locked").is_empty());
    assert_eq!(got.1, Some((3, vec!["Locked".into()])));

    // They are not asked for at each sync, which would cost a connection each.
    let before = mood.lock().unwrap().connections;
    let mut got = Got::default();
    let mut c = p.sync(Some(c), &mut got).await.unwrap();
    assert!(got.0.is_empty(), "{:?}", got.0);
    assert_eq!(mood.lock().unwrap().connections, before);

    // The folder comes once it opens, the messages when it is time to ask again.
    *mood.lock().unwrap() = Mood { closes: vec![9], ..Default::default() };
    c.0["folders"]["INBOX"]["missed_at"] = 1.into();
    c.0["folders"]["Sent"]["missed_at"] = 1.into();
    let mut got = Got::default();
    let c = p.sync(Some(c), &mut got).await.unwrap();
    assert_eq!(got.of("INBOX"), [4]);
    assert_eq!(got.of("Sent"), [12]);
    assert_eq!(got.of("Locked"), all_but(&[]));
    assert_eq!(got.1, Some((1, vec![])));
    assert_eq!(c.0["folders"]["INBOX"]["missed"], "9");
    assert!(c.0["folders"]["Sent"].get("missed").is_none());
}

#[tokio::test]
async fn a_refused_inbox_is_an_error() {
    let mood = Arc::new(Mutex::new(Mood { no_inbox: true, ..Default::default() }));
    let p = provider(server(mood.clone()).await);
    p.sync(None, &mut Got::default()).await.unwrap_err();
    mood.lock().unwrap().no_inbox = false;
    let mut got = Got::default();
    p.sync(None, &mut got).await.unwrap();
    assert_eq!(got.of("INBOX"), all_but(&[]));
}

/// Three messages: 1 and 3 in order; 2 ends the connection, or is refused.
async fn pop3_server(bad: Arc<Mutex<Option<&'static str>>>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = l.accept().await {
            let bad = bad.clone();
            tokio::spawn(async move {
                let (r, mut w) = tcp.into_split();
                let mut lines = BufReader::new(r).lines();
                w.write_all(b"+OK hello\r\n").await.unwrap();
                while let Ok(Some(line)) = lines.next_line().await {
                    let is_bad = *bad.lock().unwrap();
                    let out = match (line.as_str(), is_bad) {
                        ("CAPA", _) => "+OK\r\nUSER\r\nUIDL\r\n.\r\n".to_string(),
                        ("UIDL", _) => "+OK\r\n1 a\r\n2 b\r\n3 c\r\n.\r\n".into(),
                        ("RETR 2", Some("")) => return,
                        ("RETR 2", Some(no)) => no.into(),
                        (c, _) if c.starts_with("RETR") => format!("+OK\r\nSubject: INBOX {}\r\n\r\nhello\r\n.\r\n", &c[5..]),
                        _ => "+OK\r\n".into(),
                    };
                    if w.write_all(out.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    port
}

#[derive(Default)]
struct Ids(Vec<String>);

#[async_trait]
impl SyncSink for Ids {
    async fn event(&mut self, event: SyncEvent) -> Result<(), ProviderError> {
        if let SyncEvent::Upsert { message, .. } = event {
            self.0.push(message.remote_id);
        }
        Ok(())
    }
    async fn checkpoint(&mut self, _: &SyncCursor) -> Result<(), ProviderError> {
        Ok(())
    }
}

#[tokio::test]
async fn one_bad_message_does_not_stop_pop3() {
    for how in ["", "-ERR cannot read it\r\n"] {
        let bad = Arc::new(Mutex::new(Some(how)));
        let smtp = SmtpConfig { host: "127.0.0.1".into(), port: 1, security: Security::Plain, username: None, pinned_fingerprint: None };
        let port = pop3_server(bad.clone()).await;
        let p = Pop3Provider::new(Pop3Config::new("127.0.0.1", port, Security::Plain, "u", ImapAuth::Password { password: "p".into() }, smtp));
        let mut got = Ids::default();
        let c = p.sync(None, &mut got).await.unwrap();
        assert_eq!(got.0, ["c", "a"]);
        assert!(c.0["pop3"]["missed"]["b"].is_i64());
        // Once a day.
        *bad.lock().unwrap() = None;
        let mut got = Ids::default();
        let mut c = p.sync(Some(c), &mut got).await.unwrap();
        assert!(got.0.is_empty());
        c.0["pop3"]["missed"]["b"] = 1.into();
        let c = p.sync(Some(c), &mut got).await.unwrap();
        assert_eq!(got.0, ["b"]);
        assert!(c.0["pop3"].get("missed").is_none());
    }
}

/// Makes a change in the middle of a sync, and waits for it.
struct Meddler<'a>(&'a ImapProvider, u32);

#[async_trait]
impl SyncSink for Meddler<'_> {
    async fn event(&mut self, event: SyncEvent) -> Result<(), ProviderError> {
        if let SyncEvent::Upsert { message, .. } = event {
            let flags = mailmux_core::Flags { seen: true, ..Default::default() };
            self.0.apply(&mailmux_core::RemoteAction::SetFlags { remote_id: message.remote_id, flags }).await?;
            self.1 += 1;
        }
        Ok(())
    }
    async fn checkpoint(&mut self, _: &SyncCursor) -> Result<(), ProviderError> {
        Ok(())
    }
}

#[tokio::test]
async fn changes_do_not_wait_for_an_import() {
    let mood = Arc::new(Mutex::new(Mood::default()));
    let p = provider(server(mood.clone()).await).with_live_interval(std::time::Duration::from_millis(300));
    let mut sink = Meddler(&p, 0);
    tokio::time::timeout(std::time::Duration::from_secs(10), p.sync(None, &mut sink)).await.expect("waited for the sync").unwrap();
    assert_eq!(sink.1, 36);
    assert_eq!(mood.lock().unwrap().connections, 2);
}
