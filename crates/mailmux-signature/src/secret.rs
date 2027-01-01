//! The user's own OpenPGP keys, and the mail encrypted to them.

use std::io::Read;

use chrono::{DateTime, Utc};
use pgp::composed::{
    ArmorOptions, Deserializable, DecryptionOptions, EncryptionCaps, KeyType, Message, SecretKeyParamsBuilder, SignedPublicKey, SignedSecretKey, SubkeyParamsBuilder, TheRing,
};
use pgp::crypto::ecc_curve::ECCCurve;
use pgp::crypto::sym::SymmetricKeyAlgorithm;
use pgp::errors::Error;
use pgp::packet::Signature;
use pgp::ser::Serialize;
use pgp::types::{KeyDetails, Password, SigningKey};
use zeroize::Zeroizing;

use crate::pgp as public;
use crate::{Check, Kind, Status};

/// Most of a decrypted message that is read: a few bytes can unpack to a lot.
const MAX_OPENED: u64 = 100 << 20;
/// Compressed or encrypted in itself more often than this is no mail.
const LAYERS: usize = 4;

/// A key of the user's, without its passphrase.
#[derive(Clone)]
pub struct SecretKey {
    pub fingerprint: String,
    pub addresses: Vec<String>,
    pub created_at: Option<DateTime<Utc>>,
    /// The public half, to be handed out.
    pub public: String,
    pub bytes: Zeroizing<Vec<u8>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyError {
    /// Not an OpenPGP key.
    Unreadable,
    /// The half that others have.
    PublicOnly,
    /// Locked, and not with this passphrase.
    Passphrase,
    /// It can only sign, or that part of it is kept elsewhere.
    CannotDecrypt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenError {
    /// For none of the keys.
    NoKey,
    /// Nothing would show whether it was changed on the way.
    Unprotected,
    /// Cut off or changed.
    Damaged,
}

/// What was in an encrypted message.
#[derive(Debug)]
pub struct Opened {
    pub content: Vec<u8>,
    signatures: Vec<Signature>,
}

impl Opened {
    pub fn is_signed(&self) -> bool {
        !self.signatures.is_empty()
    }

    /// Who signed it, as [`crate::check`] has it; None when nobody did.
    pub fn check(&self, from: &str, received: DateTime<Utc>, keys: &[Vec<u8>]) -> Option<Check> {
        if self.signatures.is_empty() {
            return None;
        }
        let run = || public::check_all(&self.signatures, &self.content, from, received, keys);
        Some(std::panic::catch_unwind(run).unwrap_or_else(|_| Check::new(Kind::Openpgp, Status::Unsupported)))
    }
}

/// Reads the user's key from a file, armoured or not, and unlocks it.
pub fn read_key(file: &[u8], passphrase: &str) -> Result<SecretKey, KeyError> {
    if file.len() > public::MAX_KEY {
        return Err(KeyError::Unreadable);
    }
    let read = || {
        let armored = find(file, b"-----BEGIN PGP PRIVATE KEY BLOCK-----");
        let key = match armored {
            Some(at) => SignedSecretKey::from_armor_single(&file[at..]).ok().map(|(k, _)| k),
            None => SignedSecretKey::from_bytes(file).ok(),
        };
        let mut key = key.ok_or_else(|| {
            let public = find(file, b"-----BEGIN PGP PUBLIC KEY BLOCK-----").is_some() || pgp::composed::SignedPublicKey::from_bytes(file).is_ok();
            if public { KeyError::PublicOnly } else { KeyError::Unreadable }
        })?;
        key.verify_bindings().map_err(|_| KeyError::Unreadable)?;
        unlock(&mut key, passphrase)?;
        known(&key)
    };
    std::panic::catch_unwind(read).unwrap_or(Err(KeyError::Unreadable))
}

/// Takes the passphrase off. Parts that are kept elsewhere (a smart card, or
/// a primary key left offline) stay as they are, if one that decrypts is here.
fn unlock(key: &mut SignedSecretKey, passphrase: &str) -> Result<(), KeyError> {
    let pw = Password::from(passphrase);
    let (mut can, mut locked) = (false, false);
    let decrypts = |k: &pgp::types::SecretParams, alg: pgp::crypto::public_key::PublicKeyAlgorithm| !k.is_encrypted() && alg.can_encrypt();
    let _ = key.primary_key.remove_password(&pw);
    locked |= key.primary_key.secret_params().is_encrypted();
    can |= decrypts(key.primary_key.secret_params(), key.primary_key.algorithm());
    for sub in &mut key.secret_subkeys {
        let _ = sub.key.remove_password(&pw);
        locked |= sub.key.secret_params().is_encrypted();
        can |= decrypts(sub.key.secret_params(), sub.key.algorithm());
    }
    match (can, locked) {
        (true, _) => Ok(()),
        (false, true) => Err(KeyError::Passphrase),
        (false, false) => Err(KeyError::CannotDecrypt),
    }
}

fn known(key: &SignedSecretKey) -> Result<SecretKey, KeyError> {
    let half = key.to_public_key();
    Ok(SecretKey {
        fingerprint: hex::encode_upper(half.fingerprint().as_bytes()),
        addresses: public::addresses(&half),
        created_at: DateTime::from_timestamp(i64::from(half.primary_key.created_at().as_secs()), 0),
        public: half.to_armored_string(ArmorOptions::default()).map_err(|_| KeyError::Unreadable)?,
        bytes: Zeroizing::new(key.to_bytes().map_err(|_| KeyError::Unreadable)?),
    })
}

/// A new key for `address`, of the kind every OpenPGP program can read.
pub fn new_key(name: &str, address: &str) -> Result<SecretKey, KeyError> {
    let name: String = name.chars().filter(|c| !c.is_control() && !"<>()\"".contains(*c)).take(100).collect();
    let id = match name.trim() {
        "" => address.to_string(),
        n => format!("{n} <{address}>"),
    };
    let make = || {
        let sub = SubkeyParamsBuilder::default()
            .key_type(KeyType::ECDH(ECCCurve::Curve25519Legacy))
            .can_encrypt(EncryptionCaps::All)
            .build()
            .ok()?;
        SecretKeyParamsBuilder::default()
            .key_type(KeyType::Ed25519Legacy)
            .can_certify(true)
            .can_sign(true)
            .primary_user_id(id)
            .preferred_symmetric_algorithms([SymmetricKeyAlgorithm::AES256, SymmetricKeyAlgorithm::AES128].into_iter().collect())
            .preferred_hash_algorithms([pgp::crypto::hash::HashAlgorithm::Sha512, pgp::crypto::hash::HashAlgorithm::Sha256].into_iter().collect())
            .subkeys(vec![sub])
            .build()
            .ok()?
            .generate(&mut rand::rng())
            .ok()
    };
    known(&make().ok_or(KeyError::Unreadable)?)
}

/// The whole key in a file for another program, locked with `passphrase`.
pub fn export(bytes: &[u8], passphrase: &str) -> Result<String, KeyError> {
    let pw = Password::from(passphrase);
    let mut key = SignedSecretKey::from_bytes(bytes).map_err(|_| KeyError::Unreadable)?;
    let mut rng = rand::rng();
    if !key.primary_key.secret_params().is_encrypted() {
        key.primary_key.set_password(&mut rng, &pw).map_err(|_| KeyError::Unreadable)?;
    }
    for sub in &mut key.secret_subkeys {
        if !sub.key.secret_params().is_encrypted() {
            sub.key.set_password(&mut rng, &pw).map_err(|_| KeyError::Unreadable)?;
        }
    }
    key.to_armored_string(ArmorOptions::default()).map_err(|_| KeyError::Unreadable)
}

/// Opens an encrypted message with whichever of `keys` it is for. Nothing of
/// one that was changed on the way is handed out.
pub fn open(data: &[u8], keys: &[impl AsRef<[u8]>]) -> Result<Opened, OpenError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| open_inner(data, keys))).unwrap_or(Err(OpenError::Damaged))
}

