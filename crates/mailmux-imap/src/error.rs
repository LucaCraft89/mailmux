//! Crate error type and its mapping onto [`ProviderError`].

use std::time::Duration;

use mailmux_core::ProviderError;

/// Marker used in [`ProviderError::Permanent`] messages for untrusted certificates,
/// so callers that only see a `ProviderError` can still recover the fingerprint.
pub const UNTRUSTED_CERT_MARKER: &str = "untrusted certificate";

#[derive(Debug, thiserror::Error)]
pub enum ImapError {
    #[error("connection failed: {0}")]
    Connect(String),
    /// The TLS handshake failed, for another reason than the certificate.
    #[error("connection failed: {0}")]
    Handshake(String),
    #[error("timed out: {0}")]
    Timeout(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("connection lost")]
    ConnectionLost,
    /// The server certificate failed validation and is not pinned. The UI should show
    /// `fingerprint` to the user and, if approved, store it as the pinned fingerprint.
    #[error(
        "{UNTRUSTED_CERT_MARKER} for {service} server {host}: sha256={fingerprint} ({reason})"
    )]
    UntrustedCertificate {
        service: &'static str,
        host: String,
        fingerprint: String,
        reason: String,
    },
    #[error("authentication failed: {0}")]
    Auth(String),
    /// Tagged NO from the server (text includes any response code).
    #[error("server refused: {0}")]
    No(String),
    /// Tagged BAD from the server.
    #[error("server rejected command: {0}")]
    Bad(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("not supported: {0}")]
    Unsupported(&'static str),
    #[error("smtp: {0}")]
    Smtp(String),
    #[error("{0}")]
    SmtpPermanent(String),
    /// The server has the message, but never said what became of it.
    #[error("smtp, after the message: {0}")]
    SmtpUnsure(String),
    #[error("rate limited: {0}")]
    RateLimited(String),
    /// An error raised by the caller's sink, passed through unchanged.
    #[error("sink: {0}")]
    Sink(ProviderError),
}

impl ImapError {
    /// True when the connection can no longer be trusted to be in sync and must be dropped.
    pub(crate) fn breaks_connection(&self) -> bool {
        matches!(
            self,
            ImapError::Connect(_)
                | ImapError::Handshake(_)
                | ImapError::Timeout(_)
                | ImapError::Io(_)
                | ImapError::ConnectionLost
                | ImapError::Protocol(_)
                | ImapError::UntrustedCertificate { .. }
                | ImapError::Auth(_)
        )
    }

    /// Classify a tagged NO by its response code / text.
    pub(crate) fn from_no(text: String) -> Self {
        let up = text.to_ascii_uppercase();
        if up.contains("THROTTLED") || up.contains("[LIMIT]") || up.contains("RATE LIMIT") {
            ImapError::RateLimited(text)
        } else if up.contains("AUTHENTICATIONFAILED")
            || up.contains("AUTHORIZATIONFAILED")
            || up.contains("[EXPIRED]")
        {
            ImapError::Auth(text)
        } else if up.contains("UNAVAILABLE") || up.contains("SERVERBUG") || up.contains("INUSE") {
            ImapError::Connect(text)
        } else if up.contains("NONEXISTENT") || up.contains("TRYCREATE") {
            ImapError::NotFound(text)
        } else {
            ImapError::No(text)
        }
    }
}

impl From<ImapError> for ProviderError {
    fn from(e: ImapError) -> Self {
        match e {
            ImapError::Auth(m) => ProviderError::Auth(m),
            ImapError::RateLimited(_) => ProviderError::RateLimited {
                retry_after: Some(Duration::from_secs(60)),
            },
            ImapError::Connect(_)
            | ImapError::Handshake(_)
            | ImapError::Timeout(_)
            | ImapError::Io(_)
            | ImapError::ConnectionLost
            | ImapError::Protocol(_)
            | ImapError::Smtp(_) => ProviderError::Transient(e.to_string()),
            ImapError::Unsupported(what) => ProviderError::Unsupported(what),
            ImapError::Sink(p) => p,
            ImapError::SmtpUnsure(m) => ProviderError::Unsure(m),
            ImapError::UntrustedCertificate { .. }
            | ImapError::No(_)
            | ImapError::Bad(_)
            | ImapError::Invalid(_)
            | ImapError::NotFound(_)
            | ImapError::SmtpPermanent(_) => ProviderError::Permanent(e.to_string()),
        }
    }
}

