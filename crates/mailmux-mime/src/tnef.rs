//! `winmail.dat`: Outlook can wrap a message's files in a format of its own
//! (TNEF, MS-OXTNEF), which then arrive as one file that nothing opens.

use std::borrow::Cow;
use std::sync::LazyLock;

use base64::Engine;
use mail_parser::{MessageParser, MessagePart, MimeHeaders, PartType};
use regex::bytes::Regex;

use crate::charset::decode_text;

const SIGNATURE: [u8; 4] = [0x78, 0x9F, 0x3E, 0x22];
const MOST_FILES: usize = 200;
/// Messages inside messages are looked through this deep.
const DEEPEST: usize = 3;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct File {
    name: Option<String>,
    /// The short name of old, in case there is no other.
    title: Option<String>,
    mime: Option<String>,
    content_id: Option<String>,
    data: Vec<u8>,
}

static WRAPPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)ms-tnef|winmail\.dat").expect("a valid pattern"));

/// The message with the files in a `winmail.dat` in its place. Later parts
/// keep their order.
pub(crate) fn unwrapped(raw: Cow<'_, [u8]>) -> Cow<'_, [u8]> {
    if !WRAPPED.is_match(&raw) {
        return raw;
    }
    let Some(msg) = MessageParser::default().parse(&raw[..]) else { return raw };
    let mut out: Vec<u8> = Vec::new();
    let mut done = 0;
    for p in &msg.parts {
        let (from, to) = (p.offset_header as usize, p.offset_end as usize);
        let Some(files) = is_tnef(p).and_then(files) else { continue };
        if from < done || to < from || to > raw.len() {
            continue;
        }
        if files.is_empty() && from > 0 {
            // Goes with the boundary above it: no parts at all would confuse
            // who reads it.
            let line = raw[done..from].trim_ascii_end();
            let line = line.iter().rposition(|b| *b == b'\n').map_or(0, |n| n + 1);
            out.extend_from_slice(&raw[done..done + line]);
            done = to;
            continue;
        }
        out.extend_from_slice(&raw[done..from]);
        if from == 0 {
            // The whole message: its own headers stay.
            out.extend(msg.parts[0].headers.iter().filter(|h| !h.name.as_str().to_ascii_lowercase().starts_with("content-")).flat_map(
                |h| raw.get(h.offset_field as usize..h.offset_end as usize).unwrap_or_default().iter().copied(),
            ));
        }
        put(&mut out, &files);
        done = to;
    }
    if done == 0 {
        return raw;
    }
    out.extend_from_slice(&raw[done..]);
    Cow::Owned(out)
}

fn is_tnef<'a>(p: &'a MessagePart<'_>) -> Option<&'a [u8]> {
    let (PartType::Binary(b) | PartType::InlineBinary(b)) = &p.body else { return None };
    let kind = p.content_type().and_then(|c| c.subtype()).unwrap_or_default().to_ascii_lowercase();
    let named = p.attachment_name().is_some_and(|n| n.eq_ignore_ascii_case("winmail.dat"));
    ((named || kind.ends_with("ms-tnef")) && b.starts_with(&SIGNATURE)).then_some(&b[..])
}

/// The files as a part of a message, with its headers.
fn put(out: &mut Vec<u8>, files: &[File]) {
    let token = |s: &str| !s.is_empty() && s.len() < 100 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"/.+-_".contains(&b));
    let mut boundary = String::from("=_tnef");
    // Base64 has no underscore, but what comes around may have this too.
    while out.windows(boundary.len()).any(|w| w == boundary.as_bytes()) {
        boundary.push('_');
    }
    out.extend_from_slice(format!("Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n").as_bytes());
    if files.is_empty() {
        out.extend_from_slice(format!("--{boundary}\r\n\r\n").as_bytes());
    }
    for (n, f) in files.iter().enumerate() {
        let name = f.name.as_deref().or(f.title.as_deref()).map_or_else(|| format!("file-{}", n + 1), str::to_string);
        let encoded: String =
            name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect();
        let mime = f.mime.as_deref().filter(|m| token(m) && m.split('/').count() == 2 && !m.to_ascii_lowercase().starts_with("multipart/"));
        let id = f.content_id.as_deref().filter(|i| token(&i.replace('@', "")));
        let id = id.map(|i| format!("Content-ID: <{i}>\r\n")).unwrap_or_default();
        out.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Type: {}\r\nContent-Disposition: attachment; filename*=utf-8''{encoded}\r\n{id}Content-Transfer-Encoding: base64\r\n\r\n",
                mime.unwrap_or("application/octet-stream")
            )
            .as_bytes(),
        );
        for line in base64::engine::general_purpose::STANDARD.encode(&f.data).as_bytes().chunks(76) {
            out.extend_from_slice(line);
            out.extend_from_slice(b"\r\n");
        }
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
}

