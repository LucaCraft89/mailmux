//! Thin Microsoft Graph client: access-token cache with refresh-token
//! rotation, request execution (pacing, per-mailbox concurrency limit, one
//! 401-driven refresh, in-place throttling retries) and the response types
//! the provider needs.

use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use reqwest::{Client, Method};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use tokio::sync::{Mutex, Semaphore};

use crate::config::GraphConfig;
use crate::error::{classify_api, classify_token, retry_after, GraphError};
use crate::oauth::{CALENDAR_SCOPES, SCOPES};

/// Default per-request timeout.
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// MIME downloads and uploads can be tens of MB.
pub(crate) const RAW_TIMEOUT: Duration = Duration::from_secs(120);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Refresh the access token this long before Microsoft says it expires.
const EXPIRY_MARGIN: Duration = Duration::from_secs(60);
/// Longest throttling wait handled inside a request; longer ones go to the sync engine.
const MAX_INLINE_WAIT: Duration = Duration::from_secs(32);
/// Pacing never drops below this many requests per second.
const MIN_RATE: f64 = 0.5;
/// Sent on every Graph call: message ids then stay the same when a message
/// moves between folders, which is what makes them usable as `remote_id`.
pub(crate) const PREFER_IMMUTABLE: &str = "IdType=\"ImmutableId\"";

/// Called with the new refresh token whenever Microsoft rotates it.
pub(crate) type RotationCallback = Arc<dyn Fn(&str) + Send + Sync>;

