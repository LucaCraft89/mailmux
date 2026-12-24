//! Whether a message may get a reply on its own (RFC 3834): only what a
//! person wrote, so that no two machines answer each other for ever.

use mail_parser::MessageParser;

use crate::{classify, raw_headers, Category, ParsedMessage};

/// Names whose mail nobody reads.
const MACHINES: &[&str] = &[
    "mailer-daemon", "postmaster", "daemon", "root", "majordomo", "listserv", "bounce", "bounces", "autoreply", "auto-reply",
    "autoresponder", "nobody",
];

/// An out-of-office reply, a bounce or a read receipt: nobody answered.
pub fn is_automatic(p: &ParsedMessage, raw: &[u8]) -> bool {
    let from = p.from.as_ref().map(|f| f.address.trim().to_ascii_lowercase()).unwrap_or_default();
    let bounce = matches!(from.split('@').next(), Some("mailer-daemon" | "postmaster"));
    if bounce || automatic(p) || p.precedence.as_deref() == Some("auto_reply") {
        return true;
    }
    let Some(msg) = MessageParser::default().parse_headers(raw) else { return false };
    let marked = msg.headers_raw().any(|(n, _)| matches!(n.trim().to_ascii_lowercase().as_str(), "x-autoreply" | "x-autorespond" | "x-autoresponder"));
    marked || is_report(&msg)
}

fn automatic(p: &ParsedMessage) -> bool {
    p.auto_submitted.as_deref().is_some_and(|v| v.split(';').next().unwrap_or("").trim() != "no")
}

fn is_report(msg: &mail_parser::Message<'_>) -> bool {
    raw_headers(msg, "Content-Type").iter().any(|v| v.to_ascii_lowercase().starts_with("multipart/report"))
}

pub fn may_auto_reply(p: &ParsedMessage, raw: &[u8]) -> bool {
    let from = p.from.as_ref().map(|f| f.address.trim().to_ascii_lowercase()).unwrap_or_default();
    let Some((local, domain)) = from.rsplit_once('@') else { return false };
    if local.is_empty() || !domain.contains('.') || from.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let machine = MACHINES.contains(&local)
        || ["bounce-", "bounce+", "bounces-", "bounces+", "owner-"].iter().any(|s| local.starts_with(s))
        || ["-owner", "-request", "-bounces"].iter().any(|s| local.ends_with(s));
    // Never to an answer of another machine; `no` is what a person's says.
    let bulk = matches!(p.precedence.as_deref(), Some("bulk" | "junk" | "list" | "auto_reply"));
    if machine || automatic(p) || bulk || classify(p) != Category::Primary {
        return false;
    }
    let Some(msg) = MessageParser::default().parse_headers(raw) else { return false };
    let report = msg.headers_raw().any(|(n, _)| {
        let n = n.trim().to_ascii_lowercase();
        n.starts_with("list-") || matches!(n.as_str(), "x-autoreply" | "x-autorespond" | "x-autoresponder" | "x-mailing-list")
    }) || is_report(&msg);
    let asked_not = raw_headers(&msg, "X-Auto-Response-Suppress").iter().any(|v| {
        v.split(',').any(|w| matches!(w.trim().to_ascii_lowercase().as_str(), "all" | "oof" | "autoreply"))
    });
    // A bounce, whatever it says it is.
    let nobody = raw_headers(&msg, "Return-Path").iter().any(|v| v.replace(' ', "") == "<>");
    !report && !asked_not && !nobody
}

#[cfg(test)]
mod tests {
    use super::*;

    fn may(head: &str) -> bool {
        let raw = format!("{head}Subject: Hi\r\nTo: me@x.example\r\n\r\nHello");
        may_auto_reply(&crate::parse(raw.as_bytes()), raw.as_bytes())
    }

    #[test]
    fn an_answer_is_what_a_person_wrote() {
        let auto = |head: &str| {
            let raw = format!("{head}Subject: Re: Hi\r\nTo: me@x.example\r\n\r\nHello");
            is_automatic(&crate::parse(raw.as_bytes()), raw.as_bytes())
        };
        assert!(!auto("From: Anna <anna@y.example>\r\n"));
        assert!(!auto("From: support@y.example\r\nAuto-Submitted: no\r\nPrecedence: list\r\n"));
        assert!(auto("From: anna@y.example\r\nAuto-Submitted: auto-replied\r\n"));
        assert!(auto("From: anna@y.example\r\nX-Autoreply: yes\r\n"));
        assert!(auto("From: MAILER-DAEMON@y.example\r\n"));
        assert!(auto("From: a@y.example\r\nContent-Type: multipart/report; boundary=b\r\n"));
    }

    #[test]
    fn people_are_answered_and_machines_are_not() {
        let anna = "From: Anna <anna@y.example>\r\n";
        assert!(may(anna));
        assert!(may(&format!("Return-Path: <anna@y.example>\r\nAuto-Submitted: no\r\nPrecedence: normal\r\n{anna}")));
        assert!(may(&format!("X-Auto-Response-Suppress: DR, RN\r\n{anna}")));
        for h in [
            "Auto-Submitted: auto-replied",
            "Auto-Submitted: auto-generated; type=x",
            "Precedence: bulk",
            "Precedence: auto_reply",
            "List-Id: <talk.y.example>",
            "List-Unsubscribe: <https://y.example/u>",
            "X-Auto-Response-Suppress: DR, OOF",
            "X-Auto-Response-Suppress: All",
            "X-Autoreply: yes",
            "Return-Path: <>",
            "Content-Type: multipart/report; report-type=disposition-notification; boundary=b",
        ] {
            assert!(!may(&format!("{h}\r\n{anna}")), "{h}");
        }
        for f in [
            "noreply@y.example", "MAILER-DAEMON@y.example", "bounces+12@y.example", "talk-request@y.example",
            "notifications@y.example", "someone@facebookmail.com", "root@localhost", "", "x",
        ] {
            assert!(!may(&format!("From: {f}\r\n")), "{f}");
        }
        assert!(!may(""));
    }
}