/// What is in a `winmail.dat`; empty when it only has the message's looks.
/// None when it cannot be read: then it stays a file.
fn files(data: &[u8]) -> Option<Vec<File>> {
    let mut all = Vec::new();
    read(data, 0, &mut all)?;
    all.retain(|f| !f.data.is_empty() || f.name.is_some() || f.title.is_some());
    Some(all)
}

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// With what fills it up to four bytes.
    fn padded(&mut self, n: usize) -> Option<&'a [u8]> {
        let b = self.take(n)?;
        let _ = self.take(n.next_multiple_of(4) - n);
        Some(b)
    }
}

fn read(data: &[u8], depth: usize, all: &mut Vec<File>) -> Option<()> {
    let mut b = Bytes(data.strip_prefix(&SIGNATURE)?);
    b.take(2)?;
    let mut whole = false;
    let mut file: Option<File> = None;
    while let Some(&[level]) = b.take(1) {
        let Some(id) = b.u32() else { break };
        // Cut short, or something else follows: what was read so far counts.
        let Some(value) = b.u32().and_then(|n| b.take(n as usize)) else { break };
        whole = true;
        b.take(2);
        if level != 2 {
            continue;
        }
        match id & 0xFFFF {
            // A new file begins.
            0x9002 => {
                all.extend(file.replace(File::default()));
                if all.len() >= MOST_FILES {
                    return Some(());
                }
            }
            0x8010 => file.get_or_insert_default().title = text(value),
            0x800F => file.get_or_insert_default().data = value.to_vec(),
            0x9005 => {
                let f = file.get_or_insert_default();
                if let Some(inner) = properties(value, f) {
                    let mut more = Vec::new();
                    if depth < DEEPEST && read(inner, depth + 1, &mut more).is_some() && !more.is_empty() {
                        file = None;
                        all.extend(more);
                    } else if f.data.is_empty() {
                        f.data = inner.to_vec();
                    }
                }
            }
            _ => {}
        }
    }
    all.extend(file);
    all.truncate(MOST_FILES);
    whole.then_some(())
}

fn text(b: &[u8]) -> Option<String> {
    clean(&decode_text(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]))
}

fn wide(b: &[u8]) -> Option<String> {
    let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect();
    clean(&String::from_utf16_lossy(&units))
}

/// A name without the way to it on the sender's computer.
fn clean(s: &str) -> Option<String> {
    let s = s.rsplit(['/', '\\']).next().unwrap_or(s).trim().trim_matches('\0');
    (!s.is_empty()).then(|| s.chars().filter(|c| !c.is_control()).take(255).collect())
}

