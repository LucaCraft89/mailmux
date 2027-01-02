//! Crate error type, HTTP response classification and mapping onto [`ProviderError`].

use std::time::Duration;

use mailmux_core::ProviderError;
use reqwest::header::{HeaderMap, RETRY_AFTER};
use reqwest::StatusCode;

/// Shown with every refresh-token rejection: the most common cause in practice.
pub const TESTING_APP_HINT: &str = "Re-authenticate the account. If this happens about every 7 days, the Google Cloud \
     OAuth app is still in \"Testing\" publishing status, which expires refresh tokens after 7 days: publish it to \
     \"In production\" (unverified is fine for your own accounts).";

#[derive(Debug, thiserror::Error)]
pub enum GmailError {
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
    /// HTTP 404: message gone, or history id too old.
    #[error("not found: {0}")]
    NotFound(String),
    /// An error raised by the caller's sink, passed through unchanged.
    #[error("sink: {0}")]
    Sink(ProviderError),
}

impl From<GmailError> for ProviderError {
    fn from(e: GmailError) -> Self {
        match e {
            GmailError::Auth(m) => ProviderError::Auth(m),
            GmailError::RateLimited(retry_after) => ProviderError::RateLimited { retry_after },
            GmailError::Transient(m) | GmailError::Lost(m) => ProviderError::Transient(m),
            GmailError::Permanent(m) => ProviderError::Permanent(m),
            GmailError::NotFound(m) => ProviderError::Permanent(format!("not found: {m}")),
            GmailError::Sink(p) => p,
        }
    }
}

impl GmailError {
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

impl From<reqwest::Error> for GmailError {
    fn from(e: reqwest::Error) -> Self {
        // Never include the URL: query strings can carry page tokens, and the
        // token endpoint body is form data, but be conservative anyway.
        let e = e.without_url();
        if e.is_timeout() {
            GmailError::Transient(format!("request timed out: {e}"))
        } else if e.is_connect() {
            GmailError::Transient(format!("connection failed: {e}"))
        } else if e.is_builder() {
            GmailError::Permanent(format!("invalid request: {e}"))
        } else if e.is_decode() {
            GmailError::Permanent(format!("unexpected response: {e}"))
        } else {
            GmailError::Transient(format!("http error: {e}"))
        }
    }
}

/// Parse `Retry-After` (delta-seconds; HTTP-date is not used by Google APIs).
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

/// Classify a non-success Gmail API response.
pub(crate) fn classify_api(status: StatusCode, headers: &HeaderMap, body: &str) -> GmailError {
    let parsed: Option<serde_json::Value> = serde_json::from_str(body).ok();
    let err = parsed.as_ref().and_then(|v| v.get("error"));
    let message = err
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| body.chars().take(200).collect());
    let reasons: Vec<String> = err
        .and_then(|e| e.get("errors"))
        .and_then(|e| e.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.get("reason")?.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let details = err.map(|e| e.to_string()).unwrap_or_default();
    let has = |r: &str| reasons.iter().any(|x| x == r);
    let text = format!("Gmail API {}: {message}", status.as_u16());

    match status.as_u16() {
        429 => GmailError::RateLimited(retry_after(headers)),
        403 if has("rateLimitExceeded")
            || has("userRateLimitExceeded")
            || has("dailyLimitExceeded")
            || has("quotaExceeded")
            || has("concurrentLimitExceeded") =>
        {
            GmailError::RateLimited(retry_after(headers))
        }
        // Token lacks the gmail.modify scope (user unticked it on the consent screen):
        // only a new consent fixes this, so treat it as needing re-authentication.
        403 if has("insufficientPermissions")
            || details.contains("ACCESS_TOKEN_SCOPE_INSUFFICIENT") =>
        {
            GmailError::Auth(format!(
                "{text}. Re-authenticate and grant Gmail access on the consent screen."
            ))
        }
        401 => GmailError::Auth(format!("{text}. {TESTING_APP_HINT}")),
        404 => GmailError::NotFound(text),
        408 => GmailError::Transient(text),
        504 => GmailError::Lost(text),
        500..=599 => GmailError::Transient(text),
        _ => GmailError::Permanent(text),
    }
}

/// Classify a non-success OAuth token endpoint response (RFC 6749 §5.2 error body).
pub(crate) fn classify_token(status: StatusCode, headers: &HeaderMap, body: &str) -> GmailError {
    let v: Option<serde_json::Value> = serde_json::from_str(body).ok();
    let code = v
        .as_ref()
        .and_then(|v| v.get("error"))
        .and_then(|e| e.as_str())
        .unwrap_or("");
    let desc = v
        .as_ref()
        .and_then(|v| v.get("error_description"))
        .and_then(|e| e.as_str())
        .unwrap_or("");
    match (status.as_u16(), code) {
        (_, "invalid_grant") | (_, "unauthorized_client") | (_, "invalid_client") => {
            GmailError::Auth(format!(
                "Google rejected the OAuth credentials ({code}{}{desc}). {TESTING_APP_HINT}",
                if desc.is_empty() { "" } else { ": " }
            ))
        }
        (429, _) => GmailError::RateLimited(retry_after(headers)),
        (500..=599, _) => {
            GmailError::Transient(format!("token endpoint {}: {code} {desc}", status.as_u16()))
        }
        _ => GmailError::Permanent(format!("token endpoint {}: {code} {desc}", status.as_u16())),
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
        let rl = r#"{"error":{"code":403,"message":"slow","errors":[{"reason":"userRateLimitExceeded"}]}}"#;
        assert!(matches!(
            classify_api(StatusCode::FORBIDDEN, &h(Some("7")), rl),
            GmailError::RateLimited(Some(d)) if d == Duration::from_secs(7)
        ));
        let forbidden =
            r#"{"error":{"code":403,"message":"nope","errors":[{"reason":"forbidden"}]}}"#;
        assert!(matches!(
            classify_api(StatusCode::FORBIDDEN, &h(None), forbidden),
            GmailError::Permanent(_)
        ));
        let scope = r#"{"error":{"code":403,"message":"x","errors":[{"reason":"insufficientPermissions"}]}}"#;
        assert!(matches!(
            classify_api(StatusCode::FORBIDDEN, &h(None), scope),
            GmailError::Auth(_)
        ));
        assert!(matches!(
            classify_api(StatusCode::TOO_MANY_REQUESTS, &h(None), ""),
            GmailError::RateLimited(None)
        ));
        assert!(matches!(
            classify_api(StatusCode::BAD_GATEWAY, &h(None), "<html>"),
            GmailError::Transient(_)
        ));
        assert!(matches!(
            classify_api(StatusCode::NOT_FOUND, &h(None), "{}"),
            GmailError::NotFound(_)
        ));
        assert!(matches!(
            classify_api(StatusCode::BAD_REQUEST, &h(None), "{}"),
            GmailError::Permanent(_)
        ));
    }

    #[test]
    fn token_classification() {
        let e = classify_token(
            StatusCode::BAD_REQUEST,
            &h(None),
            r#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#,
        );
        let GmailError::Auth(m) = e else {
            panic!("{e:?}")
        };
        assert!(
            m.contains("7 days") && m.contains("expired or revoked"),
            "{m}"
        );
        assert!(matches!(
            classify_token(StatusCode::SERVICE_UNAVAILABLE, &h(None), ""),
            GmailError::Transient(_)
        ));
        assert!(matches!(
            classify_token(
                StatusCode::BAD_REQUEST,
                &h(None),
                r#"{"error":"invalid_request"}"#
            ),
            GmailError::Permanent(_)
        ));
    }
}
