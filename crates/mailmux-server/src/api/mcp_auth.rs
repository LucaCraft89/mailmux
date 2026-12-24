//! Sign-in for AI assistants that cannot be given a key (OAuth 2.1 with
//! PKCE, as the MCP specification asks): the assistant sends the browser
//! here, the user says in the app what it may do, and it gets a key of its
//! own that it renews every hour.
//!
//! Assistants are not registered. They are known by the address of a
//! document about them, or by a `client_id` that itself holds what they said
//! when they "registered"; neither proves who they are. What the user can
//! rely on is where the browser goes with the answer, so that is what the
//! app shows.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use base64::prelude::{Engine, BASE64_URL_SAFE_NO_PAD};
use chrono::Utc;
use mailmux_core::UserId;
use mailmux_gmail::oauth::{random_state, Pkce};
use mailmux_store::agents::{self, Refreshed};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use super::agents::{checked, NewAgent, KEY_PREFIX};
use super::auth::{client_ip, new_token, token_hash, AuthUser};
use super::mcp::visible;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

/// How long the user may take to decide.
const REQUEST_LIFETIME: Duration = Duration::from_secs(15 * 60);
const CODE_LIFETIME: Duration = Duration::from_secs(60);
const KEY_LIFETIME: chrono::Duration = chrono::Duration::hours(1);
const MAX_PENDING: usize = 10_000;
const REFRESH_PREFIX: &str = "mailmux_refresh_";
/// Marks a `client_id` made by [`register`].
const REGISTERED: &str = "mailmux-client.";
const MAX_CLIENT_ID: usize = 4096;
const MAX_REDIRECTS: usize = 10;
pub const MAX_BODY: usize = 64 * 1024;

struct Request {
    at: Instant,
    client_id: String,
    name: String,
    redirect: Url,
    state: Option<String>,
    challenge: String,
}

struct Code {
    at: Instant,
    client_id: String,
    redirect: String,
    challenge: String,
    user: UserId,
    agent: NewAgent,
}

#[derive(Default)]
pub struct McpAuth {
    requests: Mutex<HashMap<String, Request>>,
    codes: Mutex<HashMap<String, Code>>,
}

impl McpAuth {
    fn put(&self, r: Request) -> ApiResult<String> {
        let mut map = self.requests.lock().unwrap();
        if map.len() >= MAX_PENDING {
            map.retain(|_, r| r.at.elapsed() < REQUEST_LIFETIME);
            if map.len() >= MAX_PENDING {
                return Err(ApiError::TooManyRequests);
            }
        }
        let id = random_state();
        map.insert(id.clone(), r);
        Ok(id)
    }

    fn take(&self, id: &str) -> Option<Request> {
        self.requests.lock().unwrap().remove(id).filter(|r| r.at.elapsed() < REQUEST_LIFETIME)
    }

    fn put_code(&self, c: Code) -> String {
        let mut map = self.codes.lock().unwrap();
        map.retain(|_, c| c.at.elapsed() < CODE_LIFETIME);
        let code = random_state();
        map.insert(code.clone(), c);
        code
    }

    /// Each code is good for one try.
    fn take_code(&self, code: &str) -> Option<Code> {
        self.codes.lock().unwrap().remove(code).filter(|c| c.at.elapsed() < CODE_LIFETIME)
    }

    /// The user's password changed: codes not yet used are worth nothing.
    pub fn forget(&self, user: UserId) {
        self.codes.lock().unwrap().retain(|_, c| c.user != user);
    }
}

fn base(st: &AppState) -> ApiResult<&str> {
    Ok(st.config.public_url.as_deref().ok_or(ApiError::NotFound)?.trim().trim_end_matches('/'))
}

fn resource(base: &str) -> String {
    format!("{base}/mcp")
}

/// Where `/mcp` tells an assistant without a key to sign in.
pub(super) fn challenge(st: &AppState) -> String {
    match base(st) {
        Ok(b) => format!("Bearer resource_metadata=\"{b}/.well-known/oauth-protected-resource/mcp\""),
        Err(_) => "Bearer".into(),
    }
}