fn open_inner(data: &[u8], keys: &[impl AsRef<[u8]>]) -> Result<Opened, OpenError> {
    let keys: Vec<SignedSecretKey> = keys.iter().filter_map(|k| SignedSecretKey::from_bytes(k.as_ref()).ok()).collect();
    let damaged = |_| OpenError::Damaged;
    let mut msg = match find(data, b"-----BEGIN PGP MESSAGE-----") {
        Some(at) => Message::from_armor(&data[at..]).map_err(damaged)?.0,
        None => Message::from_bytes(data).map_err(damaged)?,
    };
    let none = Password::empty();
    let mut encrypted = false;
    for _ in 0..LAYERS {
        if let Message::Encrypted { edata, .. } = &msg {
            if matches!(edata, pgp::composed::Edata::SymEncryptedData { .. }) {
                return Err(OpenError::Unprotected);
            }
            let ring = TheRing {
                secret_keys: keys.iter().collect(),
                key_passwords: vec![&none],
                // What newer versions of GnuPG write to each other.
                decrypt_options: DecryptionOptions::new().enable_gnupg_aead(),
                ..Default::default()
            };
            msg = match msg.decrypt_the_ring(ring, true) {
                Ok((m, _)) => m,
                Err(Error::MissingKey) => return Err(OpenError::NoKey),
                Err(_) => return Err(OpenError::Damaged),
            };
            encrypted = true;
        } else if msg.is_compressed() {
            msg = msg.decompress().map_err(damaged)?;
        } else {
            break;
        }
    }
    if !encrypted || msg.is_compressed() || msg.is_encrypted() {
        return Err(OpenError::Damaged);
    }
    let mut content = Vec::new();
    let n = (&mut msg).take(MAX_OPENED + 1).read_to_end(&mut content).map_err(|_| OpenError::Damaged)?;
    if n as u64 > MAX_OPENED {
        return Err(OpenError::Damaged);
    }
    let mut signatures = Vec::new();
    if let Message::Signed { reader, .. } = &msg {
        for i in 0..reader.num_signatures().unwrap_or(0).min(public::MOST) {
            if let Ok(Some(s)) = reader.signature(i) {
                signatures.push(s.clone());
            }
        }
    }
    Ok(Opened { content, signatures })
}

