//! Text in whatever charset it is in, also when the mail names none, one
//! that does not exist or the wrong one.
//!
//! mail-parser decodes what is declared rightly. This module mends the rest:
//! header lines before parsing ([`mended`]), text parts after it
//! ([`part_text`]).

use std::borrow::Cow;
use std::sync::LazyLock;

use encoding_rs::{Encoding, UTF_16BE, UTF_16LE, UTF_8, WINDOWS_1252};
use mail_parser::{Encoding as Transfer, Message, MessagePart, MimeHeaders};
use regex::bytes::{Captures, Regex};

/// Text without a declared charset, such as an attached file.
pub fn decode_text(bytes: &[u8]) -> String {
    decode(bytes, None)
}

/// Text with a declared charset, believed unless the bytes contradict it.
pub fn decode_as(bytes: &[u8], declared: Option<&str>) -> String {
    decode(bytes, declared)
}

/// `bytes` as text. `declared` is believed unless the bytes contradict it.
pub(crate) fn decode(bytes: &[u8], declared: Option<&str>) -> String {
    let name = declared.map(|d| d.split('*').next().unwrap_or(d).trim().trim_matches(['"', '\'']).to_ascii_lowercase()).unwrap_or_default();
    let compact: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
    if let Some(t) = utf32(bytes, &compact) {
        return t;
    }
    if let Some((e, skip)) = Encoding::for_bom(bytes) {
        return e.decode_without_bom_handling(&bytes[skip..]).0.into_owned();
    }
    if !compact.starts_with("utf16") {
        if let Some(e) = bare_utf16(bytes) {
            return e.decode_without_bom_handling(bytes).0.into_owned();
        }
    }
    if matches!(compact.as_str(), "utf7" | "csutf7" | "unicode11utf7") {
        return utf7(bytes);
    }
    let known = match compact.as_str() {
        "utf16" | "csutf16" | "csunicode" | "iso10646ucs2" => Some(UTF_16BE),
        // The WHATWG names say nothing of these.
        "cp949" | "uhc" | "ms949" => Some(encoding_rs::EUC_KR),
        "cp932" | "ms932" | "windows932" => Some(encoding_rs::SHIFT_JIS),
        "cp936" => Some(encoding_rs::GBK),
        "cp950" => Some(encoding_rs::BIG5),
        "cp874" => Some(encoding_rs::WINDOWS_874),
        "utf8mb4" | "unicode11utf8" => Some(UTF_8),
        c => Encoding::for_label(name.as_bytes())
            .or_else(|| Encoding::for_label(c.as_bytes()))
            .or_else(|| c.strip_prefix("cp").and_then(|n| Encoding::for_label(format!("windows-{n}").as_bytes()))),
    };
    match known {
        // What programs name when they do not know: ASCII and Latin-1 are
        // this one too. Text that happens to be UTF-8 is UTF-8.
        None => {}
        Some(e) if e == UTF_8 || e == WINDOWS_1252 => {}
        // Refused by browsers, which leaves one � of the whole text.
        Some(e) if e == encoding_rs::REPLACEMENT => {}
        Some(e) => return e.decode_without_bom_handling(bytes).0.into_owned(),
    }
    if let Ok(t) = std::str::from_utf8(bytes) {
        return t.to_string();
    }
    if known == Some(WINDOWS_1252) {
        return WINDOWS_1252.decode_without_bom_handling(bytes).0.into_owned();
    }
    if let Some(f) = mail_parser::decoders::charsets::map::charset_decoder(name.as_bytes()).filter(|_| known.is_none() && !name.is_empty()) {
        return f(bytes);
    }
    if mostly_utf8(bytes) {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    guess(bytes).decode_without_bom_handling(bytes).0.into_owned()
}

/// Bytes that are not UTF-8, by what they look like.
fn guess(bytes: &[u8]) -> &'static Encoding {
    let mut d = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Allow);
    d.feed(bytes, true);
    d.guess(None, chardetng::Utf8Detection::Deny)
}

/// UTF-8 with a scratch: cut off, or with a few bad bytes in it.
fn mostly_utf8(bytes: &[u8]) -> bool {
    let (mut good, mut bad) = (0, 0);
    for c in bytes.utf8_chunks() {
        good += c.valid().chars().filter(|c| !c.is_ascii()).count();
        bad += usize::from(!c.invalid().is_empty());
    }
    good > bad * 3
}

