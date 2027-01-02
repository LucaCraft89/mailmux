//! Crate error type and what server answers mean.

use std::time::Duration;

use mailmux_core::ProviderError;
use reqwest::header::{HeaderMap, RETRY_AFTER};
use reqwest::StatusCode;
use serde_json::Value;

#[derive(Debug, thiserror::Error)]
pub enum JmapError {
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
    /// The message, or the place in the list, is gone.
    #[error("not found: {0}")]
    NotFound(String),
    /// The server no longer knows what changed since our state.
    #[error("the server cannot tell what changed")]
    StateLost,
    /// An error raised by the caller's sink, passed through unchanged.
    #[error("sink: {0}")]
    Sink(ProviderError),
}

impl From<JmapError> for ProviderError {
    fn from(e: JmapError) -> Self {
        match e {
            JmapError::Auth(m) => ProviderError::Auth(m),
            JmapError::RateLimited(retry_after) => ProviderError::RateLimited { retry_after },
            JmapError::Transient(m) | JmapError::Lost(m) => ProviderError::Transient(m),
            JmapError::Permanent(m) => ProviderError::Permanent(m),
            JmapError::NotFound(m) => ProviderError::Permanent(format!("not found: {m}")),
            e @ JmapError::StateLost => ProviderError::Transient(e.to_string()),
            JmapError::Sink(p) => p,
        }
    }
}

impl JmapError {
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

impl From<reqwest::Error> for JmapError {
    fn from(e: reqwest::Error) -> Self {
        let e = e.without_url();
        // `source` says what went wrong with TLS or DNS.
        let mut why = e.to_string();
        let mut src = std::error::Error::source(&e);
        while let Some(s) = src {
            why = format!("{why}: {s}");
            src = s.source();
        }
        if e.is_builder() {
            JmapError::Permanent(format!("invalid request: {why}"))
        } else if e.is_decode() {
            JmapError::Permanent(format!("this does not look like a JMAP server: {why}"))
        } else {
            JmapError::Transient(why)
        }
    }
}

/// The start of what a server wrote, to show.
fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(200).collect()
}

/// A failed HTTP request.
pub(crate) fn http(status: StatusCode, headers: &HeaderMap, body: &str) -> JmapError {
    let problem: Value = serde_json::from_str(body).unwrap_or_default();
    let kind = problem["type"].as_str().unwrap_or_default();
    let detail = problem["detail"].as_str().or(problem["title"].as_str()).map(short).unwrap_or_default();
    let text = format!("the server answered {}{}{detail}", status.as_u16(), if detail.is_empty() { "" } else { ": " });
    let wait = || headers.get(RETRY_AFTER).and_then(|v| v.to_str().ok()?.trim().parse().ok()).map(Duration::from_secs);
    match status.as_u16() {
        401 | 403 => JmapError::Auth(text),
        404 | 410 => JmapError::NotFound(text),
        429 => JmapError::RateLimited(wait()),
        // The limits on requests at once and on size share a type.
        400 if kind.ends_with(":limit") && problem["limit"].as_str().is_some_and(|l| l.starts_with("maxConcurrent")) => {
            JmapError::RateLimited(wait())
        }
        504 => JmapError::Lost(text),
        408 | 500..=599 => JmapError::Transient(text),
        _ => JmapError::Permanent(text),
    }
}

/// An `error` answer to one method call, or why a `/set` left one object
/// alone.
pub(crate) fn method(e: &Value) -> JmapError {
    let kind = e["type"].as_str().unwrap_or("unknown error");
    let detail = e["description"].as_str().map(short).unwrap_or_default();
    let text = format!("{}{}{detail}", short(kind), if detail.is_empty() { "" } else { ": " });
    match kind {
        "cannotCalculateChanges" => JmapError::StateLost,
        "notFound" | "anchorNotFound" | "blobNotFound" => JmapError::NotFound(text),
        "rateLimit" => JmapError::RateLimited(None),
        "serverUnavailable" | "serverFail" | "serverPartialFail" | "stateMismatch" => JmapError::Transient(text),
        _ => JmapError::Permanent(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_answers_mean() {
        let h = HeaderMap::new();
        let of = |s: u16, b: &str| http(StatusCode::from_u16(s).unwrap(), &h, b);
        assert!(matches!(of(401, ""), JmapError::Auth(_)));
        assert!(matches!(of(429, ""), JmapError::RateLimited(None)));
        assert!(matches!(of(503, "<html>"), JmapError::Transient(_)));
        let limit = |l: &str| json!({ "type": "urn:ietf:params:jmap:error:limit", "limit": l }).to_string();
        assert!(matches!(of(400, &limit("maxConcurrentRequests")), JmapError::RateLimited(_)));
        assert!(matches!(of(400, &limit("maxSizeRequest")), JmapError::Permanent(_)));
        assert!(matches!(method(&json!({ "type": "cannotCalculateChanges" })), JmapError::StateLost));
        assert_eq!(method(&json!({ "type": "tooLarge", "description": "50 MB" })).to_string(), "tooLarge: 50 MB");
    }
}
