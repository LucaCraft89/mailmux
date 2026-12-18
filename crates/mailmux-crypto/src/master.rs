use std::collections::HashMap;
use std::fmt;
use std::path::Path;

use base64::Engine as _;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::error::{CryptoError, Result};
use crate::KEY_LEN;

/// Env var holding the master key as text (hex, base64 or recovery key).
pub const MASTER_KEY_ENV: &str = "MAILMUX_MASTER_KEY";
/// Env var holding a path to a key file (e.g. `/run/secrets/mailmux_master_key`).
pub const MASTER_KEY_FILE_ENV: &str = "MAILMUX_MASTER_KEY_FILE";

const RECOVERY_CHECKSUM_LEN: usize = 3;
const RECOVERY_GROUP: usize = 4;
const RECOVERY_DOMAIN: &[u8] = b"mailmux-recovery-key-v1";
const KEY_ID_DOMAIN: &[u8] = b"mailmux-master-key-id-v1";

/// Public, non-secret identifier of a master key (8 bytes of a domain-separated
/// SHA-256 of the key). Stored in every wrapped data key.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyId(pub [u8; 8]);

impl KeyId {
    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }
}

impl fmt::Display for KeyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for KeyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "KeyId({})", self.to_hex())
    }
}

/// The server master key. Zeroized on drop; `Debug` never prints it.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct MasterKey {
    bytes: [u8; KEY_LEN],
}

impl fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MasterKey(id={}, <redacted>)", self.id())
    }
}

impl MasterKey {
    /// Generate a fresh random master key from the OS CSPRNG.
    pub fn generate() -> Self {
        let mut bytes = [0u8; KEY_LEN];
        OsRng.fill_bytes(&mut bytes);
        Self { bytes }
    }

    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self { bytes }
    }

    pub fn from_slice(bytes: &[u8]) -> Result<Self> {
        let arr: [u8; KEY_LEN] = bytes.try_into().map_err(|_| {
            CryptoError::InvalidKey(format!("expected {KEY_LEN} bytes, got {}", bytes.len()))
        })?;
        Ok(Self { bytes: arr })
    }

    pub(crate) fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.bytes
    }

    /// Stable public identifier of this key.
    pub fn id(&self) -> KeyId {
        let mut h = Sha256::new();
        h.update(KEY_ID_DOMAIN);
        h.update(self.bytes);
        let d = h.finalize();
        let mut id = [0u8; 8];
        id.copy_from_slice(&d[..8]);
        KeyId(id)
    }

    /// Parse a textual key: 64 hex chars, base64 (standard or URL-safe, padded
    /// or not) of 32 bytes, or a recovery key. Surrounding whitespace is ignored.
    pub fn from_secret_str(s: &str) -> Result<Self> {
        let s = s.trim();
        if s.is_empty() {
            return Err(CryptoError::InvalidKey("empty key".into()));
        }
        if s.len() == KEY_LEN * 2 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
            let raw =
                Zeroizing::new(hex::decode(s).map_err(|e| CryptoError::InvalidKey(e.to_string()))?);
            return Self::from_slice(&raw);
        }
        use base64::engine::general_purpose::{
            STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD,
        };
        for engine in [&STANDARD, &STANDARD_NO_PAD, &URL_SAFE, &URL_SAFE_NO_PAD] {
            if let Ok(raw) = engine.decode(s) {
                let raw = Zeroizing::new(raw);
                if raw.len() == KEY_LEN {
                    return Self::from_slice(&raw);
                }
            }
        }
        if s.contains('-') || s.len() >= 50 {
            return Self::from_recovery_key(s);
        }
        Err(CryptoError::InvalidKey(
            "expected 32 raw bytes, 64 hex chars, base64 or a recovery key".into(),
        ))
    }

    /// Load a key file: exactly 32 raw bytes, or text accepted by
    /// [`from_secret_str`](Self::from_secret_str).
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self> {
        let data = Zeroizing::new(std::fs::read(path.as_ref())?);
        if data.len() == KEY_LEN {
            return Self::from_slice(&data);
        }
        let text = std::str::from_utf8(&data).map_err(|_| {
            CryptoError::InvalidKey("key file is neither 32 raw bytes nor text".into())
        })?;
        Self::from_secret_str(text)
    }

    /// Read the key from the named environment variable.
    pub fn from_env_var(name: &str) -> Result<Self> {
        let v = Zeroizing::new(std::env::var(name).map_err(|_| {
            CryptoError::InvalidKey(format!("environment variable {name} not set"))
        })?);
        Self::from_secret_str(&v)
    }

    /// Standard lookup: `MAILMUX_MASTER_KEY_FILE` (path, e.g. a docker secret)
    /// first, then `MAILMUX_MASTER_KEY`. Returns `Ok(None)` if neither is set.
    pub fn from_environment() -> Result<Option<Self>> {
        if let Some(path) = std::env::var_os(MASTER_KEY_FILE_ENV) {
            return Self::from_file(path).map(Some);
        }
        if std::env::var_os(MASTER_KEY_ENV).is_some() {
            return Self::from_env_var(MASTER_KEY_ENV).map(Some);
        }
        Ok(None)
    }

    /// Write the key to `path` as hex text (mode 0600 on Unix). Fails if the
    /// file exists.
    pub fn write_key_file(&self, path: impl AsRef<Path>) -> Result<()> {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(path)?;
        let text = Zeroizing::new(hex::encode(self.bytes));
        f.write_all(text.as_bytes())?;
        f.write_all(b"\n")?;
        f.sync_all()?;
        Ok(())
    }

    /// Human-friendly recovery key: RFC 4648 base32 of key || 3-byte checksum,
    /// 56 characters in 14 dash-separated groups of four.
    pub fn to_recovery_key(&self) -> Zeroizing<String> {
        let mut buf = Zeroizing::new([0u8; KEY_LEN + RECOVERY_CHECKSUM_LEN]);
        buf[..KEY_LEN].copy_from_slice(&self.bytes);
        buf[KEY_LEN..].copy_from_slice(&recovery_checksum(&self.bytes));
        let enc = Zeroizing::new(data_encoding::BASE32_NOPAD.encode(&buf[..]));
        let mut out = Zeroizing::new(String::with_capacity(
            enc.len() + enc.len() / RECOVERY_GROUP,
        ));
        for (i, c) in enc.chars().enumerate() {
            if i > 0 && i % RECOVERY_GROUP == 0 {
                out.push('-');
            }
            out.push(c);
        }
        out
    }

    /// Parse a recovery key. Case, dashes and whitespace are ignored, and the
    /// look-alikes `0`/`1`/`8` are read as `O`/`I`/`B`. A wrong character is
    /// detected by the checksum.
    pub fn from_recovery_key(s: &str) -> Result<Self> {
        let mut norm = Zeroizing::new(String::with_capacity(s.len()));
        for c in s.chars() {
            match c {
                '-' | ' ' | '\t' | '\n' | '\r' => {}
                '0' => norm.push('O'),
                '1' => norm.push('I'),
                '8' => norm.push('B'),
                c if c.is_ascii_alphanumeric() => norm.push(c.to_ascii_uppercase()),
                _ => return Err(CryptoError::InvalidRecoveryKey("invalid character")),
            }
        }
        let raw = Zeroizing::new(
            data_encoding::BASE32_NOPAD
                .decode(norm.as_bytes())
                .map_err(|_| CryptoError::InvalidRecoveryKey("not valid base32 or wrong length"))?,
        );
        if raw.len() != KEY_LEN + RECOVERY_CHECKSUM_LEN {
            return Err(CryptoError::InvalidRecoveryKey("wrong length"));
        }
        let (key, sum) = raw.split_at(KEY_LEN);
        if !crate::ct_eq(sum, &recovery_checksum(key)) {
            return Err(CryptoError::InvalidRecoveryKey("checksum mismatch (typo?)"));
        }
        Self::from_slice(key)
    }
}

