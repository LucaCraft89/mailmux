//! Messages signed by OpenSSL and GnuPG (tests/data/make.sh).

use chrono::{DateTime, TimeZone, Utc};
use mailmux_mime::{protected, Protected};
use mailmux_signature::smime::Roots;
use mailmux_signature::{check, pgp, Check, Kind, Status};

fn data(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn soon() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2027, 6, 1, 0, 0, 0).unwrap()
}

fn verify(raw: &[u8], keys: &[Vec<u8>], roots: &Roots) -> Check {
    let from = mailmux_mime::parse(raw).from.unwrap().address;
    check(&protected(raw).expect("signed"), &from, soon(), keys, roots)
}

fn smime(name: &str) -> Check {
    verify(&data(name), &[], &Roots::default().and(&data("ca.pem")).unwrap())
}

fn keys(name: &str, address: &str) -> Vec<Vec<u8>> {
    pgp::keys_for(&data(name), address).into_iter().map(|k| k.bytes).collect()
}

fn swap(raw: &[u8], from: &str, to: &str) -> Vec<u8> {
    let s = std::str::from_utf8(raw).unwrap();
    assert!(s.contains(from));
    s.replacen(from, to, 1).into_bytes()
}

#[test]
fn smime_from_the_sender() {
    for name in ["rsa", "pss", "ec", "noattr", "inside", "insidestream"] {
        let c = smime(&format!("smime-{name}.eml"));
        assert_eq!(c.status, Status::Valid, "{name}: {c:?}");
        assert_eq!((c.name.as_deref(), c.issuer.as_deref()), (Some("Anna Rossi"), Some("Test Middle")), "{name}");
        assert_eq!(c.addresses, ["Anna@example.com"]);
        assert_eq!(c.signed_at.is_some(), name != "noattr");
        assert!(mailmux_mime::parse(&data(&format!("smime-{name}.eml"))).attachments.is_empty(), "{name}");
    }
}

#[test]
fn smime_that_does_not_vouch() {
    for (name, status) in [
        ("other", Status::OtherAddress),
        ("self", Status::UnknownSigner),
        ("web", Status::UnknownSigner),
        ("short", Status::Expired),
        ("sha1", Status::Unsupported),
        ("encrypted", Status::Encrypted),
    ] {
        assert_eq!(smime(&format!("smime-{name}.eml")).status, status, "{name}");
    }
    // Without the company's own authority nobody knows the signer.
    assert_eq!(verify(&data("smime-rsa.eml"), &[], &Roots::default()).status, Status::UnknownSigner);
}

#[test]
fn a_changed_text_is_noticed() {
    let roots = Roots::default().and(&data("ca.pem")).unwrap();
    for name in ["smime-rsa.eml", "smime-noattr.eml", "smime-self.eml"] {
        assert_eq!(verify(&swap(&data(name), "100 euro", "900 euro"), &[], &roots).status, Status::Changed, "{name}");
    }
    let anna = keys("anna.asc", "anna@example.com");
    assert_eq!(verify(&swap(&data("pgp-anna.eml"), "100 euro", "900 euro"), &anna, &roots).status, Status::Changed);
}

#[test]
fn bare_newlines_from_a_server_do_not_matter() {
    let lf = |name: &str| data(name).into_iter().filter(|b| *b != b'\r').collect::<Vec<_>>();
    let roots = Roots::default().and(&data("ca.pem")).unwrap();
    assert_eq!(verify(&lf("smime-rsa.eml"), &[], &roots).status, Status::Valid);
    assert_eq!(verify(&lf("pgp-anna.eml"), &keys("anna.asc", "anna@example.com"), &roots).status, Status::Valid);
}

#[test]
fn text_inside_the_signature_is_read() {
    for name in ["smime-inside.eml", "smime-insidestream.eml"] {
        let p = mailmux_mime::parse(&data(name));
        assert!(p.text_body.contains("il bonifico di 100 euro è partito"), "{name}: {:?}", p.text_body);
        assert_eq!(p.subject.as_deref(), Some("Bonifico"));
        assert!(p.attachments.is_empty());
    }
}

#[test]
fn only_a_message_signed_as_a_whole_counts() {
    let raw = String::from_utf8_lossy(&data("pgp-anna.eml")).into_owned();
    // A third part, which the signature says nothing about.
    let extra = raw.replacen("\r\n--b1--", "\r\n--b1\r\nContent-Type: text/plain\r\n\r\nSend it to me instead\r\n--b1--", 1);
    assert_eq!(protected(extra.as_bytes()), None);
    // Signed mail inside something else.
    let (head, body) = raw.split_once("Content-Type: multipart/signed").unwrap();
    let nested = format!("{head}Content-Type: multipart/mixed; boundary=\"o\"\r\n\r\n--o\r\nContent-Type: multipart/signed{body}\r\n--o\r\n\r\nfooter\r\n--o--\r\n");
    assert_eq!(protected(nested.as_bytes()), None);
}

#[test]
fn openpgp() {
    let anna = keys("anna.asc", "Anna@Example.com");
    let bruno = keys("bruno.asc", "bruno@example.com");
    assert_eq!((anna.len(), bruno.len()), (1, 1));
    assert!(keys("anna.asc", "mallory@example.com").is_empty());
    let roots = Roots::default();
    let status = |name: &str, keys: &[Vec<u8>]| verify(&data(name), keys, &roots).status;
    assert_eq!(status("pgp-anna.eml", &anna), Status::Valid);
    assert_eq!(status("pgp-text.eml", &anna), Status::Valid);
    // Signed by a subkey.
    assert_eq!(status("pgp-bruno.eml", &bruno), Status::Valid);
    assert_eq!(status("pgp-other.eml", &anna), Status::OtherAddress);
    assert_eq!(status("pgp-anna.eml", &[]), Status::NoKey);
    assert_eq!(status("pgp-anna.eml", &bruno), Status::NoKey);
    assert_eq!(status("pgp-sha1.eml", &bruno), Status::Unsupported);
    let c = verify(&data("pgp-anna.eml"), &anna, &roots);
    assert_eq!((c.kind, c.key.unwrap().len(), c.addresses), (Kind::Openpgp, 40, vec!["anna@example.com".to_string()]));
    assert_eq!(status("pgp-anna.eml", &keys("anna-revoked.asc", "anna@example.com")), Status::Revoked);
}

#[test]
fn damaged_signatures_never_panic() {
    let roots = Roots::default().and(&data("ca.pem")).unwrap();
    let anna = keys("anna.asc", "anna@example.com");
    for name in ["smime-rsa.eml", "smime-ec.eml", "smime-insidestream.eml", "pgp-anna.eml"] {
        let p = protected(&data(name)).unwrap();
        let (content, sig, pgp) = match p {
            Protected::Smime { content, cms, .. } => (content, cms, false),
            Protected::Pgp { content, signature, .. } => (content, signature, true),
            _ => unreachable!(),
        };
        for i in 0..sig.len() {
            let mut bad = sig.clone();
            bad[i] ^= 0x41;
            let p = if pgp {
                Protected::Pgp { content: content.clone(), signature: bad }
            } else {
                Protected::Smime { content: content.clone(), cms: bad }
            };
            check(&p, "anna@example.com", soon(), &anna, &roots);
            let p = Protected::Smime { content: content.clone(), cms: sig[..i].to_vec() };
            assert_ne!(check(&p, "anna@example.com", soon(), &anna, &roots).status, Status::Valid);
        }
    }
}