pub async fn resource_metadata(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let b = base(&st)?;
    Ok(Json(json!({
        "resource": resource(b), "resource_name": "Mailmux",
        "authorization_servers": [b], "bearer_methods_supported": ["header"],
    })))
}

pub async fn server_metadata(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let b = base(&st)?;
    Ok(Json(json!({
        "issuer": b,
        "authorization_endpoint": format!("{b}/oauth/authorize"),
        "token_endpoint": format!("{b}/oauth/token"),
        "registration_endpoint": format!("{b}/oauth/register"),
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none"],
        "code_challenge_methods_supported": ["S256"],
        "client_id_metadata_document_supported": true,
        "authorization_response_iss_parameter_supported": true,
    })))
}

/// What an assistant says about itself.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Client {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client_id: Option<String>,
    #[serde(default)]
    client_name: String,
    redirect_uris: Vec<String>,
}

fn is_loopback(u: &Url) -> bool {
    u.scheme() == "http" && matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

/// Web pages, programs on the user's own computer, and apps with their own
/// scheme. The browser goes there, so never `javascript:` and the like.
fn may_redirect(u: &Url) -> bool {
    let scheme = u.scheme();
    let app = scheme.contains('.') || matches!(scheme, "cursor" | "vscode" | "vscode-insiders");
    u.fragment().is_none() && u.username().is_empty() && u.password().is_none() && (scheme == "https" || is_loopback(u) || app)
}

/// Exactly one it named; on the user's own computer the port may differ
/// (RFC 8252 7.3).
fn redirect_of(client: &Client, asked: &str) -> Option<Url> {
    let url = Url::parse(asked).ok().filter(may_redirect)?;
    let without_port = |u: &Url| {
        let mut u = u.clone();
        let _ = u.set_port(None);
        u
    };
    let known = client.redirect_uris.iter().any(|r| {
        r == asked || Url::parse(r).is_ok_and(|r| is_loopback(&r) && is_loopback(&url) && without_port(&r) == without_port(&url))
    });
    known.then_some(url)
}

/// `https://` with a path: a document the assistant's maker publishes.
fn document_url(client_id: &str) -> Option<Url> {
    let u = Url::parse(client_id).ok()?;
    (u.scheme() == "https" && u.path().len() > 1 && u.fragment().is_none() && u.as_str() == client_id).then_some(u)
}

async fn client(st: &AppState, client_id: &str) -> Option<Client> {
    if client_id.len() > MAX_CLIENT_ID {
        return None;
    }
    if let Some(own) = client_id.strip_prefix(REGISTERED) {
        return serde_json::from_slice(&BASE64_URL_SAFE_NO_PAD.decode(own).ok()?).ok();
    }
    let doc = st.web.json(document_url(client_id)?).await?;
    let c: Client = serde_json::from_value(doc).ok()?;
    (c.client_id.as_deref() == Some(client_id)).then_some(c)
}

#[derive(Debug, Serialize)]
pub struct OauthError {
    #[serde(skip)]
    status: StatusCode,
    error: &'static str,
    error_description: &'static str,
}

fn oauth_error(error: &'static str, error_description: &'static str) -> OauthError {
    OauthError { status: StatusCode::BAD_REQUEST, error, error_description }
}

impl IntoResponse for OauthError {
    fn into_response(self) -> Response {
        (self.status, no_store(), Json(self)).into_response()
    }
}

fn no_store() -> [(header::HeaderName, &'static str); 2] {
    [(header::CACHE_CONTROL, "no-store"), (header::PRAGMA, "no-cache")]
}

/// For assistants from before client documents (RFC 7591). Nothing is kept:
/// the `client_id` holds the answer.
pub async fn register(Json(req): Json<Value>) -> Result<Response, OauthError> {
    let mut c: Client = serde_json::from_value(req).map_err(|_| oauth_error("invalid_client_metadata", "redirect_uris is required"))?;
    c.client_id = None;
    c.client_name = name(&c.client_name);
    let good = |r: &String| Url::parse(r).is_ok_and(|u| may_redirect(&u));
    if c.redirect_uris.is_empty() || c.redirect_uris.len() > MAX_REDIRECTS || !c.redirect_uris.iter().all(good) {
        return Err(oauth_error("invalid_redirect_uri", "redirect_uris: https, loopback or an app's own scheme"));
    }
    let id = format!("{REGISTERED}{}", BASE64_URL_SAFE_NO_PAD.encode(serde_json::to_vec(&c).expect("plain strings")));
    if id.len() > MAX_CLIENT_ID {
        return Err(oauth_error("invalid_client_metadata", "too long"));
    }
    let body = json!({
        "client_id": id, "client_name": c.client_name, "redirect_uris": c.redirect_uris,
        "grant_types": ["authorization_code", "refresh_token"], "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    Ok((StatusCode::CREATED, no_store(), Json(body)).into_response())
}

fn name(s: &str) -> String {
    let s: String = visible(s).replace(['\n', '\t'], " ").trim().chars().take(60).collect();
    if s.is_empty() { "AI assistant".into() } else { s }
}

#[derive(Deserialize)]
pub struct Authorize {
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    redirect_uri: String,
    #[serde(default)]
    response_type: String,
    #[serde(default)]
    code_challenge: String,
    #[serde(default)]
    code_challenge_method: String,
    state: Option<String>,
    resource: Option<String>,
}

/// The way back to the assistant.
fn answer(base: &str, redirect: &Url, state: Option<&str>, what: &[(&str, &str)]) -> Url {
    let mut u = redirect.clone();
    let mut q = u.query_pairs_mut();
    for (k, v) in what {
        q.append_pair(k, v);
    }
    if let Some(s) = state {
        q.append_pair("state", s);
    }
    q.append_pair("iss", base);
    drop(q);
    u
}

fn go(to: &str) -> Response {
    (StatusCode::SEE_OTHER, [(header::LOCATION, to), (header::CACHE_CONTROL, "no-store"), (header::REFERRER_POLICY, "no-referrer")])
        .into_response()
}

pub async fn authorize(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(q): Query<Authorize>,
) -> ApiResult<Response> {
    let b = base(&st)?.to_string();
    if !st.login_limiter.check(&format!("mcp:{}", client_ip(&st, peer, &headers))) {
        return Err(ApiError::TooManyRequests);
    }
    // Until the address is known to be the assistant's, nothing goes there.
    let refuse = |why: &'static str| Ok((StatusCode::BAD_REQUEST, why).into_response());
    let Some(c) = client(&st, &q.client_id).await else {
        return refuse("Mailmux could not find out which assistant this is (client_id).");
    };
    let Some(redirect) = redirect_of(&c, &q.redirect_uri) else {
        return refuse("The assistant asked to be answered at an address it did not name (redirect_uri).");
    };
    let state = q.state.as_deref();
    let error = |e: &str| Ok(go(answer(&b, &redirect, state, &[("error", e)]).as_str()));
    if q.response_type != "code" {
        return error("unsupported_response_type");
    }
    // SHA-256 in base64url.
    if q.code_challenge_method != "S256" || q.code_challenge.len() != 43 {
        return error("invalid_request");
    }
    if q.resource.as_deref().is_some_and(|r| !same_resource(r, &b)) {
        return error("invalid_target");
    }
    let request = Request {
        at: Instant::now(),
        name: name(&c.client_name),
        client_id: q.client_id,
        state: q.state,
        challenge: q.code_challenge,
        redirect,
    };
    let id = st.mcp_auth.put(request)?;
    Ok(go(&format!("{b}/#assistant?{id}")))
}

fn same_resource(asked: &str, base: &str) -> bool {
    let parse = |s: &str| Url::parse(s.trim_end_matches('/')).ok();
    // Some clients name only the server.
    parse(asked).is_some_and(|a| Some(&a) == parse(&resource(base)).as_ref() || Some(&a) == parse(base).as_ref())
}

#[derive(Serialize)]
pub struct RequestView {
    /// What it calls itself; anyone can claim any name.
    name: String,
    /// Where the access goes: a host name, an app's scheme, or null for a
    /// program on the user's own computer.
    to: Option<String>,
}

pub async fn request(State(st): State<AppState>, _user: AuthUser, Path(id): Path<String>) -> ApiResult<Json<RequestView>> {
    let map = st.mcp_auth.requests.lock().unwrap();
    let r = map.get(&id).filter(|r| r.at.elapsed() < REQUEST_LIFETIME).ok_or(ApiError::NotFound)?;
    let to = match r.redirect.scheme() {
        _ if is_loopback(&r.redirect) => None,
        "https" => r.redirect.host_str().map(str::to_string),
        s => Some(format!("{s}:")),
    };
    Ok(Json(RequestView { name: r.name.clone(), to }))
}

pub async fn approve(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>, Json(mut agent): Json<NewAgent>) -> ApiResult<Json<Value>> {
    let b = base(&st)?;
    let mut tx = st.store.user_tx(user.id).await?;
    checked(&mut tx, &mut agent).await?;
    tx.commit().await?;
    let r = st.mcp_auth.take(&id).ok_or(ApiError::NotFound)?;
    let code = st.mcp_auth.put_code(Code {
        at: Instant::now(),
        client_id: r.client_id,
        redirect: r.redirect.to_string(),
        challenge: r.challenge,
        user: user.id,
        agent,
    });
    Ok(Json(json!({ "url": answer(b, &r.redirect, r.state.as_deref(), &[("code", &code)]) })))
}

pub async fn deny(State(st): State<AppState>, _user: AuthUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let r = st.mcp_auth.take(&id).ok_or(ApiError::NotFound)?;
    Ok(Json(json!({ "url": answer(base(&st)?, &r.redirect, r.state.as_deref(), &[("error", "access_denied")]) })))
}

#[derive(Deserialize)]
pub struct TokenRequest {
    #[serde(default)]
    grant_type: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    redirect_uri: String,
    #[serde(default)]
    code_verifier: String,
    #[serde(default)]
    refresh_token: String,
    resource: Option<String>,
}

fn invalid_grant() -> OauthError {
    oauth_error("invalid_grant", "not valid, used or too old: sign in again")
}

fn internal(e: impl Into<anyhow::Error>) -> OauthError {
    tracing::error!(error = ?e.into(), "assistant sign-in failed");
    OauthError { status: StatusCode::INTERNAL_SERVER_ERROR, error: "server_error", error_description: "internal error" }
}

pub async fn token(State(st): State<AppState>, Form(q): Form<TokenRequest>) -> Result<Response, OauthError> {
    let b = base(&st).map_err(|_| oauth_error("invalid_request", "not available"))?;
    if q.resource.as_deref().is_some_and(|r| !same_resource(r, b)) {
        return Err(oauth_error("invalid_target", "not this server"));
    }
    let (key, refresh) = (format!("{KEY_PREFIX}{}", new_token()), format!("{REFRESH_PREFIX}{}", new_token()));
    let (key_hash, refresh_hash) = (token_hash(&key), token_hash(&refresh));
    let expires = Utc::now() + KEY_LIFETIME;
    match q.grant_type.as_str() {
        "authorization_code" => {
            let c = st.mcp_auth.take_code(&q.code).ok_or_else(invalid_grant)?;
            let same = c.client_id == q.client_id && Url::parse(&q.redirect_uri).is_ok_and(|u| u.as_str() == c.redirect);
            if !same || Pkce::from_verifier(q.code_verifier).challenge != c.challenge {
                return Err(invalid_grant());
            }
            let a = &c.agent;
            let mut tx = st.store.user_tx(c.user).await.map_err(internal)?;
            let made = agents::create(&mut tx, c.user, &a.name, &key_hash, a.limits()).await.map_err(internal)?;
            agents::set_oauth(&mut tx, made.id, &c.client_id, &refresh_hash, expires).await.map_err(internal)?;
            tx.commit().await.map_err(internal)?;
            let detail = json!({ "agent": made.id, "name": a.name, "can_change": a.can_change, "oauth": true });
            st.store.audit(Some(c.user), "user", "agent.created", detail, None).await.map_err(internal)?;
        }
        "refresh_token" => {
            let r = st.store.refresh_agent(&token_hash(&q.refresh_token), &q.client_id, &key_hash, &refresh_hash, expires).await;
            match r.map_err(internal)? {
                Refreshed::Yes => {}
                Refreshed::No => return Err(invalid_grant()),
                Refreshed::Reused { user, id } => {
                    tracing::warn!(agent = %id, "an assistant's old refresh token was used again: access removed");
                    st.store.audit(Some(user), "system", "agent.token_reused", json!({ "agent": id }), None).await.map_err(internal)?;
                    return Err(invalid_grant());
                }
            }
        }
        _ => return Err(oauth_error("unsupported_grant_type", "authorization_code or refresh_token")),
    }
    let body = json!({
        "access_token": key, "token_type": "Bearer", "expires_in": KEY_LIFETIME.num_seconds(), "refresh_token": refresh,
    });
    Ok((no_store(), Json(body)).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(redirects: &[&str]) -> Client {
        Client { client_id: None, client_name: "x".into(), redirect_uris: redirects.iter().map(|s| s.to_string()).collect() }
    }

    #[test]
    fn answers_go_only_to_addresses_the_assistant_named() {
        let web = client(&["https://claude.ai/api/mcp/auth_callback"]);
        assert!(redirect_of(&web, "https://claude.ai/api/mcp/auth_callback").is_some());
        for bad in ["https://claude.ai/api/mcp/auth_callback/x", "https://claude.ai:444/api/mcp/auth_callback", "https://evil.example/", ""] {
            assert!(redirect_of(&web, bad).is_none(), "{bad}");
        }
        let local = client(&["http://localhost/callback", "http://127.0.0.1/callback"]);
        assert!(redirect_of(&local, "http://localhost:3118/callback").is_some());
        assert!(redirect_of(&local, "http://127.0.0.1:9/callback").is_some());
        for bad in ["http://localhost:3118/other", "https://localhost:3118/callback", "http://localhost.evil.example/callback", "http://[::1]:1/callback"] {
            assert!(redirect_of(&local, bad).is_none(), "{bad}");
        }
        // Even when named.
        for bad in ["javascript:alert(1)", "data:text/html,x", "http://a.example/", "file:///x", "https://a.example/#x", "https://u:p@a.example/"] {
            assert!(redirect_of(&client(&[bad]), bad).is_none(), "{bad}");
        }
        assert!(redirect_of(&client(&["cursor://a/b"]), "cursor://a/b").is_some());
        assert!(redirect_of(&client(&["com.example.app:/cb"]), "com.example.app:/cb").is_some());
    }

    #[test]
    fn client_documents() {
        assert!(document_url("https://claude.ai/oauth/claude-code-client-metadata").is_some());
        for bad in ["http://a.example/x", "https://a.example", "https://a.example/", "https://a.example/x#y", "https://a.example/a/../b", "x"] {
            assert!(document_url(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn resources_and_answers() {
        let b = "https://mail.example.com";
        assert!(same_resource("https://mail.example.com/mcp", b) && same_resource("https://Mail.example.com/mcp/", b) && same_resource(b, b));
        assert!(!same_resource("https://other.example/mcp", b) && !same_resource("mcp", b));
        let to = Url::parse("https://a.example/cb?k=1").unwrap();
        assert_eq!(
            answer(b, &to, Some("s&t"), &[("code", "c")]).as_str(),
            "https://a.example/cb?k=1&code=c&state=s%26t&iss=https%3A%2F%2Fmail.example.com"
        );
        assert_eq!(name(" \u{202E}Cla\nude "), "Cla ude");
        assert_eq!(name("\u{200B}"), "AI assistant");
    }

    #[test]
    fn codes_work_once_and_end_with_the_password() {
        let auth = McpAuth::default();
        let user = UserId::new();
        let code = |at| Code {
            at,
            client_id: "c".into(),
            redirect: "r".into(),
            challenge: "h".into(),
            user,
            agent: serde_json::from_value(json!({ "name": "x" })).unwrap(),
        };
        let c = auth.put_code(code(Instant::now()));
        assert!(auth.take_code(&c).is_some() && auth.take_code(&c).is_none());
        let old = auth.put_code(code(Instant::now().checked_sub(CODE_LIFETIME * 2).unwrap()));
        assert!(auth.take_code(&old).is_none());
        let c = auth.put_code(code(Instant::now()));
        auth.forget(user);
        assert!(auth.take_code(&c).is_none());
    }
}
