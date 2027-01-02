//! End-to-end tests against a mocked Google token endpoint and Gmail API (wiremock).

use std::time::{Duration, Instant};

use async_trait::async_trait;
use base64::Engine;
use mailmux_core::{
    Envelope, Flags, MailProvider, MailboxRole, ProviderError, RemoteAction, SyncCursor, SyncEvent,
    SyncSink,
};
use mailmux_gmail::{oauth, GmailConfig, GmailCursor, GmailProvider};
use serde_json::{json, Value};
use wiremock::matchers::{
    body_json, body_string_contains, header, method, path, query_param, query_param_is_missing,
};
use wiremock::{Mock, MockServer, ResponseTemplate};

const B: &str = "/gmail/v1/users/me";

fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

fn raw_of(id: &str) -> Vec<u8> {
    format!("Message-ID: <{id}@x>\r\nSubject: {id}\r\n\r\nbody of {id}\r\n").into_bytes()
}

fn config(server: &MockServer) -> GmailConfig {
    let mut c = GmailConfig::new("me@gmail.com", "cid", "csecret", "rtoken");
    c.api_base = server.uri();
    c.token_url = format!("{}/token", server.uri());
    c.batch_size = 2;
    c.max_concurrency = 4;
    c.quota_units_per_sec = 0;
    c.rate_limit_retries = 0;
    // These tests cover the spam/trash-excluding mirror (off by default now).
    c.include_spam_trash = false;
    c
}

async fn provider(server: &MockServer) -> GmailProvider {
    GmailProvider::new(config(server)).unwrap()
}

async fn mount_token(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"access_token": "at1", "expires_in": 3599, "token_type": "Bearer"}),
        ))
        .mount(server)
        .await;
}

fn labels_body(extra: &[(&str, &str)]) -> Value {
    let mut l = vec![
        json!({"id": "INBOX", "name": "INBOX", "type": "system"}),
        json!({"id": "SENT", "name": "SENT", "type": "system"}),
        json!({"id": "UNREAD", "name": "UNREAD", "type": "system"}),
        json!({"id": "CATEGORY_SOCIAL", "name": "CATEGORY_SOCIAL", "type": "system"}),
    ];
    for (id, name) in extra {
        l.push(json!({"id": id, "name": name, "type": "user"}));
    }
    json!({ "labels": l })
}

async fn mount_labels(server: &MockServer, body: Value) {
    Mock::given(method("GET"))
        .and(path(format!("{B}/labels")))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

async fn mount_profile(server: &MockServer, history_id: &str) {
    Mock::given(method("GET"))
        .and(path(format!("{B}/profile")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"emailAddress": "me@gmail.com", "historyId": history_id})),
        )
        .mount(server)
        .await;
}

async fn mount_raw(server: &MockServer, id: &str, labels: &[&str], expect: u64) {
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/{id}")))
        .and(query_param("format", "raw"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": id, "threadId": format!("t-{id}"), "labelIds": labels, "raw": b64(&raw_of(id))
        })))
        .expect(expect)
        .mount(server)
        .await;
}

async fn mount_minimal(server: &MockServer, id: &str, labels: &[&str]) {
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/{id}")))
        .and(query_param("format", "minimal"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"id": id, "threadId": format!("t-{id}"), "labelIds": labels}),
            ),
        )
        .expect(1)
        .mount(server)
        .await;
}

#[derive(Default)]
struct Rec {
    events: Vec<SyncEvent>,
    checkpoints: Vec<Value>,
    /// Fail (simulated crash) when an Upsert for this id arrives.
    crash_on: Option<String>,
}

#[async_trait]
impl SyncSink for Rec {
    async fn event(&mut self, event: SyncEvent) -> Result<(), ProviderError> {
        if let (Some(c), SyncEvent::Upsert { message, .. }) = (&self.crash_on, &event) {
            if &message.remote_id == c {
                return Err(ProviderError::Transient("simulated crash".into()));
            }
        }
        self.events.push(event);
        Ok(())
    }
    async fn checkpoint(&mut self, cursor: &SyncCursor) -> Result<(), ProviderError> {
        self.checkpoints.push(cursor.0.clone());
        Ok(())
    }
}

