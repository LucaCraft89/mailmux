//! OpenPGP: the message only names its key, so the key must be known here.
//! rPGP checks the mathematics; which parts of a key count, and when, is
//! decided here (RFC 9580, section 10).

use chrono::{DateTime, Utc};
use pgp::composed::{Deserializable, DetachedSignature, SignedPublicKey, SignedPublicSubKey};
use pgp::crypto::hash::HashAlgorithm;
use pgp::packet::{RevocationCode, Signature, SignatureType};
use pgp::types::{KeyDetails, Tag, VerifyingKey};

use crate::{forms, plain, Check, Kind, Status};

/// Largest key file read, and most signatures looked at in one message.
pub const MAX_KEY: usize = 1 << 20;
pub(crate) const MOST: usize = 16;
/// Clocks differ; a signature from further in the future is not believed.
const SKEW: i64 = 86_400;

/// A sender's key, as it is kept.
#[derive(Debug, Clone, PartialEq)]
pub struct Key {
    pub fingerprint: String,
    pub bytes: Vec<u8>,
}

/// The keys in a published key file that belong to `address`.
pub fn keys_for(file: &[u8], address: &str) -> Vec<Key> {
    if file.len() > MAX_KEY {
        return Vec::new();
    }
    let read = || {
        let armored = file.trim_ascii_start().starts_with(b"-----BEGIN");
        let keys: Vec<SignedPublicKey> = if armored {
            SignedPublicKey::from_armor_many(file).ok()?.0.filter_map(|k| k.ok()).take(MOST).collect()
        } else {
            SignedPublicKey::from_bytes_many(file).ok()?.filter_map(|k| k.ok()).take(MOST).collect()
        };
        let mine = keys.into_iter().filter(|k| addresses(k).iter().any(|a| a.eq_ignore_ascii_case(address.trim())));
        Some(
            mine.filter_map(|k| {
                let bytes = pgp::ser::Serialize::to_bytes(&k).ok()?;
                Some(Key { fingerprint: hex::encode_upper(k.fingerprint().as_bytes()), bytes })
            })
            .collect(),
        )
    };
    std::panic::catch_unwind(read).ok().flatten().unwrap_or_default()
}

pub fn check(content: &[u8], signature: &[u8], from: &str, received: DateTime<Utc>, keys: &[Vec<u8>]) -> Check {
    let sigs: Vec<Signature> = {
        let armored = signature.trim_ascii_start().starts_with(b"-----BEGIN");
        let all = if armored {
            DetachedSignature::from_armor_many(signature).map(|(s, _)| s)
        } else {
            DetachedSignature::from_bytes_many(signature)
        };
        all.map(|s| s.filter_map(|s| s.ok()).take(MOST).map(|s| s.signature).collect()).unwrap_or_default()
    };
    check_all(&sigs, content, from, received, keys)
}

pub(crate) fn check_all(sigs: &[Signature], content: &[u8], from: &str, received: DateTime<Utc>, keys: &[Vec<u8>]) -> Check {
    let keys: Vec<SignedPublicKey> = keys.iter().filter_map(|k| SignedPublicKey::from_bytes(&k[..]).ok()).collect();
    let forms = forms(content);
    // With several signatures, the one by a known key decides.
    let mut all: Vec<Check> = sigs.iter().map(|s| check_one(s, &forms, from, received, &keys)).collect();
    all.sort_by_key(|c| match c.status {
        Status::Valid => 0,
        Status::Changed => 1,
        Status::Revoked => 2,
        Status::Expired => 3,
        Status::OtherAddress => 4,
        Status::NoKey => 5,
        _ => 6,
    });
    all.into_iter().next().unwrap_or_else(|| Check::new(Kind::Openpgp, Status::Unsupported))
}

