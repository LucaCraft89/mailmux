//! How a message arrived: who handed it over, who signed it, and whether the
//! line was encrypted. Only the words of the receiving server count.

use mail_parser::MessageParser;
use serde::Serialize;

use crate::trust::base_domain;
use crate::{raw_headers, strip_comments, ParsedMessage};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Delivery {
    /// Domain of the server that sent it, confirmed by SPF.
    pub mailed_by: Option<String>,
    /// Domain that signed it, confirmed by DKIM.
    pub signed_by: Option<String>,
    /// Whether it reached the receiving server encrypted; None if unknown.
    pub tls: Option<bool>,
}

/// Reads the topmost `Authentication-Results` and the `Received` header of
/// the same server. The caller must know that the first is the receiving
/// server's own: a sender can write both.
pub fn delivery(msg: &ParsedMessage, raw: &[u8]) -> Delivery {
    let mut out = Delivery::default();
    let Some(top) = msg.authentication_results.first() else { return out };
    let from = msg.from.as_ref().and_then(|f| domain(&f.address)).map(|d| base_domain(&d));
    for entry in strip_comments(top).split(';') {
        let mut words = entry.split_whitespace();
        let result = words.next().unwrap_or_default().to_ascii_lowercase();
        let props: Vec<(String, &str)> = words.filter_map(|w| w.split_once('=')).map(|(k, v)| (k.to_ascii_lowercase(), v)).collect();
        let prop = |name: &str| props.iter().find(|(k, _)| k == name).and_then(|(_, v)| domain(v));
        match result.as_str() {
            "spf=pass" if out.mailed_by.is_none() => out.mailed_by = prop("smtp.mailfrom").or_else(|| prop("smtp.helo")),
            "dkim=pass" => {
                let Some(d) = prop("header.d").or_else(|| prop("header.i")) else { continue };
                // Of several, the sender's own rather than its mail service's.
                if out.signed_by.is_none() || (from.as_ref() == Some(&base_domain(&d)) && out.signed_by.as_ref().map(|s| base_domain(s)) != from) {
                    out.signed_by = Some(d);
                }
            }
            _ => {}
        }
    }
    if let Some(server) = msg.authserv_id() {
        out.tls = MessageParser::default()
            .parse_headers(raw)
            .and_then(|m| raw_headers(&m, "Received").iter().find_map(|h| arrived_at(h, &server)))
            .flatten();
    }
    out
}

/// The domain of `ann@example.org`, `@example.org` or `example.org`.
fn domain(v: &str) -> Option<String> {
    let v = v.trim_matches(['"', '<', '>']);
    let d = v.rsplit_once('@').map_or(v, |(_, d)| d).trim_end_matches('.').to_ascii_lowercase();
    let ok = d.contains('.') && d.len() <= 253 && d.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '-' || c == '_');
    ok.then_some(d)
}

/// None: another server wrote this `Received` header, or it only moved the
/// message within itself. Otherwise whether it came encrypted, if it says so.
fn arrived_at(received: &str, server: &str) -> Option<Option<bool>> {
    let plain = strip_comments(received).to_ascii_lowercase();
    let head = plain.split(';').next()?;
    let words: Vec<&str> = head.split_whitespace().collect();
    let after = |k: &str| words.iter().position(|w| *w == k).and_then(|i| words.get(i + 1)).copied();
    if after("from").is_none() || after("by") != Some(server) {
        return None;
    }
    // The version stands in a comment.
    let all = received.to_ascii_lowercase();
    if all.contains("version=tls") || all.contains("using tls") {
        return Some(Some(true));
    }
    Some(match after("with") {
        Some("esmtps" | "esmtpsa" | "smtps" | "lmtps" | "lmtpsa" | "utf8smtps" | "utf8smtpsa") => Some(true),
        Some("smtp" | "esmtp" | "esmtpa" | "utf8smtp" | "utf8smtpa") => Some(false),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(headers: &str) -> Delivery {
        let raw = format!("{headers}From: Ann <ann@shop.example>\r\nTo: me@example.org\r\nSubject: x\r\n\r\nhi\r\n");
        delivery(&crate::parse(raw.as_bytes()), raw.as_bytes())
    }

    #[test]
    fn as_gmail_writes_it() {
        let d = of("Delivered-To: me@example.org\r\n\
            Received: by 2002:a05:6402:1 with SMTP id x1; Wed, 23 Dec 2026 05:54:00 -0800 (PST)\r\n\
            Authentication-Results: mx.google.com;\r\n dkim=pass header.i=@mailer.example header.s=s1;\r\n \
            dkim=pass header.i=@shop.example header.s=k;\r\n spf=pass (google.com: domain of b@send.shop.example designates 1.2.3.4 as permitted sender) smtp.mailfrom=b@send.shop.example;\r\n dmarc=pass header.from=shop.example\r\n\
            Received: from o1.mailer.example (o1.mailer.example. [1.2.3.4])\r\n by mx.google.com with ESMTPS id q1\r\n (version=TLS1_3 cipher=TLS_AES_128_GCM_SHA256 bits=128/128);\r\n Wed, 23 Dec 2026 05:54:00 -0800 (PST)\r\n\
            Received: from inside by mx.google.com with SMTP id forged; Wed, 23 Dec 2026 05:00:00 -0800\r\n");
        assert_eq!(d.mailed_by.as_deref(), Some("send.shop.example"));
        assert_eq!(d.signed_by.as_deref(), Some("shop.example"));
        assert_eq!(d.tls, Some(true));
    }

    #[test]
    fn only_what_passed_and_what_is_known() {
        let d = of("Authentication-Results: mx.example.org; spf=softfail smtp.mailfrom=shop.example; dkim=fail header.d=shop.example\r\n\
            Received: from a.example by mx.example.org (Postfix) with ESMTP id 1; Wed, 23 Dec 2026 05:54:00 +0000\r\n");
        assert_eq!(d, Delivery { tls: Some(false), ..Delivery::default() });
        // Another server's hop says nothing about this one.
        let d = of("Authentication-Results: mx.example.org; spf=pass smtp.mailfrom=shop.example\r\n\
            Received: from a.example by relay.example with ESMTPS id 1; Wed, 23 Dec 2026 05:54:00 +0000\r\n");
        assert_eq!(d, Delivery { mailed_by: Some("shop.example".into()), ..Delivery::default() });
        assert_eq!(of("Received: from a.example by b.example with ESMTPS id 1; x\r\n"), Delivery::default());
    }
}
