//! Crate error type, HTTP response classification and mapping onto [`ProviderError`].

use std::time::Duration;

use mailmux_core::{ProviderError, FOLDER_EXISTS};
use reqwest::header::{HeaderMap, RETRY_AFTER};
use reqwest::StatusCode;

/// Shown with refresh-token rejections: the usual causes, and the one that is a setup mistake.
pub const REFRESH_HINT: &str = "Re-authenticate the account. Microsoft revokes refresh tokens after 90 days without \
     use, when the password changes, or when consent is withdrawn. If it happens about every 24 hours, the redirect \
     URI is registered under the \"Single-page application\" platform (whose refresh tokens last 24 hours): register \
     it under the \"Web\" platform instead.";

/// Shown when the client credentials themselves are rejected.
pub const CLIENT_HINT: &str = "Check the application (client) id and secret in the admin settings. Entra ID client \
     secrets expire (at most 24 months after creation): create a new secret under Certificates & secrets.";

#[derive(Debug, thiserror::Error)]
pub enum GraphError {
    #[error("authentication failed: {0}")]
    Auth(String),
    #[error("rate limited")]
    RateLimited(Option<Duration>),
    #[error("{0}")]
    Transient(String),
    /// The request went out, but no answer came: it may have been done.
    #[error("{0}")]
    Lost(String),
    #[error("{0}")]
    Permanent(String),
    /// HTTP 404: message or folder gone.
    #[error("not found: {0}")]
    NotFound(String),
    /// The delta sync state is no longer valid (410 Gone, `syncStateNotFound`):
    /// restart that folder's delta from scratch.
    #[error("sync state expired: {0}")]
    SyncStateGone(String),
    /// An error raised by the caller's sink, passed through unchanged.
    #[error("sink: {0}")]
    Sink(ProviderError),
}

impl From<GraphError> for ProviderError {
    fn from(e: GraphError) -> Self {
        match e {
            GraphError::Auth(m) => ProviderError::Auth(m),
            GraphError::RateLimited(retry_after) => ProviderError::RateLimited { retry_after },
            GraphError::Transient(m) | GraphError::Lost(m) => ProviderError::Transient(m),
            GraphError::Permanent(m) => ProviderError::Permanent(m),
            GraphError::NotFound(m) => ProviderError::Permanent(format!("not found: {m}")),
            // Only escapes when a freshly started delta is rejected again.
            GraphError::SyncStateGone(m) => {
                ProviderError::Transient(format!("delta state rejected: {m}"))
            }
            GraphError::Sink(p) => p,
        }
    }
}

impl GraphError {
    /// What broke off an API request.
    pub(crate) fn broken_off(e: reqwest::Error) -> Self {
        let sent = !e.is_connect() && !e.is_builder();
        match Self::from(e) {
            Self::Transient(m) if sent => Self::Lost(m),
            e => e,
        }
    }

    /// Of the request that sends a message: trying it again could make it
    /// arrive twice.
    pub(crate) fn of_sending(self) -> ProviderError {
        match self {
            Self::Lost(m) => ProviderError::Unsure(m),
            e => e.into(),
        }
    }
}

impl From<reqwest::Error> for GraphError {
    fn from(e: reqwest::Error) -> Self {
        // Never include the URL: delta and next links carry sync tokens.
        let e = e.without_url();
        if e.is_timeout() {
            GraphError::Transient(format!("request timed out: {e}"))
        } else if e.is_connect() {
            GraphError::Transient(format!("connection failed: {e}"))
        } else if e.is_builder() {
            GraphError::Permanent(format!("invalid request: {e}"))
        } else if e.is_decode() {
            GraphError::Permanent(format!("unexpected response: {e}"))
        } else {
            GraphError::Transient(format!("http error: {e}"))
        }
    }
}

/// Parse `Retry-After` as delta-seconds (what Graph sends).
pub(crate) fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    headers
        .get(RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
}

/// `(code, message)` of a Graph error body: `{"error":{"code":"…","message":"…"}}`.
fn graph_error_parts(body: &str) -> (String, String) {
    let parsed: Option<serde_json::Value> = serde_json::from_str(body).ok();
    let err = parsed.as_ref().and_then(|v| v.get("error"));
    let code = err
        .and_then(|e| e.get("code"))
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .to_string();
    let message = err
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| body.chars().take(200).collect());
    (code, message)
}