fn check_one(sig: &Signature, forms: &[Vec<u8>], from: &str, received: DateTime<Utc>, keys: &[SignedPublicKey]) -> Check {
    let mut out = Check::new(Kind::Openpgp, Status::Unsupported);
    out.signed_at = made(sig).and_then(|t| DateTime::from_timestamp(t, 0));
    out.key = sig
        .issuer_fingerprint()
        .first()
        .map(|f| hex::encode_upper(f.as_bytes()))
        .or_else(|| sig.issuer_key_id().first().map(|k| hex::encode_upper(k.as_ref())));
    let (Some(at), true) = (made(sig), sig.hash_alg().is_some_and(strong)) else { return out };
    if !matches!(sig.typ(), Some(SignatureType::Binary | SignatureType::Text)) {
        return out;
    }
    let mut status = Status::NoKey;
    for key in keys {
        let sub = key.public_subkeys.iter().find(|s| made_by(sig, *s));
        let good = match sub {
            Some(s) => forms.iter().any(|f| sig.verify(&s.key, &f[..]).is_ok()),
            None if made_by(sig, key) => forms.iter().any(|f| sig.verify(&key.primary_key, &f[..]).is_ok()),
            None => continue,
        };
        out.addresses = addresses(key);
        out.key = Some(hex::encode_upper(key.fingerprint().as_bytes()));
        if !good {
            status = Status::Changed;
            continue;
        }
        let late = sig.signature_expiration_time().and_then(|d| d.as_secs()).is_some_and(|s| at + i64::from(s) < received.timestamp());
        status = match usable(key, sub, at) {
            _ if at > received.timestamp() + SKEW || late => Status::Expired,
            Err(s) => s,
            Ok(()) if out.addresses.iter().any(|a| a.eq_ignore_ascii_case(from.trim())) => Status::Valid,
            Ok(()) => Status::OtherAddress,
        };
        break;
    }
    out.status = status;
    out
}

fn made(sig: &Signature) -> Option<i64> {
    sig.created().map(|t| i64::from(t.as_secs()))
}

/// No MD5, SHA-1 or RIPEMD-160: two texts with one signature can be made.
fn strong(h: HashAlgorithm) -> bool {
    matches!(h, HashAlgorithm::Sha224 | HashAlgorithm::Sha256 | HashAlgorithm::Sha384 | HashAlgorithm::Sha512 | HashAlgorithm::Sha3_256 | HashAlgorithm::Sha3_512)
}

fn made_by(sig: &Signature, key: &impl KeyDetails) -> bool {
    let (ids, prints) = (sig.issuer_key_id(), sig.issuer_fingerprint());
    if !prints.is_empty() {
        return prints.iter().any(|f| **f == key.fingerprint());
    }
    ids.is_empty() || ids.iter().any(|i| **i == key.legacy_key_id())
}

/// Whether `key` (its subkey `sub`, if that signed) could sign at `at`.
pub(crate) fn usable(key: &SignedPublicKey, sub: Option<&SignedPublicSubKey>, at: i64) -> Result<(), Status> {
    let own = standing(key, at)?;
    let Some(sub) = sub else {
        // Said nothing about what the key is for: it may sign.
        let flags = own.key_flags();
        return if flags.sign() || !(flags.certify() || flags.encrypt_comms() || flags.encrypt_storage() || flags.authentication()) {
            Ok(())
        } else {
            Err(Status::Unsupported)
        };
    };
    bound(key, sub, at, |s| {
        // The subkey must agree, or anyone could claim it as theirs.
        s.key_flags().sign() && s.embedded_signature().is_some_and(|b| b.verify_primary_key_binding(&sub.key, &key.primary_key).is_ok())
    })
    .map(|_| ())
}

/// The part of `key` to encrypt to at `at`: the newest subkey meant for it,
/// else the key itself if it says so.
pub(crate) fn encrypts(key: &SignedPublicKey, at: i64) -> Option<Encrypts<'_>> {
    let own = standing(key, at).ok()?;
    let may = |s: &Signature| s.key_flags().encrypt_comms() || s.key_flags().encrypt_storage();
    let subs = key.public_subkeys.iter().filter(|s| s.key.algorithm().can_encrypt());
    let newest = subs.filter_map(|s| Some((made(bound(key, s, at, may).ok()?), s))).max_by_key(|(t, _)| *t);
    match newest {
        Some((_, s)) => Some(Encrypts::Sub(s)),
        None => (may(own) && key.primary_key.algorithm().can_encrypt()).then_some(Encrypts::Primary(key)),
    }
}

