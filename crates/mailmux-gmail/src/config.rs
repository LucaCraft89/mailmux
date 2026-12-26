//! Account configuration for the Gmail API provider.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Production Gmail API base URL.
pub const DEFAULT_API_BASE: &str = "https://gmail.googleapis.com";
/// Production Google OAuth 2.0 token endpoint.
pub const DEFAULT_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

/// Configuration of one Gmail account. `Debug` redacts the client secret and refresh token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GmailConfig {
    /// The account's address (informational; the API always addresses `users/me`).
    pub email: String,
    /// OAuth client id of the admin's own Google Cloud app.
    pub client_id: String,
    pub client_secret: String,
    /// Long-lived refresh token obtained through [`crate::oauth`].
    pub refresh_token: String,
    /// Also mirror messages labelled SPAM or TRASH. On by default: trash, spam and their undo need
    /// the copies to stay visible.
    #[serde(default = "default_true")]
    pub include_spam_trash: bool,
    /// Gmail API base URL; overridable so tests can point at a mock server.
    #[serde(default = "default_api_base")]
    pub api_base: String,
    /// OAuth token endpoint; overridable for tests.
    #[serde(default = "default_token_url")]
    pub token_url: String,
    /// Concurrent message fetches during import and sync.
    #[serde(default = "default_max_concurrency")]
    pub max_concurrency: usize,
    /// Page size for `messages.list` and `history.list` (Gmail caps it at 500).
    #[serde(default = "default_batch_size")]
    pub batch_size: u32,
    /// Client-side pacing in Gmail quota units per second. Google allows 6,000
    /// a minute per user since May 2026, and a whole message costs 60. 0
    /// disables pacing.
    #[serde(default = "default_quota_units_per_sec")]
    pub quota_units_per_sec: u32,
    /// How many times a rate-limited request is retried in place, with
    /// backoff, before the error reaches the sync engine.
    #[serde(default = "default_rate_limit_retries")]
    pub rate_limit_retries: u32,
}

fn default_api_base() -> String {
    DEFAULT_API_BASE.to_string()
}
fn default_token_url() -> String {
    DEFAULT_TOKEN_URL.to_string()
}
fn default_max_concurrency() -> usize {
    8
}
fn default_batch_size() -> u32 {
    100
}
fn default_quota_units_per_sec() -> u32 {
    90
}
fn default_rate_limit_retries() -> u32 {
    6
}

impl GmailConfig {
    /// A config with the production endpoints and default tuning.
    pub fn new(
        email: impl Into<String>,
        client_id: impl Into<String>,
        client_secret: impl Into<String>,
        refresh_token: impl Into<String>,
    ) -> Self {
        GmailConfig {
            email: email.into(),
            client_id: client_id.into(),
            client_secret: client_secret.into(),
            refresh_token: refresh_token.into(),
            include_spam_trash: true,
            api_base: default_api_base(),
            token_url: default_token_url(),
            max_concurrency: default_max_concurrency(),
            batch_size: default_batch_size(),
            quota_units_per_sec: default_quota_units_per_sec(),
            rate_limit_retries: default_rate_limit_retries(),
        }
    }

    pub(crate) fn concurrency(&self) -> usize {
        self.max_concurrency.clamp(1, 64)
    }

    pub(crate) fn page_size(&self) -> u32 {
        self.batch_size.clamp(1, 500)
    }
}

impl fmt::Debug for GmailConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GmailConfig")
            .field("email", &self.email)
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .field("include_spam_trash", &self.include_spam_trash)
            .field("api_base", &self.api_base)
            .field("token_url", &self.token_url)
            .field("max_concurrency", &self.max_concurrency)
            .field("batch_size", &self.batch_size)
            .finish()
    }
}

fn default_true() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_redaction() {
        let c: GmailConfig = serde_json::from_value(serde_json::json!({
            "email": "a@gmail.com", "client_id": "cid", "client_secret": "s3cret", "refresh_token": "rt-xyz"
        }))
        .unwrap();
        assert_eq!(c.api_base, DEFAULT_API_BASE);
        assert_eq!(c.token_url, DEFAULT_TOKEN_URL);
        assert_eq!(c.max_concurrency, 8);
        assert_eq!(c.batch_size, 100);
        assert!(c.include_spam_trash);
        let d = format!("{c:?}");
        assert!(!d.contains("s3cret") && !d.contains("rt-xyz"), "{d}");
        assert!(d.contains("cid"));
    }
}
