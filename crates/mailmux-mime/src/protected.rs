//! Finding what a signed or encrypted message protects: S/MIME (RFC 8551)
//! and PGP/MIME (RFC 3156). Whether a signature holds is worked out in
//! `mailmux-signature`.

use std::borrow::Cow;

use mail_parser::{Message, MessageParser, MessagePart, MimeHeaders, PartType};

use crate::cms;

/// A message that is signed or encrypted as a whole. A signed part inside
/// something else (a list's footer around it, say) is not found on purpose:
/// what is shown next to it is not signed.
#[derive(Debug, PartialEq)]
pub enum Protected {
    /// `cms` signs `content`, which may also travel inside it.
    Smime { content: Vec<u8>, cms: Vec<u8> },
    /// `signature` (armoured or not) signs `content`.
    Pgp { content: Vec<u8>, signature: Vec<u8> },
    SmimeEncrypted,
    /// `data` is the encrypted message, armoured or not.
    PgpEncrypted { data: Vec<u8> },
}

pub fn protected(raw: &[u8]) -> Option<Protected> {
    std::panic::catch_unwind(|| {
        let msg = MessageParser::default().parse(raw)?;
        let root = msg.parts.first()?;
        if is(root, "multipart", &["signed"]) {
            let PartType::Multipart(ids) = &root.body else { return None };
            // Anything beside the content and its signature is not signed.
            let &[content, signature] = &ids[..] else { return None };
            let signed = msg.parts.get(content as usize)?;
            let bytes = raw.get(signed.offset_header as usize..signed.offset_end as usize)?.to_vec();
            signature_part(&msg)?;
            let part = msg.parts.get(signature as usize)?;
            let data = body(part)?;
            return Some(if is(part, "application", &["pgp-signature"]) {
                Protected::Pgp { content: bytes, signature: data }
            } else {
                Protected::Smime { content: bytes, cms: data }
            });
        }
        if let Some(data) = pgp_encrypted(&msg, root) {
            return Some(Protected::PgpEncrypted { data });
        }
        let data = pkcs7(&msg)?;
        match cms::content_type(&data)? {
            cms::SIGNED_DATA => {
                let content = cms::SignedData::read(&data)?.content?;
                Some(Protected::Smime { content, cms: data })
            }
            cms::ENVELOPED_DATA | cms::AUTH_ENVELOPED_DATA => Some(Protected::SmimeEncrypted),
            _ => None,
        }
    })
    .ok()
    .flatten()
}

pub(crate) const PGP_MESSAGE: &str = "-----BEGIN PGP MESSAGE-----";

/// An OpenPGP message that is all there is to read.
fn pgp_encrypted(msg: &Message<'_>, root: &MessagePart<'_>) -> Option<Vec<u8>> {
    if let PartType::Text(t) = &root.body {
        // Without MIME, as older programs write it.
        return is_armored(t).then(|| t.as_bytes().to_vec());
    }
    let PartType::Multipart(ids) = &root.body else { return None };
    let parts: Vec<&MessagePart<'_>> = ids.iter().filter_map(|i| msg.parts.get(*i as usize)).collect();
    let data = |p: &&MessagePart<'_>| body(p).filter(|b| !b.is_empty());
    if is(root, "multipart", &["encrypted"]) {
        // Empty for one with a part missing: it is encrypted all the same.
        return Some(parts.get(1).and_then(data).unwrap_or_default());
    }
    // Exchange makes a multipart/mixed of it, with an empty text on top.
    let at = parts.iter().position(|p| is(p, "application", &["pgp-encrypted"]))?;
    let empty = |p: &&MessagePart<'_>| matches!(&p.body, PartType::Text(t) | PartType::Html(t) if t.trim().is_empty());
    (at + 2 == parts.len() && parts[..at].iter().all(empty)).then(|| data(&parts[at + 1])).flatten()
}

fn is_armored(text: &str) -> bool {
    let t = text.trim();
    t.starts_with(PGP_MESSAGE) && t.ends_with("-----END PGP MESSAGE-----") && t.matches(PGP_MESSAGE).count() == 1
}

/// The message as a reader should see it, once `content` was found in it:
/// its own headers, and a subject that only the content has.
pub fn with_content(raw: &[u8], content: &[u8]) -> Option<(Vec<u8>, Option<String>)> {
    let run = || {
        let msg = MessageParser::default().parse(raw)?;
        let inline = matches!(msg.parts.first()?.body, PartType::Text(_));
        if inline {
            // No MIME inside either: everything is text.
            let mut mime = b"Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n".to_vec();
            mime.extend_from_slice(content);
            return Some((replaced(&msg, raw, &mime)?, None));
        }
        let inner = MessageParser::default().parse(content)?;
        let hides = inner.parts.first()?.content_type().is_some_and(|c| c.attribute("protected-headers").is_some());
        let subject = inner.subject().filter(|_| hides).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        Some((replaced(&msg, raw, content)?, subject))
    };
    std::panic::catch_unwind(run).ok().flatten()
}

