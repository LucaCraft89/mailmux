use std::fmt;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use rand::rngs::OsRng;
use rand::RngCore;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::error::{CryptoError, Result};
use crate::master::{KeyId, Keyring, MasterKey};
use crate::KEY_LEN;

/// Version byte of [`WrappedDataKey`] format v1:
/// `version(1) || key_id(8) || nonce(24) || XChaCha20-Poly1305(data key)(32+16)`.
pub const WRAPPED_KEY_VERSION: u8 = 1;
/// Version byte of data ciphertexts: `version(1) || nonce(24) || ciphertext+tag`.
pub const CIPHERTEXT_VERSION: u8 = 1;

const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;
const KEY_ID_LEN: usize = 8;
const WRAP_HEADER_LEN: usize = 1 + KEY_ID_LEN;
const WRAPPED_LEN: usize = WRAP_HEADER_LEN + NONCE_LEN + KEY_LEN + TAG_LEN;
const WRAP_DOMAIN: &[u8] = b"mailmux/wrap/v1\0";
const DATA_DOMAIN: &[u8] = b"mailmux/data/v1\0";

fn random_nonce() -> [u8; NONCE_LEN] {
    let mut n = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut n);
    n
}

/// Build AAD = domain || header || len(ctx) || ctx, so caller context cannot be
/// confused with header bytes.
fn build_aad(domain: &[u8], header: &[u8], ctx: &[u8]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(domain.len() + header.len() + 8 + ctx.len());
    aad.extend_from_slice(domain);
    aad.extend_from_slice(header);
    aad.extend_from_slice(&(ctx.len() as u64).to_be_bytes());
    aad.extend_from_slice(ctx);
    aad
}

/// A per-user data key. Zeroized on drop; `Debug` never prints it.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct DataKey {
    bytes: [u8; KEY_LEN],
}

impl fmt::Debug for DataKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DataKey(<redacted>)")
    }
}

impl DataKey {
    /// Generate a fresh random data key.
    pub fn generate() -> Self {
        let mut bytes = [0u8; KEY_LEN];
        OsRng.fill_bytes(&mut bytes);
        Self { bytes }
    }

    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self { bytes }
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(Key::from_slice(&self.bytes))
    }

    /// Encrypt `plaintext`, binding it to `aad` (e.g. user id + blob hash).
    /// Output: `version || nonce || ciphertext+tag`.
    pub fn encrypt(&self, plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
        let nonce = random_nonce();
        let header = [CIPHERTEXT_VERSION];
        let full_aad = build_aad(DATA_DOMAIN, &header, aad);
        let ct = self
            .cipher()
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: plaintext,
                    aad: &full_aad,
                },
            )
            .map_err(|_| CryptoError::Encrypt)?;
        let mut out = Vec::with_capacity(1 + NONCE_LEN + ct.len());
        out.push(CIPHERTEXT_VERSION);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    /// Decrypt output of [`encrypt`](Self::encrypt). Fails if the key, the
    /// `aad` or any byte of the ciphertext differs. Wrap the result in
    /// [`Zeroizing`] for secrets such as OAuth tokens.
    pub fn decrypt(&self, ciphertext: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
        let (&version, rest) = ciphertext.split_first().ok_or(CryptoError::Malformed)?;
        if version != CIPHERTEXT_VERSION {
            return Err(CryptoError::UnsupportedVersion(version));
        }
        if rest.len() < NONCE_LEN + TAG_LEN {
            return Err(CryptoError::Malformed);
        }
        let (nonce, ct) = rest.split_at(NONCE_LEN);
        let full_aad = build_aad(DATA_DOMAIN, &[version], aad);
        self.cipher()
            .decrypt(
                XNonce::from_slice(nonce),
                Payload {
                    msg: ct,
                    aad: &full_aad,
                },
            )
            .map_err(|_| CryptoError::Decrypt)
    }

    /// Wrap this data key with `master`, binding it to `context` (e.g. the user id).
    pub fn wrap(&self, master: &MasterKey, context: &[u8]) -> Result<WrappedDataKey> {
        let id = master.id();
        let mut header = [0u8; WRAP_HEADER_LEN];
        header[0] = WRAPPED_KEY_VERSION;
        header[1..].copy_from_slice(&id.0);
        let nonce = random_nonce();
        let aad = build_aad(WRAP_DOMAIN, &header, context);
        let cipher = XChaCha20Poly1305::new(Key::from_slice(master.as_bytes()));
        let ct = cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &self.bytes,
                    aad: &aad,
                },
            )
            .map_err(|_| CryptoError::Encrypt)?;
        let mut bytes = Vec::with_capacity(WRAPPED_LEN);
        bytes.extend_from_slice(&header);
        bytes.extend_from_slice(&nonce);
        bytes.extend_from_slice(&ct);
        debug_assert_eq!(bytes.len(), WRAPPED_LEN);
        Ok(WrappedDataKey { bytes })
    }

    /// Wrap with the keyring's primary master key.
    pub fn wrap_with_keyring(&self, ring: &Keyring, context: &[u8]) -> Result<WrappedDataKey> {
        self.wrap(ring.primary(), context)
    }
}

