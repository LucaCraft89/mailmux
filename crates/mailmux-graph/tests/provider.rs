//! End-to-end tests against a mocked Entra ID token endpoint and Microsoft Graph (wiremock).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine;
use mailmux_core::{
    Envelope, Flags, FolderChange, MailProvider, MailboxRole, OutgoingFile, ProviderError, PushRequest, RemoteAction, SyncCursor, SyncEvent,
    SyncSink, FOLDER_EXISTS, FOLDER_NOT_EMPTY,
};
use mailmux_graph::{oauth, GraphConfig, GraphCursor, GraphProvider};
use serde_json::{json, Value};
use wiremock::matchers::{
    body_json, body_string, body_string_contains, header, method, path, path_regex, query_param,
};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const B: &str = "/v1.0/me";

fn raw_of(id: &str) -> Vec<u8> {
    format!("Message-ID: <{id}@x>\r\nSubject: {id}\r\n\r\nbody of {id}\r\n").into_bytes()
}

fn config(server: &MockServer) -> GraphConfig {
    let mut c = GraphConfig::new("me@contoso.com", "cid", "csecret", "rtoken");
    c.api_base = format!("{}/v1.0", server.uri());
    c.token_url = format!("{}/token", server.uri());
    c.page_size = 2;
    c.max_concurrency = 4;
    c.requests_per_sec = 0;
    // Most tests cover the opt-out; `include_spam_trash` below turns it on.
    c.include_spam_trash = false;
    c.rate_limit_retries = 0;
    c
}

fn provider(server: &MockServer) -> GraphProvider {
    GraphProvider::new(config(server)).unwrap()
}

/// Absolute link under the mock's API base (stands in for Graph's next/delta links).
fn link(server: &MockServer, rest: &str) -> String {
    format!("{}/v1.0/{rest}", server.uri())
}

fn not_found() -> ResponseTemplate {
    ResponseTemplate::new(404)
        .set_body_json(json!({"error": {"code": "ErrorItemNotFound", "message": "The specified object was not found in the store."}}))
}

/// Every request must carry the immutable-id preference.
fn prefers_immutable(req: &Request) -> bool {
    req.headers
        .get("prefer")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("IdType=\"ImmutableId\""))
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

const WELL_KNOWN: &[&str] = &[
    "inbox",
    "sentitems",
    "drafts",
    "deleteditems",
    "junkemail",
    "archive",
    "outbox",
    "syncissues",
    "conversationhistory",
];

/// Well-known folder lookups: names in `known` resolve to the given id, the rest 404.
async fn mount_well_known(server: &MockServer, known: &[(&str, &str)]) {
    for name in WELL_KNOWN {
        let resp = match known.iter().find(|(n, _)| n == name) {
            Some((_, id)) => ResponseTemplate::new(200).set_body_json(json!({"id": id})),
            None => not_found(),
        };
        Mock::given(method("GET"))
            .and(path(format!("{B}/mailFolders/{name}")))
            .and(prefers_immutable)
            .respond_with(resp)
            .mount(server)
            .await;
    }
}

fn folder(id: &str, name: &str, children: u64, total: u64) -> Value {
    json!({"id": id, "displayName": name, "childFolderCount": children, "totalItemCount": total})
}

/// Inbox, Sent, Junk, Deleted Items, Outbox and Work (with child Projects);
/// the top-level listing is split over two pages.
async fn mount_standard_folders(server: &MockServer) {
    mount_well_known(
        server,
        &[
            ("inbox", "F-IN"),
            ("sentitems", "F-SENT"),
            ("junkemail", "F-JUNK"),
            ("deleteditems", "F-DEL"),
            ("outbox", "F-OUT"),
        ],
    )
    .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/mailFolders")))
        .and(query_param(
            "$select",
            "id,displayName,childFolderCount,totalItemCount",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [
                folder("F-IN", "Inbox", 0, 3),
                folder("F-SENT", "Sent Items", 0, 1),
                folder("F-JUNK", "Junk Email", 0, 9),
            ],
            "@odata.nextLink": link(server, "folders/page2"),
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0/folders/page2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [
                folder("F-DEL", "Deleted Items", 1, 9),
                folder("F-OUT", "Outbox", 0, 0),
                folder("F-WORK", "Work", 1, 0),
            ],
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/mailFolders/F-WORK/childFolders")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [folder("F-SUB", "Projects", 0, 0)],
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/mailFolders/F-DEL/childFolders")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [folder("F-DELSUB", "Old stuff", 0, 4)],
        })))
        .mount(server)
        .await;
}

/// Only an Inbox.
async fn mount_inbox_only(server: &MockServer) {
    mount_well_known(server, &[("inbox", "F-IN"), ("deleteditems", "F-DEL")]).await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/mailFolders")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [folder("F-IN", "Inbox", 0, 2)],
        })))
        .mount(server)
        .await;
}

async fn mount_mime(server: &MockServer, id: &str, expect: u64) {
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/{id}/$value")))
        .and(prefers_immutable)
        .respond_with(ResponseTemplate::new(200).set_body_bytes(raw_of(id)))
        .expect(expect)
        .mount(server)
        .await;
}

/// The first delta request of a folder (no link yet).
async fn mount_initial_delta(server: &MockServer, folder: &str, body: Value, expect: u64) {
    Mock::given(method("GET"))
        .and(path(format!("{B}/mailFolders/{folder}/messages/delta")))
        .and(query_param(
            "$select",
            "id,isRead,flag,parentFolderId,internetMessageId,conversationId,isDraft,categories",
        ))
        .and(|req: &Request| {
            req.headers
                .get("prefer")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| {
                    v.contains("IdType=\"ImmutableId\"") && v.contains("odata.maxpagesize=2")
                })
        })
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .expect(expect)
        .mount(server)
        .await;
}

async fn mount_link(server: &MockServer, rest: &str, resp: ResponseTemplate, expect: u64) {
    Mock::given(method("GET"))
        .and(path(format!("/v1.0/{rest}")))
        .and(prefers_immutable)
        .respond_with(resp)
        .expect(expect)
        .mount(server)
        .await;
}

fn msg(id: &str, folder: &str, read: bool, flagged: bool) -> Value {
    json!({
        "id": id, "isRead": read, "parentFolderId": folder, "conversationId": format!("conv-{id}"),
        "internetMessageId": format!("<{id}@x>"), "isDraft": false,
        "flag": {"flagStatus": if flagged { "flagged" } else { "notFlagged" }},
    })
}