/// Encrypts `content` to the keys in `to` and `hidden` (public halves); the
/// message names the first but not the second. Signed with `signer`, one of
/// the user's own, when that can sign. None when one of the keys cannot be
/// encrypted to.
pub fn seal(content: Vec<u8>, to: &[impl AsRef<[u8]>], hidden: &[impl AsRef<[u8]>], signer: Option<&[u8]>) -> Option<String> {
    let run = || seal_inner(content, to, hidden, signer);
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).ok().flatten()
}

fn seal_inner(content: Vec<u8>, to: &[impl AsRef<[u8]>], hidden: &[impl AsRef<[u8]>], signer: Option<&[u8]>) -> Option<String> {
    use public::Encrypts::{Primary, Sub};
    if to.is_empty() && hidden.is_empty() {
        return None;
    }
    let now = Utc::now().timestamp();
    let mut rng = rand::rng();
    // The form that every program reads; GnuPG knows no newer standard one.
    let mut b = pgp::composed::MessageBuilder::from_bytes("", content).seipd_v1(&mut rng, SymmetricKeyAlgorithm::AES256);
    for k in to {
        let k = SignedPublicKey::from_bytes(k.as_ref()).ok()?;
        match public::encrypts(&k, now)? {
            Primary(k) => b.encrypt_to_key(&mut rng, k),
            Sub(k) => b.encrypt_to_key(&mut rng, k),
        }
        .ok()?;
    }
    for k in hidden {
        let k = SignedPublicKey::from_bytes(k.as_ref()).ok()?;
        match public::encrypts(&k, now)? {
            Primary(k) => b.encrypt_to_key_anonymous(&mut rng, k),
            Sub(k) => b.encrypt_to_key_anonymous(&mut rng, k),
        }
        .ok()?;
    }
    let signer = signer.and_then(|k| SignedSecretKey::from_bytes(k).ok());
    if let Some(key) = signer.as_ref().and_then(|k| signing_part(k, now)) {
        b.sign(key, Password::empty(), key.hash_alg());
    }
    b.to_armored_string(&mut rng, ArmorOptions::default()).ok()
}

/// The part of the user's key that signs, if it is here.
fn signing_part(key: &SignedSecretKey, now: i64) -> Option<&dyn SigningKey> {
    let half = key.to_public_key();
    let sub = key.secret_subkeys.iter().find(|s| {
        let print = s.key.fingerprint();
        let public = half.public_subkeys.iter().find(|p| p.key.fingerprint() == print);
        !s.key.secret_params().is_encrypted() && public.is_some_and(|p| public::usable(&half, Some(p), now).is_ok())
    });
    if let Some(s) = sub {
        return Some(&s.key);
    }
    let here = !key.primary_key.secret_params().is_encrypted();
    (here && public::usable(&half, None, now).is_ok()).then_some(&key.primary_key)
}