/// A [`DataKey`] encrypted under a master key; safe to store in the database.
#[derive(Clone, PartialEq, Eq)]
pub struct WrappedDataKey {
    bytes: Vec<u8>,
}

impl fmt::Debug for WrappedDataKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "WrappedDataKey(v{}, key_id={})",
            self.version(),
            self.key_id()
        )
    }
}

impl WrappedDataKey {
    /// Parse a stored wrapped key, checking version and length.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let &version = bytes.first().ok_or(CryptoError::Malformed)?;
        if version != WRAPPED_KEY_VERSION {
            return Err(CryptoError::UnsupportedVersion(version));
        }
        if bytes.len() != WRAPPED_LEN {
            return Err(CryptoError::Malformed);
        }
        Ok(Self {
            bytes: bytes.to_vec(),
        })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    pub fn version(&self) -> u8 {
        self.bytes[0]
    }

    /// Id of the master key that wrapped this key.
    pub fn key_id(&self) -> KeyId {
        let mut id = [0u8; KEY_ID_LEN];
        id.copy_from_slice(&self.bytes[1..WRAP_HEADER_LEN]);
        KeyId(id)
    }

    /// Unwrap with `master`; `context` must match the one used to wrap.
    pub fn unwrap(&self, master: &MasterKey, context: &[u8]) -> Result<DataKey> {
        if !crate::ct_eq(&master.id().0, &self.key_id().0) {
            return Err(CryptoError::UnknownKeyId(self.key_id().to_hex()));
        }
        let (header, rest) = self.bytes.split_at(WRAP_HEADER_LEN);
        let (nonce, ct) = rest.split_at(NONCE_LEN);
        let aad = build_aad(WRAP_DOMAIN, header, context);
        let cipher = XChaCha20Poly1305::new(Key::from_slice(master.as_bytes()));
        let pt = Zeroizing::new(
            cipher
                .decrypt(XNonce::from_slice(nonce), Payload { msg: ct, aad: &aad })
                .map_err(|_| CryptoError::Decrypt)?,
        );
        let arr: [u8; KEY_LEN] = pt
            .as_slice()
            .try_into()
            .map_err(|_| CryptoError::Malformed)?;
        Ok(DataKey { bytes: arr })
    }

    /// Unwrap using whichever keyring key matches [`key_id`](Self::key_id).
    pub fn unwrap_with_keyring(&self, ring: &Keyring, context: &[u8]) -> Result<DataKey> {
        let id = self.key_id();
        let master = ring
            .get(&id)
            .ok_or_else(|| CryptoError::UnknownKeyId(id.to_hex()))?;
        self.unwrap(master, context)
    }

    /// True if this key is not wrapped by the keyring's primary key.
    pub fn needs_rewrap(&self, ring: &Keyring) -> bool {
        self.key_id() != ring.primary_id()
    }

