//! MIME parsing for Mailmux.
//!
//! A thin, defensive wrapper around [`mail_parser`]. [`parse`] turns raw
//! RFC 5322 bytes into an owned, serialisable [`ParsedMessage`] and never
//! panics or fails hard: hostile or malformed input yields a best-effort
//! result with whatever fields could be recovered.

mod booking;
mod auto_reply;
mod bounce;
mod category;
mod certified;
mod charset;
mod delivery;
pub mod cms;
mod invite;
mod code;
mod markdown;
mod parcel;
mod plain_event;
mod plans;
mod protected;
mod receipt;
mod subject;
mod text;
mod tnef;
mod trust;

use chrono::{DateTime, TimeZone, Utc};
use mail_parser::{
    Address, HeaderName, HeaderValue, Message, MessageParser, MessagePart, MimeHeaders, PartType,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub use subject::normalize_subject;
pub use auto_reply::{is_automatic, may_auto_reply};
pub use category::{classify, Category};
pub use certified::{Certified, CertifiedKind};
pub use charset::{decode_as, decode_text};
pub use delivery::{delivery, Delivery};
pub use booking::{event_file, bookings, Booking};
pub use code::login_code;
pub use bounce::{bounce, Bounce, Undelivered};
pub use markdown::markdown;
pub use parcel::{parcels, Parcel};
pub use plans::{plans, Plan};
pub use plain_event::{plain_events, Moment, PlainEvent, Repeat};
pub use receipt::{read_receipt, receipt_to, ReadReceipt};
pub use protected::{protected, single_from, enclosed_keys, with_content, Protected};
pub use invite::{as_cancelled, calendar_change, calendar_file, event_version, has_event, invite, invite_reply, invite_uid, organizer, repeats, without_details, without_people, Attendee, CalendarChange, EventVersion, Invite};
pub use trust::{assess as assess_trust, AuthSummary, Trust, TrustContext, TrustLevel, TrustReason};

/// Maximum snippet length in characters.
pub const SNIPPET_LEN: usize = 200;

/// A mailbox: display name plus address.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EmailAddress {
    pub name: Option<String>,
    /// The address as written (trimmed). May be empty for malformed input
    /// that only carried a display name.
    pub address: String,
}

/// One attachment (or inline resource) of a message.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Attachment {
    pub filename: Option<String>,
    /// Lowercased `type/subtype`, e.g. `application/pdf`.
    pub content_type: String,
    /// Decoded size in bytes.
    pub size: usize,
    /// Content-ID without angle brackets.
    pub content_id: Option<String>,
    pub is_inline: bool,
    /// The formatted text shows this picture. The server says so once it
    /// has put them together.
    #[serde(default)]
    pub in_body: bool,
    /// Index of the part in the parsed MIME tree; pass to
    /// [`extract_part`] to get the decoded bytes later.
    pub part_index: u32,
}

impl Attachment {
    /// Whether it is a mail of its own. By name too: many programs label an
    /// `.eml` file `application/octet-stream`.
    pub fn is_mail(&self) -> bool {
        self.content_type == "message/rfc822" || self.filename.as_deref().is_some_and(|n| n.trim().to_ascii_lowercase().ends_with(".eml"))
    }
}

/// `List-Unsubscribe` data (RFC 2369 / RFC 8058).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ListUnsubscribe {
    /// URIs in header order (`mailto:` and `https:`), without angle brackets.
    pub uris: Vec<String>,
    /// True when `List-Unsubscribe-Post: List-Unsubscribe=One-Click` is present.
    pub one_click: bool,
}