fn removed(id: &str) -> Value {
    json!({"@odata.type": "#microsoft.graph.message", "id": id, "@removed": {"reason": "deleted"}})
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

fn summary(events: &[SyncEvent]) -> Vec<String> {
    events
        .iter()
        .filter(|e| !matches!(e, SyncEvent::Missing { folders, .. } if folders.is_empty()))
        .map(|e| match e {
            SyncEvent::Mailboxes(m) => format!(
                "mailboxes:{}",
                m.iter()
                    .map(|x| x.remote_id.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            SyncEvent::Upsert { message, raw } => format!(
                "upsert:{}@{}:{}",
                message.remote_id,
                message.mailboxes.join("+"),
                if raw.is_some() { "raw" } else { "noraw" }
            ),
            SyncEvent::Update(m) => format!("update:{}", m.remote_id),
            SyncEvent::Remove { remote_id } => format!("remove:{remote_id}"),
            SyncEvent::MailboxReset { mailbox } => format!("reset:{mailbox}"),
            SyncEvent::RescanStart => "rescan-start".to_string(),
            SyncEvent::RescanEnd => "rescan-end".to_string(),
            SyncEvent::Live(on) => format!("live:{on}"),
            SyncEvent::Missing { folders, .. } => format!("missing:{}", folders.join(",")),
            SyncEvent::Progress { done, total } => format!(
                "progress:{done}/{}",
                total.map(|t| t.to_string()).unwrap_or_default()
            ),
        })
        .collect()
}

// ------------------------------------------------------------------ auth

#[tokio::test]
async fn token_refresh_uses_basic_auth_and_follows_rotation() {
    let server = MockServer::start().await;
    // client_secret_basic: Basic base64("cid:csecret"); neither id nor secret in the body.
    let basic = "Basic Y2lkOmNzZWNyZXQ=";
    let no_client_in_body = |req: &Request| {
        let b = String::from_utf8_lossy(&req.body);
        !b.contains("csecret") && !b.contains("client_id") && !b.contains("client_secret")
    };
    // expires_in shorter than the refresh margin: every call refreshes.
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(header("authorization", basic))
        .and(body_string_contains("grant_type=refresh_token"))
        .and(body_string_contains("refresh_token=rtoken"))
        .and(body_string_contains("scope=offline_access"))
        .and(no_client_in_body)
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"access_token": "at1", "expires_in": 1, "refresh_token": "rt2"}),
            ),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(header("authorization", basic))
        .and(body_string_contains("refresh_token=rt2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"access_token": "at2", "expires_in": 3599, "refresh_token": "rt3"}),
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(B))
        .and(header("authorization", "Bearer at1"))
        .and(prefers_immutable)
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"mail": "Me@Contoso.com", "userPrincipalName": "me@contoso.onmicrosoft.com"}),
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/mailFolders/inbox")))
        .and(header("authorization", "Bearer at2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "F-IN"})))
        .expect(1)
        .mount(&server)
        .await;

    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen2 = seen.clone();
    let p = provider(&server)
        .with_refresh_token_callback(move |t| seen2.lock().unwrap().push(t.to_string()));
    p.check().await.unwrap();
    assert_eq!(*seen.lock().unwrap(), vec!["rt2", "rt3"]);
    assert_eq!(p.take_rotated_refresh_token().as_deref(), Some("rt3"));
    assert_eq!(p.take_rotated_refresh_token(), None);
    assert_eq!(p.current_refresh_token(), "rt3");
}

#[tokio::test]
async fn unrotated_refresh_token_is_not_reported() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"access_token": "at1", "expires_in": 3599, "refresh_token": "rtoken"}),
        ))
        .mount(&server)
        .await;
    mount_mime(&server, "m1", 1).await;
    let p = provider(&server);
    p.fetch_raw("m1").await.unwrap();
    assert_eq!(p.take_rotated_refresh_token(), None);
}

#[tokio::test]
async fn persistent_401_is_auth_after_one_refresh() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"access_token": "at1", "expires_in": 3599})),
        )
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(B))
        .respond_with(ResponseTemplate::new(401).set_body_json(
            json!({"error": {"code": "InvalidAuthenticationToken", "message": "Access token has expired."}}),
        ))
        .expect(2)
        .mount(&server)
        .await;
    let e = provider(&server).check().await.unwrap_err();
    assert!(matches!(e, ProviderError::Auth(_)), "{e:?}");
}

#[tokio::test]
async fn invalid_grant_is_auth_with_hint() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": "invalid_grant",
            "error_description": "AADSTS700082: The refresh token has expired due to inactivity.\r\nTrace ID: 1\r\nTimestamp: x"
        })))
        .mount(&server)
        .await;
    let e = provider(&server).check().await.unwrap_err();
    let ProviderError::Auth(m) = e else {
        panic!("{e:?}")
    };
    assert!(
        m.contains("AADSTS700082") && m.contains("Re-authenticate") && !m.contains("rtoken"),
        "{m}"
    );
}

#[tokio::test]
async fn check_rejects_other_account() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    Mock::given(method("GET"))
        .and(path(B))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"mail": "other@contoso.com", "userPrincipalName": "other@contoso.com"}),
        ))
        .mount(&server)
        .await;
    let e = provider(&server).check().await.unwrap_err();
    assert!(matches!(e, ProviderError::Permanent(m) if m.contains("other@contoso.com")));
}

// ------------------------------------------------------------------ throttling

#[tokio::test]
async fn throttling_with_long_retry_after_is_rate_limited() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/m1/$value")))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("Retry-After", "7")
                .set_body_json(json!({"error": {"code": "ApplicationThrottled", "message": "Application is over its MailboxConcurrency limit."}})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let e = provider(&server).fetch_raw("m1").await.unwrap_err();
    assert!(
        matches!(e, ProviderError::RateLimited { retry_after: Some(d) } if d == Duration::from_secs(7)),
        "{e:?}"
    );
    assert!(e.is_retryable());
}

#[tokio::test]
async fn throttling_and_unavailable_are_retried_in_place() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/m1/$value")))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "0"))
        .up_to_n_times(1)
        .with_priority(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/m1/$value")))
        .respond_with(ResponseTemplate::new(503).insert_header("Retry-After", "0"))
        .up_to_n_times(1)
        .with_priority(2)
        .expect(1)
        .mount(&server)
        .await;
    mount_mime(&server, "m1", 1).await;
    let mut cfg = config(&server);
    cfg.rate_limit_retries = 2;
    let p = GraphProvider::new(cfg).unwrap();
    assert_eq!(
        p.fetch_raw("m1").await.unwrap().as_ref(),
        raw_of("m1").as_slice()
    );
}