/// UTF-16 that nobody declared: every other byte of Western text is zero.
fn bare_utf16(b: &[u8]) -> Option<&'static Encoding> {
    let b = &b[..b.len().min(4096) & !1];
    let zero = |at: usize| b.iter().skip(at).step_by(2).filter(|x| **x == 0).count();
    let (even, odd, half) = (zero(0), zero(1), b.len() / 2);
    if half < 2 {
        None
    } else if odd * 10 >= half * 7 && even * 10 < half {
        Some(UTF_16LE)
    } else if even * 10 >= half * 7 && odd * 10 < half {
        Some(UTF_16BE)
    } else {
        None
    }
}

fn utf32(b: &[u8], name: &str) -> Option<String> {
    let (big, skip) = match b {
        [0, 0, 0xfe, 0xff, ..] => (true, 4),
        [0xff, 0xfe, 0, 0, ..] => (false, 4),
        _ if name == "utf32le" => (false, 0),
        _ if matches!(name, "utf32" | "utf32be" | "ucs4" | "iso10646ucs4") => (true, 0),
        _ => return None,
    };
    let char_of = |c: &[u8]| {
        let c: [u8; 4] = c.try_into().ok()?;
        char::from_u32(if big { u32::from_be_bytes(c) } else { u32::from_le_bytes(c) })
    };
    Some(b[skip..].chunks(4).map(|c| char_of(c).unwrap_or('\u{fffd}')).collect())
}

/// RFC 2152.
fn utf7(b: &[u8]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'+' {
            let end = b[i..].iter().position(|c| *c == b'+').map_or(b.len(), |n| i + n);
            out.push_str(&String::from_utf8_lossy(&b[i..end]));
            i = end;
            continue;
        }
        let run = b[i + 1..].iter().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/')).count();
        let (mut bits, mut n, mut units) = (0u32, 0, Vec::new());
        for c in &b[i + 1..i + 1 + run] {
            bits = (bits << 6 | u32::from(sextet(*c).unwrap_or(0))) & 0x3f_ffff;
            n += 6;
            if n >= 16 {
                n -= 16;
                units.push((bits >> n) as u16);
            }
        }
        i += 1 + run;
        if b.get(i) == Some(&b'-') {
            i += 1;
            if run == 0 {
                out.push('+');
            }
        } else if run == 0 {
            out.push('+');
        }
        out.extend(char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')));
    }
    out
}

fn sextet(c: u8) -> Option<u8> {
    Some(match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' | b'-' => 62,
        b'/' | b'_' => 63,
        _ => return None,
    })
}