/// Owned, provider-independent view of a parsed message.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ParsedMessage {
    /// Message-ID without angle brackets.
    pub message_id: Option<String>,
    pub in_reply_to: Vec<String>,
    pub references: Vec<String>,
    pub subject: Option<String>,
    /// Subject with reply/forward prefixes and `[list]` tags removed. Empty
    /// for certified mail, which never joins a conversation by subject.
    pub normalized_subject: String,
    pub from: Option<EmailAddress>,
    pub sender: Option<EmailAddress>,
    pub reply_to: Vec<EmailAddress>,
    pub to: Vec<EmailAddress>,
    pub cc: Vec<EmailAddress>,
    pub bcc: Vec<EmailAddress>,
    pub date: Option<DateTime<Utc>>,
    /// The day it was sent, where the sender was.
    #[serde(default)]
    pub sent_day: Option<chrono::NaiveDate>,
    /// Plain text body; derived from HTML when the message has no text part.
    pub text_body: String,
    /// Raw (unsanitised) HTML body, if the message has an HTML part.
    pub html_body: Option<String>,
    pub snippet: String,
    pub attachments: Vec<Attachment>,
    pub list_unsubscribe: Option<ListUnsubscribe>,
    /// The list identifier (inside the angle brackets of `List-Id`).
    pub list_id: Option<String>,
    /// Lowercased `Precedence` header (`bulk`, `list`, `junk`, ...).
    pub precedence: Option<String>,
    /// A `List-Post` header with an address: a discussion list, where
    /// members can write (announce-only lists say `NO`).
    #[serde(default)]
    pub list_post: bool,
    /// Lowercased `Auto-Submitted` header (`auto-generated`, `auto-replied`).
    #[serde(default)]
    pub auto_submitted: Option<String>,
    /// Microsoft's Bulk Complaint Level (`BCL:n` in `X-Microsoft-Antispam`,
    /// 0 to 9), stamped by Outlook and Exchange Online on arrival.
    #[serde(default)]
    pub bulk_level: Option<u8>,
    /// Raw, unfolded `Authentication-Results` header values.
    pub authentication_results: Vec<String>,
    /// True when a `text/calendar` (or `application/ics`) part is present.
    pub has_calendar: bool,
    /// Italian certified mail, or a receipt of it.
    #[serde(default)]
    pub certified: Option<Certified>,
    /// Size of the raw message in bytes.
    pub size: usize,
}

impl ParsedMessage {
    /// The server named at the start of the topmost Authentication-Results
    /// header ("mx.google.com"), lowercase; None when it names none (as
    /// Microsoft writes it) or there is no such header.
    pub fn authserv_id(&self) -> Option<String> {
        let top = strip_comments(self.authentication_results.first()?);
        let first = top.split(';').next()?.split_whitespace().next()?;
        (!first.contains('=')).then(|| first.to_ascii_lowercase())
    }

    /// Did the receiving server report a DMARC pass for the From domain?
    ///
    /// Only the topmost `Authentication-Results` header counts: the receiving
    /// server adds its own above everything the sender wrote, so headers
    /// further down may be forged. Fails closed when the header is missing,
    /// does not say `dmarc=pass`, or names another `header.from` domain.
    pub fn dmarc_pass(&self) -> bool {
        let Some(domain) = self.from.as_ref().and_then(|f| f.address.rsplit_once('@')).map(|(_, d)| d.trim()) else {
            return false;
        };
        self.authentication_results.first().is_some_and(|top| dmarc_passed(top, domain))
    }

    /// Lowercased addresses of From, Sender, Reply-To, To, Cc and Bcc.
    pub fn participants(&self) -> BTreeSet<String> {
        self.from
            .iter()
            .chain(self.sender.iter())
            .chain(self.reply_to.iter())
            .chain(self.to.iter())
            .chain(self.cc.iter())
            .chain(self.bcc.iter())
            .map(|a| a.address.trim().to_lowercase())
            .filter(|a| !a.is_empty())
            .collect()
    }
}

/// Does an `Authentication-Results` value say `dmarc=pass` for the From
/// domain `domain`?
pub fn dmarc_passed(results: &str, domain: &str) -> bool {
    strip_comments(results).split(';').any(|entry| {
        let mut words = entry.split_whitespace();
        let Some(result) = words.next() else { return false };
        result.eq_ignore_ascii_case("dmarc=pass")
            && words.any(|w| {
                w.split_once('=')
                    .is_some_and(|(k, v)| k.eq_ignore_ascii_case("header.from") && v.trim_matches('"').eq_ignore_ascii_case(domain))
            })
    })
}

/// Parse a raw RFC 5322 message. Never panics; on unparseable input the
/// result holds best-effort fields (at least `size` and a text body).
pub fn parse(raw: &[u8]) -> ParsedMessage {
    let mut p = std::panic::catch_unwind(|| parse_inner(&readable(raw))).unwrap_or_else(|_| fallback(raw));
    p.size = raw.len();
    make_storable(&mut p);
    p
}