#[tokio::test]
async fn gateway_timeout_is_transient() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/m1/$value")))
        .respond_with(ResponseTemplate::new(504))
        .mount(&server)
        .await;
    let e = provider(&server).fetch_raw("m1").await.unwrap_err();
    assert!(matches!(e, ProviderError::Transient(_)), "{e:?}");
}

// ------------------------------------------------------------------ folders

#[tokio::test]
async fn folders_map_to_mailboxes_with_roles() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_standard_folders(&server).await;
    let p = provider(&server);
    let m = p.list_mailboxes().await.unwrap();
    let summary: Vec<(&str, &str, MailboxRole)> = m
        .iter()
        .map(|x| (x.remote_id.as_str(), x.name.as_str(), x.role))
        .collect();
    assert_eq!(
        summary,
        vec![
            ("F-IN", "Inbox", MailboxRole::Inbox),
            ("F-SENT", "Sent Items", MailboxRole::Sent),
            ("F-SUB", "Work/Projects", MailboxRole::Custom),
            ("F-WORK", "Work", MailboxRole::Custom),
        ]
    );
    assert!(m.iter().all(|x| x.selectable && x.delimiter.is_none()));

    let mut cfg = config(&server);
    cfg.include_spam_trash = true;
    let p = GraphProvider::new(cfg).unwrap();
    let m = p.list_mailboxes().await.unwrap();
    let role = |id: &str| {
        m.iter()
            .find(|x| x.remote_id == id)
            .map(|x| (x.role, x.name.clone()))
    };
    assert_eq!(
        role("F-JUNK"),
        Some((MailboxRole::Spam, "Junk Email".into()))
    );
    assert_eq!(
        role("F-DEL"),
        Some((MailboxRole::Trash, "Deleted Items".into()))
    );
    assert_eq!(
        role("F-DELSUB"),
        Some((MailboxRole::Custom, "Deleted Items/Old stuff".into()))
    );
    assert_eq!(role("F-OUT"), None, "outbox is never mirrored");
    assert!(!p.capabilities().multi_label);
}

// ------------------------------------------------------------------ sync

async fn mount_empty_deltas(server: &MockServer, folders: &[&str]) {
    for f in folders {
        mount_initial_delta(
            server,
            f,
            json!({"value": [], "@odata.deltaLink": link(server, &format!("delta/{f}/d1"))}),
            1,
        )
        .await;
    }
}

#[tokio::test]
async fn first_import_pages_with_progress_checkpoints_and_resume() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_standard_folders(&server).await;
    mount_initial_delta(
        &server,
        "F-IN",
        json!({
            "value": [msg("m1", "F-IN", false, true), msg("m2", "F-IN", true, false)],
            "@odata.nextLink": link(&server, "delta/F-IN/p2"),
        }),
        1,
    )
    .await;
    mount_link(
        &server,
        "delta/F-IN/p2",
        ResponseTemplate::new(200).set_body_json(json!({
            "value": [msg("m3", "F-IN", true, false)],
            "@odata.deltaLink": link(&server, "delta/F-IN/d1"),
        })),
        2, // once before the crash, once on resume
    )
    .await;
    mount_initial_delta(
        &server,
        "F-SENT",
        json!({"value": [msg("s1", "F-SENT", true, false)], "@odata.deltaLink": link(&server, "delta/F-SENT/d1")}),
        1,
    )
    .await;
    mount_empty_deltas(&server, &["F-WORK", "F-SUB"]).await;
    mount_mime(&server, "m1", 1).await;
    mount_mime(&server, "m2", 1).await;
    mount_mime(&server, "m3", 2).await;
    mount_mime(&server, "s1", 1).await;

    // First attempt crashes while storing m3.
    let p = provider(&server);
    let mut rec = Rec {
        crash_on: Some("m3".into()),
        ..Default::default()
    };
    let e = p.sync(None, &mut rec).await.unwrap_err();
    assert!(matches!(e, ProviderError::Transient(_)), "{e:?}");
    assert_eq!(
        summary(&rec.events),
        vec![
            "mailboxes:F-IN,F-SENT,F-SUB,F-WORK",
            "upsert:m1@F-IN:raw",
            "upsert:m2@F-IN:raw",
            "progress:2/4",
        ]
    );
    let SyncEvent::Upsert { message, raw } = &rec.events[1] else {
        unreachable!()
    };
    assert!(!message.flags.seen && message.flags.flagged);
    assert_eq!(message.thread_hint.as_deref(), Some("conv-m1"));
    assert_eq!(raw.as_deref(), Some(raw_of("m1").as_slice()));
    let last = rec.checkpoints.last().unwrap().clone();
    assert_eq!(
        last["folders"]["F-IN"]["next_link"],
        link(&server, "delta/F-IN/p2")
    );
    assert_eq!(last["import"]["fetched"], 2);
    assert_eq!(last["import"]["total"], 4);

    // Resume from the last checkpoint with a fresh provider (as after a restart).
    let p = provider(&server);
    let mut rec = Rec::default();
    let cur = p.sync(Some(SyncCursor(last)), &mut rec).await.unwrap();
    assert_eq!(
        summary(&rec.events),
        vec![
            "mailboxes:F-IN,F-SENT,F-SUB,F-WORK",
            "upsert:m3@F-IN:raw",
            "progress:3/4",
            "upsert:s1@F-SENT:raw",
            "progress:4/5",
            "progress:4/5",
            "progress:4/5",
            "progress:4/4",
        ]
    );
    // One checkpoint per page plus the final one.
    assert_eq!(rec.checkpoints.len(), 5);
    let c = GraphCursor::from_sync(&cur).unwrap();
    assert!(c.import.as_ref().unwrap().done);
    assert_eq!(c.folders.len(), 4);
    for (id, st) in &c.folders {
        assert_eq!(
            st.delta_link.as_deref(),
            Some(link(&server, &format!("delta/{id}/d1")).as_str())
        );
        assert!(st.next_link.is_none());
    }
    assert_eq!(rec.checkpoints.last().unwrap(), &cur.0);
}

