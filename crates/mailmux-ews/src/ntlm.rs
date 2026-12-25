//! NTLMv2 sign-in (MS-NLMP), which Exchange asks for unless its admin
//! turned Basic on: three messages on one connection, which then stays
//! signed in. With the server's certificate the answer is tied to the TLS
//! connection ("Extended Protection", on by default since Exchange 2019
//! CU14), so nobody in between can pass it on.

use hmac::{Hmac, Mac};
use md4::Md4;
use md5::Md5;
use sha2::{Digest, Sha256, Sha384, Sha512};

const SIGNATURE: &[u8; 8] = b"NTLMSSP\0";
/// Unicode, target name and info, NTLM with extended session security, 128
/// and 56 bits.
const FLAGS: u32 = 0xA288_8205;
/// A version must be there; nobody looks at it (Windows 10).
const VERSION: [u8; 8] = [10, 0, 0x61, 0x4A, 0, 0, 0, 15];

const AV_EOL: u16 = 0;
const AV_FLAGS: u16 = 6;
const AV_TIMESTAMP: u16 = 7;
const AV_TARGET_NAME: u16 = 9;
const AV_CHANNEL_BINDINGS: u16 = 10;

/// The first message.
pub(crate) fn negotiate() -> Vec<u8> {
    let mut m = SIGNATURE.to_vec();
    m.extend(1u32.to_le_bytes());
    m.extend(FLAGS.to_le_bytes());
    m.extend([0; 16]);
    m.extend(VERSION);
    m
}

pub(crate) struct Answer<'a> {
    /// `DOMAIN\name`, `name@example.com` or a bare name.
    pub login: &'a str,
    pub password: &'a str,
    /// The name of the server, for which this answer is.
    pub host: &'a str,
    /// Its certificate (DER).
    pub certificate: Option<&'a [u8]>,
    /// Eight random bytes.
    pub nonce: [u8; 8],
    /// Windows time, should the server not tell its own.
    pub now: u64,
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 16] {
    let mut h = <Hmac<Md5> as Mac>::new_from_slice(key).expect("HMAC takes any key");
    parts.iter().for_each(|p| h.update(p));
    h.finalize().into_bytes().into()
}

/// Letters that become several stay, as in Windows.
fn upper(s: &str) -> String {
    s.chars()
        .map(|c| {
            let mut u = c.to_uppercase();
            match (u.next(), u.next()) {
                (Some(u), None) => u,
                _ => c,
            }
        })
        .collect()
}

fn key_of(user: &str, domain: &str, password: &str) -> [u8; 16] {
    hmac(&Md4::digest(utf16(password)), &[&utf16(&(upper(user) + domain))])
}

fn field(m: &[u8], at: usize) -> Option<&[u8]> {
    let len = u16::from_le_bytes(m.get(at..at + 2)?.try_into().ok()?) as usize;
    let from = u32::from_le_bytes(m.get(at + 4..at + 8)?.try_into().ok()?) as usize;
    m.get(from..from.checked_add(len)?)
}

fn pairs(mut info: &[u8]) -> Vec<(u16, &[u8])> {
    let mut out = Vec::new();
    while info.len() >= 4 {
        let id = u16::from_le_bytes([info[0], info[1]]);
        let len = u16::from_le_bytes([info[2], info[3]]) as usize;
        let Some(v) = info.get(4..4 + len).filter(|_| id != AV_EOL) else { break };
        out.push((id, v));
        info = &info[4 + len..];
    }
    out
}