/// Skips what does not belong, as mail programs do.
fn base64(b: &[u8]) -> Vec<u8> {
    let (mut bits, mut n) = (0u32, 0);
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    for c in b {
        if *c == b'=' {
            // The end, or that of one of several put together.
            n = 0;
            continue;
        }
        let Some(s) = sextet(*c) else { continue };
        bits = (bits << 6 | u32::from(s)) & 0xff_ffff;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    out
}

/// What is no `=XX` stays as it is. In a header, `_` is a blank.
fn quoted_printable(b: &[u8], header: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let rest = &b[i + 1..];
        match b[i] {
            b'=' if !header && rest.starts_with(b"\r\n") => i += 3,
            b'=' if !header && rest.starts_with(b"\n") => i += 2,
            b'=' => match hex(rest) {
                Some(c) => {
                    out.push(c);
                    i += 3;
                }
                None => {
                    out.push(b'=');
                    i += 1;
                }
            },
            b'_' if header => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

fn hex(b: &[u8]) -> Option<u8> {
    let d = |c: &u8| char::from(*c).to_digit(16);
    Some((d(b.first()?)? * 16 + d(b.get(1)?)?) as u8)
}

/// The content of a part, its transfer encoding undone and its charset kept.
pub(crate) fn part_bytes(msg: &Message<'_>, part: &MessagePart<'_>) -> Option<Vec<u8>> {
    let b = msg.raw_message.get(part.offset_body as usize..part.offset_end as usize)?;
    Some(match part.encoding {
        Transfer::None => b.to_vec(),
        Transfer::Base64 => base64(b),
        Transfer::QuotedPrintable => quoted_printable(b, false),
    })
}

/// The text of a part; `known` is what mail-parser made of it.
pub(crate) fn part_text(msg: &Message<'_>, part: &MessagePart<'_>, known: &str, html: bool) -> String {
    static META: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<meta[^>]{0,200}charset\s*=\s*["']?\s*([\w:.-]{2,40})"#).unwrap());
    if known.is_ascii() && !known.contains(['\0', '+', '\x1b']) {
        return known.to_string();
    }
    let Some(bytes) = part_bytes(msg, part) else { return known.to_string() };
    let declared = part.content_type().and_then(|c| c.attribute("charset"));
    let mut name = declared.map(Cow::Borrowed);
    let vague = declared.is_none_or(|d| matches!(d.to_ascii_lowercase().as_str(), "us-ascii" | "ascii" | "utf-8" | "utf8"));
    if html && vague && std::str::from_utf8(&bytes).is_err() {
        let head = &bytes[..bytes.len().min(4096)];
        if let Some(m) = META.captures(head) {
            name = Some(String::from_utf8_lossy(&m[1]).into_owned().into());
        }
    }
    decode(&bytes, name.as_deref())
}

/// The message with its header lines in UTF-8, where they were not or were
/// encoded in a way that mail-parser does not take apart. The bodies stay as
/// they are. Not for checking signatures.
pub(crate) fn mended(raw: Cow<'_, [u8]>) -> Cow<'_, [u8]> {
    let mut out: Vec<u8> = Vec::new();
    let mut done = 0;
    let mut at = 0;
    loop {
        let end = headers_end(&raw, at);
        if let Some(new) = mend_headers(&raw[at..end]) {
            out.extend_from_slice(&raw[done..at]);
            out.extend_from_slice(&new);
            done = end;
        }
        match next_part(&raw, end) {
            Some(n) => at = n,
            None => break,
        }
    }
    if done == 0 {
        return raw;
    }
    out.extend_from_slice(&raw[done..]);
    Cow::Owned(out)
}

fn line_end(b: &[u8], at: usize) -> usize {
    b[at..].iter().position(|c| *c == b'\n').map_or(b.len(), |n| at + n + 1)
}

/// Where the empty line after the headers is.
fn headers_end(b: &[u8], mut at: usize) -> usize {
    while at < b.len() {
        let end = line_end(b, at);
        if matches!(&b[at..end], b"\n" | b"\r\n") {
            return at;
        }
        at = end;
    }
    b.len()
}

/// Where the headers of the next part begin: after a line with `--`, and
/// they say what the content is. Anything else may be text.
fn next_part(b: &[u8], mut at: usize) -> Option<usize> {
    while at < b.len() {
        let end = line_end(b, at);
        if b[at..end].starts_with(b"--") && b.get(end..end + 8).is_some_and(|h| h.eq_ignore_ascii_case(b"content-")) {
            return Some(end);
        }
        at = end;
    }
    None
}

fn mend_headers(block: &[u8]) -> Option<Vec<u8>> {
    static WORDS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?-u)=\?[^?\s]{1,60}\?[BbQq]\?[^?\r\n]*\?=(?:[ \t\r\n]*=\?[^?\s]{1,60}\?[BbQq]\?[^?\r\n]*\?=)*").unwrap()
    });
    static CHARSET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i-u)charset\s*=\s*"?([\w:.-]{2,40})"#).unwrap());
    let mut b = Cow::Borrowed(block);
    if std::str::from_utf8(&b).is_err() {
        // One for all its lines: more to tell the charset by.
        let declared = CHARSET.captures(&b).map(|c| String::from_utf8_lossy(&c[1]).into_owned());
        b = Cow::Owned(decode(&b, declared.as_deref()).into_bytes());
    }
    if b.windows(2).any(|w| w == b"=?") {
        if let Cow::Owned(new) = WORDS.replace_all(&b, |c: &Captures| words(&c[0])) {
            b = Cow::Owned(new);
        }
    }
    if b.windows(3).any(|w| w == b"*0*") {
        b = Cow::Owned(joined_parameters(&b));
    }
    match b {
        Cow::Owned(new) if new != block => Some(new),
        _ => None,
    }
}

/// Encoded words that follow each other, as one: a character may be split
/// between two of them.
fn words(run: &[u8]) -> Vec<u8> {
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?-u)=\?([^?\s]{1,60})\?([BbQq])\?([^?\r\n]*)\?=").unwrap());
    let mut text = String::new();
    let mut same: Option<(String, Vec<u8>)> = None;
    for w in WORD.captures_iter(run) {
        let charset = String::from_utf8_lossy(&w[1]).split('*').next().unwrap_or_default().to_ascii_lowercase();
        let bytes = if w[2].eq_ignore_ascii_case(b"b") { base64(&w[3]) } else { quoted_printable(&w[3], true) };
        match &mut same {
            // Those that shift between alphabets start anew in each word.
            Some((c, all)) if *c == charset && !charset.starts_with("iso-2022") && !charset.starts_with("utf-7") && Encoding::for_bom(&bytes).is_none() => all.extend(bytes),
            _ => {
                if let Some((c, all)) = same.replace((charset, bytes)) {
                    text.push_str(&decode(&all, Some(&c)));
                }
            }
        }
    }
    if let Some((c, all)) = same {
        text.push_str(&decode(&all, Some(&c)));
    }
    let mut out = b"=?utf-8?Q?".to_vec();
    for c in text.bytes() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else {
            out.extend(format!("={c:02X}").bytes());
        }
    }
    out.extend_from_slice(b"?=");
    out
}