/// Compact rendering of events for assertions.
fn summary(events: &[SyncEvent]) -> Vec<String> {
    events
        .iter()
        .map(|e| match e {
            SyncEvent::Mailboxes(m) => format!(
                "mailboxes:{}",
                m.iter()
                    .map(|x| x.remote_id.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            SyncEvent::Upsert { message, raw } => {
                format!(
                    "upsert:{}:{}",
                    message.remote_id,
                    if raw.is_some() { "raw" } else { "noraw" }
                )
            }
            SyncEvent::Update(m) => format!("update:{}", m.remote_id),
            SyncEvent::Remove { remote_id } => format!("remove:{remote_id}"),
            SyncEvent::MailboxReset { mailbox } => format!("reset:{mailbox}"),
            SyncEvent::RescanStart => "rescan-start".to_string(),
            SyncEvent::RescanEnd => "rescan-end".to_string(),
            SyncEvent::Live(on) => format!("live:{on}"),
            SyncEvent::Missing { .. } => "missing".into(),
            SyncEvent::Progress { done, total } => format!(
                "progress:{done}/{}",
                total.map(|t| t.to_string()).unwrap_or_default()
            ),
        })
        .collect()
}

// ------------------------------------------------------------------ auth

#[tokio::test]
async fn token_refresh_is_cached_and_401_retried_once() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains("grant_type=refresh_token"))
        .and(body_string_contains("refresh_token=rtoken"))
        // client_secret_basic: Basic base64("cid:csecret"); the secret is not in the body
        .and(header("authorization", "Basic Y2lkOmNzZWNyZXQ="))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"access_token": "at1", "expires_in": 3599})),
        )
        .expect(2) // initial + once after the 401
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/profile")))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"error": {"code": 401, "message": "Invalid Credentials"}})),
        )
        .up_to_n_times(1)
        .with_priority(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/profile")))
        .and(header("authorization", "Bearer at1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"emailAddress": "me@gmail.com", "historyId": "1"})),
        )
        .expect(3)
        .mount(&server)
        .await;
    let p = provider(&server).await;
    p.check().await.unwrap();
    // Cached: no further token requests.
    p.check().await.unwrap();
    p.check().await.unwrap();
}

#[tokio::test]
async fn persistent_401_is_auth() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/labels")))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"error": {"code": 401, "message": "Invalid Credentials"}})),
        )
        .expect(2)
        .mount(&server)
        .await;
    let e = provider(&server).await.list_mailboxes().await.unwrap_err();
    assert!(matches!(e, ProviderError::Auth(_)), "{e:?}");
}

#[tokio::test]
async fn invalid_grant_is_auth_with_testing_hint() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(json!({"error": "invalid_grant", "error_description": "Token has been expired or revoked."})),
        )
        .mount(&server)
        .await;
    let e = provider(&server).await.check().await.unwrap_err();
    let ProviderError::Auth(msg) = e else {
        panic!("{e:?}")
    };
    assert!(
        msg.contains("invalid_grant") && msg.contains("7 days") && msg.contains("Testing"),
        "{msg}"
    );
}

#[tokio::test]
async fn rate_limit_is_retried_in_place() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/labels")))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "0"))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/labels")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"labels": []})))
        .mount(&server)
        .await;
    let mut c = config(&server);
    c.rate_limit_retries = 3;
    c.quota_units_per_sec = 200;
    let p = GmailProvider::new(c).unwrap();
    p.list_mailboxes().await.unwrap();
}

#[tokio::test]
async fn rate_limit_honours_retry_after() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/labels")))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "12"))
        .mount(&server)
        .await;
    let e = provider(&server).await.list_mailboxes().await.unwrap_err();
    assert!(
        matches!(e, ProviderError::RateLimited { retry_after: Some(d) } if d == Duration::from_secs(12)),
        "{e:?}"
    );

    let server = MockServer::start().await;
    mount_token(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/labels")))
        .respond_with(ResponseTemplate::new(403).set_body_json(
            json!({"error": {"code": 403, "message": "Quota", "errors": [{"reason": "rateLimitExceeded"}]}}),
        ))
        .mount(&server)
        .await;
    let e = provider(&server).await.list_mailboxes().await.unwrap_err();
    assert!(matches!(e, ProviderError::RateLimited { .. }), "{e:?}");
}

