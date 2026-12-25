//! Account settings.

use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::EwsError;

/// Where Exchange answers unless told otherwise.
const PATH: &str = "/EWS/Exchange.asmx";

#[derive(Clone, Serialize, Deserialize)]
pub struct EwsConfig {
    /// The server's name (`mail.example.com`) or the address of its EWS.
    pub url: String,
    /// The account's own address, which mail is sent from.
    pub email: String,
    /// `DOMAIN\name` or `name@example.com`. Empty: the address.
    #[serde(default)]
    pub username: String,
    pub auth: EwsAuth,
}

/// The shape IMAP and JMAP accounts have too, so the server handles the
/// secret of all alike.
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum EwsAuth {
    Password { password: String },
}

impl std::fmt::Debug for EwsConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EwsConfig").field("url", &self.url).field("email", &self.email).field("username", &self.username).finish_non_exhaustive()
    }
}

impl EwsConfig {
    pub fn endpoint(&self) -> Result<Url, EwsError> {
        let s = self.url.trim();
        let s = if s.contains("://") { s.to_string() } else { format!("https://{s}") };
        let bad = |why: &str| EwsError::Permanent(format!("invalid server address: {why}"));
        let mut u = Url::parse(&s).map_err(|e| bad(&e.to_string()))?;
        if !u.username().is_empty() || u.password().is_some() {
            return Err(bad("it must not contain a password"));
        }
        // The password goes only over TLS, or to this machine.
        let ok = match u.scheme() {
            "https" => u.has_host(),
            "http" => is_loopback(&u),
            _ => false,
        };
        if !ok {
            return Err(EwsError::Permanent("the server's address must start with https://".into()));
        }
        // People copy the address of the web mail, too.
        let path = u.path().trim_end_matches('/').to_ascii_lowercase();
        if matches!(path.as_str(), "" | "/owa" | "/ews" | "/ecp") {
            u.set_path(PATH);
        }
        u.set_query(None);
        u.set_fragment(None);
        Ok(u)
    }

    pub(crate) fn login(&self) -> &str {
        let u = self.username.trim();
        if u.is_empty() { self.email.trim() } else { u }
    }

    pub(crate) fn password(&self) -> &str {
        let EwsAuth::Password { password } = &self.auth;
        password
    }
}

fn is_loopback(u: &Url) -> bool {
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

    fn at(url: &str) -> Result<String, EwsError> {
        let auth = EwsAuth::Password { password: "s3cret".into() };
        let c = EwsConfig { url: url.into(), email: "a@x.example".into(), username: String::new(), auth };
        assert!(!format!("{c:?}").contains("s3cret"));
        assert_eq!(c.login(), "a@x.example");
        c.endpoint().map(|u| u.to_string())
    }

    #[test]
    fn addresses() {
        let full = "https://mail.x.example/EWS/Exchange.asmx";
        for s in [" mail.x.example ", "https://mail.x.example/owa/", "https://mail.x.example/ews", full] {
            assert_eq!(at(s).unwrap(), full, "{s}");
        }
        assert_eq!(at("http://127.0.0.1:81/other/e.asmx").unwrap(), "http://127.0.0.1:81/other/e.asmx");
        for bad in ["http://mail.x.example", "ftp://x.example", "https://me:pw@x.example", ""] {
            assert!(at(bad).is_err(), "{bad}");
        }
    }
}
