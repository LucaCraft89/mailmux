//! Account configuration for the Microsoft Graph provider.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Production Microsoft Graph base URL (v1.0 endpoint).
pub const DEFAULT_API_BASE: &str = "https://graph.microsoft.com/v1.0";
/// Default Entra ID tenant: any work/school or personal Microsoft account.
pub const DEFAULT_TENANT: &str = "common";
/// Microsoft identity platform host.
pub const LOGIN_BASE: &str = "https://login.microsoftonline.com";

/// Token endpoint of a tenant (`common`, `organizations`, `consumers`, a tenant id or domain).
pub fn token_url_for_tenant(tenant: &str) -> String {
    format!("{LOGIN_BASE}/{}/oauth2/v2.0/token", tenant_segment(tenant))
}

/// Authorization endpoint of a tenant.
pub fn authorize_url_for_tenant(tenant: &str) -> String {
    format!(
        "{LOGIN_BASE}/{}/oauth2/v2.0/authorize",
        tenant_segment(tenant)
    )
}

/// Tenants are GUIDs, domain names or the fixed aliases; anything else would
/// let a config value change the endpoint path, so fall back to `common`.
fn tenant_segment(tenant: &str) -> &str {
    let t = tenant.trim();
    let ok = !t.is_empty()
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
        && !t.starts_with('.');
    if ok {
        t
    } else {
        DEFAULT_TENANT
    }
}

/// Configuration of one Outlook / Microsoft 365 account. `Debug` redacts the
/// client secret and refresh token.
///
/// When deserialised without `token_url`, it is derived from `tenant`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "RawGraphConfig")]
pub struct GraphConfig {
    /// The account's address (informational; the API always addresses `/me`).
    pub email: String,
    /// Application (client) id of the admin's own Entra ID app registration.
    pub client_id: String,
    pub client_secret: String,
    /// Refresh token obtained through [`crate::oauth`]. Microsoft rotates it on
    /// refresh: see [`crate::GraphProvider::take_rotated_refresh_token`].
    pub refresh_token: String,
    /// Entra ID tenant used for the token endpoint.
    pub tenant: String,
    /// Also mirror Junk Email and Deleted Items. On by default, like Gmail and
    /// IMAP accounts: without them, deleted mail is not in Mailmux's Trash and
    /// "undo" after a delete has nothing to bring back.
    pub include_spam_trash: bool,
    /// Graph base URL including the version segment; overridable for tests.
    pub api_base: String,
    /// OAuth token endpoint; defaults to the tenant's v2.0 endpoint.
    pub token_url: String,
    /// Concurrent Graph requests for this mailbox. Exchange Online allows 4
    /// concurrent requests per app per mailbox; more just earns 429s.
    pub max_concurrency: usize,
    /// `odata.maxpagesize` for delta and list queries.
    pub page_size: u32,
    /// Client-side pacing in requests per second (Exchange Online allows
    /// 10 000 requests per 10 minutes per app per mailbox). 0 disables pacing.
    pub requests_per_sec: u32,
    /// How many times a throttled (429) or unavailable (503/504) request is
    /// retried in place, with backoff, before the error reaches the sync engine.
    pub rate_limit_retries: u32,
}

/// Wire form with every tuning field optional, so `token_url` can default from `tenant`.
#[derive(Deserialize)]
struct RawGraphConfig {
    email: String,
    client_id: String,
    client_secret: String,
    refresh_token: String,
    #[serde(default = "default_tenant")]
    tenant: String,
    #[serde(default = "default_true")]
    include_spam_trash: bool,
    #[serde(default = "default_api_base")]
    api_base: String,
    #[serde(default)]
    token_url: Option<String>,
    #[serde(default = "default_max_concurrency")]
    max_concurrency: usize,
    #[serde(default = "default_page_size")]
    page_size: u32,
    #[serde(default = "default_requests_per_sec")]
    requests_per_sec: u32,
    #[serde(default = "default_rate_limit_retries")]
    rate_limit_retries: u32,
}

impl From<RawGraphConfig> for GraphConfig {
    fn from(r: RawGraphConfig) -> Self {
        let token_url = r
            .token_url
            .filter(|u| !u.trim().is_empty())
            .unwrap_or_else(|| token_url_for_tenant(&r.tenant));
        GraphConfig {
            email: r.email,
            client_id: r.client_id,
            client_secret: r.client_secret,
            refresh_token: r.refresh_token,
            tenant: r.tenant,
            include_spam_trash: r.include_spam_trash,
            api_base: r.api_base,
            token_url,
            max_concurrency: r.max_concurrency,
            page_size: r.page_size,
            requests_per_sec: r.requests_per_sec,
            rate_limit_retries: r.rate_limit_retries,
        }
    }
}

