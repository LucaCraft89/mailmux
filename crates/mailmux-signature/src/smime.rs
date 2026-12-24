//! S/MIME: the sender's certificate travels with the message, and counts
//! when an authority trusted for email issued it for the From address.
//! Whether a certificate was withdrawn is not asked: that would tell its
//! issuer who reads which mail.

use std::sync::LazyLock;

use chrono::{DateTime, Utc};
use mailmux_mime::cms::{self, tlv, SignedData, Signer, SignerId, Tlv};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, SignatureVerificationAlgorithm, TrustAnchor, UnixTime};
use sha2::{Digest, Sha256, Sha384, Sha512};
use webpki::{aws_lc_rs as alg, EndEntityCert, KeyUsage};

use crate::{forms, plain, Check, Kind, Status};

static MOZILLA: LazyLock<Vec<TrustAnchor<'static>>> =
    LazyLock::new(|| anchors(include_bytes!("roots.pem")).expect("the built-in authorities are readable"));

const EMAIL_PROTECTION: &[u8] = &[0x2b, 6, 1, 5, 5, 7, 3, 4];
/// Most certificates and signatures looked at in one message.
const MOST: usize = 16;

/// The authorities that may vouch for a certificate.
#[derive(Clone)]
pub struct Roots(Vec<TrustAnchor<'static>>);

impl Default for Roots {
    fn default() -> Self {
        Self(MOZILLA.clone())
    }
}

impl Roots {
    /// Also those in `pem`, a company's own for instance.
    pub fn and(mut self, pem: &[u8]) -> Result<Self, String> {
        self.0.extend(anchors(pem)?);
        Ok(self)
    }
}

fn anchors(pem: &[u8]) -> Result<Vec<TrustAnchor<'static>>, String> {
    let certs: Vec<_> = CertificateDer::pem_slice_iter(pem).collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    if certs.is_empty() {
        return Err("no certificate in it".into());
    }
    certs.iter().map(|c| webpki::anchor_from_trusted_cert(c).map(|a| a.to_owned()).map_err(|e| e.to_string())).collect()
}

pub fn check(content: &[u8], cms: &[u8], from: &str, received: DateTime<Utc>, roots: &Roots) -> Check {
    let unsupported = || Check::new(Kind::Smime, Status::Unsupported);
    let Some(data) = SignedData::read(cms).filter(|d| d.content_type == cms::DATA && !d.signers.is_empty()) else {
        return unsupported();
    };
    // Content inside the signature is taken as it is.
    let forms = if data.content.is_some() { vec![content.to_vec()] } else { forms(content) };
    // With several signatures, the sender's own decides.
    let mut all: Vec<Check> =
        data.signers.iter().take(MOST).map(|s| check_one(s, &data, &forms, from, received, roots).unwrap_or_else(unsupported)).collect();
    all.sort_by_key(|c| match c.status {
        Status::Valid => 0,
        Status::Changed => 1,
        Status::Expired => 2,
        Status::OtherAddress => 3,
        Status::UnknownSigner => 4,
        _ => 5,
    });
    all.swap_remove(0)
}

