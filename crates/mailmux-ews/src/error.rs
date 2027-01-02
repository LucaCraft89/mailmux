//! Crate error type and what the server's answers mean.

use std::time::Duration;

use mailmux_core::{ProviderError, FOLDER_EXISTS};
use reqwest::header::{HeaderMap, RETRY_AFTER};
use reqwest::StatusCode;

#[derive(Debug, thiserror::Error)]
pub enum EwsError {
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
    /// The message, folder or subscription is gone.
    #[error("not found: {0}")]
    NotFound(String),
    /// The server no longer knows what changed since our state.
    #[error("the server cannot tell what changed")]
    StateLost,
    /// The server does not know the version of EWS we asked for.
    #[error("the server is too old: {0}")]
    OldServer(String),
    /// An error raised by the caller's sink, passed through unchanged.
    #[error("sink: {0}")]
    Sink(ProviderError),
}

impl From<EwsError> for ProviderError {
    fn from(e: EwsError) -> Self {
        match e {
            EwsError::Auth(m) => ProviderError::Auth(m),
            EwsError::RateLimited(retry_after) => ProviderError::RateLimited { retry_after },
            EwsError::Transient(m) | EwsError::Lost(m) => ProviderError::Transient(m),
            EwsError::Permanent(m) => ProviderError::Permanent(m),
            EwsError::NotFound(m) => ProviderError::Permanent(format!("not found: {m}")),
            e @ EwsError::StateLost => ProviderError::Transient(e.to_string()),
            e @ EwsError::OldServer(_) => ProviderError::Permanent(e.to_string()),
            EwsError::Sink(p) => p,
        }
    }
}

impl EwsError {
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

impl From<reqwest::Error> for EwsError {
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
            EwsError::Permanent(format!("invalid request: {why}"))
        } else {
            EwsError::Transient(why)
        }
    }
}

/// The start of what a server wrote, to show.
fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(200).collect()
}

/// An HTTP answer that is not SOAP.
pub(crate) fn http(status: StatusCode, headers: &HeaderMap) -> EwsError {
    let text = format!("the server answered {}", status.as_u16());
    let wait = headers.get(RETRY_AFTER).and_then(|v| v.to_str().ok()?.trim().parse().ok()).map(Duration::from_secs);
    match status.as_u16() {
        401 | 403 => EwsError::Auth(text),
        404 | 405 | 410 => EwsError::Permanent(format!("{text}: there is no Exchange (EWS) at this address")),
        300..=399 => EwsError::Permanent(format!("{text}: it sends us to another address; enter that one")),
        429 | 503 => EwsError::RateLimited(wait),
        504 => EwsError::Lost(text),
        408 | 500..=599 => EwsError::Transient(text),
        _ => EwsError::Permanent(text),
    }
}

/// A `ResponseCode`, with the text and the wait the server gave.
pub(crate) fn code(code: &str, text: &str, wait: Option<Duration>) -> EwsError {
    let full = if text.is_empty() { short(code) } else { format!("{}: {}", short(code), short(text)) };
    match code {
        "ErrorItemNotFound" | "ErrorFolderNotFound" | "ErrorParentFolderNotFound" | "ErrorSyncFolderNotFound"
        | "ErrorSubscriptionNotFound" | "ErrorInvalidSubscription" | "ErrorExpiredSubscription" => EwsError::NotFound(full),
        "ErrorInvalidSyncStateData" => EwsError::StateLost,
        "ErrorInvalidServerVersion" | "ErrorIncorrectSchemaVersion" | "ErrorSchemaValidation" => EwsError::OldServer(full),
        "ErrorServerBusy" | "ErrorExceededConnectionCount" | "ErrorExceededSubscriptionCount" | "ErrorExceededFindCountLimit" => EwsError::RateLimited(wait),
        "ErrorInternalServerError" | "ErrorInternalServerTransientError" | "ErrorMailboxStoreUnavailable" | "ErrorMailboxMoveInProgress" | "ErrorConnectionFailed"
        | "ErrorTimeoutExpired" | "ErrorADUnavailable" | "ErrorBatchProcessingStopped" | "ErrorNoRespondingCASInDestinationSite" => EwsError::Transient(full),
        "ErrorFolderExists" => EwsError::Permanent(FOLDER_EXISTS.into()),
        _ => EwsError::Permanent(full),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_answers_mean() {
        let h = HeaderMap::new();
        let of = |s: u16| http(StatusCode::from_u16(s).unwrap(), &h);
        assert!(matches!(of(401), EwsError::Auth(_)));
        assert!(matches!(of(302), EwsError::Permanent(_)));
        assert!(matches!(of(503), EwsError::RateLimited(None)));
        assert!(matches!(of(502), EwsError::Transient(_)));
        let second = Some(Duration::from_secs(1));
        assert!(matches!(code("ErrorServerBusy", "", second), EwsError::RateLimited(w) if w == second));
        assert_eq!(code("ErrorFolderExists", "x", None).to_string(), FOLDER_EXISTS);
        assert_eq!(code("ErrorQuotaExceeded", "The mailbox is full.", None).to_string(), "ErrorQuotaExceeded: The mailbox is full.");
    }
}