impl From<async_imap::error::Error> for ImapError {
    fn from(e: async_imap::error::Error) -> Self {
        use async_imap::error::Error as E;
        match e {
            E::Io(io) => ImapError::Io(io),
            E::ConnectionLost => ImapError::ConnectionLost,
            E::No(m) => ImapError::from_no(m),
            E::Bad(m) => ImapError::Bad(m),
            E::Parse(p) => ImapError::Protocol(p.to_string()),
            E::Validate(v) => ImapError::Invalid(v.to_string()),
            E::Append => ImapError::No("APPEND failed".into()),
            other => ImapError::Protocol(other.to_string()),
        }
    }
}

/// Recover the presented certificate fingerprint from a `ProviderError` produced by
/// this crate for an untrusted certificate.
pub fn untrusted_certificate_fingerprint(err: &ProviderError) -> Option<String> {
    untrusted_certificate(err).map(|(_, fp)| fp)
}

/// Which server presented an untrusted certificate (`"smtp"`, or `"imap"` for the
/// incoming server, IMAP or POP3), and its
/// SHA-256 fingerprint, recovered from a `ProviderError` produced by this crate.
pub fn untrusted_certificate(err: &ProviderError) -> Option<(&'static str, String)> {
    let ProviderError::Permanent(msg) = err else {
        return None;
    };
    let rest = msg.strip_prefix(UNTRUSTED_CERT_MARKER)?;
    let service = if rest.starts_with(" for smtp ") {
        "smtp"
    } else {
        "imap"
    };
    let start = msg.find("sha256=")? + "sha256=".len();
    let fp: String = msg[start..]
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .collect();
    (fp.len() == 64).then_some((service, fp))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification() {
        assert!(matches!(
            ProviderError::from(ImapError::from_no(
                "code: None, info: Some(\"[THROTTLED] slow down\")".into()
            )),
            ProviderError::RateLimited { .. }
        ));
        assert!(matches!(
            ProviderError::from(ImapError::from_no("[AUTHENTICATIONFAILED] bad".into())),
            ProviderError::Auth(_)
        ));
        assert!(matches!(
            ProviderError::from(ImapError::from_no("[UNAVAILABLE] x".into())),
            ProviderError::Transient(_)
        ));
        assert!(matches!(
            ProviderError::from(ImapError::from_no("no such thing".into())),
            ProviderError::Permanent(_)
        ));
        assert!(matches!(
            ProviderError::from(ImapError::ConnectionLost),
            ProviderError::Transient(_)
        ));
    }

    #[test]
    fn fingerprint_roundtrip() {
        let fp = "ab".repeat(32);
        let e: ProviderError = ImapError::UntrustedCertificate {
            service: "imap",
            host: "h".into(),
            fingerprint: fp.clone(),
            reason: "UnknownIssuer".into(),
        }
        .into();
        assert_eq!(untrusted_certificate_fingerprint(&e), Some(fp.clone()));
        assert_eq!(untrusted_certificate(&e), Some(("imap", fp.clone())));
        let smtp: ProviderError = ImapError::UntrustedCertificate {
            service: "smtp",
            host: "h".into(),
            fingerprint: fp.clone(),
            reason: "UnknownIssuer".into(),
        }
        .into();
        assert_eq!(untrusted_certificate(&smtp), Some(("smtp", fp)));
        assert_eq!(
            untrusted_certificate_fingerprint(&ProviderError::Permanent("x".into())),
            None
        );
    }
}