/// Classify a non-success Graph API response.
pub(crate) fn classify_api(status: StatusCode, headers: &HeaderMap, body: &str) -> GraphError {
    let (code, message) = graph_error_parts(body);
    let lc = code.to_ascii_lowercase();
    let text = if code.is_empty() {
        format!("Microsoft Graph {}: {message}", status.as_u16())
    } else {
        format!("Microsoft Graph {} {code}: {message}", status.as_u16())
    };
    // Delta tokens expire or get invalidated server-side; Graph reports it as
    // 410 Gone, and some Exchange paths as 400 with one of these codes.
    let sync_state = matches!(
        lc.as_str(),
        "syncstatenotfound" | "syncstateinvalid" | "resyncrequired" | "errorinvalidsyncstatedata"
    );

    if lc == "errorfolderexists" {
        return GraphError::Permanent(format!("{FOLDER_EXISTS}: {text}"));
    }
    match status.as_u16() {
        410 => GraphError::SyncStateGone(text),
        400 | 404 if sync_state => GraphError::SyncStateGone(text),
        429 => GraphError::RateLimited(retry_after(headers)),
        504 => GraphError::Lost(text),
        // 503 with Retry-After is throttling in disguise; without it, a hiccup.
        503 if retry_after(headers).is_some() => GraphError::RateLimited(retry_after(headers)),
        401 => GraphError::Auth(format!(
            "{text}. The access token was rejected; re-authenticate the account."
        )),
        // Missing Mail.ReadWrite / Mail.Send consent, or blocked by tenant policy.
        403 if lc.contains("accessdenied") || lc == "authorization_requestdenied" => {
            GraphError::Auth(format!(
                "{text}. Re-authenticate and grant mail access on the consent screen (a tenant admin may need to approve the app)."
            ))
        }
        404 if lc == "mailboxnotenabledforrestapi" || lc == "mailboxnotsupportedforrestapi" => {
            GraphError::Permanent(format!(
                "{text}. This mailbox is not hosted in Exchange Online (on-premises or inactive), so Microsoft Graph cannot reach it; add it over IMAP instead."
            ))
        }
        404 => GraphError::NotFound(text),
        413 => GraphError::Permanent(format!(
            "{text}. Microsoft Graph limits a request to about 4 MB, so this message is too large to send through it."
        )),
        408 => GraphError::Transient(text),
        500..=599 => GraphError::Transient(text),
        _ => GraphError::Permanent(text),
    }
}

