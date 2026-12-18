use std::fmt;

use rand::rngs::OsRng;
use rand::RngCore;
use totp_rs::{Algorithm, TOTP};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::error::{CryptoError, Result};

const DIGITS: usize = 6;
const STEP: u64 = 30;
const SECRET_LEN: usize = 20;
const MIN_SECRET_LEN: usize = 16;

/// A TOTP (RFC 6238) shared secret: SHA-1, 6 digits, 30-second steps, which is
/// what every authenticator app supports. Zeroized on drop.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct TotpSecret {
    bytes: Vec<u8>,
}

impl fmt::Debug for TotpSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TotpSecret(<redacted>)")
    }
}

impl TotpSecret {
    /// Generate a random 160-bit secret.
    pub fn generate() -> Self {
        let mut bytes = vec![0u8; SECRET_LEN];
        OsRng.fill_bytes(&mut bytes);
        Self { bytes }
    }

    /// Build from raw bytes (at least 16).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < MIN_SECRET_LEN {
            return Err(CryptoError::Totp(format!(
                "secret must be at least {MIN_SECRET_LEN} bytes"
            )));
        }
        Ok(Self {
            bytes: bytes.to_vec(),
        })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Parse base32 (case-insensitive, spaces and `=` padding ignored).
    pub fn from_base32(s: &str) -> Result<Self> {
        let norm: String = s
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '=' && *c != '-')
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let bytes = data_encoding::BASE32_NOPAD
            .decode(norm.as_bytes())
            .map_err(|e| CryptoError::Totp(format!("invalid base32 secret: {e}")))?;
        Self::from_bytes(&bytes)
    }

    /// Unpadded base32, as shown to users for manual entry.
    pub fn to_base32(&self) -> String {
        data_encoding::BASE32_NOPAD.encode(&self.bytes)
    }

    fn totp(&self, issuer: Option<String>, account: String) -> TOTP {
        TOTP::new_unchecked(
            Algorithm::SHA1,
            DIGITS,
            1,
            STEP,
            self.bytes.clone(),
            issuer,
            account,
        )
    }

    /// `otpauth://totp/...` URI for QR-code enrollment.
    pub fn otpauth_uri(&self, issuer: &str, account: &str) -> Result<String> {
        if issuer.contains(':') || account.contains(':') {
            return Err(CryptoError::Totp(
                "issuer and account must not contain ':'".into(),
            ));
        }
        Ok(self
            .totp(Some(issuer.to_owned()), account.to_owned())
            .get_url())
    }

    /// The code for the step containing `unix_time`.
    pub fn code_at(&self, unix_time: u64) -> String {
        self.totp(None, String::new()).generate(unix_time)
    }

    /// The code for the current time.
    pub fn current_code(&self) -> String {
        self.code_at(now())
    }

    /// Verify `code` at `unix_time`, accepting the previous, current and next
    /// step. Returns the matched step number (`unix_time / 30`) so callers can
    /// store it and reject reuse with [`verify_after`](Self::verify_after).
    pub fn verify(&self, code: &str, unix_time: u64) -> Option<u64> {
        let code = code.trim();
        if code.len() != DIGITS || !code.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let totp = self.totp(None, String::new());
        let current = unix_time / STEP;
        let mut matched = None;
        // check every candidate step (no early exit) and compare in constant time
        for step in [current.wrapping_sub(1), current, current + 1] {
            if step == u64::MAX {
                continue;
            }
            let expected = totp.generate(step * STEP);
            if crate::ct_eq(expected.as_bytes(), code.as_bytes()) && matched.is_none() {
                matched = Some(step);
            }
        }
        matched
    }

    /// Like [`verify`](Self::verify) but rejects steps `<= last_used_step`
    /// (replay protection).
    pub fn verify_after(
        &self,
        code: &str,
        unix_time: u64,
        last_used_step: Option<u64>,
    ) -> Option<u64> {
        let step = self.verify(code, unix_time)?;
        match last_used_step {
            Some(last) if step <= last => None,
            _ => Some(step),
        }
    }

    /// [`verify`](Self::verify) at the current system time.
    pub fn verify_now(&self, code: &str) -> Option<u64> {
        self.verify(code, now())
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 6238 Appendix B test vectors (8 digits).
    const VECTORS: &[(u64, &str, &str, &str)] = &[
        (59, "94287082", "46119246", "90693936"),
        (1111111109, "07081804", "68084774", "25091201"),
        (1111111111, "14050471", "67062674", "99943326"),
        (1234567890, "89005924", "91819424", "93441116"),
        (2000000000, "69279037", "90698825", "38618901"),
        (20000000000, "65353130", "77737706", "47863826"),
    ];

    fn rfc(alg: Algorithm, secret: &[u8], t: u64) -> String {
        TOTP::new_unchecked(alg, 8, 1, 30, secret.to_vec(), None, String::new()).generate(t)
    }

    #[test]
    fn rfc6238_vectors() {
        let s1 = b"12345678901234567890";
        let s256 = b"12345678901234567890123456789012";
        let s512 = b"1234567890123456789012345678901234567890123456789012345678901234";
        for &(t, sha1, sha256, sha512) in VECTORS {
            assert_eq!(rfc(Algorithm::SHA1, s1, t), sha1, "sha1 t={t}");
            assert_eq!(rfc(Algorithm::SHA256, s256, t), sha256, "sha256 t={t}");
            assert_eq!(rfc(Algorithm::SHA512, s512, t), sha512, "sha512 t={t}");
        }
    }

    #[test]
    fn six_digit_codes_match_rfc_suffix() {
        let s = TotpSecret::from_bytes(b"12345678901234567890").unwrap();
        for &(t, sha1, _, _) in VECTORS {
            assert_eq!(s.code_at(t), &sha1[2..], "t={t}");
            assert!(s.verify(&sha1[2..], t).is_some());
        }
    }

    #[test]
    fn window_is_plus_minus_one_step() {
        let s = TotpSecret::generate();
        let t = 1_700_000_015u64;
        let step = t / 30;
        let code = s.code_at(t);
        assert_eq!(s.verify(&code, t), Some(step));
        assert_eq!(s.verify(&code, t + 30), Some(step));
        assert_eq!(s.verify(&code, t - 30), Some(step));
        assert_eq!(s.verify(&code, t + 60), None);
        assert_eq!(s.verify(&code, t - 60), None);
        assert_eq!(s.verify("12345", t), None);
        assert_eq!(s.verify("abcdef", t), None);
        assert_eq!(s.verify(&format!(" {code} "), t), Some(step));
    }

    #[test]
    fn replay_protection() {
        let s = TotpSecret::generate();
        let t = 1_700_000_015u64;
        let code = s.code_at(t);
        let step = s.verify_after(&code, t, None).unwrap();
        assert_eq!(s.verify_after(&code, t, Some(step)), None);
        assert_eq!(s.verify_after(&code, t, Some(step - 1)), Some(step));
    }

    #[test]
    fn base32_and_uri() {
        let s = TotpSecret::generate();
        let b32 = s.to_base32();
        assert_eq!(b32.len(), 32);
        let back = TotpSecret::from_base32(&b32.to_lowercase()).unwrap();
        assert_eq!(back.as_bytes(), s.as_bytes());
        assert!(TotpSecret::from_base32("AAAA").is_err());
        assert!(TotpSecret::from_base32("!!!").is_err());

        let uri = s.otpauth_uri("Mailmux", "alice@example.com").unwrap();
        assert!(
            uri.starts_with("otpauth://totp/Mailmux:alice%40example.com?"),
            "{uri}"
        );
        assert!(uri.contains(&format!("secret={b32}")));
        assert!(uri.contains("issuer=Mailmux"));
        assert!(s.otpauth_uri("Bad:Issuer", "a").is_err());
        assert_eq!(format!("{s:?}"), "TotpSecret(<redacted>)");
    }

    #[test]
    fn current_code_verifies() {
        let s = TotpSecret::generate();
        assert!(s.verify_now(&s.current_code()).is_some());
    }
}