/// The message with what its parts hold in places a parser reads.
fn readable(raw: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    tnef::unwrapped(charset::mended(protected::opened(raw)))
}

/// Longest id or address kept, in bytes: the longest line mail may have.
const MAX_ID: usize = 998;

/// A database takes neither NUL characters in text nor endless keys in an
/// index. Nothing else in a message may keep it from being stored.
fn make_storable(p: &mut ParsedMessage) {
    fn no_nul(s: &mut String) {
        if s.contains('\0') {
            *s = s.replace('\0', "");
        }
    }
    let ids = |v: &mut Vec<String>| {
        v.iter_mut().for_each(no_nul);
        v.retain(|id| !id.is_empty() && id.len() <= MAX_ID);
    };
    // Without one, a message is told apart by its contents.
    p.message_id.iter_mut().for_each(no_nul);
    p.message_id = p.message_id.take().filter(|id| !id.is_empty() && id.len() <= MAX_ID);
    ids(&mut p.in_reply_to);
    ids(&mut p.references);
    let people = p.from.iter_mut().chain(&mut p.sender).chain(&mut p.reply_to).chain(&mut p.to).chain(&mut p.cc).chain(&mut p.bcc);
    for a in people {
        a.address = one_line(&a.address);
        a.name.iter_mut().for_each(|n| *n = one_line(n));
        if a.address.len() > MAX_ID {
            let end = (0..=MAX_ID).rev().find(|&i| a.address.is_char_boundary(i)).unwrap_or(0);
            a.address.truncate(end);
        }
    }
    for f in &mut p.attachments {
        f.filename.iter_mut().chain(&mut f.content_id).for_each(|n| *n = one_line(n));
        f.content_type = one_line(&f.content_type);
        // "photo", then from right to left "gnp.exe": it would read as a picture.
        if let Some(n) = &mut f.filename {
            n.retain(|c| !matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'));
        }
    }
    if let Some(u) = &mut p.list_unsubscribe {
        u.uris.iter_mut().for_each(no_nul);
    }
    p.authentication_results.iter_mut().for_each(no_nul);
    p.subject.iter_mut().for_each(|s| *s = one_line(s));
    let single = p.html_body.iter_mut().chain(&mut p.list_id).chain(&mut p.precedence).chain(&mut p.auto_submitted);
    single.chain([&mut p.normalized_subject, &mut p.text_body, &mut p.snippet]).for_each(no_nul);
}

/// Decoded bytes of the MIME part at `part_index` (see
/// [`Attachment::part_index`]). Returns `None` if the index is out of range,
/// the message cannot be parsed, or the part is a multipart container.
pub fn extract_part(raw: &[u8], part_index: u32) -> Option<Vec<u8>> {
    std::panic::catch_unwind(|| {
        // As in `parse`, so that the parts are the same.
        let raw = readable(raw);
        let msg = MessageParser::default().parse(&raw[..])?;
        let part = msg.parts.get(part_index as usize)?;
        match &part.body {
            // The file as it was sent, whatever its charset.
            PartType::Text(t) | PartType::Html(t) => charset::part_bytes(&msg, part).or_else(|| Some(t.as_bytes().to_vec())),
            PartType::Binary(b) | PartType::InlineBinary(b) => Some(b.to_vec()),
            PartType::Message(m) => Some(m.raw_message().to_vec()),
            PartType::Multipart(_) => None,
        }
    })
    .ok()
    .flatten()
}

/// HTML nested deeper than this is not worth parsing: the time it takes
/// grows with the square of the depth, and no real mail comes close.
pub const MAX_HTML_NESTING: usize = 3000;

/// At most how deep the elements of `html` nest, counting tags that are
/// never closed as nesting. Cheap, to tell what is safe to parse.
pub fn html_depth(html: &str) -> usize {
    const VOID: [&str; 12] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "wbr"];
    let (mut depth, mut max) = (0usize, 0);
    for t in html.split('<').skip(1) {
        if t.starts_with('/') {
            depth = depth.saturating_sub(1);
        } else if t.starts_with(|c: char| c.is_ascii_alphabetic()) {
            let name = &t[..t.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(t.len())];
            if !VOID.iter().any(|v| name.eq_ignore_ascii_case(v)) {
                depth += 1;
                max = max.max(depth);
            }
        }
    }
    max
}