// ------------------------------------------------------------------ mailboxes

#[tokio::test]
async fn labels_map_to_mailboxes() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_labels(&server, labels_body(&[("Label_1", "Receipts")])).await;
    let m = provider(&server).await.list_mailboxes().await.unwrap();
    let ids: Vec<_> = m
        .iter()
        .map(|x| (x.remote_id.as_str(), x.role, x.name.as_str()))
        .collect();
    assert_eq!(
        ids,
        vec![
            ("INBOX", MailboxRole::Inbox, "Inbox"),
            ("Label_1", MailboxRole::Custom, "Receipts"),
            ("SENT", MailboxRole::Sent, "Sent")
        ]
    );
}

#[tokio::test]
async fn names_the_addresses_it_may_send_from() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/settings/sendAs")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"sendAs": [
            {"sendAsEmail": "me@gmail.com", "isPrimary": true},
            {"sendAsEmail": "shop@x.example", "displayName": "The Shop", "verificationStatus": "accepted"},
            {"sendAsEmail": "new@x.example", "verificationStatus": "pending"}
        ]})))
        .mount(&server)
        .await;
    let got = provider(&server).await.addresses().await.unwrap();
    let got: Vec<_> = got.iter().map(|a| (a.address.as_str(), a.name.as_str())).collect();
    assert_eq!(got, [("me@gmail.com", ""), ("shop@x.example", "The Shop")]);
}