fn check_one(s: &Signer, data: &SignedData, forms: &[Vec<u8>], from: &str, received: DateTime<Utc>, roots: &Roots) -> Option<Check> {
    let certs = &data.certificates[..data.certificates.len().min(MOST)];
    let (der, cert) = certs.iter().filter_map(|c| Some((c, Cert::read(c)?))).find(|(_, c)| c.is(&s.id))?;
    let mut out = Check::new(Kind::Smime, Status::Unsupported);
    out.addresses = cert.addresses.clone();
    out.name = cert.name.clone();
    out.issuer = cert.issuer_name.clone();
    let hash = Hash::of(&s.digest);
    let attr = |oid: &[u8]| s.signed_attrs.as_ref()?.1.iter().find(|(o, _)| o == oid).map(|(_, v)| &v[..]);
    out.signed_at = attr(SIGNING_TIME).and_then(|v| time(tlv(v)?.0));
    let Some((hash, ways)) = hash.and_then(|h| Some((h, h.ways(&s.algorithm)?))).filter(|_| cert.may_sign) else {
        return Some(out);
    };
    let der = CertificateDer::from(&der[..]);
    let Ok(key) = EndEntityCert::try_from(&der) else { return Some(out) };

    // The signature is over the attributes, which hold the content's hash;
    // without attributes it is over the content itself.
    let signed: Vec<&[u8]> = match &s.signed_attrs {
        Some((set, _)) => {
            let kind = attr(CONTENT_TYPE).and_then(|v| Some(tlv(v)?.0)).filter(|t| t.tag == 0x06);
            let digest = attr(MESSAGE_DIGEST).and_then(|v| Some(tlv(v)?.0)).filter(|t| t.tag == 0x04);
            let (Some(kind), Some(digest)) = (kind, digest) else { return Some(out) };
            if kind.value != cms::DATA {
                return Some(out);
            }
            if !forms.iter().any(|f| hash.digest(f) == digest.value) {
                out.status = Status::Changed;
                return Some(out);
            }
            vec![set]
        }
        None => forms.iter().map(|f| &f[..]).collect(),
    };
    let mut wrong_key = true;
    let good = ways.iter().any(|way| {
        signed.iter().any(|msg| match key.verify_signature(*way, msg, &s.signature) {
            Ok(()) => true,
            Err(webpki::Error::InvalidSignatureForPublicKey) => {
                wrong_key = false;
                false
            }
            Err(_) => false,
        })
    });
    if !good {
        // A key of a kind that is not checked here says nothing about the mail.
        if !wrong_key {
            out.status = Status::Changed;
        }
        return Some(out);
    }

    let others: Vec<CertificateDer<'_>> = certs.iter().map(|c| CertificateDer::from(&c[..])).collect();
    let at = UnixTime::since_unix_epoch(std::time::Duration::from_secs(received.timestamp().max(0) as u64));
    let usage = KeyUsage::required_if_present(EMAIL_PROTECTION);
    out.status = match key.verify_for_usage(webpki::ALL_VERIFICATION_ALGS, &roots.0, &others, at, usage, None, None) {
        Ok(_) if cert.addresses.iter().any(|a| a.eq_ignore_ascii_case(from.trim())) => Status::Valid,
        Ok(_) => Status::OtherAddress,
        Err(webpki::Error::CertExpired { .. } | webpki::Error::CertNotValidYet { .. }) => Status::Expired,
        Err(_) => Status::UnknownSigner,
    };
    Some(out)
}

const CONTENT_TYPE: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 3];
const MESSAGE_DIGEST: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 4];
const SIGNING_TIME: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 5];

/// The hashes still safe for signatures: no MD5, no SHA-1.
#[derive(Clone, Copy)]
enum Hash {
    S256,
    S384,
    S512,
}

type Ways = &'static [&'static dyn SignatureVerificationAlgorithm];

impl Hash {
    fn of(oid: &[u8]) -> Option<Self> {
        match oid {
            [0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 1] => Some(Self::S256),
            [0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 2] => Some(Self::S384),
            [0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 3] => Some(Self::S512),
            _ => None,
        }
    }

    fn digest(self, b: &[u8]) -> Vec<u8> {
        match self {
            Self::S256 => Sha256::digest(b).to_vec(),
            Self::S384 => Sha384::digest(b).to_vec(),
            Self::S512 => Sha512::digest(b).to_vec(),
        }
    }

    /// How a signature of algorithm `oid` with this hash may be checked.
    fn ways(self, oid: &[u8]) -> Option<Ways> {
        static RSA: [Ways; 3] = [&[alg::RSA_PKCS1_2048_8192_SHA256], &[alg::RSA_PKCS1_2048_8192_SHA384], &[alg::RSA_PKCS1_2048_8192_SHA512]];
        static PSS: [Ways; 3] =
            [&[alg::RSA_PSS_2048_8192_SHA256_LEGACY_KEY], &[alg::RSA_PSS_2048_8192_SHA384_LEGACY_KEY], &[alg::RSA_PSS_2048_8192_SHA512_LEGACY_KEY]];
        static EC: [Ways; 3] = [
            &[alg::ECDSA_P256_SHA256, alg::ECDSA_P384_SHA256, alg::ECDSA_P521_SHA256],
            &[alg::ECDSA_P256_SHA384, alg::ECDSA_P384_SHA384, alg::ECDSA_P521_SHA384],
            &[alg::ECDSA_P256_SHA512, alg::ECDSA_P384_SHA512, alg::ECDSA_P521_SHA512],
        ];
        let i = self as usize;
        match oid {
            // PKCS #1: rsaEncryption, or RSA named with this very hash.
            [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, n] => match n {
                1 => Some(RSA[i]),
                10 => Some(PSS[i]),
                n if *n == 11 + i as u8 => Some(RSA[i]),
                _ => None,
            },
            // ecdsa-with-SHA256, -SHA384, -SHA512
            [0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3, n] if *n == 2 + i as u8 => Some(EC[i]),
            _ => None,
        }
    }
}

