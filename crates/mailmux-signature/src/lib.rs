//! Is a signed message really from its sender, and unchanged?
//!
//! Only signatures over a whole message count (see
//! [`mailmux_mime::protected`]). They cover the text and the attachments, not
//! the subject or the other headers, so the signer is compared with the From
//! address here. Private keys are only needed to read what is encrypted to
//! the user ([`secret`]).

pub mod pgp;
pub mod secret;
pub mod smime;

use chrono::{DateTime, Utc};
use mailmux_mime::Protected;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Smime,
    Openpgp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Unchanged, and signed by the sender.
    Valid,
    /// Unchanged, but signed for another address than the sender's.
    OtherAddress,
    /// Unchanged, but nobody known vouches for who signed it (S/MIME).
    UnknownSigner,
    /// The key or certificate was no longer, or not yet, valid.
    Expired,
    /// The key was withdrawn by its owner (OpenPGP).
    Revoked,
    /// The sender's key is not known here (OpenPGP).
    NoKey,
    /// The text or an attachment is not what was signed.
    Changed,
    /// Made in a way that is not, or no longer, safe to rely on.
    Unsupported,
    /// Not signed on the outside: it cannot be read here at all.
    Encrypted,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Check {
    pub kind: Kind,
    pub status: Status,
    /// The addresses the signer's certificate or key is for.
    pub addresses: Vec<String>,
    /// The signer's name, as the certificate has it (S/MIME).
    pub name: Option<String>,
    /// Who issued the certificate.
    pub issuer: Option<String>,
    /// The OpenPGP key's fingerprint, or its id when the key is not known.
    pub key: Option<String>,
    /// When it was signed, as the signature says.
    pub signed_at: Option<DateTime<Utc>>,
}

impl Check {
    fn new(kind: Kind, status: Status) -> Self {
        Self { kind, status, addresses: Vec::new(), name: None, issuer: None, key: None, signed_at: None }
    }
}

/// Checks `p`, from the address `from`, received at `received`. `keys` are
/// the OpenPGP keys known for that address, `roots` who may vouch for S/MIME
/// certificates.
pub fn check(p: &Protected, from: &str, received: DateTime<Utc>, keys: &[Vec<u8>], roots: &smime::Roots) -> Check {
    let run = || match p {
        Protected::Smime { content, cms } => smime::check(content, cms, from, received, roots),
        Protected::Pgp { content, signature } => pgp::check(content, signature, from, received, keys),
        Protected::SmimeEncrypted => Check::new(Kind::Smime, Status::Encrypted),
        Protected::PgpEncrypted { .. } => Check::new(Kind::Openpgp, Status::Encrypted),
    };
    // What a stranger wrote may not take a request down with it.
    std::panic::catch_unwind(run).unwrap_or_else(|_| {
        let kind = if matches!(p, Protected::Smime { .. } | Protected::SmimeEncrypted) { Kind::Smime } else { Kind::Openpgp };
        Check::new(kind, Status::Unsupported)
    })
}

/// The content as it was signed: as it came, and with the line ends that
/// mail has on the wire, for servers that hand out bare newlines.
fn forms(content: &[u8]) -> Vec<Vec<u8>> {
    let mut wire = Vec::with_capacity(content.len());
    let mut last = 0;
    for &b in content {
        if b == b'\n' && last != b'\r' {
            wire.push(b'\r');
        }
        wire.push(b);
        last = b;
    }
    if wire == content {
        vec![wire]
    } else {
        vec![content.to_vec(), wire]
    }
}

/// Text from a certificate or key, fit to be shown on one line.
fn plain(s: &str) -> Option<String> {
    let hidden = |c: char| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
    let s: String = s.chars().filter(|c| !hidden(*c)).take(200).collect();
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}