/// OpenPGP keys that came with a message: in its Autocrypt header, for
/// `from`, or as files. Nothing says yet that they are the sender's.
pub fn enclosed_keys(raw: &[u8], from: &str) -> Vec<Vec<u8>> {
    const MOST: usize = 5;
    let run = || {
        let msg = MessageParser::default().parse(raw)?;
        let header = msg.parts.first()?.headers.iter().filter(|h| h.name.as_str().eq_ignore_ascii_case("autocrypt"));
        let mut out: Vec<Vec<u8>> = header.filter_map(|h| autocrypt(raw.get(h.offset_start as usize..h.offset_end as usize)?, from)).collect();
        for p in &msg.parts {
            let named = p.attachment_name().is_some_and(|n| n.to_ascii_lowercase().ends_with(".asc"));
            if is(p, "application", &["pgp-keys"]) || named {
                out.extend(body(p).filter(|b| b.len() <= 1 << 20));
            }
        }
        out.truncate(MOST);
        Some(out)
    };
    std::panic::catch_unwind(run).ok().flatten().unwrap_or_default()
}

/// The key in an Autocrypt header (autocrypt.org, level 1) for `from`.
fn autocrypt(value: &[u8], from: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let value: String = String::from_utf8_lossy(value).chars().filter(|c| !c.is_whitespace()).collect();
    let get = |k: &str| value.split(';').find_map(|p| p.split_once('=').filter(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v));
    if !get("addr")?.eq_ignore_ascii_case(from.trim()) {
        return None;
    }
    base64::engine::general_purpose::STANDARD.decode(get("keydata")?).ok()
}

/// The From address, when there is exactly one.
pub fn single_from(raw: &[u8]) -> Option<String> {
    let find = || {
        let msg = MessageParser::default().parse(raw)?;
        let root = msg.parts.first()?;
        if root.headers.iter().filter(|h| h.name.as_str().eq_ignore_ascii_case("from")).count() != 1 {
            return None;
        }
        let mut all = msg.from()?.iter();
        let one = all.next()?.address()?.trim().to_string();
        all.next().is_none().then_some(one)
    };
    std::panic::catch_unwind(find).ok().flatten()
}

/// The message as a reader should see it: when its content travels inside an
/// S/MIME signature, that content under the message's own headers.
pub(crate) fn opened(raw: &[u8]) -> Cow<'_, [u8]> {
    open(raw).map(Cow::Owned).unwrap_or(Cow::Borrowed(raw))
}

fn open(raw: &[u8]) -> Option<Vec<u8>> {
    // Cheap for the other 99.9%.
    let head = &raw[..raw.len().min(256 << 10)];
    if !head.windows(10).any(|w| w.eq_ignore_ascii_case(b"pkcs7-mime")) {
        return None;
    }
    let msg = MessageParser::default().parse(raw)?;
    let content = cms::SignedData::read(&pkcs7(&msg)?)?.content?;
    replaced(&msg, raw, &content)
}

/// `raw` with its own headers and `content` as what it says.
fn replaced(msg: &Message<'_>, raw: &[u8], content: &[u8]) -> Option<Vec<u8>> {
    let root = msg.parts.first()?;
    let mut out = Vec::with_capacity(raw.len());
    for h in &root.headers {
        let name = h.name.as_str();
        if !name.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("content-")) {
            out.extend_from_slice(raw.get(h.offset_field as usize..h.offset_end as usize)?);
            if !out.ends_with(b"\n") {
                out.extend_from_slice(b"\r\n");
            }
        }
    }
    // The content may bring a From of its own; only its MIME headers count.
    let inner = MessageParser::default().parse(content)?;
    let part = inner.parts.first()?;
    for h in &part.headers {
        if h.name.as_str().get(..8).is_some_and(|p| p.eq_ignore_ascii_case("content-")) {
            out.extend_from_slice(content.get(h.offset_field as usize..h.offset_end as usize)?);
            if !out.ends_with(b"\n") {
                out.extend_from_slice(b"\r\n");
            }
        }
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(content.get(part.offset_body as usize..)?);
    Some(out)
}