#[tokio::test]
async fn labels_are_made_renamed_and_deleted() {
    use mailmux_core::{FolderChange as F, FOLDER_EXISTS};
    let server = MockServer::start().await;
    mount_token(&server).await;
    let label = |id: &str, name: &str| json!({"id": id, "name": name, "type": if id == "INBOX" { "system" } else { "user" }});
    Mock::given(method("GET"))
        .and(path(format!("{B}/labels")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"labels": [label("INBOX", "INBOX"), label("Label_1", "Work"), label("Label_2", "Work/A"), label("Label_3", "Workshop")]})))
        .mount(&server)
        .await;
    let sent = |verb: &str, at: &str, name: &str, id: &str| {
        Mock::given(method(verb))
            .and(path(format!("{B}/labels{at}")))
            .and(wiremock::matchers::body_json(json!({"name": name})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": id})))
            .expect(1)
    };
    sent("POST", "", "Work/B", "Label_4").mount(&server).await;
    sent("PATCH", "/Label_1", "Job", "Label_1").mount(&server).await;
    sent("PATCH", "/Label_2", "Job/A", "Label_2").mount(&server).await;
    Mock::given(method("DELETE")).and(path(format!("{B}/labels/Label_3"))).respond_with(ResponseTemplate::new(204)).expect(1).mount(&server).await;
    let p = provider(&server).await;
    let new = |name: &str, parent: Option<&str>| F::Create { name: name.into(), parent: parent.map(Into::into) };
    assert_eq!(p.change_folder(&new("B", Some("Label_1"))).await.unwrap().as_deref(), Some("Label_4"));
    assert!(p.change_folder(&new("a", Some("Label_1"))).await.unwrap_err().to_string().contains(FOLDER_EXISTS));
    p.change_folder(&F::Rename { remote_id: "Label_1".into(), name: "Job".into() }).await.unwrap();
    assert_eq!(p.change_folder(&F::Delete { remote_id: "Label_3".into() }).await.unwrap(), None);
    assert!(p.change_folder(&F::Delete { remote_id: "INBOX".into() }).await.is_err());
}

#[tokio::test]
async fn files_a_message_from_elsewhere() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    Mock::given(method("POST"))
        .and(path(format!("{B}/messages")))
        .and(query_param("internalDateSource", "dateHeader"))
        .and(wiremock::matchers::body_json(json!({"raw": b64(b"Subject: x\r\n\r\ny"), "labelIds": ["Label_1", "UNREAD", "STARRED"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "1"})))
        .expect(1)
        .mount(&server)
        .await;
    let flags = Flags { flagged: true, ..Default::default() };
    provider(&server).await.import("Label_1", b"Subject: x\r\n\r\ny", &flags, None).await.unwrap();
}

// ------------------------------------------------------------------ import

#[tokio::test]
async fn first_import_two_pages_with_resume_from_page_token() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_labels(&server, labels_body(&[("Label_1", "Receipts")])).await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/profile")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"historyId": "100", "messagesTotal": 3})))
        .up_to_n_times(2)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages")))
        .and(query_param_is_missing("pageToken"))
        .and(query_param("includeSpamTrash", "false"))
        .and(query_param("maxResults", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "messages": [{"id": "m3", "threadId": "t-m3"}, {"id": "m2", "threadId": "t-m2"}],
            "nextPageToken": "p2", "resultSizeEstimate": 2
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages")))
        .and(query_param("pageToken", "p2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "messages": [{"id": "m1", "threadId": "t-m1"}], "resultSizeEstimate": 3
        })))
        .expect(2) // crashed run + resumed run
        .mount(&server)
        .await;
    mount_raw(&server, "m3", &["INBOX", "UNREAD"], 1).await;
    mount_raw(&server, "m2", &["INBOX", "Label_1", "STARRED"], 1).await;
    mount_raw(&server, "m1", &["SENT"], 2).await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/history")))
        .and(query_param("startHistoryId", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"historyId": "100"})))
        .expect(2) // the look for new mail, and the end
        .mount(&server)
        .await;
    // Later: the resume must not take this history id for its own.
    mount_profile(&server, "900").await;

    // Run 1 "crashes" while handling the first message of page 2.
    let p = provider(&server).await;
    let mut sink = Rec {
        crash_on: Some("m1".into()),
        ..Default::default()
    };
    let e = p.sync(None, &mut sink).await.unwrap_err();
    assert!(matches!(e, ProviderError::Transient(_)));
    assert_eq!(
        summary(&sink.events),
        vec![
            "mailboxes:INBOX,Label_1,SENT",
            "upsert:m3:raw",
            "upsert:m2:raw",
            "progress:2/3"
        ]
    );
    let SyncEvent::Upsert { message, raw } = &sink.events[1] else {
        panic!()
    };
    assert_eq!(raw.as_deref(), Some(&raw_of("m3")[..]));
    assert_eq!(message.thread_hint.as_deref(), Some("t-m3"));
    assert!(!message.flags.seen);
    let SyncEvent::Upsert { message, .. } = &sink.events[2] else {
        panic!()
    };
    assert_eq!(message.mailboxes, vec!["INBOX", "Label_1", "STARRED"]);
    assert!(message.flags.flagged && message.flags.seen);
    assert_eq!(sink.checkpoints.len(), 2);
    assert_eq!(
        sink.checkpoints[0],
        json!({"history_id": "100", "import": {"page_token": null, "done": false, "fetched": 0}})
    );
    let saved = sink.checkpoints.last().unwrap().clone();
    assert_eq!(saved["history_id"], "100");
    assert_eq!(saved["import"]["page_token"], "p2");
    assert_eq!(saved["import"]["done"], false);

    // Run 2 (fresh process) resumes from the page token.
    let p = provider(&server).await;
    let mut sink = Rec::default();
    let c = p.sync(Some(SyncCursor(saved)), &mut sink).await.unwrap();
    assert_eq!(
        summary(&sink.events),
        vec![
            "live:true",
            "mailboxes:INBOX,Label_1,SENT",
            "live:false",
            "upsert:m1:raw",
            "progress:3/3"
        ]
    );
    let g = GmailCursor::from_sync(&c).unwrap();
    assert_eq!(g.history_id, "100");
    assert!(g.import.as_ref().unwrap().done);
    assert_eq!(g.import.as_ref().unwrap().page_token, None);
}

// ------------------------------------------------------------------ incremental