/// The last message, in answer to the server's `challenge`. `None` when that
/// is no such thing.
pub(crate) fn authenticate(a: &Answer<'_>, challenge: &[u8]) -> Option<Vec<u8>> {
    if !challenge.starts_with(SIGNATURE) || challenge.get(8..12)? != 2u32.to_le_bytes() {
        return None;
    }
    let theirs = challenge.get(24..32)?;
    let given = pairs(field(challenge, 40)?);
    let time = given.iter().find(|p| p.0 == AV_TIMESTAMP && p.1.len() == 8).map(|p| p.1.to_vec());
    let (domain, user) = match a.login.split_once('\\') {
        Some((d, u)) => (d, u),
        None => ("", a.login),
    };

    let mut info = Vec::new();
    let mut add = |id: u16, v: &[u8]| {
        info.extend(id.to_le_bytes());
        info.extend((v.len() as u16).to_le_bytes());
        info.extend(v);
    };
    for (id, v) in &given {
        if ![AV_FLAGS, AV_TARGET_NAME, AV_CHANNEL_BINDINGS].contains(id) {
            add(*id, v);
        }
    }
    if time.is_some() {
        // The message carries a check of all three.
        add(AV_FLAGS, &2u32.to_le_bytes());
    }
    add(AV_CHANNEL_BINDINGS, &a.certificate.map(binding).unwrap_or_default());
    add(AV_TARGET_NAME, &utf16(&format!("HTTP/{}", a.host)));
    add(AV_EOL, &[]);

    let key = key_of(user, domain, a.password);
    let mut blob = vec![1, 1, 0, 0, 0, 0, 0, 0];
    blob.extend(time.clone().unwrap_or_else(|| a.now.to_le_bytes().to_vec()));
    blob.extend(a.nonce);
    blob.extend([0; 4]);
    blob.extend(&info);
    blob.extend([0; 4]);
    let proof = hmac(&key, &[theirs, &blob]);
    let nt = [&proof[..], &blob].concat();
    let lm = match time {
        Some(_) => vec![0; 24],
        None => [&hmac(&key, &[theirs, &a.nonce])[..], &a.nonce].concat(),
    };

    let parts = [lm, nt, utf16(domain), utf16(user), Vec::new(), Vec::new()];
    let mut m = SIGNATURE.to_vec();
    m.extend(3u32.to_le_bytes());
    let mut at = 88u32;
    for p in &parts {
        m.extend((p.len() as u16).to_le_bytes());
        m.extend((p.len() as u16).to_le_bytes());
        m.extend(at.to_le_bytes());
        at += p.len() as u32;
    }
    m.extend(FLAGS.to_le_bytes());
    m.extend(VERSION);
    let check = m.len();
    m.extend([0; 16]);
    parts.iter().for_each(|p| m.extend(p));
    if time.is_some() {
        let session = hmac(&key, &[&proof]);
        let sum = hmac(&session, &[&negotiate(), challenge, &m]);
        m[check..check + 16].copy_from_slice(&sum);
    }
    Some(m)
}

/// The TLS connection as named by the server's certificate (RFC 5929,
/// `tls-server-end-point`), the way Windows sums it up.
fn binding(certificate: &[u8]) -> [u8; 16] {
    let mut name = b"tls-server-end-point:".to_vec();
    match hash_of(certificate) {
        Hash::Sha256 => name.extend(Sha256::digest(certificate)),
        Hash::Sha384 => name.extend(Sha384::digest(certificate)),
        Hash::Sha512 => name.extend(Sha512::digest(certificate)),
    }
    let mut h = Md5::new();
    h.update([0; 16]);
    h.update((name.len() as u32).to_le_bytes());
    h.update(&name);
    h.finalize().into()
}

#[derive(Debug, PartialEq)]
enum Hash {
    Sha256,
    Sha384,
    Sha512,
}