fn recovery_checksum(key: &[u8]) -> [u8; RECOVERY_CHECKSUM_LEN] {
    let mut h = Sha256::new();
    h.update(RECOVERY_DOMAIN);
    h.update(key);
    let d = h.finalize();
    let mut out = [0u8; RECOVERY_CHECKSUM_LEN];
    out.copy_from_slice(&d[..RECOVERY_CHECKSUM_LEN]);
    out
}

/// A set of master keys for rotation: new wraps use the primary key, unwraps
/// select the key named by the wrapped key's [`KeyId`].
#[derive(Debug, Clone)]
pub struct Keyring {
    primary: KeyId,
    keys: HashMap<KeyId, MasterKey>,
}

impl Keyring {
    pub fn new(primary: MasterKey) -> Self {
        let id = primary.id();
        let mut keys = HashMap::new();
        keys.insert(id, primary);
        Self { primary: id, keys }
    }

    /// Add an older key that can still unwrap existing data keys.
    pub fn add_legacy(&mut self, key: MasterKey) -> KeyId {
        let id = key.id();
        self.keys.entry(id).or_insert(key);
        id
    }

    /// Make `key` the primary key (the old primary stays available for unwrap).
    pub fn rotate_to(&mut self, key: MasterKey) -> KeyId {
        let id = key.id();
        self.keys.entry(id).or_insert(key);
        self.primary = id;
        id
    }

    pub fn primary_id(&self) -> KeyId {
        self.primary
    }

    pub fn primary(&self) -> &MasterKey {
        &self.keys[&self.primary]
    }

