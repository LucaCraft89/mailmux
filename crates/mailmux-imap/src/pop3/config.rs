//! Account configuration for POP3 + SMTP.

use serde::{Deserialize, Serialize};

use crate::config::{ImapAuth, Security, SmtpConfig};

/// Configuration of one POP3 account. Mail is downloaded into the Inbox;
/// sending goes through SMTP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pop3Config {
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub security: Security,
    pub username: String,
    /// Password only: POP3 servers rarely offer OAuth.
    pub auth: ImapAuth,
    pub smtp: SmtpConfig,
    /// SHA-256 fingerprint of an approved self-signed POP3 certificate.
    #[serde(default)]
    pub pinned_fingerprint: Option<String>,
    /// Delete messages from the server this many days after they were
    /// downloaded. `None` (the default) leaves them on the server.
    #[serde(default)]
    pub delete_after_days: Option<u32>,
    /// Remove a message from Mailmux when it disappears from the server
    /// (deleted by another client). Off keeps everything ever downloaded.
    #[serde(default = "default_true")]
    pub mirror_deletions: bool,
    #[serde(default = "default_connect_timeout")]
    pub connect_timeout_secs: u64,
    #[serde(default = "default_io_timeout")]
    pub io_timeout_secs: u64,
    /// Permit `Security::Plain` to non-loopback hosts. Never enable in production.
    #[serde(default)]
    pub allow_insecure_plaintext: bool,
}

fn default_true() -> bool {
    true
}
fn default_connect_timeout() -> u64 {
    20
}
fn default_io_timeout() -> u64 {
    90
}

impl Pop3Config {
    pub fn new(
        host: impl Into<String>,
        port: u16,
        security: Security,
        username: impl Into<String>,
        auth: ImapAuth,
        smtp: SmtpConfig,
    ) -> Self {
        Pop3Config {
            host: host.into(),
            port,
            security,
            username: username.into(),
            auth,
            smtp,
            pinned_fingerprint: None,
            delete_after_days: None,
            mirror_deletions: true,
            connect_timeout_secs: default_connect_timeout(),
            io_timeout_secs: default_io_timeout(),
            allow_insecure_plaintext: false,
        }
    }

    pub(crate) fn connect_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.connect_timeout_secs.max(1))
    }

    pub(crate) fn io_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.io_timeout_secs.max(1))
    }

    pub(crate) fn smtp_params(&self) -> crate::smtp::SmtpParams<'_> {
        crate::smtp::SmtpParams {
            smtp: &self.smtp,
            username: self.smtp.username.as_deref().unwrap_or(&self.username),
            auth: &self.auth,
            io: self.io_timeout(),
            connect: self.connect_timeout(),
            allow_insecure_plaintext: self.allow_insecure_plaintext,
        }
    }
}