fn fallback(raw: &[u8]) -> ParsedMessage {
    let text: String = decode_text(raw).chars().take(1 << 20).collect();
    ParsedMessage {
        snippet: make_snippet(&text),
        text_body: text,
        size: raw.len(),
        ..Default::default()
    }
}

fn parse_inner(raw: &[u8]) -> ParsedMessage {
    let Some(msg) = MessageParser::default().parse(raw) else {
        return fallback(raw);
    };

    let subject = msg.subject().map(|s| s.trim().to_string());
    let mut normalized_subject = subject.as_deref().map(normalize_subject).unwrap_or_default();

    let (mut text_body, mut html_body) = bodies(&msg);
    let certified = certified::certified(&msg, &text_body);
    if let Some(Certified { kind: CertifiedKind::Message, part: Some(part), .. }) = certified {
        let inner = certified::inner(&msg, part).map(|raw| charset::mended(raw.into()).into_owned());
        if let Some(m) = inner.as_deref().and_then(|raw| MessageParser::default().parse(raw)) {
            (text_body, html_body) = bodies(&m);
        }
    }
    let mut references = id_list(&msg, HeaderName::References, "References");
    if certified.is_some() {
        // The message it is, or is about, as its sender's program named it.
        let about = raw_header(&msg, "X-Riferimento-Message-ID").and_then(|v| normalize_message_id(&v));
        references.extend(about.filter(|id| !references.contains(id)));
        // That says what belongs together. Two with the same subject do not.
        normalized_subject.clear();
    }
    if let Some(about) = bounce::of(&msg).and_then(|b| normalize_message_id(&b.message_id?)) {
        if !references.contains(&about) {
            references.push(about);
        }
        normalized_subject.clear();
    }
    let snippet = make_snippet(&text_body);

    let mut list_unsubscribe = raw_header(&msg, "List-Unsubscribe").map(|v| ListUnsubscribe {
        uris: angle_items(&v),
        one_click: false,
    });
    if let Some(lu) = list_unsubscribe.as_mut() {
        lu.one_click = raw_headers(&msg, "List-Unsubscribe-Post")
            .iter()
            .any(|v| v.to_ascii_lowercase().replace(' ', "").contains("list-unsubscribe=one-click"));
    }

    let list_id = raw_header(&msg, "List-Id").and_then(|v| {
        angle_items(&v)
            .into_iter()
            .next()
            .or_else(|| Some(v.trim().to_string()))
            .filter(|s| !s.is_empty())
    });

    ParsedMessage {
        message_id: msg.message_id().and_then(normalize_message_id).or_else(|| {
            raw_header(&msg, "Message-ID")
                .and_then(|v| ids_from_raw(&v).into_iter().next())
        }),
        in_reply_to: id_list(&msg, HeaderName::InReplyTo, "In-Reply-To"),
        references,
        subject,
        normalized_subject,
        from: first_addr(msg.from()),
        sender: first_addr(msg.sender()),
        reply_to: addr_list(msg.reply_to()),
        to: msg.all_to().flat_map(|a| addr_list(Some(a))).collect(),
        cc: msg.all_cc().flat_map(|a| addr_list(Some(a))).collect(),
        bcc: msg.all_bcc().flat_map(|a| addr_list(Some(a))).collect(),
        date: msg.date().and_then(|d| {
            if !d.is_valid() {
                return None;
            }
            Utc.timestamp_opt(d.to_timestamp(), 0).single()
        }),
        sent_day: msg
            .date()
            .filter(|d| d.is_valid())
            .and_then(|d| chrono::NaiveDate::from_ymd_opt(d.year.into(), d.month.into(), d.day.into())),
        text_body,
        html_body,
        snippet,
        attachments: attachments(&msg),
        list_unsubscribe,
        list_id,
        precedence: raw_header(&msg, "Precedence")
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty()),
        list_post: raw_header(&msg, "List-Post").is_some_and(|v| v.contains('<')),
        bulk_level: raw_header(&msg, "X-Microsoft-Antispam").and_then(|v| {
            v.split(';')
                .find_map(|f| f.trim().strip_prefix("BCL:").and_then(|n| n.trim().parse::<u8>().ok()))
                .filter(|n| *n <= 9)
        }),
        auto_submitted: raw_header(&msg, "Auto-Submitted")
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty() && v != "no"),
        authentication_results: raw_headers(&msg, "Authentication-Results"),
        has_calendar: msg.parts.iter().any(is_calendar),
        certified,
        size: raw.len(),
    }
}