#[tokio::test]
async fn incremental_history_is_coalesced() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    // First listing lacks Label_9; the re-list triggered by message d includes it.
    Mock::given(method("GET"))
        .and(path(format!("{B}/labels")))
        .respond_with(ResponseTemplate::new(200).set_body_json(labels_body(&[])))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    mount_labels(&server, labels_body(&[("Label_9", "New")])).await;
    let m = |id: &str| json!({"message": {"id": id, "threadId": format!("t-{id}")}});
    Mock::given(method("GET"))
        .and(path(format!("{B}/history")))
        .and(query_param("startHistoryId", "200"))
        .and(query_param("historyTypes", "messageAdded"))
        .and(query_param("historyTypes", "messageDeleted"))
        .and(query_param("historyTypes", "labelAdded"))
        .and(query_param("historyTypes", "labelRemoved"))
        .and(query_param_is_missing("pageToken"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "history": [
                {"id": "201", "messagesAdded": [m("a")], "labelsAdded": [m("a")]},
                {"id": "202", "messagesAdded": [m("b")]},
                {"id": "203", "messagesDeleted": [m("b")]},
                {"id": "204", "labelsRemoved": [m("c")], "labelsAdded": [m("c"), m("e")]}
            ],
            "nextPageToken": "h2", "historyId": "210"
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/history")))
        .and(query_param("pageToken", "h2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "history": [{"id": "205", "labelsAdded": [m("d")]}], "historyId": "210"
        })))
        .expect(1)
        .mount(&server)
        .await;
    mount_raw(&server, "a", &["INBOX", "UNREAD"], 1).await;
    mount_raw(&server, "b", &["INBOX"], 0).await; // deleted in the same batch: never fetched
    mount_minimal(&server, "c", &["INBOX"]).await;
    mount_minimal(&server, "e", &["TRASH"]).await; // trashed: leaves the mirror
    mount_minimal(&server, "d", &["Label_9"]).await;

    let p = provider(&server).await;
    let mut sink = Rec::default();
    let c = p
        .sync(Some(SyncCursor(json!({"history_id": "200"}))), &mut sink)
        .await
        .unwrap();
    assert_eq!(
        summary(&sink.events),
        vec![
            "mailboxes:INBOX,SENT",
            "upsert:a:raw",
            "remove:b",
            "upsert:c:noraw",
            "remove:e",
            "mailboxes:INBOX,Label_9,SENT",
            "upsert:d:noraw",
        ]
    );
    let SyncEvent::Upsert { message, .. } = &sink.events[3] else {
        panic!()
    };
    assert_eq!(message.mailboxes, vec!["INBOX"]);
    assert!(message.flags.seen);
    let hist: Vec<_> = sink
        .checkpoints
        .iter()
        .map(|c| c["history_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(hist, vec!["204", "205"]);
    // Google's lists may lag behind the 210 that it names.
    let g = GmailCursor::from_sync(&c).unwrap();
    assert_eq!((g.history_id.as_str(), g.ahead.unwrap().history_id), ("205", "210".into()));
}

#[tokio::test]
async fn new_mail_does_not_wait_for_the_end_of_an_import() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_labels(&server, labels_body(&[])).await;
    mount_profile(&server, "100").await;
    for (token, id, next) in [(None, "m2", Some("p2")), (Some("p2"), "m1", None)] {
        let mut m = Mock::given(method("GET")).and(path(format!("{B}/messages")));
        m = match token {
            Some(t) => m.and(query_param("pageToken", t)),
            None => m.and(query_param_is_missing("pageToken")),
        };
        m.respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "messages": [{"id": id, "threadId": "t"}], "nextPageToken": next, "resultSizeEstimate": 2
        })))
        .expect(1)
        .mount(&server)
        .await;
        mount_raw(&server, id, &["INBOX"], 1).await;
    }
    // It arrives after the first page.
    Mock::given(method("GET"))
        .and(path(format!("{B}/history")))
        .and(query_param("startHistoryId", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"historyId": "100"})))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/history")))
        .and(query_param("startHistoryId", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "history": [{"id": "101", "messagesAdded": [{"message": {"id": "new", "threadId": "n"}}]}], "historyId": "101"
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/history")))
        .and(query_param("startHistoryId", "101"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"historyId": "101"})))
        .expect(1)
        .mount(&server)
        .await;
    mount_raw(&server, "new", &["INBOX", "UNREAD"], 1).await;

    let p = provider(&server).await.with_live_interval(Duration::ZERO);
    let mut sink = Rec::default();
    p.sync(None, &mut sink).await.unwrap();
    assert_eq!(
        summary(&sink.events)[1..],
        [
            "live:true", "live:false", "upsert:m2:raw", "progress:1/2", "live:true", "upsert:new:raw", "live:false",
            "upsert:m1:raw", "progress:2/2"
        ]
    );
}

