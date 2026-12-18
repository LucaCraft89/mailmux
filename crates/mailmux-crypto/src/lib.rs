//! Cryptographic building blocks for Mailmux.
//!
//! * [`MasterKey`]: the server master key (key file, env var or docker secret),
//!   with a human-friendly [recovery key](MasterKey::to_recovery_key) export.
//! * [`DataKey`]: per-user data keys, wrapped by the master key
//!   ([`WrappedDataKey`]) and used to encrypt mail blobs and OAuth tokens.
//! * [`Keyring`]: several master keys by [`KeyId`], for master-key rotation.
//! * [`hash_password`] / [`verify_password`]: argon2id PHC strings.
//! * [`TotpSecret`]: RFC 6238 two-factor codes.
//!
//! All primitives come from maintained RustCrypto crates; nothing here
//! implements a primitive itself.

mod envelope;
mod error;
mod master;
mod password;
mod totp;

pub use envelope::{DataKey, WrappedDataKey, CIPHERTEXT_VERSION, WRAPPED_KEY_VERSION};
pub use error::{CryptoError, Result};
pub use master::{KeyId, Keyring, MasterKey, MASTER_KEY_ENV, MASTER_KEY_FILE_ENV};
pub use password::{hash_password, verify_password};
pub use totp::TotpSecret;

/// Length in bytes of every symmetric key in this crate.
pub const KEY_LEN: usize = 32;

/// Constant-time equality for byte slices (length is not secret).
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    use subtle::ConstantTimeEq;
    a.len() == b.len() && bool::from(a.ct_eq(b))
}