/// Reads the properties of a file into `f`. Gives the message it is, when it
/// is one.
fn properties<'a>(data: &'a [u8], f: &mut File) -> Option<&'a [u8]> {
    let mut b = Bytes(data);
    let mut inner = None;
    for _ in 0..b.u32()? {
        let Some(tag) = b.u32() else { break };
        let (kind, id) = (tag & 0xFFFF, tag >> 16);
        if id >= 0x8000 && named(&mut b).is_none() {
            break;
        }
        let several = kind & 0x1000 != 0;
        let fixed = match kind & 0x0FFF {
            0x02 | 0x03 | 0x04 | 0x0A | 0x0B => Some(4),
            0x05 | 0x06 | 0x07 | 0x14 | 0x40 => Some(8),
            0x48 => Some(16),
            0x0D | 0x1E | 0x1F | 0x102 => None,
            _ => break,
        };
        let count = if several || fixed.is_none() { b.u32() } else { Some(1) };
        let Some(count) = count else { break };
        let mut value: Option<&[u8]> = None;
        let mut broken = false;
        for _ in 0..count {
            let v = match fixed {
                Some(n) => b.take(n),
                None => b.u32().and_then(|n| b.padded(n as usize)),
            };
            let Some(v) = v else {
                broken = true;
                break;
            };
            value.get_or_insert(v);
        }
        let Some(value) = value.filter(|_| !broken) else {
            if broken { break } else { continue }
        };
        let string = || match kind & 0x0FFF {
            0x1E => text(value),
            0x1F => wide(value),
            _ => None,
        };
        match id {
            // The long name before the one to show.
            0x3707 => f.name = string().or(f.name.take()),
            0x3001 => f.name = f.name.take().or_else(string),
            0x3704 => f.title = string().or(f.title.take()),
            0x370E => f.mime = string_of(kind, value),
            0x3712 => f.content_id = string_of(kind, value).map(|i| i.trim_matches(['<', '>']).to_string()),
            0x3701 => {
                // An object is preceded by what kind it is.
                let v = if kind == 0x0D { value.get(16..).unwrap_or_default() } else { value };
                if v.starts_with(&SIGNATURE) {
                    inner = Some(v);
                } else if f.data.is_empty() {
                    f.data = v.to_vec();
                }
            }
            _ => {}
        }
    }
    inner
}

/// As `clean`, but with its slashes.
fn string_of(kind: u32, b: &[u8]) -> Option<String> {
    let s = if kind == 0x1F {
        String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    } else {
        String::from_utf8_lossy(b).into_owned()
    };
    Some(s.trim_matches(['\0', ' ']).to_string()).filter(|s| !s.is_empty())
}