#[tokio::test]
async fn expired_history_id_triggers_full_relist() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_labels(&server, labels_body(&[])).await;
    mount_profile(&server, "900").await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/history")))
        .and(query_param("startHistoryId", "5"))
        .respond_with(ResponseTemplate::new(404).set_body_json(
            json!({"error": {"code": 404, "message": "Requested entity was not found."}}),
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/history")))
        .and(query_param("startHistoryId", "900"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"historyId": "900"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "messages": [{"id": "x", "threadId": "t-x"}, {"id": "y", "threadId": "t-y"}], "resultSizeEstimate": 2
        })))
        .expect(1)
        .mount(&server)
        .await;
    mount_minimal(&server, "x", &["INBOX"]).await;
    mount_minimal(&server, "y", &["SENT", "UNREAD"]).await;

    let p = provider(&server).await;
    let mut sink = Rec::default();
    let c = p
        .sync(
            Some(SyncCursor(
                json!({"history_id": "5", "import": {"done": true}}),
            )),
            &mut sink,
        )
        .await
        .unwrap();
    assert_eq!(
        summary(&sink.events),
        vec![
            "mailboxes:INBOX,SENT",
            "mailboxes:INBOX,SENT",
            "rescan-start",
            "upsert:x:noraw",
            "upsert:y:noraw",
            "progress:2/2",
            "rescan-end"
        ]
    );
    let g = GmailCursor::from_sync(&c).unwrap();
    assert_eq!(g.history_id, "900");
    let imp = g.import.unwrap();
    assert!(imp.done && imp.rescan);
}

// ------------------------------------------------------------------ writes