    pub fn get(&self, id: &KeyId) -> Option<&MasterKey> {
        self.keys.get(id)
    }

    pub fn key_ids(&self) -> impl Iterator<Item = &KeyId> {
        self.keys.keys()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_key_roundtrip_and_format() {
        let k = MasterKey::generate();
        let rk = k.to_recovery_key();
        assert_eq!(rk.len(), 56 + 13);
        assert_eq!(rk.split('-').count(), 14);
        assert!(rk.split('-').all(|g| g.len() == 4));
        let back = MasterKey::from_recovery_key(&rk).unwrap();
        assert_eq!(back.as_bytes(), k.as_bytes());
        // lower case, spaces instead of dashes
        let loose = rk.to_lowercase().replace('-', " ");
        assert_eq!(
            MasterKey::from_recovery_key(&loose).unwrap().as_bytes(),
            k.as_bytes()
        );
        // also accepted via from_secret_str
        assert_eq!(
            MasterKey::from_secret_str(&rk).unwrap().as_bytes(),
            k.as_bytes()
        );
    }

    #[test]
    fn recovery_key_detects_typos() {
        let k = MasterKey::from_bytes([7u8; 32]);
        let rk = k.to_recovery_key();
        let chars: Vec<char> = rk.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            if c == '-' {
                continue;
            }
            for repl in ['A', 'Q', 'Z', '7'] {
                if repl == c {
                    continue;
                }
                let mut t = chars.clone();
                t[i] = repl;
                let s: String = t.into_iter().collect();
                assert!(
                    MasterKey::from_recovery_key(&s).is_err(),
                    "typo at {i} not detected"
                );
            }
        }
        // transposition of two adjacent different characters
        let mut t = chars.clone();
        let i = (0..t.len() - 1)
            .find(|&i| t[i] != '-' && t[i + 1] != '-' && t[i] != t[i + 1])
            .unwrap();
        t.swap(i, i + 1);
        assert!(MasterKey::from_recovery_key(&t.into_iter().collect::<String>()).is_err());
        // truncation
        assert!(MasterKey::from_recovery_key(&rk[..rk.len() - 5]).is_err());
        assert!(MasterKey::from_recovery_key("!!!!").is_err());
    }

    #[test]
    fn parse_text_formats() {
        let k = MasterKey::generate();
        let hex_s = hex::encode(k.as_bytes());
        use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
        for s in [
            hex_s.clone(),
            format!("  {}\n", hex_s.to_uppercase()),
            STANDARD.encode(k.as_bytes()),
            URL_SAFE_NO_PAD.encode(k.as_bytes()),
        ] {
            assert_eq!(
                MasterKey::from_secret_str(&s).unwrap().as_bytes(),
                k.as_bytes(),
                "{s}"
            );
        }
        assert!(MasterKey::from_secret_str("").is_err());
        assert!(MasterKey::from_secret_str("abcd").is_err());
        assert!(MasterKey::from_secret_str(&hex::encode([1u8; 16])).is_err());
    }

    #[test]
    fn key_files() {
        let dir = std::env::temp_dir().join(format!("mailmux-crypto-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let k = MasterKey::generate();

        let raw = dir.join("raw.key");
        std::fs::write(&raw, k.as_bytes()).unwrap();
        assert_eq!(MasterKey::from_file(&raw).unwrap().id(), k.id());

        let txt = dir.join("hex.key");
        let _ = std::fs::remove_file(&txt);
        k.write_key_file(&txt).unwrap();
        assert!(k.write_key_file(&txt).is_err(), "must not overwrite");
        assert_eq!(MasterKey::from_file(&txt).unwrap().id(), k.id());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&txt).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        let bad = dir.join("bad.key");
        std::fs::write(&bad, [0xffu8; 10]).unwrap();
        assert!(MasterKey::from_file(&bad).is_err());
        assert!(MasterKey::from_file(dir.join("missing")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn key_id_and_debug() {
        let a = MasterKey::from_bytes([1u8; 32]);
        let b = MasterKey::from_bytes([2u8; 32]);
        assert_eq!(a.id(), a.clone().id());
        assert_ne!(a.id(), b.id());
        let dbg = format!("{a:?}");
        assert!(dbg.contains("redacted"));
        assert!(!dbg.contains(&hex::encode([1u8; 32])));
    }

    #[test]
    fn keyring_rotation() {
        let old = MasterKey::generate();
        let new = MasterKey::generate();
        let mut ring = Keyring::new(old.clone());
        assert_eq!(ring.primary_id(), old.id());
        ring.rotate_to(new.clone());
        assert_eq!(ring.primary_id(), new.id());
        assert!(ring.get(&old.id()).is_some());
        assert_eq!(ring.key_ids().count(), 2);
    }
}