fn default_tenant() -> String {
    DEFAULT_TENANT.to_string()
}
fn default_true() -> bool {
    true
}

fn default_api_base() -> String {
    DEFAULT_API_BASE.to_string()
}
fn default_max_concurrency() -> usize {
    4
}
fn default_page_size() -> u32 {
    100
}
fn default_requests_per_sec() -> u32 {
    10
}
fn default_rate_limit_retries() -> u32 {
    5
}

impl GraphConfig {
    /// A config for the `common` tenant with the production endpoints and default tuning.
    pub fn new(
        email: impl Into<String>,
        client_id: impl Into<String>,
        client_secret: impl Into<String>,
        refresh_token: impl Into<String>,
    ) -> Self {
        GraphConfig {
            email: email.into(),
            client_id: client_id.into(),
            client_secret: client_secret.into(),
            refresh_token: refresh_token.into(),
            tenant: default_tenant(),
            include_spam_trash: true,
            api_base: default_api_base(),
            token_url: token_url_for_tenant(DEFAULT_TENANT),
            max_concurrency: default_max_concurrency(),
            page_size: default_page_size(),
            requests_per_sec: default_requests_per_sec(),
            rate_limit_retries: default_rate_limit_retries(),
        }
    }

    /// Set the tenant and the token endpoint derived from it.
    pub fn with_tenant(mut self, tenant: impl Into<String>) -> Self {
        self.tenant = tenant.into();
        self.token_url = token_url_for_tenant(&self.tenant);
        self
    }

    pub(crate) fn concurrency(&self) -> usize {
        self.max_concurrency.clamp(1, 16)
    }

    pub(crate) fn page(&self) -> u32 {
        self.page_size.clamp(1, 1000)
    }
}

impl fmt::Debug for GraphConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GraphConfig")
            .field("email", &self.email)
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .field("tenant", &self.tenant)
            .field("include_spam_trash", &self.include_spam_trash)
            .field("api_base", &self.api_base)
            .field("token_url", &self.token_url)
            .field("max_concurrency", &self.max_concurrency)
            .field("page_size", &self.page_size)
            .field("requests_per_sec", &self.requests_per_sec)
            .field("rate_limit_retries", &self.rate_limit_retries)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_redaction() {
        let c: GraphConfig = serde_json::from_value(serde_json::json!({
            "email": "a@contoso.com", "client_id": "cid", "client_secret": "s3cret", "refresh_token": "rt-xyz"
        }))
        .unwrap();
        assert_eq!(c.tenant, "common");
        assert_eq!(c.api_base, DEFAULT_API_BASE);
        assert_eq!(
            c.token_url,
            "https://login.microsoftonline.com/common/oauth2/v2.0/token"
        );
        assert_eq!(
            (c.max_concurrency, c.page_size, c.rate_limit_retries),
            (4, 100, 5)
        );
        assert!(c.include_spam_trash, "Junk and Deleted Items are mirrored by default");
        let d = format!("{c:?}");
        assert!(!d.contains("s3cret") && !d.contains("rt-xyz"), "{d}");
        assert!(d.contains("cid"));
        assert_eq!(
            c,
            GraphConfig::new("a@contoso.com", "cid", "s3cret", "rt-xyz")
        );
    }

    #[test]
    fn token_url_follows_tenant_unless_given() {
        let c: GraphConfig = serde_json::from_value(serde_json::json!({
            "email": "a", "client_id": "c", "client_secret": "s", "refresh_token": "r",
            "tenant": "contoso.onmicrosoft.com"
        }))
        .unwrap();
        assert_eq!(
            c.token_url,
            "https://login.microsoftonline.com/contoso.onmicrosoft.com/oauth2/v2.0/token"
        );
        let c: GraphConfig = serde_json::from_value(serde_json::json!({
            "email": "a", "client_id": "c", "client_secret": "s", "refresh_token": "r",
            "tenant": "x", "token_url": "http://127.0.0.1:1/token"
        }))
        .unwrap();
        assert_eq!(c.token_url, "http://127.0.0.1:1/token");
        // Round trip keeps the explicit value.
        let back: GraphConfig = serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
        assert_eq!(back, c);
        assert_eq!(
            token_url_for_tenant("../evil"),
            "https://login.microsoftonline.com/common/oauth2/v2.0/token"
        );
    }
}