#[tokio::test]
async fn apply_sends_correct_modify_bodies() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    let modify = |id: &'static str, body: Value| {
        Mock::given(method("POST"))
            .and(path(format!("{B}/messages/{id}/modify")))
            .and(body_json(body))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": id})))
            .expect(1)
    };
    modify(
        "m1",
        json!({"addLabelIds": ["STARRED"], "removeLabelIds": ["UNREAD"]}),
    )
    .mount(&server)
    .await;
    modify(
        "m1b",
        json!({"addLabelIds": ["UNREAD"], "removeLabelIds": ["STARRED"]}),
    )
    .mount(&server)
    .await;
    modify(
        "m2",
        json!({"addLabelIds": ["Label_5"], "removeLabelIds": ["INBOX", "TRASH", "SPAM"]}),
    )
    .mount(&server)
    .await;
    modify(
        "m3",
        json!({"addLabelIds": ["Label_1"], "removeLabelIds": []}),
    )
    .mount(&server)
    .await;
    modify(
        "m4",
        json!({"addLabelIds": [], "removeLabelIds": ["INBOX"]}),
    )
    .mount(&server)
    .await;
    modify(
        "m6",
        json!({"addLabelIds": ["INBOX"], "removeLabelIds": ["TRASH", "SPAM"]}),
    )
    .mount(&server)
    .await;
    for id in ["m5", "m7"] {
        Mock::given(method("POST"))
            .and(path(format!("{B}/messages/{id}/trash")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": id})))
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path(format!("{B}/messages/m8/untrash")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m8"})))
        .expect(1)
        .mount(&server)
        .await;

    let p = provider(&server).await;
    let s = |id: &str| id.to_string();
    let flags = |seen, flagged| Flags {
        seen,
        flagged,
        ..Default::default()
    };
    for a in [
        RemoteAction::SetFlags {
            remote_id: s("m1"),
            flags: flags(true, true),
        },
        RemoteAction::SetFlags {
            remote_id: s("m1b"),
            flags: flags(false, false),
        },
        RemoteAction::Move {
            remote_id: s("m2"),
            to_mailbox: s("Label_5"),
        },
        RemoteAction::AddLabel {
            remote_id: s("m3"),
            mailbox: s("Label_1"),
        },
        RemoteAction::RemoveLabel {
            remote_id: s("m4"),
            mailbox: s("INBOX"),
        },
        RemoteAction::Delete { remote_id: s("m5") },
        RemoteAction::Move {
            remote_id: s("m6"),
            to_mailbox: s("INBOX"),
        },
        RemoteAction::Move {
            remote_id: s("m7"),
            to_mailbox: s("TRASH"),
        },
        RemoteAction::RemoveLabel {
            remote_id: s("m8"),
            mailbox: s("TRASH"),
        },
    ] {
        p.apply(&a).await.unwrap_or_else(|e| panic!("{a:?}: {e:?}"));
    }
}

#[tokio::test]
async fn apply_on_missing_message_is_permanent() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    Mock::given(method("POST"))
        .and(path(format!("{B}/messages/gone/trash")))
        .respond_with(
            ResponseTemplate::new(404)
                .set_body_json(json!({"error": {"code": 404, "message": "Not Found"}})),
        )
        .mount(&server)
        .await;
    let e = provider(&server)
        .await
        .apply(&RemoteAction::Delete {
            remote_id: "gone".into(),
        })
        .await
        .unwrap_err();
    assert!(matches!(e, ProviderError::Permanent(_)), "{e:?}");
}

#[tokio::test]
async fn send_encodes_raw_as_base64url() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    // Bytes chosen so standard base64 would contain '+' and '/'.
    let raw =
        b"From: me@gmail.com\r\nTo: you@example.com\r\nSubject: hi\r\n\r\n\xfb\xff\xbf>>?\r\n"
            .to_vec();
    let expected = b64(&raw);
    assert!(expected.contains('-') || expected.contains('_'));
    Mock::given(method("POST"))
        .and(path(format!("{B}/messages/send")))
        .and(body_json(json!({ "raw": expected })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"id": "s1", "labelIds": ["SENT"]})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let env = Envelope {
        from: "me@gmail.com".into(),
        to: vec!["you@example.com".into()],
        sent_copy: None,
    };
    provider(&server).await.send(&env, &raw).await.unwrap();
}

/// Trying it again could make it arrive twice.
#[tokio::test]
async fn a_send_without_an_answer_is_not_repeated() {
    let env = Envelope { from: "me@gmail.com".into(), to: vec!["you@example.com".into()], sent_copy: None };
    for (status, unsure) in [(504, true), (500, false)] {
        let server = MockServer::start().await;
        mount_token(&server).await;
        let at = path(format!("{B}/messages/send"));
        Mock::given(method("POST")).and(at).respond_with(ResponseTemplate::new(status)).expect(1).mount(&server).await;
        let e = provider(&server).await.send(&env, b"Subject: hi\r\n\r\n").await.unwrap_err();
        assert_eq!((matches!(e, ProviderError::Unsure(_)), e.is_retryable()), (unsure, !unsure), "{e:?}");
    }
}

#[tokio::test]
async fn fetch_raw_decodes_padded_base64url() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    let raw = raw_of("zz");
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/zz")))
        .and(query_param("format", "raw"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"id": "zz", "raw": base64::engine::general_purpose::URL_SAFE.encode(&raw)}),
        ))
        .mount(&server)
        .await;
    let got = provider(&server).await.fetch_raw("zz").await.unwrap();
    assert_eq!(&got[..], &raw[..]);
}

// ------------------------------------------------------------------ change polling

#[tokio::test]
async fn wait_for_change_returns_early_on_new_history() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_profile(&server, "101").await;
    let p = provider(&server)
        .await
        .with_poll_interval(Duration::from_millis(20));
    let t = Instant::now();
    p.wait_for_change(
        &SyncCursor(json!({"history_id": "100"})),
        Duration::from_secs(10),
    )
    .await
    .unwrap();
    assert!(t.elapsed() < Duration::from_secs(5));

    // Unchanged: waits out the timeout.
    let t = Instant::now();
    p.wait_for_change(
        &SyncCursor(json!({"history_id": "101"})),
        Duration::from_millis(200),
    )
    .await
    .unwrap();
    assert!(t.elapsed() >= Duration::from_millis(190));
}