pub(crate) fn http_client() -> Result<Client, GraphError> {
    Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(RAW_TIMEOUT)
        .user_agent(concat!("mailmux/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| GraphError::Permanent(format!("cannot build HTTP client: {e}")))
}

/// Successful response of the OAuth token endpoint.
#[derive(Deserialize)]
pub(crate) struct TokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub expires_in: Option<u64>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub id_token: Option<String>,
}

/// Token endpoint call authenticated with `client_secret_basic` (RFC 6749
/// §2.3.1): the client id and secret go in an HTTP Basic header, each
/// form-urlencoded first, and never in the body. Besides being the RFC's
/// recommended method, this lets a deployment keep the secret in an egress
/// proxy that injects the header.
pub(crate) async fn token_request(
    http: &Client,
    token_url: &str,
    client_id: &str,
    client_secret: &str,
    form: &[(&str, &str)],
) -> Result<TokenResponse, GraphError> {
    use base64::Engine as _;
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    let basic = base64::engine::general_purpose::STANDARD.encode(format!(
        "{}:{}",
        enc(client_id),
        enc(client_secret)
    ));
    let resp = http
        .post(token_url)
        .timeout(REQUEST_TIMEOUT)
        .header(reqwest::header::AUTHORIZATION, format!("Basic {basic}"))
        .form(form)
        .send()
        .await?;
    let status = resp.status();
    let headers = resp.headers().clone();
    let body = resp.text().await?;
    if !status.is_success() {
        return Err(classify_token(status, &headers, &body));
    }
    serde_json::from_str(&body)
        .map_err(|e| GraphError::Permanent(format!("invalid token response: {e}")))
}

struct CachedToken {
    token: String,
    refresh_at: Instant,
}

/// Request body variants Graph needs.
#[derive(Clone)]
pub(crate) enum Body {
    None,
    Json(serde_json::Value),
    /// `Content-Type: text/plain` (base64 MIME for `sendMail`).
    Text(String),
}

pub(crate) struct Api {
    http: Client,
    cfg: GraphConfig,
    /// What the consent covers.
    scopes: &'static str,
    /// Held across a refresh, so concurrent callers wait for one exchange (single flight).
    token: Mutex<Option<CachedToken>>,
    /// The refresh token in use: starts as the configured one, replaced on rotation.
    refresh_token: StdMutex<String>,
    /// Latest rotated refresh token not yet taken by the server.
    rotated: StdMutex<Option<String>>,
    on_rotate: Option<RotationCallback>,
    /// Exchange Online allows a handful of concurrent requests per mailbox;
    /// sync and user actions share this limit.
    slots: Semaphore,
    /// Earliest instant the next request may start (pacing).
    next_slot: Mutex<Instant>,
    /// Current pacing rate in requests/second: halved on every throttle and
    /// raised slowly on success, up to the configured ceiling (AIMD), because
    /// the effective limit depends on other apps using the same mailbox.
    rate: StdMutex<f64>,
}

impl Api {
    pub(crate) fn new(cfg: GraphConfig) -> Result<Self, GraphError> {
        Self::with_scopes(cfg, SCOPES)
    }

    pub(crate) fn with_scopes(cfg: GraphConfig, scopes: &'static str) -> Result<Self, GraphError> {
        let rate = f64::from(cfg.requests_per_sec);
        Ok(Api {
            http: http_client()?,
            scopes,
            refresh_token: StdMutex::new(cfg.refresh_token.clone()),
            rotated: StdMutex::new(None),
            on_rotate: None,
            slots: Semaphore::new(cfg.concurrency()),
            next_slot: Mutex::new(Instant::now()),
            rate: StdMutex::new(rate),
            token: Mutex::new(None),
            cfg,
        })
    }

    pub(crate) fn config(&self) -> &GraphConfig {
        &self.cfg
    }

    pub(crate) fn set_rotation_callback(&mut self, f: RotationCallback) {
        self.on_rotate = Some(f);
    }

    pub(crate) fn take_rotated(&self) -> Option<String> {
        self.rotated.lock().expect("rotated lock").take()
    }

    pub(crate) fn current_refresh_token(&self) -> String {
        self.refresh_token.lock().expect("refresh lock").clone()
    }

    /// A valid access token, refreshing it when missing or about to expire.
    pub(crate) async fn access_token(&self) -> Result<String, GraphError> {
        let mut guard = self.token.lock().await;
        if let Some(t) = guard.as_ref() {
            if Instant::now() < t.refresh_at {
                return Ok(t.token.clone());
            }
        }
        let refresh = self.current_refresh_token();
        let resp = token_request(
            &self.http,
            &self.cfg.token_url,
            &self.cfg.client_id,
            &self.cfg.client_secret,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", &refresh),
                // Same scopes as the consent; Microsoft rejects a refresh that widens them.
                ("scope", self.scopes),
            ],
        )
        .await?;
        if let Some(new) = resp
            .refresh_token
            .as_deref()
            .filter(|t| !t.is_empty() && *t != refresh)
        {
            // Microsoft rotates refresh tokens: keep using the newest one and hand it
            // to the server for persistence. The old one usually keeps working until
            // it expires, but there is no guarantee, so it must be replaced.
            tracing::debug!("Microsoft rotated the refresh token");
            *self.refresh_token.lock().expect("refresh lock") = new.to_string();
            *self.rotated.lock().expect("rotated lock") = Some(new.to_string());
            if let Some(cb) = &self.on_rotate {
                cb(new);
            }
        }
        let lifetime = Duration::from_secs(resp.expires_in.unwrap_or(3600));
        let refresh_at = Instant::now() + lifetime.saturating_sub(EXPIRY_MARGIN);
        tracing::debug!(
            expires_in = lifetime.as_secs(),
            "refreshed Microsoft Graph access token"
        );
        *guard = Some(CachedToken {
            token: resp.access_token.clone(),
            refresh_at,
        });
        Ok(resp.access_token)
    }

    /// Drop the cached token if it is still `used` (another task may have refreshed already).
    async fn invalidate(&self, used: &str) {
        let mut guard = self.token.lock().await;
        if guard.as_ref().is_some_and(|t| t.token == used) {
            *guard = None;
        }
    }

    /// Absolute URL of a path under the API base (e.g. `me/mailFolders`).
    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}/{}", self.cfg.api_base.trim_end_matches('/'), path)
    }

    /// Validate a server-provided `@odata.nextLink`/`deltaLink` before sending
    /// our bearer token to it: it must point under the configured API base.
    pub(crate) fn checked_link(&self, link: &str) -> Result<String, GraphError> {
        let bad =
            || GraphError::Permanent("Graph returned a paging link outside the API base".into());
        let base = url::Url::parse(&self.cfg.api_base)
            .map_err(|e| GraphError::Permanent(format!("invalid api_base: {e}")))?;
        let l = url::Url::parse(link).map_err(|_| bad())?;
        let same_origin = l.scheme() == base.scheme()
            && l.host_str() == base.host_str()
            && l.port_or_known_default() == base.port_or_known_default();
        if !same_origin || !l.path().starts_with(base.path().trim_end_matches('/')) {
            return Err(bad());
        }
        Ok(l.to_string())
    }

    fn adjust_rate(&self, limited: bool) {
        let ceiling = f64::from(self.cfg.requests_per_sec);
        if ceiling == 0.0 {
            return;
        }
        let mut r = self.rate.lock().expect("rate lock");
        let new = if limited {
            (*r / 2.0).max(MIN_RATE)
        } else {
            (*r + 0.05).min(ceiling)
        };
        if limited && new < *r {
            tracing::info!(
                requests_per_sec = new,
                "Microsoft Graph throttling; slowing down"
            );
        }
        *r = new;
    }

    /// Wait for this request's pacing slot, reserving it.
    async fn pace(&self) {
        if self.cfg.requests_per_sec == 0 {
            return;
        }
        let rate = *self.rate.lock().expect("rate lock");
        let start = {
            let mut next = self.next_slot.lock().await;
            let now = Instant::now();
            let start = (*next).max(now);
            *next = start + Duration::from_secs_f64(1.0 / rate);
            start
        };
        tokio::time::sleep_until(start.into()).await;
    }

    /// Execute a request and return the success body: paced, limited to the
    /// configured concurrency, refreshing the token and retrying once on 401,
    /// and retrying 429/503/504 in place with backoff (honouring `Retry-After`).
    pub(crate) async fn execute(
        &self,
        method: Method,
        url: &str,
        query: &[(&str, String)],
        body: &Body,
        timeout: Duration,
        page_size: Option<u32>,
    ) -> Result<Bytes, GraphError> {
        let prefer = match page_size {
            // Events are looked up each time; their ids need not last.
            _ if self.scopes == CALENDAR_SCOPES => "outlook.timezone=\"UTC\"".to_string(),
            Some(n) => format!("{PREFER_IMMUTABLE}, odata.maxpagesize={n}"),
            None => PREFER_IMMUTABLE.to_string(),
        };
        let mut retried = false;
        let mut attempts = 0u32;
        loop {
            self.pace().await;
            let token = self.access_token().await?;
            let permit = self
                .slots
                .acquire()
                .await
                .map_err(|_| GraphError::Transient("request limiter closed".into()))?;
            let mut rb = self
                .http
                .request(method.clone(), url)
                .timeout(timeout)
                .bearer_auth(&token)
                .header("Prefer", &prefer);
            if !query.is_empty() {
                rb = rb.query(query);
            }
            rb = match body {
                // Graph's front end answers 411 to a bodiless POST without
                // an explicit length (e.g. `messages/{id}/send`).
                Body::None if method == Method::POST => rb.header(reqwest::header::CONTENT_LENGTH, "0"),
                Body::None => rb,
                Body::Json(v) => rb.json(v),
                Body::Text(t) => rb
                    .header(reqwest::header::CONTENT_TYPE, "text/plain")
                    .body(t.clone()),
            };
            let resp = rb.send().await.map_err(GraphError::broken_off)?;
            let status = resp.status();
            if status.is_success() {
                let bytes = resp.bytes().await.map_err(GraphError::broken_off)?;
                drop(permit);
                self.adjust_rate(false);
                return Ok(bytes);
            }
            let headers = resp.headers().clone();
            let text = resp.text().await.unwrap_or_default();
            drop(permit);
            if status == reqwest::StatusCode::UNAUTHORIZED && !retried {
                tracing::debug!("Graph returned 401; refreshing access token and retrying once");
                self.invalidate(&token).await;
                retried = true;
                continue;
            }
            let err = classify_api(status, &headers, &text);
            let inline = match &err {
                GraphError::RateLimited(after) => Some((*after, true)),
                // Sending is not asked for twice.
                GraphError::Lost(_) if url.ends_with("/sendMail") || url.ends_with("/send") => None,
                GraphError::Transient(_) | GraphError::Lost(_) if matches!(status.as_u16(), 502..=504) => {
                    Some((retry_after(&headers), false))
                }
                _ => None,
            };
            if let Some((after, throttled)) = inline {
                if attempts < self.cfg.rate_limit_retries
                    && after.is_none_or(|d| d <= MAX_INLINE_WAIT)
                {
                    let backoff = Duration::from_secs(1 << attempts.min(5)).min(MAX_INLINE_WAIT);
                    let jitter = Duration::from_millis(rand::random::<u64>() % 500);
                    let wait = after.unwrap_or(backoff) + jitter;
                    attempts += 1;
                    if throttled {
                        self.adjust_rate(true);
                    }
                    tracing::debug!(
                        attempt = attempts,
                        wait_ms = wait.as_millis() as u64,
                        status = status.as_u16(),
                        "Graph throttled or unavailable; retrying"
                    );
                    // Push everyone else back too: the limit is per mailbox, not per request.
                    {
                        let mut next = self.next_slot.lock().await;
                        *next = (*next).max(Instant::now() + wait);
                    }
                    tokio::time::sleep(wait).await;
                    continue;
                }
            }
            return Err(err);
        }
    }

    /// Parse a JSON success body; empty bodies (202/204) parse as `{}`.
    fn parse<T: DeserializeOwned>(bytes: &[u8], what: &str) -> Result<T, GraphError> {
        let body: &[u8] = if bytes.iter().all(u8::is_ascii_whitespace) {
            b"{}"
        } else {
            bytes
        };
        serde_json::from_slice(body).map_err(|e| {
            GraphError::Permanent(format!("unexpected Graph response for {what}: {e}"))
        })
    }

    pub(crate) async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
        page_size: Option<u32>,
    ) -> Result<T, GraphError> {
        let b = self
            .execute(
                Method::GET,
                &self.url(path),
                query,
                &Body::None,
                REQUEST_TIMEOUT,
                page_size,
            )
            .await?;
        Self::parse(&b, path)
    }

    /// Follow an `@odata.nextLink` / `@odata.deltaLink`.
    pub(crate) async fn get_link<T: DeserializeOwned>(
        &self,
        link: &str,
        page_size: Option<u32>,
    ) -> Result<T, GraphError> {
        let url = self.checked_link(link)?;
        let b = self
            .execute(
                Method::GET,
                &url,
                &[],
                &Body::None,
                REQUEST_TIMEOUT,
                page_size,
            )
            .await?;
        Self::parse(&b, "paging link")
    }

    pub(crate) async fn send_json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Body,
        timeout: Duration,
    ) -> Result<T, GraphError> {
        let b = self
            .execute(method, &self.url(path), &[], &body, timeout, None)
            .await?;
        Self::parse(&b, path)
    }

    /// One chunk of an attachment upload session. The session URL carries
    /// its own authorization, so no bearer token is sent; it must be HTTPS
    /// (or under the configured API base, for tests).
    pub(crate) async fn upload_chunk(
        &self,
        upload_url: &str,
        start: usize,
        data: &[u8],
        total: usize,
    ) -> Result<(), GraphError> {
        let url = url::Url::parse(upload_url)
            .map_err(|e| GraphError::Permanent(format!("invalid upload URL: {e}")))?;
        if url.scheme() != "https" && self.checked_link(upload_url).is_err() {
            return Err(GraphError::Permanent("upload URL is not HTTPS".into()));
        }
        let end = start + data.len() - 1;
        let resp = self
            .http
            .put(url)
            .timeout(RAW_TIMEOUT)
            .header(reqwest::header::CONTENT_RANGE, format!("bytes {start}-{end}/{total}"))
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(data.to_vec())
            .send()
            .await?;
        let status = resp.status();
        if status.is_success() {
            return Ok(());
        }
        let text = resp.text().await.unwrap_or_default();
        Err(if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            GraphError::Transient(format!("attachment upload failed: {status} {text}"))
        } else {
            GraphError::Permanent(format!("attachment upload failed: {status} {text}"))
        })
    }

    pub(crate) async fn get_bytes(&self, path: &str) -> Result<Bytes, GraphError> {
        self.execute(
            Method::GET,
            &self.url(path),
            &[],
            &Body::None,
            RAW_TIMEOUT,
            None,
        )
        .await
    }

    // ------------------------------------------------------------ endpoints

    pub(crate) async fn me(&self) -> Result<Me, GraphError> {
        self.get("me", &[("$select", "mail,userPrincipalName".into())], None)
            .await
    }

    /// Raw RFC 5322 message (`GET /me/messages/{id}/$value`).
    ///
    /// Deleted Items also holds deleted contacts and calendar entries, which
    /// the messages API lists as drafts and serves as vCard/iCalendar; those
    /// are reported as not found so sync skips them.
    pub(crate) async fn mime(&self, id: &str) -> Result<Bytes, GraphError> {
        let body = self.get_bytes(&format!("me/messages/{}/$value", seg(id)?)).await?;
        if is_vobject(&body) {
            return Err(GraphError::NotFound(format!("{id} is a contact or calendar entry, not a mail")));
        }
        Ok(body)
    }

    /// Current folder and state of one message.
    pub(crate) async fn message_state(&self, id: &str) -> Result<DeltaMessage, GraphError> {
        self.get(
            &format!("me/messages/{}", seg(id)?),
            &[("$select", MESSAGE_SELECT.into())],
            None,
        )
        .await
    }
}

