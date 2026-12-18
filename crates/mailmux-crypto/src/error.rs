use thiserror::Error;

/// Errors from this crate. Decryption failures are deliberately opaque.
#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("invalid key material: {0}")]
    InvalidKey(String),
    #[error("invalid recovery key: {0}")]
    InvalidRecoveryKey(&'static str),
    #[error("unsupported format version {0}")]
    UnsupportedVersion(u8),
    #[error("malformed ciphertext")]
    Malformed,
    #[error("decryption failed (wrong key, wrong context or tampered data)")]
    Decrypt,
    #[error("unknown master key id {0}")]
    UnknownKeyId(String),
    #[error("encryption failed")]
    Encrypt,
    #[error("password hashing error: {0}")]
    Password(String),
    #[error("totp error: {0}")]
    Totp(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, CryptoError>;
