//! Reports of a mail server that it could not deliver a message (RFC 3464).

use mail_parser::{Message, MessageParser, PartType};
use serde::Serialize;

use crate::receipt::address;

/// Most recipients listed.
const MOST: usize = 50;

/// What a mail server says it could not deliver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Bounce {
    pub recipients: Vec<Undelivered>,
    /// Message-ID of the mail it is about.
    #[serde(skip)]
    pub message_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Undelivered {
    pub address: String,
    /// The server still tries.
    pub delayed: bool,
    /// `address`, `domain`, `full`, `disabled`, `size`, `refused`,
    /// `unreachable` or `other`.
    pub reason: &'static str,
    /// What the server that turned it down said.
    pub detail: Option<String>,
}

/// The delivery report in a raw message.
pub fn bounce(raw: &[u8]) -> Option<Bounce> {
    of(&MessageParser::default().parse(raw)?)
}

pub(crate) fn of(msg: &Message<'_>) -> Option<Bounce> {
    let is = |p: &mail_parser::MessagePart<'_>, a: &str, b: &str| {
        use mail_parser::MimeHeaders;
        p.content_type().is_some_and(|c| c.ctype().eq_ignore_ascii_case(a) && c.subtype().is_some_and(|s| s.eq_ignore_ascii_case(b)))
    };
    if !msg.parts.first().is_some_and(|p| is(p, "multipart", "report")) {
        return None;
    }
    let report = msg.parts.iter().find(|p| is(p, "message", "delivery-status") || is(p, "message", "global-delivery-status"))?;
    let text = String::from_utf8_lossy(report.contents()).replace("\r\n", "\n").replace("\n ", " ").replace("\n\t", " ");
    let recipients: Vec<Undelivered> = text.split("\n\n").filter_map(recipient).take(MOST).collect();
    if recipients.is_empty() {
        return None;
    }
    let message_id = msg.parts.iter().find_map(|p| match &p.body {
        PartType::Message(m) => m.message_id().map(str::to_string),
        _ if is(p, "text", "rfc822-headers") || is(p, "message", "rfc822-headers") => {
            MessageParser::default().parse_headers(p.contents())?.message_id().map(str::to_string)
        }
        _ => None,
    });
    Some(Bounce { recipients, message_id })
}

fn recipient(block: &str) -> Option<Undelivered> {
    let field = |name: &str| {
        block.lines().filter_map(|l| l.split_once(':')).find(|(n, _)| n.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string())
    };
    // "rfc822; bo@x.example"
    let value = |v: String| match v.split_once(';') {
        Some((_, v)) => v.trim().to_string(),
        None => v,
    };
    let delayed = match field("Action")?.to_ascii_lowercase().split_whitespace().next()? {
        "failed" => false,
        "delayed" => true,
        _ => return None,
    };
    // The one the user wrote to, should it have been passed on.
    let address = ["Original-Recipient", "Final-Recipient"].iter().find_map(|f| address(&value(field(f)?)))?;
    let said = field("Diagnostic-Code").map(value).unwrap_or_default();
    let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
    let status = field("Status").and_then(|s| code(&s)).filter(|c| (c.1, c.2) != (0, 0));
    Some(Undelivered {
        address,
        delayed,
        reason: reason(status.or_else(|| code(&said)), &said.to_lowercase()),
        detail: (!said.is_empty()).then(|| said.chars().take(600).collect()),
    })
}

/// The first code such as `5.1.1`.
fn code(s: &str) -> Option<(u32, u32, u32)> {
    s.split(|c: char| !c.is_ascii_digit() && c != '.').find_map(|w| {
        let n: Vec<u32> = w.trim_end_matches('.').split('.').map(|n| n.parse().ok().filter(|n| *n < 1000)).collect::<Option<_>>()?;
        match n[..] {
            [a @ (4 | 5), b, c] => Some((a, b, c)),
            _ => None,
        }
    })
}