fn bodies(msg: &Message<'_>) -> (String, Option<String>) {
    let mut texts = Vec::new();
    let mut htmls = Vec::new();
    for &id in &msg.text_body {
        let Some(p) = msg.parts.get(id as usize) else { continue };
        match &p.body {
            PartType::Text(t) => {
                let t = charset::part_text(msg, p, t, false);
                let has = |name: &str, value: &str| p.content_type().and_then(|c| c.attribute(name)).is_some_and(|v| v.eq_ignore_ascii_case(value));
                texts.push(if has("format", "flowed") { text::unflowed(&t, has("delsp", "yes")) } else { t });
            }
            PartType::Html(h) => texts.push(text::of_html(&charset::part_text(msg, p, h, true))),
            _ => {}
        }
    }
    for &id in &msg.html_body {
        let Some(p) = msg.parts.get(id as usize) else { continue };
        if let PartType::Html(h) = &p.body {
            htmls.push(charset::part_text(msg, p, h, true));
        }
    }
    let text = texts.join("\n").trim().to_string();
    let text = if text.is_empty() && !htmls.is_empty() {
        text::of_html(&htmls.join("\n"))
    } else {
        text
    };
    let html = if htmls.is_empty() { None } else { Some(htmls.join("\n")) };
    (text, html)
}

fn attachments(msg: &Message<'_>) -> Vec<Attachment> {
    let signature = protected::signature_part(msg);
    msg.attachments
        .iter()
        .filter(|id| Some(**id) != signature)
        .filter_map(|&id| {
            let part = msg.parts.get(id as usize)?;
            let size = match &part.body {
                PartType::Text(t) | PartType::Html(t) => charset::part_bytes(msg, part).map_or(t.len(), |b| b.len()),
                PartType::Binary(b) | PartType::InlineBinary(b) => b.len(),
                PartType::Message(m) => m.raw_message().len(),
                PartType::Multipart(_) => 0,
            };
            let content_type = content_type_of(part);
            // What a read receipt says to the mail program (`read_receipt`).
            // Nor the note that an encrypted message follows.
            if matches!(content_type.as_str(), "message/disposition-notification" | "application/pgp-encrypted") {
                return None;
            }
            // An invitation among the forms of the text is one of them, no file.
            let form = is_calendar(part)
                && part.content_disposition().is_none()
                && part.attachment_name().is_none()
                && part.contents().windows(12).any(|w| w == b"BEGIN:VEVENT");
            let is_inline = form
                || matches!(part.body, PartType::InlineBinary(_))
                || part.content_disposition().is_some_and(|cd| cd.is_inline());
            let filename = part.attachment_name().map(str::to_string).or_else(|| {
                if let PartType::Message(m) = &part.body {
                    m.subject().map(|s| format!("{s}.eml"))
                } else if is_calendar(part) && !form {
                    Some("invite.ics".into())
                } else {
                    None
                }
            });
            Some(Attachment {
                filename,
                content_type,
                size,
                content_id: part.content_id().and_then(normalize_message_id),
                is_inline,
                in_body: false,
                part_index: id,
            })
        })
        .collect()
}

fn content_type_of(part: &MessagePart<'_>) -> String {
    match part.content_type() {
        Some(ct) => match &ct.c_subtype {
            Some(st) => format!("{}/{}", ct.c_type, st).to_ascii_lowercase(),
            None => ct.c_type.to_ascii_lowercase(),
        },
        None => match &part.body {
            PartType::Text(_) => "text/plain".into(),
            PartType::Html(_) => "text/html".into(),
            PartType::Message(_) => "message/rfc822".into(),
            _ => "application/octet-stream".into(),
        },
    }
}

fn is_calendar(part: &MessagePart<'_>) -> bool {
    part.is_content_type("text", "calendar") || part.is_content_type("application", "ics")
}

fn convert_addr(a: &mail_parser::Addr<'_>) -> Option<EmailAddress> {
    let name = a
        .name()
        .map(|n| n.trim().trim_matches('"').trim().to_string())
        .filter(|n| !n.is_empty());
    let address = a.address().map(|s| s.trim().to_string()).unwrap_or_default();
    if name.is_none() && address.is_empty() {
        return None;
    }
    Some(EmailAddress { name, address })
}

