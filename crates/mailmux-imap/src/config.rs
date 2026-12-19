//! Account configuration for the generic IMAP + SMTP provider.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Transport security for an IMAP or SMTP connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Security {
    /// Implicit TLS (IMAP 993, SMTP 465).
    #[default]
    Tls,
    /// Plaintext connect, then upgrade with STARTTLS (IMAP 143, SMTP 587).
    Starttls,
    /// No encryption. Refused for non-loopback hosts unless
    /// [`ImapConfig::allow_insecure_plaintext`] is set (tests only).
    Plain,
}

/// How to authenticate. The same credentials are used for IMAP and SMTP.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum ImapAuth {
    /// `AUTHENTICATE PLAIN` when offered, else `LOGIN`; SMTP PLAIN/LOGIN.
    Password { password: String },
    /// SASL XOAUTH2 with an access token obtained by the caller.
    Xoauth2 { token: String },
}

impl fmt::Debug for ImapAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImapAuth::Password { .. } => f.write_str("Password(<redacted>)"),
            ImapAuth::Xoauth2 { .. } => f.write_str("Xoauth2(<redacted>)"),
        }
    }
}

/// SMTP submission settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub security: Security,
    /// Defaults to the IMAP username.
    #[serde(default)]
    pub username: Option<String>,
    /// SHA-256 fingerprint (hex, colons optional) of an approved self-signed certificate.
    #[serde(default)]
    pub pinned_fingerprint: Option<String>,
}

/// Configuration of one generic IMAP account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImapConfig {
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub security: Security,
    pub username: String,
    pub auth: ImapAuth,
    pub smtp: SmtpConfig,
    /// SHA-256 fingerprint (hex, colons optional) of an approved self-signed IMAP certificate.
    #[serde(default)]
    pub pinned_fingerprint: Option<String>,
    /// Folder patterns to sync (`*` wildcard, matched against the raw folder path).
    /// Empty means all folders.
    #[serde(default)]
    pub include_folders: Vec<String>,
    /// Folder patterns never synced; wins over `include_folders`.
    #[serde(default)]
    pub exclude_folders: Vec<String>,
    /// Sync Spam and Trash folders too. On by default: trash, spam and their undo need
    /// the copies to stay visible.
    #[serde(default = "default_true")]
    pub include_spam_trash: bool,
    /// The SMTP server files its own Sent copy, so no IMAP APPEND after sending.
    #[serde(default)]
    pub smtp_saves_sent: bool,
    /// Messages per FETCH batch (and per checkpoint) during import.
    #[serde(default = "default_batch_size")]
    pub batch_size: u32,
    /// Without CONDSTORE, flags of known messages are re-read at most this often.
    #[serde(default = "default_flag_rescan")]
    pub flag_rescan_interval_secs: u64,
    /// TCP connect + TLS handshake timeout.
    #[serde(default = "default_connect_timeout")]
    pub connect_timeout_secs: u64,
    /// Maximum silence while waiting for a server response.
    #[serde(default = "default_io_timeout")]
    pub io_timeout_secs: u64,
    /// Capabilities to ignore even if advertised (e.g. `["QRESYNC"]` for buggy servers).
    #[serde(default)]
    pub disable_extensions: Vec<String>,
    /// Permit `Security::Plain` to non-loopback hosts. Never enable in production.
    #[serde(default)]
    pub allow_insecure_plaintext: bool,
}

fn default_batch_size() -> u32 {
    200
}
fn default_flag_rescan() -> u64 {
    900
}
fn default_connect_timeout() -> u64 {
    20
}
fn default_io_timeout() -> u64 {
    90
}

impl ImapConfig {
    /// Convenience constructor with defaults for every optional field.
    pub fn new(
        host: impl Into<String>,
        port: u16,
        security: Security,
        username: impl Into<String>,
        auth: ImapAuth,
        smtp: SmtpConfig,
    ) -> Self {
        ImapConfig {
            host: host.into(),
            port,
            security,
            username: username.into(),
            auth,
            smtp,
            pinned_fingerprint: None,
            include_folders: Vec::new(),
            exclude_folders: Vec::new(),
            include_spam_trash: true,
            smtp_saves_sent: false,
            batch_size: default_batch_size(),
            flag_rescan_interval_secs: default_flag_rescan(),
            connect_timeout_secs: default_connect_timeout(),
            io_timeout_secs: default_io_timeout(),
            disable_extensions: Vec::new(),
            allow_insecure_plaintext: false,
        }
    }

    pub(crate) fn connect_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.connect_timeout_secs.max(1))
    }

    pub(crate) fn io_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.io_timeout_secs.max(1))
    }

    pub(crate) fn smtp_username(&self) -> &str {
        self.smtp.username.as_deref().unwrap_or(&self.username)
    }

    /// Whether a folder passes the include/exclude patterns.
    pub fn folder_selected(&self, path: &str) -> bool {
        if self.exclude_folders.iter().any(|p| glob_match(p, path)) {
            return false;
        }
        self.include_folders.is_empty() || self.include_folders.iter().any(|p| glob_match(p, path))
    }
}

/// Case-sensitive match with `*` matching any run of characters (INBOX is matched
/// case-insensitively, as IMAP requires).
pub(crate) fn glob_match(pattern: &str, text: &str) -> bool {
    if pattern.eq_ignore_ascii_case("INBOX") || text.eq_ignore_ascii_case("INBOX") {
        return pattern.eq_ignore_ascii_case(text);
    }
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] != '*' && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn default_true() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globbing() {
        assert!(glob_match("*", "Archive/2020"));
        assert!(glob_match("Archive/*", "Archive/2020"));
        assert!(!glob_match("Archive/*", "Archives"));
        assert!(glob_match("inbox", "INBOX"));
        assert!(glob_match("a*c*e", "abcde"));
        assert!(!glob_match("a*c*f", "abcde"));
    }

    #[test]
    fn config_roundtrip_with_defaults() {
        let json = r#"{
            "host": "imap.example.com", "port": 993, "username": "me",
            "auth": {"method": "password", "password": "pw"},
            "smtp": {"host": "smtp.example.com", "port": 465}
        }"#;
        let c: ImapConfig = serde_json::from_str(json).unwrap();
        assert_eq!(c.security, Security::Tls);
        assert_eq!(c.batch_size, 200);
        assert!(c.include_spam_trash);
        assert!(format!("{:?}", c.auth).contains("redacted"));
        let back: ImapConfig = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
    }
}