/// Properties fetched for message state (delta pages and single lookups).
pub(crate) const MESSAGE_SELECT: &str =
    "id,isRead,flag,parentFolderId,internetMessageId,conversationId,isDraft,categories";

/// A vCard/iCalendar document (`BEGIN:VCARD`, `BEGIN:VCALENDAR`, …) rather
/// than a mail, which always starts with header fields.
fn is_vobject(body: &[u8]) -> bool {
    let start = body.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(body.len());
    body[start..].get(..6).is_some_and(|p| p.eq_ignore_ascii_case(b"BEGIN:"))
}

/// Percent-encode an id for use as one path segment. Graph ids are base64url
/// with `=` padding, but never let an id alter the request path.
pub(crate) fn seg(id: &str) -> Result<String, GraphError> {
    if id.is_empty() || id.chars().all(|c| c == '.') {
        return Err(GraphError::Permanent(format!("invalid Graph id {id:?}")));
    }
    let mut out = String::with_capacity(id.len());
    for b in id.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'=' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    Ok(out)
}

// ------------------------------------------------------------ response types

/// A collection page (`value` plus OData paging links).
#[derive(Debug, Deserialize)]
pub(crate) struct Page<T> {
    #[serde(default = "Vec::new")]
    pub value: Vec<T>,
    #[serde(rename = "@odata.nextLink", default)]
    pub next_link: Option<String>,
    #[serde(rename = "@odata.deltaLink", default)]
    pub delta_link: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Folder {
    pub id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub child_folder_count: Option<u64>,
    #[serde(default)]
    pub total_item_count: Option<u64>,
    /// Only returned by the beta endpoint; v1.0 resolves well-known folders by name.
    #[serde(default)]
    pub well_known_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct IdOnly {
    pub id: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FollowupFlag {
    #[serde(default)]
    pub flag_status: Option<String>,
}

impl DeltaMessage {
    /// A mail rather than a contact or calendar entry, which the messages API
    /// also lists (as drafts) when they sit in Deleted Items.
    pub(crate) fn is_mail(&self) -> bool {
        self.internet_message_id.as_deref().is_some_and(|i| !i.trim().is_empty())
    }
}

/// A message as returned by delta queries and `GET /me/messages/{id}?$select=…`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeltaMessage {
    pub id: String,
    #[serde(default)]
    pub is_read: Option<bool>,
    #[serde(default)]
    pub is_draft: Option<bool>,
    #[serde(default)]
    pub flag: Option<FollowupFlag>,
    #[serde(default)]
    pub parent_folder_id: Option<String>,
    #[serde(default)]
    pub conversation_id: Option<String>,
    /// Outlook category names.
    #[serde(default)]
    pub categories: Option<Vec<String>>,
    /// Every mail has one, drafts included (Exchange assigns it); contacts
    /// and calendar entries kept in Deleted Items do not.
    #[serde(default)]
    pub internet_message_id: Option<String>,
    /// Present (e.g. `{"reason":"deleted"}`) when the message left the folder.
    #[serde(rename = "@removed", default)]
    pub removed: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Me {
    #[serde(default)]
    pub mail: Option<String>,
    #[serde(default)]
    pub user_principal_name: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vobjects_are_not_mail() {
        assert!(is_vobject(b"BEGIN:VCARD\r\nVERSION:3.0\r\nEND:VCARD\r\n"));
        assert!(is_vobject(b"\r\nbegin:vcalendar\r\n"));
        assert!(!is_vobject(b"Subject: BEGIN:VCARD\r\n\r\nx"));
        assert!(!is_vobject(b"Received: from x\r\n"));
        assert!(!is_vobject(b""));
    }

    #[test]
    fn segment_encoding() {
        assert_eq!(seg("AAMkAGI2_-x==").unwrap(), "AAMkAGI2_-x==");
        assert_eq!(seg("a/b?c").unwrap(), "a%2Fb%3Fc");
        assert!(seg("..").is_err() && seg("").is_err());
    }

    #[test]
    fn link_checking() {
        let mut cfg = GraphConfig::new("a", "b", "c", "d");
        cfg.api_base = "https://graph.microsoft.com/v1.0".into();
        let api = Api::new(cfg).unwrap();
        assert!(api
            .checked_link(
                "https://graph.microsoft.com/v1.0/me/mailFolders('x')/messages/delta?$deltatoken=1"
            )
            .is_ok());
        assert!(api.checked_link("https://evil.example/v1.0/me").is_err());
        assert!(api
            .checked_link("http://graph.microsoft.com/v1.0/me")
            .is_err());
        assert!(api
            .checked_link("https://graph.microsoft.com/beta/me")
            .is_err());
        assert!(api.checked_link("not a url").is_err());
    }

    #[test]
    fn page_parsing() {
        let p: Page<DeltaMessage> = serde_json::from_value(serde_json::json!({
            "value": [
                {"id": "a", "isRead": true, "flag": {"flagStatus": "flagged"}, "parentFolderId": "f"},
                {"id": "b", "@removed": {"reason": "deleted"}}
            ],
            "@odata.deltaLink": "https://x/delta"
        }))
        .unwrap();
        assert_eq!(p.value.len(), 2);
        assert!(p.value[1].removed.is_some() && p.value[0].removed.is_none());
        assert_eq!(p.delta_link.as_deref(), Some("https://x/delta"));
    }
}