fn reason(code: Option<(u32, u32, u32)>, said: &str) -> &'static str {
    let (_, subject, detail) = code.unwrap_or_default();
    match (subject, detail) {
        (1, 2 | 10) => return "domain",
        (1, 0 | 1 | 3 | 6) => return "address",
        (2, 1) => return "disabled",
        (2, 2) => return "full",
        (2, 3) | (3, 4) => return "size",
        (7, _) => return "refused",
        _ => {}
    }
    let says = |all: &[&str]| all.iter().any(|w| said.contains(w));
    if says(&["over quota", "quota exceeded", "mailbox full", "mailbox is full", "out of storage"]) {
        "full"
    } else if says(&["user unknown", "unknown user", "no such user", "does not exist", "doesn't exist", "recipient address rejected", "invalid recipient", "no mailbox"]) {
        "address"
    } else if (subject, detail) == (4, 4) || says(&["host not found", "domain name not found", "nxdomain", "no such domain", "domain not found"]) {
        "domain"
    } else if says(&["blocked", "blacklist", "blocklist", "spam", "policy", "denied"]) {
        "refused"
    } else if subject == 4 || says(&["timed out", "connection refused", "unreachable"]) {
        "unreachable"
    } else {
        "other"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(recipients: &str, original: &str) -> Vec<u8> {
        format!(
            "From: MAILER-DAEMON@mx.x.example\nTo: me@x.example\nSubject: Undelivered Mail Returned to Sender\n\
             Message-ID: <bounce@mx.x.example>\nContent-Type: multipart/report; report-type=delivery-status; boundary=b\n\n\
             --b\nContent-Type: text/plain\n\nThis is the mail system at host mx.x.example.\n\
             --b\nContent-Type: message/delivery-status\n\nReporting-MTA: dns; mx.x.example\nArrival-Date: Fri, 1 Jan 2027 10:00:00 +0000\n\n{recipients}\n\
             {original}\n--b--\n"
        )
        .replace('\n', "\r\n")
        .into_bytes()
    }

    const WHOLE: &str = "--b\nContent-Type: message/rfc822\n\nFrom: me@x.example\nMessage-ID: <1@x.example>\nSubject: Hi\n\nHello";
    const HEADERS: &str = "--b\nContent-Type: text/rfc822-headers\n\nFrom: me@x.example\nMessage-ID: <1@x.example>\nSubject: Hi\n";

    #[test]
    fn who_did_not_get_it() {
        let two = "Final-Recipient: rfc822; bo@y.example\nOriginal-Recipient: rfc822;Bo@old.example\nAction: failed\nStatus: 5.1.1\nDiagnostic-Code: smtp; 550 5.1.1 <bo@y.example>:\n    Recipient address rejected\n\n\
                   Final-Recipient: rfc822; cy@y.example\nAction: delayed\nStatus: 4.4.1\nDiagnostic-Code: X-Postfix; connect to y.example[192.0.2.1]:25: Connection timed out\n\n\
                   Final-Recipient: rfc822; di@y.example\nAction: relayed\nStatus: 2.0.0\n";
        for original in [WHOLE, HEADERS] {
            let b = bounce(&report(two, original)).unwrap();
            assert_eq!(b.message_id.as_deref(), Some("1@x.example"));
            assert_eq!(b.recipients.iter().map(|r| (r.address.as_str(), r.delayed, r.reason)).collect::<Vec<_>>(), [("bo@old.example", false, "address"), ("cy@y.example", true, "unreachable")]);
            assert_eq!(b.recipients[0].detail.as_deref(), Some("550 5.1.1 <bo@y.example>: Recipient address rejected"));
        }
        // It joins the conversation of the mail it is about.
        let p = crate::parse(&report(two, WHOLE));
        assert!(p.references.contains(&"1@x.example".to_string()) && p.normalized_subject.is_empty());
        // Delivered, and mail that only looks like it.
        assert_eq!(bounce(&report("Final-Recipient: rfc822; bo@y.example\nAction: delivered\nStatus: 2.0.0\n", WHOLE)), None);
        assert_eq!(bounce(b"Subject: x\r\n\r\nFinal-Recipient: rfc822; a@x.example\r\nAction: failed"), None);
        assert_eq!(bounce(&report("Action: failed\nFinal-Recipient: rfc822; nobody\n", "")), None);
    }

    #[test]
    fn why() {
        let why = |status: &str, said: &str| {
            bounce(&report(&format!("Final-Recipient: rfc822; bo@y.example\nAction: failed\nStatus: {status}\nDiagnostic-Code: smtp; {said}\n"), "")).unwrap().recipients[0].reason
        };
        for (status, said, reason) in [
            ("5.0.0", "550-5.1.1 The email account that you tried to reach does not exist.", "address"),
            ("5.0.0", "550 No such user here", "address"),
            ("5.4.1", "550 5.4.1 Recipient address rejected: Access denied. 192.0.2.1", "address"),
            ("5.4.4", "Host or domain name not found. Name service error", "domain"),
            ("5.1.2", "x", "domain"),
            ("5.2.2", "552 5.2.2 x", "full"),
            ("5.0.0", "552 Mailbox is full", "full"),
            ("5.2.1", "x", "disabled"),
            ("5.3.4", "552 5.3.4 Message size exceeds fixed limit", "size"),
            ("5.7.1", "550 5.7.1 user unknown to our policy", "refused"),
            ("5.0.0", "554 Blocked, see https://x.example", "refused"),
            ("4.4.7", "message expired", "unreachable"),
            ("5.0.0", "554 from 5.6.7.8: sorry", "other"),
        ] {
            assert_eq!(why(status, said), reason, "{status} {said}");
        }
    }
}