fn addr_list(a: Option<&Address<'_>>) -> Vec<EmailAddress> {
    a.map(|a| a.iter().filter_map(convert_addr).collect()).unwrap_or_default()
}

fn first_addr(a: Option<&Address<'_>>) -> Option<EmailAddress> {
    addr_list(a).into_iter().next()
}

/// `s` without line breaks and other control characters, which encoded
/// headers can hide.
pub fn one_line(s: &str) -> String {
    if !s.contains(char::is_control) {
        return s.to_string();
    }
    let lines = s.split(['\r', '\n', '\t']).map(|p| p.replace(char::is_control, "").trim().to_string());
    lines.filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Strip angle brackets and whitespace from a Message-ID / Content-ID.
pub fn normalize_message_id(id: &str) -> Option<String> {
    let s: String = id
        .trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn id_list(msg: &Message<'_>, name: HeaderName<'static>, raw_name: &str) -> Vec<String> {
    let parsed: Vec<String> = match msg.header(name) {
        Some(HeaderValue::Text(t)) => normalize_message_id(t).into_iter().collect(),
        Some(HeaderValue::TextList(l)) => l.iter().filter_map(|t| normalize_message_id(t)).collect(),
        _ => Vec::new(),
    };
    let ids = if parsed.is_empty() {
        raw_headers(msg, raw_name)
            .iter()
            .flat_map(|v| ids_from_raw(v))
            .collect()
    } else {
        parsed
    };
    dedup_keep_order(ids)
}

/// Best-effort extraction of `<...>` ids from a raw header; falls back to
/// whitespace-separated tokens containing `@`.
fn ids_from_raw(v: &str) -> Vec<String> {
    let items = angle_items(v);
    if !items.is_empty() {
        return items.iter().filter_map(|s| normalize_message_id(s)).collect();
    }
    v.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| t.contains('@'))
        .filter_map(normalize_message_id)
        .collect()
}

fn dedup_keep_order(v: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    v.into_iter().filter(|s| seen.insert(s.clone())).collect()
}

/// Items between `<` and `>`, trimmed and non-empty.
fn angle_items(v: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = v;
    while let Some(start) = rest.find('<') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('>') else { break };
        let item: String = after[..end].chars().filter(|c| !c.is_whitespace()).collect();
        if !item.is_empty() {
            out.push(item);
        }
        rest = &after[end + 1..];
    }
    out
}