/// Skips the name of a property that has one.
fn named(b: &mut Bytes<'_>) -> Option<()> {
    b.take(16)?;
    if b.u32()? == 0 {
        b.u32()?;
    } else {
        let n = b.u32()? as usize;
        b.padded(n)?;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attribute(level: u8, id: u32, data: &[u8]) -> Vec<u8> {
        let mut v = vec![level];
        v.extend(id.to_le_bytes());
        v.extend((data.len() as u32).to_le_bytes());
        v.extend(data);
        v.extend([0, 0]);
        v
    }

    fn wrap(attributes: &[Vec<u8>]) -> Vec<u8> {
        [&SIGNATURE[..], &[1, 0], &attribute(1, 0x0008_9006, &[0, 0, 1, 0]), &attributes.concat()].concat()
    }

    /// A property of variable length.
    fn property(kind: u32, id: u32, data: &[u8]) -> Vec<u8> {
        let mut v = (id << 16 | kind).to_le_bytes().to_vec();
        if id >= 0x8000 {
            v.extend([7; 16]);
            v.extend(1u32.to_le_bytes());
            v.extend(6u32.to_le_bytes());
            v.extend(b"a\0b\0\0\0\0\0");
        }
        v.extend(1u32.to_le_bytes());
        v.extend((data.len() as u32).to_le_bytes());
        v.extend(data);
        v.resize(v.len().next_multiple_of(4), 0);
        v
    }

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }

    fn file(title: &str, data: &[u8], properties: &[Vec<u8>]) -> Vec<u8> {
        let count = (properties.len() as u32 + 2).to_le_bytes();
        // A number and several of them come before the rest.
        let numbers = [&0x0E20_0003u32.to_le_bytes()[..], &[1, 0, 0, 0], &0x0E21_1003u32.to_le_bytes(), &[2, 0, 0, 0], &[0; 8]].concat();
        [
            attribute(2, 0x0006_9002, &[0; 14]),
            attribute(2, 0x0001_8010, &[title.as_bytes(), &[0]].concat()),
            attribute(2, 0x0006_800F, data),
            attribute(2, 0x0006_9005, &[&count[..], &numbers, &properties.concat()].concat()),
        ]
        .concat()
    }

    fn mail(data: &[u8]) -> Vec<u8> {
        let encoded = base64::engine::general_purpose::STANDARD.encode(data);
        format!(
            "From: a@x.example\r\nSubject: Files\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nHello\r\n\
             --b\r\nContent-Type: application/ms-tnef; name=\"winmail.dat\"\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"winmail.dat\"\r\n\r\n{encoded}\r\n\
             --b\r\nContent-Type: text/plain; name=last.txt\r\nContent-Disposition: attachment; filename=last.txt\r\n\r\nlast\r\n--b--\r\n"
        )
        .into_bytes()
    }

    #[test]
    fn shows_the_files_inside() {
        let inside = wrap(&[file("DEEP.TXT", b"deep", &[])]);
        let object = [&[9; 16][..], &inside].concat();
        let data = wrap(&[
            file("ANGEBO~1.PDF", b"%PDF-1", &[property(0x1F, 0x8001, &utf16("x")), property(0x1F, 0x3707, &utf16("C:\\x\\Angebot \u{fc}\u{20ac}.pdf")), property(0x1E, 0x370E, b"application/pdf\0")]),
            file("logo.png", b"png", &[property(0x1E, 0x3712, b"<logo@x>\0"), property(0x1E, 0x370E, b"bad\r\nX: y\0")]),
            file("", b"", &[property(0x0D, 0x3701, &object)]),
        ]);
        let raw = mail(&data);
        let p = crate::parse(&raw);
        let got: Vec<_> = p.attachments.iter().map(|a| (a.filename.as_deref().unwrap(), a.content_type.as_str(), crate::extract_part(&raw, a.part_index).unwrap())).collect();
        assert_eq!(
            got,
            [
                ("Angebot \u{fc}\u{20ac}.pdf", "application/pdf", b"%PDF-1".to_vec()),
                ("logo.png", "application/octet-stream", b"png".to_vec()),
                ("DEEP.TXT", "application/octet-stream", b"deep".to_vec()),
                ("last.txt", "text/plain", b"last".to_vec()),
            ]
        );
        assert_eq!(p.attachments[1].content_id.as_deref(), Some("logo@x"));
        assert_eq!((p.subject.as_deref(), p.text_body.trim(), p.size), (Some("Files"), "Hello", raw.len()));
    }

    #[test]
    fn what_is_no_use_goes_and_what_is_unknown_stays() {
        let names = |data: &[u8]| crate::parse(&mail(data)).attachments.into_iter().filter_map(|a| a.filename).collect::<Vec<_>>();
        // Only how the text looks in Outlook.
        assert_eq!(names(&wrap(&[attribute(1, 0x0006_9003, &[0; 4])])), ["last.txt"]);
        let p = crate::parse(&[&b"Subject: Only\r\nContent-Type: application/ms-tnef\r\nContent-Transfer-Encoding: base64\r\n\r\n"[..], base64::engine::general_purpose::STANDARD.encode(wrap(&[])).as_bytes()].concat());
        assert_eq!((p.subject.as_deref(), p.attachments.len(), p.text_body.trim()), (Some("Only"), 0, ""));
        assert_eq!(names(b"something else"), ["winmail.dat", "last.txt"]);
        assert_eq!(names(&SIGNATURE), ["winmail.dat", "last.txt"]);
        // Cut short anywhere, it never panics.
        let data = wrap(&[file("a.txt", b"one", &[property(0x1F, 0x3707, &utf16("long.txt"))]), file("b.txt", b"two", &[])]);
        for n in 0..data.len() {
            let _ = files(&data[..n]);
        }
        assert_eq!(files(&data[..data.len() - 1]).unwrap().len(), 2);
        // All of the mail.
        let whole = [&b"From: a@x.example\r\nSubject: Only\r\nContent-Type: application/ms-tnef\r\nContent-Transfer-Encoding: base64\r\n\r\n"[..], base64::engine::general_purpose::STANDARD.encode(&data).as_bytes()].concat();
        let p = crate::parse(&whole);
        assert_eq!((p.subject.as_deref(), p.attachments.len(), p.attachments[0].filename.as_deref()), (Some("Only"), 2, Some("long.txt")));
    }
}