#[tokio::test]
async fn new_mail_does_not_wait_for_the_end_of_an_import() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_standard_folders(&server).await;
    mount_empty_deltas(&server, &["F-IN", "F-WORK", "F-SUB"]).await;
    mount_initial_delta(
        &server,
        "F-SENT",
        json!({"value": [msg("s2", "F-SENT", true, false)], "@odata.nextLink": link(&server, "delta/F-SENT/p2")}),
        1,
    )
    .await;
    mount_link(
        &server,
        "delta/F-SENT/p2",
        ResponseTemplate::new(200).set_body_json(json!({
            "value": [msg("s1", "F-SENT", true, false)], "@odata.deltaLink": link(&server, "delta/F-SENT/d1"),
        })),
        1,
    )
    .await;
    let d2 = link(&server, "delta/F-IN/d2");
    mount_link(
        &server,
        "delta/F-IN/d1",
        ResponseTemplate::new(200)
            .set_body_json(json!({"value": [msg("new", "F-IN", false, false)], "@odata.deltaLink": d2})),
        1,
    )
    .await;
    Mock::given(path("/v1.0/delta/F-IN/d2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"value": [], "@odata.deltaLink": d2})))
        .mount(&server)
        .await;
    for id in ["new", "s1", "s2"] {
        mount_mime(&server, id, 1).await;
    }
    let mut rec = Rec::default();
    provider(&server).with_live_interval(Duration::ZERO).sync(None, &mut rec).await.unwrap();
    let got: Vec<String> = summary(&rec.events)
        .into_iter()
        .filter(|e| e.starts_with("upsert") || e.starts_with("live"))
        .collect();
    assert_eq!(
        got[..5],
        ["upsert:s2@F-SENT:raw", "live:true", "upsert:new@F-IN:raw", "live:false", "upsert:s1@F-SENT:raw"]
    );
}

fn synced_cursor(server: &MockServer, folders: &[&str]) -> SyncCursor {
    let mut f = serde_json::Map::new();
    for id in folders {
        f.insert(
            id.to_string(),
            json!({"delta_link": link(server, &format!("delta/{id}/d1"))}),
        );
    }
    SyncCursor(json!({"folders": f, "import": {"done": true, "fetched": 4, "total": 4}, "with_categories": true}))
}

#[tokio::test]
async fn incremental_delta_reports_adds_updates_moves_and_removals() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_standard_folders(&server).await;
    let d2 = |f: &str| link(&server, &format!("delta/{f}/d2"));
    mount_link(
        &server,
        "delta/F-IN/d1",
        ResponseTemplate::new(200).set_body_json(json!({
            "value": [
                msg("n1", "F-IN", false, false), // new
                msg("m1", "F-IN", true, true),   // flags changed
                removed("m2"),                   // deleted
                removed("m3"),                   // moved to Work
                removed("m4"),                   // moved to Deleted Items (not mirrored)
            ],
            "@odata.deltaLink": d2("F-IN"),
        })),
        1,
    )
    .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/m2")))
        .respond_with(not_found())
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/m3")))
        .and(query_param(
            "$select",
            "id,isRead,flag,parentFolderId,internetMessageId,conversationId,isDraft,categories",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(msg("m3", "F-WORK", true, false)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/m4")))
        .respond_with(ResponseTemplate::new(200).set_body_json(msg("m4", "F-DEL", true, false)))
        .expect(1)
        .mount(&server)
        .await;
    mount_link(
        &server,
        "delta/F-WORK/d1",
        ResponseTemplate::new(200).set_body_json(
            json!({"value": [msg("m3", "F-WORK", true, false)], "@odata.deltaLink": d2("F-WORK")}),
        ),
        1,
    )
    .await;
    for f in ["F-SENT", "F-SUB"] {
        mount_link(
            &server,
            &format!("delta/{f}/d1"),
            ResponseTemplate::new(200)
                .set_body_json(json!({"value": [], "@odata.deltaLink": d2(f)})),
            1,
        )
        .await;
    }
    // No bodies are downloaded by the provider after the import.
    Mock::given(method("GET"))
        .and(path_regex(r"/\$value$"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let p = provider(&server);
    let mut rec = Rec::default();
    let cur = p
        .sync(
            Some(synced_cursor(
                &server,
                &["F-IN", "F-SENT", "F-WORK", "F-SUB"],
            )),
            &mut rec,
        )
        .await
        .unwrap();
    assert_eq!(
        summary(&rec.events),
        vec![
            "mailboxes:F-IN,F-SENT,F-SUB,F-WORK",
            "upsert:n1@F-IN:noraw",
            "upsert:m1@F-IN:noraw",
            "remove:m2",
            "upsert:m3@F-WORK:noraw",
            "remove:m4",
            "upsert:m3@F-WORK:noraw",
        ]
    );
    let SyncEvent::Upsert { message, .. } = &rec.events[2] else {
        unreachable!()
    };
    assert!(message.flags.seen && message.flags.flagged);
    let c = GraphCursor::from_sync(&cur).unwrap();
    for (id, st) in &c.folders {
        assert_eq!(st.delta_link.as_deref(), Some(d2(id).as_str()), "{id}");
    }

    // Same mailbox list on the next sync: not reported again.
    for f in ["F-IN", "F-SENT", "F-WORK", "F-SUB"] {
        mount_link(
            &server,
            &format!("delta/{f}/d2"),
            ResponseTemplate::new(200)
                .set_body_json(json!({"value": [], "@odata.deltaLink": d2(f)})),
            1,
        )
        .await;
    }
    let mut rec = Rec::default();
    p.sync(Some(cur), &mut rec).await.unwrap();
    assert!(summary(&rec.events).is_empty(), "{:?}", summary(&rec.events));
}

#[tokio::test]
async fn expired_delta_state_restarts_the_folder() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_inbox_only(&server).await;
    mount_link(
        &server,
        "delta/F-IN/d1",
        ResponseTemplate::new(410).set_body_json(
            json!({"error": {"code": "SyncStateNotFound", "message": "The sync state generation is not found."}}),
        ),
        1,
    )
    .await;
    mount_initial_delta(
        &server,
        "F-IN",
        json!({
            "value": [msg("m1", "F-IN", true, false), msg("m2", "F-IN", false, false)],
            "@odata.deltaLink": link(&server, "delta/F-IN/fresh"),
        }),
        1,
    )
    .await;
    let p = provider(&server);
    let mut rec = Rec::default();
    let cur = p
        .sync(Some(synced_cursor(&server, &["F-IN"])), &mut rec)
        .await
        .unwrap();
    assert_eq!(
        summary(&rec.events),
        vec![
            "mailboxes:F-IN",
            "upsert:m1@F-IN:noraw",
            "upsert:m2@F-IN:noraw"
        ]
    );
    assert_eq!(rec.checkpoints[0]["folders"]["F-IN"], json!({}));
    assert_eq!(
        cur.0["folders"]["F-IN"]["delta_link"],
        link(&server, "delta/F-IN/fresh")
    );
}

#[tokio::test]
async fn categories_become_label_mailboxes_and_old_links_are_relisted_once() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_inbox_only(&server).await;
    // The stored link predates categories: it must not be followed.
    mount_link(&server, "delta/F-IN/d1", ResponseTemplate::new(500), 0).await;
    let mut tagged = msg("m1", "F-IN", true, false);
    tagged["categories"] = json!(["Red category", "Work"]);
    let mut plain = msg("m2", "F-IN", false, false);
    plain["categories"] = json!([]);
    // A deleted contact: listed as a draft, no Message-ID, its own category.
    let contact = json!({
        "id": "c1", "isRead": true, "isDraft": true, "parentFolderId": "F-IN",
        "conversationId": "conv-c1", "categories": ["Phone contacts"],
    });
    mount_initial_delta(
        &server,
        "F-IN",
        json!({"value": [tagged, contact, plain], "@odata.deltaLink": link(&server, "delta/F-IN/fresh")}),
        1,
    )
    .await;
    let mut old = synced_cursor(&server, &["F-IN"]);
    old.0.as_object_mut().unwrap().remove("with_categories");
    let p = provider(&server);
    let mut rec = Rec::default();
    let cur = p.sync(Some(old), &mut rec).await.unwrap();
    assert_eq!(
        summary(&rec.events),
        vec![
            "mailboxes:F-IN",
            "mailboxes:F-IN,category:Red category,category:Work",
            "upsert:m1@F-IN+category:Red category+category:Work:noraw",
            "upsert:m2@F-IN:noraw",
        ]
    );
    assert_eq!(cur.0["with_categories"], true);
    assert_eq!(cur.0["categories"], json!(["Red category", "Work"]));
    let c = GraphCursor::from_sync(&cur).unwrap();
    assert!(c.categories.contains("Work"));
}

#[tokio::test]
async fn labels_set_and_clear_outlook_categories() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/m1")))
        .and(query_param("$select", "categories"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m1", "categories": ["Work"]})))
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(format!("{B}/messages/m1")))
        .and(body_json(json!({"categories": ["Work", "Red category"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(format!("{B}/messages/m1")))
        .and(body_json(json!({"categories": []})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;
    let p = provider(&server);
    let add = |c: &str| RemoteAction::AddLabel { remote_id: "m1".into(), mailbox: format!("category:{c}") };
    let del = |c: &str| RemoteAction::RemoveLabel { remote_id: "m1".into(), mailbox: format!("category:{c}") };
    p.apply(&add("Red category")).await.unwrap();
    p.apply(&add("Work")).await.unwrap(); // already set: no PATCH
    p.apply(&del("Work")).await.unwrap();
    p.apply(&del("Blue")).await.unwrap(); // not set: no PATCH
    let folder = RemoteAction::AddLabel { remote_id: "m1".into(), mailbox: "F-IN".into() };
    assert!(matches!(p.apply(&folder).await, Err(ProviderError::Unsupported(_))));
}

#[tokio::test]
async fn departed_folder_is_retired() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_inbox_only(&server).await;
    mount_link(
        &server,
        "delta/F-IN/d1",
        ResponseTemplate::new(200).set_body_json(
            json!({"value": [], "@odata.deltaLink": link(&server, "delta/F-IN/d2")}),
        ),
        1,
    )
    .await;
    // F-OLD was mirrored but is gone from the listing (moved into Deleted Items).
    Mock::given(method("GET"))
        .and(path(format!("{B}/mailFolders/F-OLD/messages")))
        .and(query_param("$select", "id"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"value": [{"id": "o1"}, {"id": "o2"}]})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let p = provider(&server);
    let mut rec = Rec::default();
    let cur = p
        .sync(Some(synced_cursor(&server, &["F-IN", "F-OLD"])), &mut rec)
        .await
        .unwrap();
    assert_eq!(
        summary(&rec.events),
        vec!["mailboxes:F-IN", "remove:o1", "remove:o2"]
    );
    assert!(cur.0["folders"].get("F-OLD").is_none());
}

// ------------------------------------------------------------------ actions

#[tokio::test]
async fn apply_set_flags_move_and_delete() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_well_known(&server, &[("inbox", "F-IN"), ("deleteditems", "F-DEL")]).await;
    Mock::given(method("PATCH"))
        .and(path(format!("{B}/messages/m1")))
        .and(prefers_immutable)
        .and(body_json(
            json!({"isRead": true, "flag": {"flagStatus": "flagged"}}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m1"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(format!("{B}/messages/m1")))
        .and(body_json(
            json!({"isRead": false, "flag": {"flagStatus": "notFlagged"}}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m1"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{B}/messages/m1/move")))
        .and(body_json(json!({"destinationId": "F-WORK"})))
        .respond_with(
            ResponseTemplate::new(201)
                .set_body_json(json!({"id": "m1", "parentFolderId": "F-WORK"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    // m2 is in the Inbox: Delete moves it to Deleted Items.
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/m2")))
        .respond_with(ResponseTemplate::new(200).set_body_json(msg("m2", "F-IN", true, false)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{B}/messages/m2/move")))
        .and(body_json(json!({"destinationId": "deleteditems"})))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": "m2"})))
        .expect(1)
        .mount(&server)
        .await;
    // m3 is already in Deleted Items: Delete really deletes it.
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/m3")))
        .respond_with(ResponseTemplate::new(200).set_body_json(msg("m3", "F-DEL", true, false)))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!("{B}/messages/m3")))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{B}/messages/m3/move")))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    // Deleting a message that is already gone succeeds.
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/m9")))
        .respond_with(not_found())
        .mount(&server)
        .await;

    let p = provider(&server);
    let flags = |seen, flagged| Flags {
        seen,
        flagged,
        ..Default::default()
    };
    p.apply(&RemoteAction::SetFlags {
        remote_id: "m1".into(),
        flags: flags(true, true),
    })
    .await
    .unwrap();
    p.apply(&RemoteAction::SetFlags {
        remote_id: "m1".into(),
        flags: flags(false, false),
    })
    .await
    .unwrap();
    p.apply(&RemoteAction::Move {
        remote_id: "m1".into(),
        to_mailbox: "F-WORK".into(),
    })
    .await
    .unwrap();
    p.apply(&RemoteAction::Delete {
        remote_id: "m2".into(),
    })
    .await
    .unwrap();
    p.apply(&RemoteAction::Delete {
        remote_id: "m3".into(),
    })
    .await
    .unwrap();
    p.apply(&RemoteAction::Delete {
        remote_id: "m9".into(),
    })
    .await
    .unwrap();
    let e = p
        .apply(&RemoteAction::AddLabel {
            remote_id: "m1".into(),
            mailbox: "F-WORK".into(),
        })
        .await
        .unwrap_err();
    assert!(matches!(e, ProviderError::Unsupported(_)));
}

#[tokio::test]
async fn destroy_only_from_the_bins() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_well_known(&server, &[("inbox", "F-IN"), ("deleteditems", "F-DEL"), ("junkemail", "F-JUNK")]).await;
    for (id, folder) in [("m1", "F-DEL"), ("m2", "F-JUNK"), ("m3", "F-IN")] {
        Mock::given(method("GET"))
            .and(path(format!("{B}/messages/{id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(msg(id, folder, true, false)))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path(format!("{B}/messages/{id}/permanentDelete")))
            .respond_with(ResponseTemplate::new(204))
            .expect(u64::from(folder != "F-IN"))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET")).and(path(format!("{B}/messages/m9"))).respond_with(not_found()).mount(&server).await;
    let p = provider(&server);
    let destroy = |id: &str| RemoteAction::Destroy { remote_id: id.into() };
    for id in ["m1", "m2", "m9"] {
        p.apply(&destroy(id)).await.unwrap();
    }
    assert!(matches!(p.apply(&destroy("m3")).await, Err(ProviderError::Permanent(_))));
}

#[tokio::test]
async fn folders_are_made_renamed_and_deleted_when_empty() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    let id = |id: &str| json!({ "id": id, "displayName": "x" });
    for (verb, at, name, status, answer) in [
        ("POST", "mailFolders", "Work", 201, id("F1")),
        ("POST", "mailFolders", "Again", 409, json!({ "error": { "code": "ErrorFolderExists", "message": "x" } })),
        ("POST", "mailFolders/F1/childFolders", "2026", 201, id("F2")),
        ("PATCH", "mailFolders/F1", "Job", 200, id("F1")),
    ] {
        Mock::given(method(verb))
            .and(path(format!("{B}/{at}")))
            .and(body_json(json!({ "displayName": name })))
            .respond_with(ResponseTemplate::new(status).set_body_json(answer))
            .expect(1)
            .mount(&server)
            .await;
    }
    for (id, mails, inner) in [("F1", 0, 1), ("F2", 0, 0), ("F3", 5, 0)] {
        let f = json!({ "id": id, "displayName": "x", "totalItemCount": mails, "childFolderCount": inner });
        Mock::given(method("GET")).and(path(format!("{B}/mailFolders/{id}"))).respond_with(ResponseTemplate::new(200).set_body_json(f)).mount(&server).await;
        Mock::given(method("DELETE"))
            .and(path(format!("{B}/mailFolders/{id}")))
            .respond_with(ResponseTemplate::new(204))
            .expect(u64::from(id == "F2"))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET")).and(path(format!("{B}/mailFolders/F9"))).respond_with(not_found()).mount(&server).await;
    let p = provider(&server);
    let make = |name: &str, parent: Option<&str>| FolderChange::Create { name: name.into(), parent: parent.map(Into::into) };
    let delete = |id: &str| FolderChange::Delete { remote_id: id.into() };
    assert_eq!(p.change_folder(&make("Work", None)).await.unwrap().as_deref(), Some("F1"));
    assert_eq!(p.change_folder(&make("2026", Some("F1"))).await.unwrap().as_deref(), Some("F2"));
    assert!(matches!(p.change_folder(&make("Again", None)).await, Err(ProviderError::Permanent(m)) if m.contains(FOLDER_EXISTS)));
    let rename = |id: &str| FolderChange::Rename { remote_id: id.into(), name: "Job".into() };
    assert_eq!(p.change_folder(&rename("F1")).await.unwrap().as_deref(), Some("F1"));
    for full in ["F1", "F3"] {
        assert!(matches!(p.change_folder(&delete(full)).await, Err(ProviderError::Permanent(m)) if m.contains(FOLDER_NOT_EMPTY)));
    }
    for gone in ["F2", "F9"] {
        assert_eq!(p.change_folder(&delete(gone)).await.unwrap(), None);
    }
    for c in [rename("category:Red"), delete("category:Red")] {
        assert!(matches!(p.change_folder(&c).await, Err(ProviderError::Unsupported(_))));
    }
}

#[tokio::test]
async fn move_of_missing_message_is_permanent() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    Mock::given(method("POST"))
        .and(path(format!("{B}/messages/gone/move")))
        .respond_with(not_found())
        .mount(&server)
        .await;
    let e = provider(&server)
        .apply(&RemoteAction::Move {
            remote_id: "gone".into(),
            to_mailbox: "F-IN".into(),
        })
        .await
        .unwrap_err();
    assert!(matches!(e, ProviderError::Permanent(_)), "{e:?}");
}

/// Trying it again could make it arrive twice.
#[tokio::test]
async fn a_send_without_an_answer_is_not_repeated() {
    let env = Envelope { from: "me@contoso.com".into(), to: vec!["you@example.com".into()], sent_copy: None };
    let server = MockServer::start().await;
    mount_token(&server).await;
    let gone = || ResponseTemplate::new(504);
    Mock::given(method("POST")).and(path(format!("{B}/sendMail"))).respond_with(gone()).expect(1).mount(&server).await;
    let e = provider(&server).send(&env, b"Subject: hi\r\n\r\n").await.unwrap_err();
    assert!(matches!(e, ProviderError::Unsure(_)), "{e:?}");
    // By way of a draft, which may be the copy in Sent by now.
    let draft = ResponseTemplate::new(201).set_body_json(json!({ "id": "d1" }));
    Mock::given(method("POST")).and(path(format!("{B}/messages"))).respond_with(draft).expect(1).mount(&server).await;
    Mock::given(method("POST")).and(path(format!("{B}/messages/d1/send"))).respond_with(gone()).expect(1).mount(&server).await;
    Mock::given(method("DELETE")).respond_with(ResponseTemplate::new(204)).expect(0).mount(&server).await;
    let e = provider(&server).send_with_files(&env, b"Subject: hi\r\n\r\n", &[]).await.unwrap_err();
    assert!(matches!(e, ProviderError::Unsure(_)), "{e:?}");
}

#[tokio::test]
async fn send_posts_base64_mime_as_text_plain() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    let raw =
        b"From: me@contoso.com\r\nTo: you@example.com\r\nSubject: hi\r\n\r\n\xc3\xa9t\xc3\xa9\r\n"
            .to_vec();
    let b64 = base64::engine::general_purpose::STANDARD.encode(&raw);
    Mock::given(method("POST"))
        .and(path(format!("{B}/sendMail")))
        .and(header("content-type", "text/plain"))
        .and(prefers_immutable)
        .and(body_string(b64))
        .respond_with(ResponseTemplate::new(202))
        .expect(1)
        .mount(&server)
        .await;
    provider(&server)
        .send(
            &Envelope {
                from: "me@contoso.com".into(),
                to: vec!["you@example.com".into()],
                sent_copy: None,
            },
            &raw,
        )
        .await
        .unwrap();
}

fn envelope() -> Envelope {
    Envelope { from: "me@contoso.com".into(), to: vec!["you@example.com".into()], sent_copy: None }
}

#[tokio::test]
async fn large_send_builds_a_draft_attaches_and_sends() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    let core = b"From: me@contoso.com\r\nTo: you@example.com\r\nSubject: big\r\n\r\nsee files\r\n".to_vec();
    let b64 = base64::engine::general_purpose::STANDARD.encode(&core);
    Mock::given(method("POST"))
        .and(path(format!("{B}/messages")))
        .and(header("content-type", "text/plain"))
        .and(body_string(b64))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": "D/1"})))
        .expect(1)
        .mount(&server)
        .await;
    // Small inline image: one request with the bytes and its Content-ID.
    Mock::given(method("POST"))
        .and(path(format!("{B}/messages/D%2F1/attachments")))
        .and(body_json(json!({
            "@odata.type": "#microsoft.graph.fileAttachment",
            "name": "cat.png",
            "contentType": "image/png",
            "contentBytes": base64::engine::general_purpose::STANDARD.encode(b"PNG"),
            "isInline": true,
            "contentId": "u1@mailmux",
        })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": "A1"})))
        .expect(1)
        .mount(&server)
        .await;
    // Large file: an upload session, then chunks without the bearer token.
    let big = vec![7u8; 4_000_000];
    Mock::given(method("POST"))
        .and(path(format!("{B}/messages/D%2F1/attachments/createUploadSession")))
        .and(body_json(json!({"AttachmentItem": {
            "attachmentType": "file", "name": "video.mp4", "size": 4_000_000,
            "contentType": "video/mp4", "isInline": false,
        }})))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"uploadUrl": link(&server, "upload/s1?sig=x")})))
        .expect(1)
        .mount(&server)
        .await;
    let ranges: Arc<Mutex<Vec<(String, usize)>>> = Arc::default();
    let seen = ranges.clone();
    Mock::given(method("PUT"))
        .and(path("/v1.0/upload/s1"))
        .and(query_param("sig", "x"))
        .respond_with(move |req: &Request| {
            assert!(req.headers.get("authorization").is_none(), "upload chunks must not carry the token");
            let range = req.headers.get("content-range").unwrap().to_str().unwrap().to_string();
            seen.lock().unwrap().push((range, req.body.len()));
            ResponseTemplate::new(200)
        })
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{B}/messages/D%2F1/send")))
        .and(header("content-length", "0"))
        .respond_with(ResponseTemplate::new(202))
        .expect(1)
        .mount(&server)
        .await;
    let p = provider(&server);
    assert!(p.max_send_size().is_some_and(|m| m * 4 / 3 < 4_000_000));
    assert!(p.recipients_from_headers());
    let files = [
        OutgoingFile { filename: "cat.png".into(), content_type: "image/png".into(), data: b"PNG".to_vec(), content_id: Some("u1@mailmux".into()) },
        OutgoingFile { filename: "video.mp4".into(), content_type: "video/mp4".into(), data: big, content_id: None },
    ];
    p.send_with_files(&envelope(), &core, &files).await.unwrap();
    let ranges = ranges.lock().unwrap().clone();
    assert_eq!(
        ranges,
        vec![("bytes 0-3276799/4000000".to_string(), 3_276_800), ("bytes 3276800-3999999/4000000".to_string(), 723_200)]
    );
}

#[tokio::test]
async fn failed_large_send_deletes_the_draft() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    Mock::given(method("POST"))
        .and(path(format!("{B}/messages")))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": "D2"})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{B}/messages/D2/attachments")))
        .respond_with(ResponseTemplate::new(413).set_body_json(json!({"error": {"code": "ErrorMessageSizeExceeded", "message": "too big"}})))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!("{B}/messages/D2")))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{B}/messages/D2/send")))
        .respond_with(ResponseTemplate::new(202))
        .expect(0)
        .mount(&server)
        .await;
    let files = [OutgoingFile { filename: "a.pdf".into(), content_type: "application/pdf".into(), data: b"%PDF".to_vec(), content_id: None }];
    let err = provider(&server).send_with_files(&envelope(), b"Subject: x\r\n\r\nx", &files).await.unwrap_err();
    assert!(matches!(err, ProviderError::Permanent(_)), "{err:?}");
}

#[tokio::test]
async fn push_subscriptions_are_created_renewed_and_deleted() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    Mock::given(method("POST"))
        .and(path("/v1.0/subscriptions"))
        .and(body_json(json!({
            "changeType": "created,updated,deleted",
            "notificationUrl": "https://m.example/api/v1/hooks/graph",
            "lifecycleNotificationUrl": "https://m.example/api/v1/hooks/graph/lifecycle",
            "resource": "me/messages",
            "expirationDateTime": "2026-12-25T10:00:00Z",
            "clientState": "abc",
        })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id": "sub-1", "expirationDateTime": "2026-12-25T10:00:00.1234567Z"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/v1.0/subscriptions/sub-1"))
        .and(body_json(json!({"expirationDateTime": "2026-12-28T10:00:00Z"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "sub-1", "expirationDateTime": "2026-12-28T10:00:00Z"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/v1.0/subscriptions/sub-1"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/v1.0/subscriptions/gone"))
        .respond_with(not_found())
        .expect(1)
        .mount(&server)
        .await;
    let p = provider(&server);
    let at = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&chrono::Utc);
    let req = PushRequest {
        notification_url: "https://m.example/api/v1/hooks/graph",
        lifecycle_url: "https://m.example/api/v1/hooks/graph/lifecycle",
        client_state: "abc",
        expires: at("2026-12-25T10:00:00Z"),
    };
    let sub = p.push_subscribe(&req).await.unwrap().unwrap();
    assert_eq!(sub.id, "sub-1");
    assert_eq!(sub.expires.timestamp(), at("2026-12-25T10:00:00Z").timestamp());
    let r = p.push_renew("sub-1", at("2026-12-28T10:00:00Z")).await.unwrap();
    assert_eq!(r.expires, at("2026-12-28T10:00:00Z"));
    p.push_unsubscribe("sub-1").await.unwrap();
    p.push_unsubscribe("gone").await.unwrap();
}

#[tokio::test]
async fn fetch_raw_returns_mime() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_mime(&server, "AAMk-x_y=", 1).await;
    let got = provider(&server).fetch_raw("AAMk-x_y=").await.unwrap();
    assert_eq!(got.as_ref(), raw_of("AAMk-x_y=").as_slice());
}

// ------------------------------------------------------------------ oauth

#[test]
fn authorization_url_has_expected_params() {
    let u = oauth::authorization_url(
        mailmux_graph::oauth::SCOPES,
        "11111111-2222-3333-4444-555555555555",
        "organizations",
        "https://mail.example/oauth/cb",
        "st&x",
        "chal",
    );
    let url = reqwest::Url::parse(&u).unwrap();
    assert_eq!(url.host_str(), Some("login.microsoftonline.com"));
    assert_eq!(url.path(), "/organizations/oauth2/v2.0/authorize");
    let q: std::collections::HashMap<String, String> = url.query_pairs().into_owned().collect();
    assert_eq!(q["client_id"], "11111111-2222-3333-4444-555555555555");
    assert_eq!(q["redirect_uri"], "https://mail.example/oauth/cb");
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["response_mode"], "query");
    assert_eq!(
        q["scope"],
        "offline_access openid email User.Read Mail.ReadWrite Mail.Send"
    );
    assert_eq!(q["prompt"], "select_account");
    assert_eq!(q["state"], "st&x");
    assert_eq!(q["code_challenge"], "chal");
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q.len(), 9);
}

fn jwt(claims: Value) -> String {
    let enc = |v: Value| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string());
    format!(
        "{}.{}.sig",
        enc(json!({"alg": "RS256", "typ": "JWT"})),
        enc(claims)
    )
}

#[tokio::test]
async fn exchange_code_reads_email_from_id_token() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(header("authorization", "Basic Y2lkOmNzZWNyZXQ="))
        .and(body_string_contains("grant_type=authorization_code"))
        .and(body_string_contains("code=the-code"))
        .and(body_string_contains("code_verifier=the-verifier"))
        .and(body_string_contains(
            "redirect_uri=https%3A%2F%2Fmail.example%2Fcb",
        ))
        .and(|req: &Request| !String::from_utf8_lossy(&req.body).contains("csecret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "at", "refresh_token": "rt", "expires_in": 3600,
            "id_token": jwt(json!({"preferred_username": "me@outlook.com", "tid": "9188040d"})),
        })))
        .expect(1)
        .mount(&server)
        .await;
    let t = oauth::exchange_code_with_api_base(
        mailmux_graph::oauth::SCOPES,
        "cid",
        "csecret",
        "https://mail.example/cb",
        "the-code",
        "the-verifier",
        &format!("{}/token", server.uri()),
        &format!("{}/v1.0", server.uri()),
    )
    .await
    .unwrap();
    assert_eq!(t.email, "me@outlook.com");
    assert_eq!(t.refresh_token, "rt");
    assert!(!format!("{t:?}").contains("rt\""));
}

