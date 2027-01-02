//! Thin Gmail REST client: access-token cache, request execution with one
//! 401-driven refresh, and the few response types the provider needs.

use std::time::{Duration, Instant};

use base64::Engine;
use reqwest::{Client, Method, RequestBuilder};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use tokio::sync::Mutex;

use crate::config::GmailConfig;
use crate::error::{classify_api, classify_token, GmailError};

/// Default per-request timeout.
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Raw messages can be tens of MB once base64-encoded.
pub(crate) const RAW_TIMEOUT: Duration = Duration::from_secs(120);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Refresh the access token this long before Google says it expires.
const EXPIRY_MARGIN: Duration = Duration::from_secs(60);
/// Longest rate-limit wait handled inside a request; longer ones go to the sync engine.
const MAX_INLINE_WAIT: Duration = Duration::from_secs(32);
/// Pacing never drops below this many quota units per second.
const MIN_RATE: f64 = 15.0;
/// So much may be spent at once after a pause: with the steady rate it stays
/// within what Google allows in a minute.
const BURST: f64 = 500.0;
/// Requests on their way are refused together: that counts as once.
const CUT_EVERY: Duration = Duration::from_secs(10);

pub(crate) fn http_client() -> Result<Client, GmailError> {
    Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(RAW_TIMEOUT)
        .user_agent(concat!("mailmux/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| GmailError::Permanent(format!("cannot build HTTP client: {e}")))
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

/// POST a form to the token endpoint and classify failures.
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
) -> Result<TokenResponse, GmailError> {
    use base64::Engine as _;
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    let basic = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", enc(client_id), enc(client_secret)));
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
        .map_err(|e| GmailError::Permanent(format!("invalid token response: {e}")))
}

struct CachedToken {
    token: String,
    refresh_at: Instant,
}

pub(crate) struct Api {
    http: Client,
    cfg: GmailConfig,
    /// Held across a refresh, so concurrent callers wait for one exchange (single flight).
    token: Mutex<Option<CachedToken>>,
    /// Earliest instant the next request may start (quota pacing).
    next_slot: Mutex<Instant>,
    /// Current pacing rate in units/second: halved on every rate limit and
    /// raised slowly on success, up to the configured ceiling (AIMD), because
    /// the real per-minute quota of a Google project is not discoverable.
    rate: std::sync::Mutex<Rate>,
}

struct Rate {
    now: f64,
    cut: Option<Instant>,
}

/// Approximate Gmail quota cost of a call, per Google's published table.
/// Messages cost by what is asked for: see [`Api::message`].
fn quota_cost(method: &Method, path: &str, query: &[(&str, String)]) -> u32 {
    let p = path.split('?').next().unwrap_or(path);
    match (method.as_str(), p) {
        ("GET", _) if p.starts_with("messages/") => {
            if query.iter().any(|(k, v)| *k == "format" && v == "minimal") { 20 } else { 60 }
        }
        ("POST", _) if p.ends_with("/trash") => 20,
        (_, "settings/sendAs") => 1,
        (_, "profile") | (_, "labels") => 1,
        ("GET", "history") => 2,
        ("POST", "messages/send") => 100,
        ("POST", "messages/batchModify") => 50,
        ("GET", _) if p.starts_with("labels/") => 1,
        _ => 5,
    }
}

impl Api {
    pub(crate) fn new(cfg: GmailConfig) -> Result<Self, GmailError> {
        let rate = f64::from(cfg.quota_units_per_sec);
        Ok(Api {
            http: http_client()?,
            cfg,
            token: Mutex::new(None),
            next_slot: Mutex::new(Instant::now()),
            rate: std::sync::Mutex::new(Rate { now: rate, cut: None }),
        })
    }

    pub(crate) fn config(&self) -> &GmailConfig {
        &self.cfg
    }

    /// A valid access token, refreshing it when missing or about to expire.
    pub(crate) async fn access_token(&self) -> Result<String, GmailError> {
        let mut guard = self.token.lock().await;
        if let Some(t) = guard.as_ref() {
            if Instant::now() < t.refresh_at {
                return Ok(t.token.clone());
            }
        }
        let resp = token_request(
            &self.http,
            &self.cfg.token_url,
            &self.cfg.client_id,
            &self.cfg.client_secret,
            &[
                ("refresh_token", &self.cfg.refresh_token),
                ("grant_type", "refresh_token"),
            ],
        )
        .await?;
        let lifetime = Duration::from_secs(resp.expires_in.unwrap_or(3600));
        let refresh_at = Instant::now() + lifetime.saturating_sub(EXPIRY_MARGIN);
        tracing::debug!(
            expires_in = lifetime.as_secs(),
            "refreshed Gmail access token"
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

    fn url(&self, path: &str) -> String {
        format!(
            "{}/gmail/v1/users/me/{}",
            self.cfg.api_base.trim_end_matches('/'),
            path
        )
    }

    fn adjust_rate(&self, limited: bool) {
        let ceiling = f64::from(self.cfg.quota_units_per_sec);
        if ceiling == 0.0 {
            return;
        }
        let mut r = self.rate.lock().expect("rate lock");
        if !limited {
            r.now = (r.now + 0.5).min(ceiling);
        } else if r.cut.is_none_or(|t| t.elapsed() >= CUT_EVERY) {
            r.now = (r.now / 2.0).max(MIN_RATE.min(ceiling));
            r.cut = Some(Instant::now());
            tracing::info!(units_per_sec = r.now, "Gmail quota hit; slowing down");
        }
    }

    /// Wait until `cost` quota units may be spent, reserving them.
    async fn pace(&self, cost: u32) {
        if self.cfg.quota_units_per_sec > 0 {
            let start = self.reserve(cost).await;
            tokio::time::sleep_until(start.into()).await;
        }
    }

    /// When a request of that cost may start.
    async fn reserve(&self, cost: u32) -> Instant {
        let rate = self.rate.lock().expect("rate lock").now;
        let saved = Duration::from_secs_f64(BURST / f64::from(self.cfg.quota_units_per_sec));
        let mut next = self.next_slot.lock().await;
        let now = Instant::now();
        // Behind the clock by what is saved up.
        let slot = now.checked_sub(saved).map_or(*next, |early| (*next).max(early));
        *next = slot + Duration::from_secs_f64(f64::from(cost) / rate);
        slot.max(now)
    }

    /// Execute a request built by `build`: paced by quota cost, refreshing the
    /// token and retrying once on 401, and retrying rate limits with backoff.
    pub(crate) async fn execute(
        &self,
        cost: u32,
        build: impl Fn(&Client) -> RequestBuilder,
    ) -> Result<reqwest::Response, GmailError> {
        let mut retried = false;
        let mut limited = 0u32;
        loop {
            self.pace(cost).await;
            let token = self.access_token().await?;
            let resp = build(&self.http).bearer_auth(&token).send().await.map_err(GmailError::broken_off)?;
            let status = resp.status();
            if status.is_success() {
                self.adjust_rate(false);
                return Ok(resp);
            }
            if status == reqwest::StatusCode::UNAUTHORIZED && !retried {
                tracing::debug!("Gmail returned 401; refreshing access token and retrying once");
                self.invalidate(&token).await;
                retried = true;
                continue;
            }
            let headers = resp.headers().clone();
            let body = resp.text().await.unwrap_or_default();
            match classify_api(status, &headers, &body) {
                GmailError::RateLimited(after)
                    if limited < self.cfg.rate_limit_retries
                        && after.is_none_or(|d| d <= MAX_INLINE_WAIT) =>
                {
                    let backoff = Duration::from_secs(1 << limited.min(5)).min(MAX_INLINE_WAIT);
                    let jitter = Duration::from_millis(rand::random::<u64>() % 500);
                    let wait = after.unwrap_or(backoff) + jitter;
                    limited += 1;
                    self.adjust_rate(true);
                    tracing::debug!(attempt = limited, wait_ms = wait.as_millis() as u64, status = status.as_u16(), body = %body.chars().take(300).collect::<String>(), "Gmail rate limit; retrying");
                    // Push everyone else back too: the quota is per user, not per request.
                    {
                        let mut next = self.next_slot.lock().await;
                        *next = (*next).max(Instant::now() + wait);
                    }
                    continue;
                }
                e => return Err(e),
            }
        }
    }

    pub(crate) async fn json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&serde_json::Value>,
        timeout: Duration,
    ) -> Result<T, GmailError> {
        let url = self.url(path);
        let resp = self
            .execute(quota_cost(&method, path, query), |c| {
                let mut rb = c
                    .request(method.clone(), &url)
                    .query(query)
                    .timeout(timeout);
                if let Some(b) = body {
                    rb = rb.json(b);
                }
                rb
            })
            .await?;
        let text = resp.text().await.map_err(GmailError::broken_off)?;
        if text.trim().is_empty() {
            return serde_json::from_str("{}")
                .map_err(|e| GmailError::Permanent(format!("empty response: {e}")));
        }
        serde_json::from_str(&text).map_err(|e| {
            GmailError::Permanent(format!("unexpected Gmail response for {path}: {e}"))
        })
    }

    pub(crate) async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T, GmailError> {
        self.json(Method::GET, path, query, None, REQUEST_TIMEOUT)
            .await
    }

    pub(crate) async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<T, GmailError> {
        self.json(Method::POST, path, &[], Some(body), REQUEST_TIMEOUT)
            .await
    }

    // ------------------------------------------------------------ endpoints

    pub(crate) async fn profile(&self) -> Result<Profile, GmailError> {
        self.get("profile", &[]).await
    }

    pub(crate) async fn labels(&self) -> Result<Vec<Label>, GmailError> {
        let r: LabelList = self.get("labels", &[]).await?;
        Ok(r.labels)
    }

    pub(crate) async fn list_messages(
        &self,
        page_token: Option<&str>,
        max: u32,
    ) -> Result<MessageList, GmailError> {
        let mut q = vec![
            ("maxResults", max.min(self.cfg.page_size()).to_string()),
            ("includeSpamTrash", self.cfg.include_spam_trash.to_string()),
        ];
        if let Some(t) = page_token {
            q.push(("pageToken", t.to_string()));
        }
        self.get("messages", &q).await
    }

    /// `format` is `raw` or `minimal`. 404 surfaces as [`GmailError::NotFound`].
    pub(crate) async fn message(&self, id: &str, format: &str) -> Result<Message, GmailError> {
        let timeout = if format == "raw" {
            RAW_TIMEOUT
        } else {
            REQUEST_TIMEOUT
        };
        self.json(
            Method::GET,
            &format!("messages/{id}"),
            &[("format", format.to_string())],
            None,
            timeout,
        )
        .await
    }

    pub(crate) async fn history(
        &self,
        start: &str,
        page_token: Option<&str>,
    ) -> Result<HistoryList, GmailError> {
        let mut q = vec![
            ("startHistoryId", start.to_string()),
            ("maxResults", self.cfg.page_size().to_string()),
            ("historyTypes", "messageAdded".to_string()),
            ("historyTypes", "messageDeleted".to_string()),
            ("historyTypes", "labelAdded".to_string()),
            ("historyTypes", "labelRemoved".to_string()),
        ];
        if let Some(t) = page_token {
            q.push(("pageToken", t.to_string()));
        }
        self.get("history", &q).await
    }
}

/// Gmail returns base64url, sometimes padded; accept either and the standard alphabet too.
pub(crate) fn decode_b64url(s: &str) -> Result<Vec<u8>, GmailError> {
    let cleaned: String = s
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && *c != '=')
        .map(|c| match c {
            '+' => '-',
            '/' => '_',
            c => c,
        })
        .collect();
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(cleaned)
        .map_err(|e| GmailError::Permanent(format!("invalid base64url payload: {e}")))
}

pub(crate) fn encode_b64url(b: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

// ------------------------------------------------------------ response types

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Profile {
    #[serde(default)]
    pub email_address: Option<String>,
    pub history_id: String,
    #[serde(default)]
    pub messages_total: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct LabelList {
    #[serde(default)]
    pub labels: Vec<Label>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Label {
    pub id: String,
    pub name: String,
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MessageList {
    #[serde(default)]
    pub messages: Vec<MessageId>,
    #[serde(default)]
    pub next_page_token: Option<String>,
    #[serde(default)]
    pub result_size_estimate: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MessageId {
    pub id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Message {
    pub id: String,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub label_ids: Vec<String>,
    #[serde(default)]
    pub raw: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HistoryList {
    #[serde(default)]
    pub history: Vec<History>,
    #[serde(default)]
    pub next_page_token: Option<String>,
    #[serde(default)]
    pub history_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct History {
    pub id: String,
    #[serde(default)]
    pub messages_added: Vec<HistoryMessage>,
    #[serde(default)]
    pub messages_deleted: Vec<HistoryMessage>,
    #[serde(default)]
    pub labels_added: Vec<HistoryMessage>,
    #[serde(default)]
    pub labels_removed: Vec<HistoryMessage>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct HistoryMessage {
    pub message: MessageId,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn paced_within_a_minutes_quota() {
        let api = Api::new(GmailConfig::new("a@gmail.com", "c", "s", "r")).unwrap();
        // Nothing saved up beyond the burst, however long nobody asked.
        *api.next_slot.lock().await = Instant::now() - Duration::from_secs(600);
        let (from, mut spent) = (Instant::now(), 0);
        while api.reserve(60).await < from + Duration::from_secs(60) {
            spent += 60;
        }
        assert!((5000..=6000).contains(&spent), "{spent}");
    }

    #[test]
    fn refusals_at_once_count_once() {
        let api = Api::new(GmailConfig::new("a@gmail.com", "c", "s", "r")).unwrap();
        (0..8).for_each(|_| api.adjust_rate(true));
        assert_eq!(api.rate.lock().unwrap().now, 45.0);
        assert_eq!(quota_cost(&Method::GET, "messages/1", &[("format", "raw".into())]), 60);
        assert_eq!(quota_cost(&Method::GET, "messages/1", &[("format", "minimal".into())]), 20);
        assert_eq!(quota_cost(&Method::GET, "messages", &[]), 5);
    }

    #[test]
    fn b64url_roundtrip_and_tolerance() {
        let data = b"Subject: hi\r\n\r\n\xff\xfe?>";
        let enc = encode_b64url(data);
        assert!(!enc.contains('=') && !enc.contains('+') && !enc.contains('/'));
        assert_eq!(decode_b64url(&enc).unwrap(), data);
        let std = base64::engine::general_purpose::STANDARD.encode(data);
        assert_eq!(decode_b64url(&std).unwrap(), data);
        let padded = base64::engine::general_purpose::URL_SAFE.encode(b"ab");
        assert_eq!(decode_b64url(&padded).unwrap(), b"ab");
    }
}