/// What is read from a certificate besides its chain.
struct Cert {
    issuer: Vec<u8>,
    serial: Vec<u8>,
    key_id: Option<Vec<u8>>,
    name: Option<String>,
    issuer_name: Option<String>,
    addresses: Vec<String>,
    may_sign: bool,
}

/// The values in a sequence.
fn items(mut b: &[u8]) -> Option<Vec<Tlv<'_>>> {
    let mut out = Vec::new();
    while !b.is_empty() {
        let (t, rest) = tlv(b)?;
        out.push(t);
        b = rest;
    }
    Some(out)
}

impl Cert {
    fn read(der: &[u8]) -> Option<Self> {
        let cert = items(tlv(der)?.0.value)?;
        let fields = items(cert.first()?.value)?;
        // The version stands first since version 2.
        let (_, f) = fields.split_first().filter(|(v, _)| v.tag == 0xa0)?;
        let [serial, _, issuer, _, subject, _, more @ ..] = f else { return None };
        let mut out = Self {
            issuer: issuer.full.to_vec(),
            serial: serial.value.to_vec(),
            key_id: None,
            name: named(subject.value, &[0x55, 4, 3]).or_else(|| named(subject.value, &[0x55, 4, 10])),
            issuer_name: named(issuer.value, &[0x55, 4, 10]).or_else(|| named(issuer.value, &[0x55, 4, 3])),
            addresses: named(subject.value, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 1]).into_iter().collect(),
            may_sign: true,
        };
        if let Some(ext) = more.iter().find(|t| t.tag == 0xa3) {
            for e in items(tlv(ext.value)?.0.value)? {
                let e = items(e.value)?;
                let (oid, value) = (e.first()?.value, tlv(e.last().filter(|v| v.tag == 0x04)?.value)?.0);
                match oid {
                    [0x55, 0x1d, 14] => out.key_id = Some(value.value.to_vec()),
                    [0x55, 0x1d, 15] => {
                        // digitalSignature or nonRepudiation
                        out.may_sign = value.value.get(1).is_some_and(|b| b & 0xc0 != 0);
                    }
                    [0x55, 0x1d, 17] => {
                        let mail = items(value.value)?.into_iter().filter(|t| t.tag == 0x81);
                        out.addresses.extend(mail.filter_map(|t| std::str::from_utf8(t.value).ok().and_then(plain)));
                    }
                    _ => {}
                }
            }
        }
        out.addresses.retain(|a| a.contains('@'));
        let mut seen = std::collections::HashSet::new();
        out.addresses.retain(|a| seen.insert(a.to_ascii_lowercase()));
        Some(out)
    }

    fn is(&self, id: &SignerId) -> bool {
        match id {
            SignerId::Issuer(name, serial) => self.issuer == *name && self.serial == *serial,
            SignerId::KeyId(id) => self.key_id.as_ref() == Some(id),
        }
    }
}

/// The attribute `oid` of a distinguished name.
fn named(name: &[u8], oid: &[u8]) -> Option<String> {
    items(name)?.iter().filter_map(|set| items(set.value)).flatten().find_map(|a| {
        let a = items(a.value)?;
        let [o, v] = &a[..] else { return None };
        (o.value == oid).then(|| text(v)).flatten()
    })
}

fn text(t: &Tlv<'_>) -> Option<String> {
    let s = match t.tag {
        0x0c | 0x13 | 0x16 => std::str::from_utf8(t.value).ok()?.to_string(),
        0x14 => t.value.iter().map(|b| *b as char).collect(),
        0x1e => String::from_utf16(&t.value.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect::<Vec<_>>()).ok()?,
        _ => return None,
    };
    plain(&s)
}

fn time(t: Tlv<'_>) -> Option<DateTime<Utc>> {
    let s = std::str::from_utf8(t.value).ok()?;
    let full = match t.tag {
        // Two-digit years: 1950 to 2049.
        0x17 => format!("{}{s}", if s.get(..2)? < "50" { "20" } else { "19" }),
        0x18 => s.to_string(),
        _ => return None,
    };
    chrono::NaiveDateTime::parse_from_str(&full, "%Y%m%d%H%M%SZ").ok().map(|d| d.and_utc())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_authorities_load() {
        assert!(Roots::default().0.len() > 70);
        assert!(Roots::default().and(b"nothing").is_err());
    }
}