/// The part of a signed message that is nothing but its signature: not an
/// attachment to a reader.
pub(crate) fn signature_part(msg: &Message<'_>) -> Option<u32> {
    let root = msg.parts.first().filter(|p| is(p, "multipart", &["signed"]))?;
    let PartType::Multipart(ids) = &root.body else { return None };
    let id = *ids.get(1)?;
    is(msg.parts.get(id as usize)?, "application", &["pkcs7-signature", "x-pkcs7-signature", "pgp-signature"]).then_some(id)
}

fn pkcs7(msg: &Message<'_>) -> Option<Vec<u8>> {
    let root = msg.parts.first()?;
    is(root, "application", &["pkcs7-mime", "x-pkcs7-mime"]).then(|| body(root)).flatten()
}

fn is(part: &MessagePart<'_>, kind: &str, subs: &[&str]) -> bool {
    part.content_type().is_some_and(|c| {
        c.c_type.eq_ignore_ascii_case(kind) && c.c_subtype.as_ref().is_some_and(|s| subs.iter().any(|x| s.eq_ignore_ascii_case(x)))
    })
}

fn body(part: &MessagePart<'_>) -> Option<Vec<u8>> {
    match &part.body {
        PartType::Text(t) | PartType::Html(t) => Some(t.as_bytes().to_vec()),
        PartType::Binary(b) | PartType::InlineBinary(b) => Some(b.to_vec()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_encrypted_takes_its_place() {
        let armored = "-----BEGIN PGP MESSAGE-----\r\n\r\nabc\r\n-----END PGP MESSAGE-----\r\n";
        let head = "From: a@x.example\r\nSubject: ...\r\nContent-Type: ";
        let mime = format!("{head}multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=b\r\n\r\n--b\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n--b\r\nContent-Type: application/octet-stream\r\n\r\n{armored}--b--\r\n");
        let data = |raw: &str| match protected(raw.as_bytes()) {
            Some(Protected::PgpEncrypted { data }) => Some(String::from_utf8(data).unwrap()),
            _ => None,
        };
        assert!(data(&mime).unwrap().starts_with(PGP_MESSAGE));
        // As Exchange hands it on.
        let mangled = mime.replace("multipart/encrypted; protocol=\"application/pgp-encrypted\";", "multipart/mixed;").replacen("--b\r\n", "--b\r\nContent-Type: text/plain\r\n\r\n\r\n--b\r\n", 1);
        assert!(data(&mangled).unwrap().starts_with(PGP_MESSAGE));
        let inline = format!("{head}text/plain\r\n\r\n{armored}");
        assert!(data(&inline).is_some());
        // With something next to it, it is not all there is to read.
        assert!(data(&inline.replace("-----BEGIN", "Look:\r\n-----BEGIN")).is_none());
        assert!(data(&mangled.replacen("text/plain\r\n\r\n\r\n", "text/plain\r\n\r\nLook:\r\n", 1)).is_none());

        let inner = b"Content-Type: text/html; charset=utf-8; protected-headers=\"v1\"\r\nFrom: eve@x.example\r\nSubject: Real\r\n\r\n<p>Hi</p>\r\n";
        let (whole, subject) = with_content(mime.as_bytes(), inner).unwrap();
        let p = crate::parse(&whole);
        assert_eq!((p.from.unwrap().address.as_str(), p.subject.as_deref().unwrap(), subject.as_deref()), ("a@x.example", "...", Some("Real")));
        assert_eq!((p.html_body.as_deref().map(str::trim), p.attachments.len()), (Some("<p>Hi</p>"), 0));
        let (whole, subject) = with_content(inline.as_bytes(), "Subject: no\r\n\r\nGrüße".as_bytes()).unwrap();
        let p = crate::parse(&whole);
        assert_eq!((p.text_body.as_str(), subject), ("Subject: no\r\n\r\nGrüße", None));
        assert_eq!(crate::parse(inline.as_bytes()).snippet, "");
    }

    #[test]
    fn keys_that_come_along() {
        let raw = b"From: a@x.example\r\nAutocrypt: addr=A@x.example; prefer-encrypt=mutual; keydata=\r\n YW\r\n Jj\r\nAutocrypt: addr=eve@x.example; keydata=eHl6\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\n\r\nHi\r\n--b\r\nContent-Type: application/pgp-keys\r\n\r\nKEY\r\n--b--\r\n";
        let got = enclosed_keys(raw, "a@x.example");
        assert_eq!((got.len(), &got[0][..], got[1].trim_ascii()), (2, &b"abc"[..], &b"KEY"[..]));
        assert_eq!(enclosed_keys(raw, "b@x.example").len(), 1);
    }
}