fn unfold(v: &str) -> String {
    v.split(['\r', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn raw_headers(msg: &Message<'_>, name: &str) -> Vec<String> {
    msg.headers_raw()
        .filter(|(n, _)| n.trim().eq_ignore_ascii_case(name))
        .map(|(_, v)| unfold(v))
        .filter(|v| !v.is_empty())
        .collect()
}

/// Drops RFC 5322 comments (nested parentheses), which may hold any text.
pub(crate) fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    let mut escaped = false;
    for c in s.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' if depth > 0 => escaped = true,
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fn raw_header(msg: &Message<'_>, name: &str) -> Option<String> {
    raw_headers(msg, name).into_iter().next()
}

fn make_snippet(text: &str) -> String {
    if text.trim_start().starts_with(protected::PGP_MESSAGE) {
        return String::new();
    }
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= SNIPPET_LEN {
        collapsed
    } else {
        let mut s: String = collapsed.chars().take(SNIPPET_LEN).collect();
        s.truncate(s.trim_end().len());
        s.push('…');
        s
    }
}

#[cfg(test)]
mod tests {
    fn with_auth(from: &str, headers: &[&str]) -> ParsedMessage {
        let mut raw = String::new();
        for h in headers {
            raw.push_str(&format!("Authentication-Results: {h}\r\n"));
        }
        raw.push_str(&format!("From: {from}\r\nSubject: x\r\n\r\nbody\r\n"));
        super::parse(raw.as_bytes())
    }

    #[test]
    fn nothing_a_database_refuses() {
        let long = "x".repeat(3000);
        let raw = format!(
            "From: \"A\0b\" <{}\u{e8}@x.example>\r\nTo: \"c\0\" <d@x.example>\r\nSubject: =?utf-8?B?YQBi?=\r\nMessage-ID: <{long}@x>\r\n\
             References: <{long}@x> <ok@x>\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nHel\0lo\r\n\
             --b\r\nContent-Type: text/html\r\n\r\n<p>\0hi</p>\r\n--b\r\nContent-Type: application/pdf; name=\"a\0.pdf\"\r\n\r\nx\r\n--b--\r\n",
            "y".repeat(997),
        );
        let p = parse(raw.as_bytes());
        assert!(!format!("{p:?}").contains("\\0"), "{p:?}");
        assert_eq!((p.subject.as_deref(), p.message_id), (Some("ab"), None));
        assert_eq!(p.references, ["ok@x"]);
        assert!(p.text_body.contains("Hello"));
        assert!(p.from.unwrap().address.len() <= MAX_ID);
    }

    #[test]
    fn authserv_id_is_the_first_word_unless_it_is_a_result() {
        assert_eq!(with_auth("a@b.it", &["mx.google.com; dkim=pass"]).authserv_id().as_deref(), Some("mx.google.com"));
        assert_eq!(with_auth("a@b.it", &["Mail.PNLUG.it 1; spf=pass"]).authserv_id().as_deref(), Some("mail.pnlug.it"));
        assert_eq!(with_auth("a@b.it", &["spf=pass (x) smtp.mailfrom=b.it"]).authserv_id(), None);
        assert_eq!(with_auth("a@b.it", &[]).authserv_id(), None);
    }

    #[test]
    fn dmarc_pass_reads_only_the_topmost_header() {
        let gmail = "mx.google.com; dkim=pass header.i=@amazon.it; spf=pass smtp.mailfrom=amazon.it; dmarc=pass (p=QUARANTINE sp=QUARANTINE dis=NONE) header.from=amazon.it";
        assert!(with_auth("Amazon <ship@amazon.it>", &[gmail]).dmarc_pass());
        // Outlook writes no authserv-id.
        let outlook = "spf=pass (sender IP is 1.2.3.4) smtp.mailfrom=Amazon.it; dkim=pass (signature was verified) header.d=amazon.it;dmarc=pass action=none header.from=amazon.it;compauth=pass reason=100";
        assert!(with_auth("ship@AMAZON.it", &[outlook]).dmarc_pass());
        // A forged pass below the receiver's own failing header is ignored.
        let fail = "mx.example.net; dmarc=fail (p=REJECT) header.from=amazon.it";
        assert!(!with_auth("ship@amazon.it", &[fail, gmail]).dmarc_pass());
        // Pass for another domain, a pass only inside a comment, none at all.
        assert!(!with_auth("ship@amazon.it", &["mx.x; dmarc=pass header.from=evil.example"]).dmarc_pass());
        assert!(!with_auth("ship@amazon.it", &["mx.x; dmarc=none (dmarc=pass header.from=amazon.it) header.from=amazon.it"]).dmarc_pass());
        assert!(!with_auth("ship@amazon.it", &[]).dmarc_pass());
        assert!(!with_auth("ship@amazon.it", &["mx.x; dmarc=pass"]).dmarc_pass());
    }

    use super::*;

    #[test]
    fn hidden_line_breaks_end_no_header() {
        // "Offer\r\nBcc: x@y.example", encoded.
        let p = parse(b"From: =?utf-8?Q?Eve=0D=0AX:_1?= <e@y.example>\r\nSubject: =?utf-8?B?T2ZmZXINCkJjYzogeEB5LmV4YW1wbGU=?=\r\n\r\nhi");
        assert_eq!(p.subject.as_deref(), Some("Offer Bcc: x@y.example"));
        assert_eq!(p.from.unwrap().name.as_deref(), Some("Eve X: 1"));
    }

    #[test]
    fn message_id_normalisation() {
        assert_eq!(normalize_message_id(" <a@b> ").as_deref(), Some("a@b"));
        assert_eq!(normalize_message_id("<>"), None);
    }

    #[test]
    fn angle_items_works() {
        assert_eq!(
            angle_items("<mailto:x@y>, <https://u/1>"),
            vec!["mailto:x@y".to_string(), "https://u/1".to_string()]
        );
        assert!(angle_items("<unterminated").is_empty());
    }

    #[test]
    fn snippet_truncates() {
        let s = make_snippet(&"word ".repeat(100));
        assert!(s.chars().count() <= SNIPPET_LEN + 1);
        assert!(s.ends_with('…'));
    }
}
