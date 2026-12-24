//! Account settings.

use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::JmapError;

#[derive(Clone, Serialize, Deserialize)]
pub struct JmapConfig {
    /// The server's name (`mail.example.com`), its address, or the address of
    /// its session resource.
    pub url: String,
    /// The account's own address, which mail is sent from.
    pub email: String,
    /// Empty: `auth` holds an API token.
    #[serde(default)]
    pub username: String,
    pub auth: JmapAuth,
}

/// The shape IMAP accounts have too, so the server handles the secret of
/// both alike.
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum JmapAuth {
    /// A password, or without a username an API token.
    Password { password: String },
}

impl std::fmt::Debug for JmapConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JmapConfig").field("url", &self.url).field("email", &self.email).field("username", &self.username).finish_non_exhaustive()
    }
}

impl JmapConfig {
    /// Where to ask for the session.
    pub fn session_url(&self) -> Result<Url, JmapError> {
        let s = self.url.trim();
        let s = if s.contains("://") { s.to_string() } else { format!("https://{s}") };
        let bad = |why: &str| JmapError::Permanent(format!("invalid server address: {why}"));
        let mut u = Url::parse(&s).map_err(|e| bad(&e.to_string()))?;
        if !u.username().is_empty() || u.password().is_some() {
            return Err(bad("it must not contain a password"));
        }
        check(&u)?;
        if matches!(u.path(), "" | "/") {
            u.set_path("/.well-known/jmap");
        }
        u.set_fragment(None);
        Ok(u)
    }
}

/// The password goes only over TLS, or to this machine.
pub(crate) fn check(u: &Url) -> Result<(), JmapError> {
    let ok = match u.scheme() {
        "https" => u.has_host(),
        "http" => is_loopback(u),
        _ => false,
    };
    ok.then_some(()).ok_or_else(|| JmapError::Permanent("the server's address must start with https://".into()))
}

pub(crate) fn is_loopback(u: &Url) -> bool {
    match u.host() {
        Some(url::Host::Domain(d)) => d == "localhost",
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(url: &str) -> Result<String, JmapError> {
        let auth = JmapAuth::Password { password: "s3cret".into() };
        let c = JmapConfig { url: url.into(), email: "a@x.example".into(), username: String::new(), auth };
        assert!(!format!("{c:?}").contains("s3cret"));
        c.session_url().map(|u| u.to_string())
    }

    #[test]
    fn addresses() {
        assert_eq!(at(" mail.x.example ").unwrap(), "https://mail.x.example/.well-known/jmap");
        assert_eq!(at("https://api.x.example/jmap/session").unwrap(), "https://api.x.example/jmap/session");
        assert_eq!(at("http://127.0.0.1:8080").unwrap(), "http://127.0.0.1:8080/.well-known/jmap");
        for bad in ["http://mail.x.example", "ftp://x.example", "https://me:pw@x.example", "", "http://localhost.evil.example"] {
            assert!(at(bad).is_err(), "{bad}");
        }
    }
}