    /// Re-wrap under the keyring's primary key (master-key rotation). The data
    /// key itself, and therefore all data encrypted with it, is unchanged.
    pub fn rewrap(&self, ring: &Keyring, context: &[u8]) -> Result<WrappedDataKey> {
        self.unwrap_with_keyring(ring, context)?
            .wrap_with_keyring(ring, context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypt_roundtrip() {
        let dk = DataKey::generate();
        for msg in [&b""[..], b"hello", &vec![0xabu8; 100_000]] {
            let ct = dk.encrypt(msg, b"user:1|blob:abc").unwrap();
            assert_eq!(ct[0], CIPHERTEXT_VERSION);
            assert_eq!(ct.len(), 1 + NONCE_LEN + msg.len() + TAG_LEN);
            assert_eq!(dk.decrypt(&ct, b"user:1|blob:abc").unwrap(), msg);
        }
    }

    #[test]
    fn nonces_are_unique() {
        let dk = DataKey::generate();
        let a = dk.encrypt(b"same", b"").unwrap();
        let b = dk.encrypt(b"same", b"").unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn tamper_detection_every_bit() {
        let dk = DataKey::generate();
        let ct = dk.encrypt(b"secret token", b"aad").unwrap();
        for byte in 0..ct.len() {
            for bit in 0..8 {
                let mut t = ct.clone();
                t[byte] ^= 1 << bit;
                assert!(
                    dk.decrypt(&t, b"aad").is_err(),
                    "flip at {byte}:{bit} accepted"
                );
            }
        }
        assert!(dk.decrypt(&ct[..ct.len() - 1], b"aad").is_err());
        assert!(matches!(
            dk.decrypt(&ct[..10], b"aad"),
            Err(CryptoError::Malformed)
        ));
        assert!(matches!(
            dk.decrypt(&[], b"aad"),
            Err(CryptoError::Malformed)
        ));
    }

    #[test]
    fn wrong_aad_and_wrong_key_fail() {
        let dk = DataKey::generate();
        let ct = dk.encrypt(b"mail", b"user:1|blob:abc").unwrap();
        assert!(matches!(
            dk.decrypt(&ct, b"user:2|blob:abc"),
            Err(CryptoError::Decrypt)
        ));
        assert!(dk.decrypt(&ct, b"").is_err());
        assert!(matches!(
            DataKey::generate().decrypt(&ct, b"user:1|blob:abc"),
            Err(CryptoError::Decrypt)
        ));
    }

    #[test]
    fn unknown_version_rejected() {
        let dk = DataKey::generate();
        let mut ct = dk.encrypt(b"x", b"").unwrap();
        ct[0] = 9;
        assert!(matches!(
            dk.decrypt(&ct, b""),
            Err(CryptoError::UnsupportedVersion(9))
        ));
    }

    #[test]
    fn wrap_roundtrip_and_format() {
        let mk = MasterKey::generate();
        let dk = DataKey::generate();
        let w = dk.wrap(&mk, b"user-42").unwrap();
        assert_eq!(w.as_bytes().len(), WRAPPED_LEN);
        assert_eq!(w.version(), WRAPPED_KEY_VERSION);
        assert_eq!(w.key_id(), mk.id());
        let parsed = WrappedDataKey::from_bytes(w.as_bytes()).unwrap();
        let dk2 = parsed.unwrap(&mk, b"user-42").unwrap();
        assert_eq!(dk2.bytes, dk.bytes);
        // data encrypted before wrapping decrypts with the unwrapped key
        let ct = dk.encrypt(b"blob", b"ctx").unwrap();
        assert_eq!(dk2.decrypt(&ct, b"ctx").unwrap(), b"blob");
    }

    #[test]
    fn wrap_failures() {
        let mk = MasterKey::generate();
        let w = DataKey::generate().wrap(&mk, b"user-42").unwrap();
        // wrong context
        assert!(matches!(
            w.unwrap(&mk, b"user-43"),
            Err(CryptoError::Decrypt)
        ));
        // wrong master key
        assert!(matches!(
            w.unwrap(&MasterKey::generate(), b"user-42"),
            Err(CryptoError::UnknownKeyId(_))
        ));
        // every bit flip in nonce/ciphertext fails; header flips fail parse or id/aad check
        let bytes = w.as_bytes().to_vec();
        for byte in 0..bytes.len() {
            for bit in 0..8 {
                let mut t = bytes.clone();
                t[byte] ^= 1 << bit;
                let ok = WrappedDataKey::from_bytes(&t).and_then(|w| w.unwrap(&mk, b"user-42"));
                assert!(ok.is_err(), "flip at {byte}:{bit} accepted");
            }
        }
        assert!(WrappedDataKey::from_bytes(&bytes[..bytes.len() - 1]).is_err());
        assert!(WrappedDataKey::from_bytes(&[]).is_err());
    }

    #[test]
    fn forged_key_id_still_fails() {
        // Same key id but different key material can't happen in practice; check
        // that the key id is authenticated by swapping it to another real key's id.
        let a = MasterKey::generate();
        let b = MasterKey::generate();
        let w = DataKey::generate().wrap(&a, b"u").unwrap();
        let mut t = w.as_bytes().to_vec();
        t[1..9].copy_from_slice(&b.id().0);
        let forged = WrappedDataKey::from_bytes(&t).unwrap();
        assert!(forged.unwrap(&b, b"u").is_err());
    }

    #[test]
    fn keyring_rewrap() {
        let old = MasterKey::generate();
        let mut ring = Keyring::new(old.clone());
        let dk = DataKey::generate();
        let ct = dk.encrypt(b"oauth-token", b"user-1|token").unwrap();
        let w_old = dk.wrap_with_keyring(&ring, b"user-1").unwrap();
        assert!(!w_old.needs_rewrap(&ring));

        let new = MasterKey::generate();
        ring.rotate_to(new.clone());
        assert!(w_old.needs_rewrap(&ring));
        // old wrap still opens through the keyring
        let dk_old = w_old.unwrap_with_keyring(&ring, b"user-1").unwrap();
        assert_eq!(
            dk_old.decrypt(&ct, b"user-1|token").unwrap(),
            b"oauth-token"
        );

        let w_new = w_old.rewrap(&ring, b"user-1").unwrap();
        assert_eq!(w_new.key_id(), new.id());
        assert!(!w_new.needs_rewrap(&ring));
        let dk_new = w_new.unwrap(&new, b"user-1").unwrap();
        assert_eq!(
            dk_new.decrypt(&ct, b"user-1|token").unwrap(),
            b"oauth-token"
        );

        // a keyring without the old key cannot open the old wrap
        let only_new = Keyring::new(new);
        assert!(matches!(
            w_old.unwrap_with_keyring(&only_new, b"user-1"),
            Err(CryptoError::UnknownKeyId(_))
        ));
    }

    #[test]
    fn debug_redacts() {
        assert_eq!(
            format!("{:?}", DataKey::from_bytes([9; 32])),
            "DataKey(<redacted>)"
        );
    }
}