#[tokio::test]
async fn exchange_code_falls_back_to_me() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "at", "refresh_token": "rt",
            "id_token": jwt(json!({"name": "No Email"})),
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(B))
        .and(header("authorization", "Bearer at"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"mail": null, "userPrincipalName": "upn@contoso.com"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let t = oauth::exchange_code_with_api_base(
        mailmux_graph::oauth::SCOPES,
        "cid",
        "csecret",
        "https://mail.example/cb",
        "c",
        "v",
        &format!("{}/token", server.uri()),
        &format!("{}/v1.0", server.uri()),
    )
    .await
    .unwrap();
    assert_eq!(t.email, "upn@contoso.com");
}

#[tokio::test]
async fn exchange_code_without_refresh_token_fails() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"access_token": "at"})))
        .mount(&server)
        .await;
    let e = oauth::exchange_code(
        mailmux_graph::oauth::SCOPES,
        "cid",
        "s",
        "https://x/cb",
        "c",
        "v",
        &format!("{}/token", server.uri()),
    )
    .await
    .unwrap_err();
    assert!(matches!(e, ProviderError::Permanent(m) if m.contains("offline_access")));
}

#[tokio::test]
async fn a_message_the_server_trips_over_goes_on_without_its_text() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_inbox_only(&server).await;
    mount_initial_delta(
        &server,
        "F-IN",
        json!({
            "value": [msg("m1", "F-IN", false, true), msg("m2", "F-IN", true, false)],
            "@odata.deltaLink": link(&server, "delta/F-IN/d1"),
        }),
        1,
    )
    .await;
    mount_mime(&server, "m2", 1).await;
    Mock::given(method("GET"))
        .and(path(format!("{B}/messages/m1/$value")))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;
    let mut rec = Rec::default();
    provider(&server).sync(None, &mut rec).await.unwrap();
    let seen = summary(&rec.events);
    assert!(seen.contains(&"upsert:m1@F-IN:noraw".to_string()) && seen.contains(&"upsert:m2@F-IN:raw".to_string()), "{seen:?}");
}

#[tokio::test]
async fn one_folder_the_server_refuses_does_not_stop_the_rest() {
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_standard_folders(&server).await;
    mount_empty_deltas(&server, &["F-IN", "F-SENT", "F-SUB"]).await;
    let refused = Mock::given(method("GET")).and(path(format!("{B}/mailFolders/F-WORK/messages/delta")));
    refused.respond_with(ResponseTemplate::new(400)).mount(&server).await;
    let mut rec = Rec::default();
    provider(&server).sync(None, &mut rec).await.unwrap();
    assert!(summary(&rec.events).contains(&"missing:Work".to_string()));

    // An outage is no fault of the folders.
    let server = MockServer::start().await;
    mount_token(&server).await;
    mount_standard_folders(&server).await;
    mount_empty_deltas(&server, &["F-IN"]).await;
    Mock::given(method("GET")).and(path_regex("/messages/delta$")).respond_with(ResponseTemplate::new(500)).mount(&server).await;
    let e = provider(&server).sync(None, &mut Rec::default()).await.unwrap_err();
    assert!(matches!(e, ProviderError::Transient(_)), "{e:?}");
}