/// `name*0*=utf-8''a; name*1*=b` (RFC 2231) as one `name*=`.
fn joined_parameters(b: &[u8]) -> Vec<u8> {
    static PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?-u);\s*([A-Za-z-]{1,40})\*(\d{1,3})(\*?)=("[^"]*"|[^;\s]*)"#).unwrap());
    let mut all: std::collections::BTreeMap<String, Vec<(u16, bool, Vec<u8>)>> = Default::default();
    for c in PART.captures_iter(b) {
        let text = |i: usize| String::from_utf8_lossy(&c[i]).to_ascii_lowercase();
        let value = c[4].strip_prefix(b"\"").and_then(|v| v.strip_suffix(b"\"")).unwrap_or(&c[4]);
        all.entry(text(1)).or_default().push((text(2).parse().unwrap_or(u16::MAX), !c[3].is_empty(), value.to_vec()));
    }
    // Two parts of one block with a name each cannot be told apart.
    let twice = |v: &[(u16, bool, Vec<u8>)]| v.iter().filter(|p| p.0 == 0).count() != 1;
    let value = |parts: &mut Vec<(u16, bool, Vec<u8>)>| {
        parts.sort_by_key(|p| p.0);
        let mut charset = None;
        let mut bytes = Vec::new();
        for (i, coded, v) in parts.iter() {
            let mut v = &v[..];
            if *i == 0 && *coded {
                let mut s = v.splitn(3, |c| *c == b'\'');
                if let (Some(c), Some(_), Some(rest)) = (s.next(), s.next(), s.next()) {
                    charset = Some(String::from_utf8_lossy(c).into_owned());
                    v = rest;
                }
            }
            while let Some((c, rest)) = v.split_first() {
                match hex(rest).filter(|_| *coded && *c == b'%') {
                    Some(h) => {
                        bytes.push(h);
                        v = &rest[2..];
                    }
                    None => {
                        bytes.push(*c);
                        v = rest;
                    }
                }
            }
        }
        decode(&bytes, charset.as_deref()).bytes().map(|c| format!("%{c:02X}")).collect::<String>()
    };
    all.retain(|_, v| !twice(v));
    let joined: std::collections::BTreeMap<String, String> = all.iter_mut().map(|(k, v)| (k.clone(), value(v))).collect();
    PART.replace_all(b, |c: &Captures| {
        let name = String::from_utf8_lossy(&c[1]).to_ascii_lowercase();
        match joined.get(&name) {
            None => c[0].to_vec(),
            Some(v) if &c[2] == b"0" => format!("; {name}*=utf-8''{v}").into_bytes(),
            Some(_) => Vec::new(),
        }
    })
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf7_as_the_rfc_has_it() {
        assert_eq!(utf7(b"A+ImIDkQ."), "A\u{2262}\u{391}.");
        assert_eq!(utf7(b"Hi Mom -+Jjo--!"), "Hi Mom -\u{263a}-!");
        assert_eq!(utf7(b"1 +- 1 +"), "1 + 1 +");
    }

    #[test]
    fn a_broken_byte_does_not_change_the_charset() {
        assert_eq!(decode(b"Citt\xc3\xa0 perch\xc3\xa9 gi\xc3\xa0 cos\xc3\xac pi\xc3\xb9 \xe2\x82", Some("utf-8")), "Città perché già così più \u{fffd}");
    }

    #[test]
    fn plain_messages_are_left_alone() {
        let raw = b"Subject: hi\r\n\r\n--\r\nTel: \xe8\r\n";
        assert!(matches!(mended(Cow::Borrowed(raw)), Cow::Borrowed(_)));
    }
}
