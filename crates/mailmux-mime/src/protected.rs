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
    PgpEncrypted,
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
        if is(root, "multipart", &["encrypted"]) {
            return Some(Protected::PgpEncrypted);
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
    let inner = MessageParser::default().parse(&content[..])?;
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