/// Classify a non-success token endpoint response (RFC 6749 §5.2 error body).
/// Entra ID puts an `AADSTS…` code and explanation in `error_description`.
pub(crate) fn classify_token(status: StatusCode, headers: &HeaderMap, body: &str) -> GraphError {
    let v: Option<serde_json::Value> = serde_json::from_str(body).ok();
    let code = v
        .as_ref()
        .and_then(|v| v.get("error"))
        .and_then(|e| e.as_str())
        .unwrap_or("");
    // The description is long and multi-line (trace ids, timestamps): keep its first line.
    let desc = v
        .as_ref()
        .and_then(|v| v.get("error_description"))
        .and_then(|e| e.as_str())
        .and_then(|d| d.lines().next())
        .unwrap_or("");
    let detail = if desc.is_empty() {
        code.to_string()
    } else {
        format!("{code}: {desc}")
    };
    match (status.as_u16(), code) {
        (_, "invalid_grant") | (_, "interaction_required") | (_, "consent_required") => {
            GraphError::Auth(format!(
                "Microsoft rejected the refresh token ({detail}). {REFRESH_HINT}"
            ))
        }
        (_, "invalid_client") | (_, "unauthorized_client") => GraphError::Auth(format!(
            "Microsoft rejected the OAuth client ({detail}). {CLIENT_HINT}"
        )),
        (429, _) => GraphError::RateLimited(retry_after(headers)),
        (500..=599, _) => {
            GraphError::Transient(format!("token endpoint {}: {detail}", status.as_u16()))
        }
        _ => GraphError::Permanent(format!("token endpoint {}: {detail}", status.as_u16())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(retry: Option<&str>) -> HeaderMap {
        let mut m = HeaderMap::new();
        if let Some(r) = retry {
            m.insert(RETRY_AFTER, r.parse().unwrap());
        }
        m
    }

    #[test]
    fn api_classification() {
        let throttled = r#"{"error":{"code":"ApplicationThrottled","message":"slow down"}}"#;
        assert!(matches!(
            classify_api(StatusCode::TOO_MANY_REQUESTS, &h(Some("7")), throttled),
            GraphError::RateLimited(Some(d)) if d == Duration::from_secs(7)
        ));
        assert!(matches!(
            classify_api(StatusCode::SERVICE_UNAVAILABLE, &h(Some("3")), ""),
            GraphError::RateLimited(Some(_))
        ));
        assert!(matches!(
            classify_api(StatusCode::SERVICE_UNAVAILABLE, &h(None), ""),
            GraphError::Transient(_)
        ));
        assert!(matches!(
            classify_api(StatusCode::GATEWAY_TIMEOUT, &h(None), "<html>"),
            GraphError::Lost(_)
        ));
        assert!(matches!(
            classify_api(
                StatusCode::GONE,
                &h(None),
                r#"{"error":{"code":"SyncStateNotFound","message":"x"}}"#
            ),
            GraphError::SyncStateGone(_)
        ));
        assert!(matches!(
            classify_api(
                StatusCode::BAD_REQUEST,
                &h(None),
                r#"{"error":{"code":"syncStateNotFound","message":"x"}}"#
            ),
            GraphError::SyncStateGone(_)
        ));
        assert!(matches!(
            classify_api(
                StatusCode::NOT_FOUND,
                &h(None),
                r#"{"error":{"code":"ErrorItemNotFound","message":"x"}}"#
            ),
            GraphError::NotFound(_)
        ));
        assert!(matches!(
            classify_api(StatusCode::NOT_FOUND, &h(None), r#"{"error":{"code":"MailboxNotEnabledForRESTAPI","message":"x"}}"#),
            GraphError::Permanent(m) if m.contains("IMAP")
        ));
        assert!(matches!(
            classify_api(
                StatusCode::FORBIDDEN,
                &h(None),
                r#"{"error":{"code":"ErrorAccessDenied","message":"x"}}"#
            ),
            GraphError::Auth(_)
        ));
        assert!(matches!(
            classify_api(
                StatusCode::FORBIDDEN,
                &h(None),
                r#"{"error":{"code":"ErrorQuotaExceeded","message":"x"}}"#
            ),
            GraphError::Permanent(_)
        ));
        assert!(matches!(
            classify_api(StatusCode::UNAUTHORIZED, &h(None), ""),
            GraphError::Auth(_)
        ));
        assert!(matches!(
            classify_api(
                StatusCode::BAD_REQUEST,
                &h(None),
                r#"{"error":{"code":"ErrorInvalidIdMalformed","message":"x"}}"#
            ),
            GraphError::Permanent(_)
        ));
    }

    #[test]
    fn token_classification() {
        let e = classify_token(
            StatusCode::BAD_REQUEST,
            &h(None),
            r#"{"error":"invalid_grant","error_description":"AADSTS700082: The refresh token has expired due to inactivity.\r\nTrace ID: abc"}"#,
        );
        let GraphError::Auth(m) = e else {
            panic!("{e:?}")
        };
        assert!(
            m.contains("AADSTS700082") && m.contains("90 days") && !m.contains("Trace ID"),
            "{m}"
        );
        let e = classify_token(
            StatusCode::UNAUTHORIZED,
            &h(None),
            r#"{"error":"invalid_client","error_description":"AADSTS7000215: Invalid client secret provided."}"#,
        );
        assert!(matches!(e, GraphError::Auth(m) if m.contains("secret")));
        assert!(matches!(
            classify_token(StatusCode::SERVICE_UNAVAILABLE, &h(None), ""),
            GraphError::Transient(_)
        ));
        assert!(matches!(
            classify_token(
                StatusCode::BAD_REQUEST,
                &h(None),
                r#"{"error":"invalid_request"}"#
            ),
            GraphError::Permanent(_)
        ));
    }
}