fn find(data: &[u8], what: &[u8]) -> Option<usize> {
    // Programs put a few lines above it at most.
    data[..data.len().min(8 << 10)].windows(what.len()).position(|w| w == what)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(to: &SecretKey, by: Option<&SecretKey>, text: &str) -> Vec<u8> {
        let to = SignedSecretKey::from_bytes(&to.bytes[..]).unwrap().to_public_key();
        let mut rng = rand::rng();
        let mut b = pgp::composed::MessageBuilder::from_bytes("", text.as_bytes().to_vec()).seipd_v1(&mut rng, pgp::crypto::sym::SymmetricKeyAlgorithm::AES256);
        b.encrypt_to_key(&mut rng, &to.public_subkeys[0]).unwrap();
        b.compression(pgp::types::CompressionAlgorithm::ZLIB);
        let by = by.map(|k| SignedSecretKey::from_bytes(&k.bytes[..]).unwrap());
        if let Some(k) = &by {
            b.sign(&k.primary_key, Password::empty(), pgp::crypto::hash::HashAlgorithm::Sha256);
        }
        b.to_vec(&mut rng).unwrap()
    }

    #[test]
    fn a_new_key_opens_what_is_sent_to_it() {
        let (me, anna, other) = (new_key("Me <x>", "me@x.example").unwrap(), new_key("", "anna@x.example").unwrap(), new_key("", "o@x.example").unwrap());
        assert_eq!((me.addresses.as_slice(), anna.addresses.as_slice()), (["me@x.example".to_string()].as_slice(), ["anna@x.example".to_string()].as_slice()));
        let sealed = message(&me, Some(&anna), "The hut is ours.");
        let got = open(&sealed, &[&other.bytes[..], &me.bytes[..]]).unwrap();
        assert_eq!(got.content, b"The hut is ours.");
        let keys = public::keys_for(anna.public.as_bytes(), "anna@x.example");
        let keys: Vec<Vec<u8>> = keys.into_iter().map(|k| k.bytes).collect();
        let status = |from: &str, keys: &[Vec<u8>]| got.check(from, Utc::now(), keys).unwrap().status;
        assert_eq!(status("anna@x.example", &keys), Status::Valid);
        assert_eq!(status("eve@x.example", &keys), Status::OtherAddress);
        assert_eq!(status("anna@x.example", &[]), Status::NoKey);
        assert!(open(&message(&me, None, "x"), &[&me.bytes[..]]).unwrap().check("anna@x.example", Utc::now(), &keys).is_none());

        assert_eq!(open(&sealed, &[&other.bytes[..]]).unwrap_err(), OpenError::NoKey);
        assert_eq!(open(b"nothing", &[&me.bytes[..]]).unwrap_err(), OpenError::Damaged);
        for at in [sealed.len() - 1, sealed.len() - 40, sealed.len() / 2] {
            let mut bad = sealed.clone();
            bad[at] ^= 1;
            assert!(open(&bad, &[&me.bytes[..]]).is_err(), "{at}");
        }
        assert!(open(&sealed[..sealed.len() - 30], &[&me.bytes[..]]).is_err());
    }

    #[test]
    fn a_key_goes_out_locked_and_comes_back() {
        let me = new_key("Me", "me@x.example").unwrap();
        let file = export(&me.bytes, "correct horse").unwrap();
        assert_eq!(read_key(file.as_bytes(), "wrong").err(), Some(KeyError::Passphrase));
        let back = read_key(format!("My key:\n\n{file}").as_bytes(), "correct horse").unwrap();
        assert_eq!((&back.fingerprint, &back.addresses), (&me.fingerprint, &me.addresses));
        assert_eq!(open(&message(&me, None, "hi"), &[&back.bytes[..]]).unwrap().content, b"hi");
        assert_eq!(read_key(me.public.as_bytes(), "").err(), Some(KeyError::PublicOnly));
        assert_eq!(read_key(b"Hello", "").err(), Some(KeyError::Unreadable));
    }

    #[test]
    fn sealed_for_everyone_it_goes_to() {
        let (me, anna, bcc, other) = (new_key("", "me@x.example").unwrap(), new_key("", "anna@x.example").unwrap(), new_key("", "b@x.example").unwrap(), new_key("", "o@x.example").unwrap());
        let half = |k: &SecretKey, a: &str| public::keys_for(k.public.as_bytes(), a).remove(0).bytes;
        let (mine, annas) = (half(&me, "me@x.example"), half(&anna, "anna@x.example"));
        assert!(public::can_encrypt_to(&annas) && !public::can_encrypt_to(b"x"));
        let sealed = seal(b"The hut is ours.".to_vec(), &[&mine, &annas], &[half(&bcc, "b@x.example")], Some(&me.bytes)).unwrap();
        for k in [&me, &anna, &bcc] {
            let got = open(sealed.as_bytes(), &[&k.bytes[..]]).unwrap();
            assert_eq!(got.content, b"The hut is ours.");
            assert_eq!(got.check("me@x.example", Utc::now(), std::slice::from_ref(&mine)).unwrap().status, Status::Valid);
        }
        assert_eq!(open(sealed.as_bytes(), &[&other.bytes[..]]).unwrap_err(), OpenError::NoKey);
        let none: [&[u8]; 0] = [];
        assert!(!open(seal(b"x".to_vec(), &[&annas], &none, None).unwrap().as_bytes(), &[&anna.bytes[..]]).unwrap().is_signed());
        assert!(seal(b"x".to_vec(), &none, &none, None).is_none());
        assert!(seal(b"x".to_vec(), &[&b"junk"[..]], &none, None).is_none());
    }
}