// ------------------------------------------------------------------ oauth

#[tokio::test]
async fn exchange_code_reads_email_from_id_token() {
    let server = MockServer::start().await;
    let id_token = format!(
        "{}.{}.sig",
        b64(br#"{"alg":"RS256"}"#),
        b64(br#"{"email":"me@gmail.com","email_verified":true}"#)
    );
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains("grant_type=authorization_code"))
        .and(body_string_contains("code=the-code"))
        .and(body_string_contains("code_verifier=ver"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "at", "refresh_token": "rt", "expires_in": 3599, "id_token": id_token
        })))
        .expect(1)
        .mount(&server)
        .await;
    let t = oauth::exchange_code(
        "cid",
        "sec",
        "https://h/cb",
        "the-code",
        "ver",
        &format!("{}/token", server.uri()),
    )
    .await
    .unwrap();
    assert_eq!(
        (
            t.refresh_token.as_str(),
            t.access_token.as_str(),
            t.email.as_str()
        ),
        ("rt", "at", "me@gmail.com")
    );
    assert!(!format!("{t:?}").contains("rt\""));
}

#[tokio::test]
async fn exchange_code_falls_back_to_profile() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"access_token": "at", "refresh_token": "rt"})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/profile")))
        .and(header("authorization", "Bearer at"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"emailAddress": "p@gmail.com", "historyId": "1"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let t = oauth::exchange_code_with_api_base(
        "cid",
        "sec",
        "https://h/cb",
        "c",
        "v",
        &format!("{}/token", server.uri()),
        &server.uri(),
    )
    .await
    .unwrap();
    assert_eq!(t.email, "p@gmail.com");

    // A rejected code is an auth error.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(
            ResponseTemplate::new(400).set_body_json(
                json!({"error": "invalid_grant", "error_description": "Bad Request"}),
            ),
        )
        .mount(&server)
        .await;
    let e = oauth::exchange_code(
        "cid",
        "sec",
        "https://h/cb",
        "c",
        "v",
        &format!("{}/token", server.uri()),
    )
    .await
    .unwrap_err();
    assert!(matches!(e, ProviderError::Auth(_)));
}

#[tokio::test]
async fn label_changes_of_many_messages_go_in_one_request() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    Mock::given(method("POST"))
        .and(path(format!("{B}/messages/batchModify")))
        .and(body_json(json!({"ids": ["a", "b"], "addLabelIds": [], "removeLabelIds": ["INBOX"]})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let p = provider(&server).await;
    let archive = |id: &str| RemoteAction::RemoveLabel { remote_id: id.into(), mailbox: "INBOX".into() };
    let both = [archive("a"), archive("b")];
    assert!(p.batch_key(&both[0]).is_some());
    assert_eq!(p.batch_key(&both[0]), p.batch_key(&both[1]));
    p.apply_batch(&both).await.unwrap();
    // Trash takes one message at a time.
    assert_eq!(p.batch_key(&RemoteAction::Delete { remote_id: "a".into() }), None);
}

#[tokio::test]
async fn a_message_google_trips_over_goes_on_without_its_text() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_labels(&server, labels_body(&[])).await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/history")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "history": [{"id": "201", "messagesAdded": [{"message": {"id": "a", "threadId": "t"}}, {"message": {"id": "b", "threadId": "t"}}]}],
            "historyId": "210"
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/a")))
        .and(query_param("format", "raw"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    mount_minimal(&server, "a", &["INBOX"]).await;
    mount_raw(&server, "b", &["INBOX"], 1).await;
    let mut sink = Rec::default();
    provider(&server).await.sync(Some(SyncCursor(json!({"history_id": "200"}))), &mut sink).await.unwrap();
    let seen = summary(&sink.events);
    assert!(seen.contains(&"upsert:a:noraw".to_string()) && seen.contains(&"upsert:b:raw".to_string()), "{seen:?}");
}