pub(crate) enum Encrypts<'a> {
    Primary(&'a SignedPublicKey),
    Sub(&'a SignedPublicSubKey),
}

/// Whether mail can be encrypted to a key, as [`keys_for`] gives it, now.
pub fn can_encrypt_to(key: &[u8]) -> bool {
    let run = || SignedPublicKey::from_bytes(key).is_ok_and(|k| encrypts(&k, chrono::Utc::now().timestamp()).is_some());
    std::panic::catch_unwind(run).unwrap_or(false)
}

/// What the key says about itself at `at`, unless it is withdrawn or expired.
fn standing(key: &SignedPublicKey, at: i64) -> Result<&Signature, Status> {
    let primary = &key.primary_key;
    let born = i64::from(primary.created_at().as_secs());
    for r in &key.details.revocation_signatures {
        if r.typ() == Some(SignatureType::KeyRevocation) && r.verify_key(primary).is_ok() && withdrawn(r, at) {
            return Err(Status::Revoked);
        }
    }
    // The newest thing the key says about itself holds.
    let own = key
        .details
        .direct_signatures
        .iter()
        .filter(|s| s.verify_key(primary).is_ok())
        .chain(key.details.users.iter().filter_map(|u| certified(primary, u)))
        .max_by_key(|s| made(s));
    let Some(own) = own else { return Err(Status::Unsupported) };
    in_time(own, born, at)?;
    Ok(own)
}

/// The newest signature that ties `sub` to the key for what `fits` asks.
fn bound<'a>(key: &SignedPublicKey, sub: &'a SignedPublicSubKey, at: i64, fits: impl Fn(&Signature) -> bool) -> Result<&'a Signature, Status> {
    let primary = &key.primary_key;
    let valid = || sub.signatures.iter().filter(|s| s.verify_subkey_binding(primary, &sub.key).is_ok());
    if valid().any(|s| s.typ() == Some(SignatureType::SubkeyRevocation) && withdrawn(s, at)) {
        return Err(Status::Revoked);
    }
    let newest = valid().filter(|s| s.typ() == Some(SignatureType::SubkeyBinding) && fits(s)).max_by_key(|s| made(s)).ok_or(Status::Unsupported)?;
    in_time(newest, i64::from(sub.key.created_at().as_secs()), at)?;
    Ok(newest)
}

/// A key replaced or retired still vouches for what it signed before; one
/// that fell into other hands does not.
fn withdrawn(r: &Signature, at: i64) -> bool {
    match r.revocation_reason_code() {
        Some(RevocationCode::KeySuperseded | RevocationCode::KeyRetired) => made(r).is_none_or(|t| t <= at),
        _ => true,
    }
}

fn in_time(own: &Signature, born: i64, at: i64) -> Result<(), Status> {
    let end = own.key_expiration_time().and_then(|d| d.as_secs()).map(|s| born + i64::from(s));
    if at < born || end.is_some_and(|e| at >= e) {
        return Err(Status::Expired);
    }
    Ok(())
}

/// The newest signature with which the key claims this name, unless it took
/// the name back since.
fn certified<'a>(primary: &(impl VerifyingKey + pgp::ser::Serialize), user: &'a pgp::types::SignedUser) -> Option<&'a Signature> {
    let own = |s: &&Signature| s.verify_certification(primary, Tag::UserId, &user.id).is_ok();
    let newest = user.signatures.iter().filter(own).max_by_key(|s| (made(s), s.typ() == Some(SignatureType::CertRevocation)))?;
    (newest.typ() != Some(SignatureType::CertRevocation)).then_some(newest)
}

/// The addresses in the names the key claims.
pub(crate) fn addresses(key: &SignedPublicKey) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for u in key.details.users.iter().take(100) {
        let Some(id) = u.id.as_str() else { continue };
        let address = match id.rsplit_once('<') {
            Some((_, a)) => a.trim_end().strip_suffix('>'),
            None => Some(id.trim()).filter(|a| !a.contains(char::is_whitespace)),
        };
        let Some(a) = address.filter(|a| a.contains('@')).and_then(plain) else { continue };
        if !out.iter().any(|o| o.eq_ignore_ascii_case(&a)) && certified(&key.primary_key, u).is_some() {
            out.push(a);
        }
    }
    out
}