/// The hash a certificate is signed with; SHA-256 stands in for older ones.
fn hash_of(certificate: &[u8]) -> Hash {
    /// Skips one DER element: its content, and what follows.
    fn element(d: &[u8]) -> Option<(&[u8], &[u8])> {
        let first = *d.get(1)? as usize;
        let (len, head) = if first < 0x80 {
            (first, 2)
        } else {
            let n = first & 0x7F;
            let bytes = d.get(2..2 + n).filter(|_| (1..=4).contains(&n))?;
            (bytes.iter().fold(0, |l, b| l << 8 | *b as usize), 2 + n)
        };
        Some((d.get(head..head.checked_add(len)?)?, &d[head + len..]))
    }
    let algorithm = || {
        let (inner, _) = element(certificate)?;
        let (_, after_body) = element(inner)?;
        Some(element(after_body)?.0)
    };
    let id = algorithm().and_then(|a| element(a)).map(|e| e.0).unwrap_or_default();
    // sha384WithRSA, ecdsa-with-SHA384 and the same for 512. RSA-PSS names
    // its hash in the parameters.
    let rest = algorithm().unwrap_or_default();
    let has = |oid: &[u8]| rest.windows(oid.len()).any(|w| w == oid);
    let (pkcs, ecdsa) = ([0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 1, 1], [0x2A, 0x86, 0x48, 0xCE, 0x3D, 4, 3]);
    let last = |p: &[u8]| id.strip_prefix(p).and_then(|r| r.first().copied());
    let sha2 = [0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2];
    match (last(&pkcs), last(&ecdsa)) {
        (Some(12), _) | (_, Some(3)) => Hash::Sha384,
        (Some(13), _) | (_, Some(4)) => Hash::Sha512,
        (Some(10), _) if has(&[&sha2[..], &[2]].concat()) => Hash::Sha384,
        (Some(10), _) if has(&[&sha2[..], &[3]].concat()) => Hash::Sha512,
        _ => Hash::Sha256,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The worked example of MS-NLMP 4.2.4.
    #[test]
    fn as_in_the_specification() {
        let key = key_of("User", "Domain", "Password");
        assert_eq!(hex(&key), "0c868a403bfd7a93a3001ef22ef02e3f");
        let theirs = [0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF];
        let mut blob = vec![1, 1, 0, 0, 0, 0, 0, 0];
        blob.extend([0; 8]);
        blob.extend([0xAA; 8]);
        blob.extend([0; 4]);
        for (id, v) in [(2u16, "Domain"), (1, "Server")] {
            blob.extend(id.to_le_bytes());
            blob.extend((v.len() as u16 * 2).to_le_bytes());
            blob.extend(utf16(v));
        }
        blob.extend([0; 8]);
        let proof = hmac(&key, &[&theirs, &blob]);
        assert_eq!(hex(&proof), "68cd0ab851e51c96aabc927bebef6a1c");
        assert_eq!(hex(&hmac(&key, &[&proof])), "8de40ccadbc14a82f15cb0ad0de95ca3");
        assert_eq!(hex(&hmac(&key, &[&theirs, &[0xAA; 8]])), "86c35097ac9cec102554764a57cccc19");
    }

    fn challenge(info: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let info: Vec<u8> = info.iter().flat_map(|(id, v)| [&id.to_le_bytes()[..], &(v.len() as u16).to_le_bytes(), v].concat()).chain([0; 4]).collect();
        let mut m = SIGNATURE.to_vec();
        m.extend(2u32.to_le_bytes());
        m.extend([0; 8]);
        m.extend(FLAGS.to_le_bytes());
        m.extend([7; 8]);
        m.extend([0; 8]);
        m.extend((info.len() as u16).to_le_bytes());
        m.extend((info.len() as u16).to_le_bytes());
        m.extend(48u32.to_le_bytes());
        m.extend(info);
        m
    }

    #[test]
    fn answers_a_challenge() {
        let a = Answer { login: "CORP\\anna", password: "pw", host: "mail.corp.example", certificate: None, nonce: [1; 8], now: 5 };
        let m = authenticate(&a, &challenge(&[(2, utf16("CORP")), (AV_TIMESTAMP, vec![9; 8])])).unwrap();
        assert_eq!((field(&m, 28).unwrap(), field(&m, 36).unwrap()), (&utf16("CORP")[..], &utf16("anna")[..]));
        let nt = field(&m, 20).unwrap();
        assert_eq!(&nt[24..32], [9; 8], "the server's time");
        let ids: Vec<u16> = pairs(&nt[44..]).iter().map(|p| p.0).collect();
        assert_eq!(ids, [2, AV_TIMESTAMP, AV_FLAGS, AV_CHANNEL_BINDINGS, AV_TARGET_NAME]);
        assert_ne!(m[72..88], [0; 16], "a check of all messages");

        let m = authenticate(&Answer { login: "anna@corp.example", ..a }, &challenge(&[])).unwrap();
        assert_eq!((field(&m, 28).unwrap().len(), field(&m, 36).unwrap()), (0, &utf16("anna@corp.example")[..]));
        assert_eq!(m[72..88], [0; 16]);
        for bad in [&b""[..], b"NTLMSSP\0", &challenge(&[])[..47]] {
            assert!(authenticate(&Answer { login: "a", password: "", host: "", certificate: None, nonce: [0; 8], now: 0 }, bad).is_none());
        }
    }

    #[test]
    fn hashes_of_certificates() {
        // SEQUENCE { SEQUENCE {}, SEQUENCE { OID }, ... }
        let cert = |oid: &[u8], more: &[u8]| {
            let alg = [&[6, oid.len() as u8], oid, more].concat();
            let inner = [&[0x30, 0, 0x30, alg.len() as u8], &alg[..]].concat();
            [&[0x30, inner.len() as u8], &inner[..]].concat()
        };
        let rsa = |n: u8| [0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 1, 1, n];
        assert_eq!(hash_of(&cert(&rsa(11), &[])), Hash::Sha256);
        assert_eq!(hash_of(&cert(&rsa(5), &[])), Hash::Sha256, "SHA-1");
        assert_eq!(hash_of(&cert(&rsa(12), &[])), Hash::Sha384);
        assert_eq!(hash_of(&cert(&[0x2A, 0x86, 0x48, 0xCE, 0x3D, 4, 3, 4], &[])), Hash::Sha512);
        assert_eq!(hash_of(&cert(&rsa(10), &[6, 9, 0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 2])), Hash::Sha384);
        assert_eq!(hash_of(b"junk"), Hash::Sha256);
    }
}
