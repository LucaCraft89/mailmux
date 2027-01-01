//! An explainable trust score: a badge (Trusted, Normal, Caution,
//! Suspicious) and the reasons behind it. Pure and offline: headers, links
//! and attachment names of the message, plus what the caller knows about
//! the sender ([`TrustContext`]). No language model, no network.

use serde::{Deserialize, Serialize};

use crate::{strip_comments, ParsedMessage};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustLevel {
    Suspicious,
    Caution,
    Normal,
    Trusted,
}

/// One finding. `code` is stable (clients translate it); `detail` names
/// what it is about (a domain, an address, a file name) where that helps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrustReason {
    pub code: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Negative for warnings (1 weak, 2 medium, 3 strong), positive for
    /// reassurances.
    pub weight: i8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Trust {
    pub level: TrustLevel,
    /// Warnings first, strongest first; then reassurances.
    pub reasons: Vec<TrustReason>,
}

/// What the server knows about the sender beyond the message itself.
#[derive(Debug, Clone, Default)]
pub struct TrustContext {
    /// From is one of the user's own addresses.
    pub own: bool,
    /// The user has written to this address.
    pub sent_to: bool,
    /// Messages from this address older than this one.
    pub earlier_received: i64,
    /// An address the user has written to whose display name is the same as
    /// this message's From name.
    pub same_name_other_address: Option<String>,
    /// Domains the user has written to (lowercase).
    pub known_domains: Vec<String>,
    /// The From name is the user's own, on someone else's address.
    pub own_name: bool,
    /// The topmost Authentication-Results header may have been written by
    /// the sender rather than the receiving server (an IMAP or POP3 server
    /// that adds none of its own): its passes are not believed.
    pub untrusted_auth_results: bool,
    /// Signing domain of a DKIM signature that Mailmux verified itself when
    /// the message arrived, aligned with the From domain.
    pub dkim_domain: Option<String>,
    /// Certified mail whose provider's signature was checked: "On behalf of
    /// anna@..." in front of the provider's own address is how it has to be.
    pub certified: bool,
}

const STRONG: i8 = -3;
const MEDIUM: i8 = -2;
const WEAK: i8 = -1;

/// File types that run code when opened, or carry macros, or disk images
/// that hide them.
const RISKY_EXT: [&str; 27] = [
    "exe", "scr", "com", "pif", "bat", "cmd", "js", "jse", "vbs", "vbe", "wsf", "wsh", "hta", "msi", "msp", "jar", "ps1",
    "lnk", "cpl", "reg", "iso", "img", "vhd", "vhdx", "docm", "xlsm", "pptm",
];
/// Extensions a double-extension trick pretends to be.
const DOC_EXT: [&str; 14] =
    ["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "jpg", "jpeg", "png", "gif", "zip", "rtf"];
const FREEMAIL: [&str; 16] = [
    "gmail.com", "googlemail.com", "outlook.com", "hotmail.com", "live.com", "msn.com", "yahoo.com", "icloud.com",
    "me.com", "aol.com", "gmx.com", "gmx.net", "mail.com", "proton.me", "libero.it", "yandex.ru",
];
const SHORTENERS: [&str; 14] = [
    "bit.ly", "tinyurl.com", "goo.gl", "ow.ly", "is.gd", "buff.ly", "rebrand.ly", "cutt.ly", "shorturl.at", "tiny.cc",
    "rb.gy", "t.ly", "s.id", "v.gd",
];

pub fn assess(msg: &ParsedMessage, cx: &TrustContext) -> Trust {
    let mut r: Vec<TrustReason> = Vec::new();
    let mut add = |code: &'static str, detail: Option<String>, weight: i8| {
        if !r.iter().any(|x| x.code == code && x.detail == detail) {
            r.push(TrustReason { code, detail, weight });
        }
    };
    let from = msg.from.as_ref().map(|f| f.address.trim().to_lowercase()).unwrap_or_default();
    let from_domain = domain_of(&from).unwrap_or_default();
    let auth = msg.auth_summary();
    let reported = !cx.untrusted_auth_results && msg.dmarc_pass();
    let verified = reported || cx.dkim_domain.is_some();

    // Authentication, as the receiving server reported it or as Mailmux
    // checked it. A failure is believed from any header: forging one only
    // hurts the forger.
    if reported {
        add("dmarc_pass", Some(from_domain.clone()), 1);
    } else if let Some(d) = &cx.dkim_domain {
        add("dkim_verified", Some(d.clone()), 1);
    } else if auth.dmarc.as_deref() == Some("fail") {
        add("dmarc_fail", Some(from_domain.clone()), STRONG);
    } else if auth.spf.as_deref() == Some("fail") || auth.dkim.as_deref() == Some("fail") {
        add("auth_fail", Some(from_domain.clone()), MEDIUM);
    }

    // Impersonation.
    let name = msg.from.as_ref().and_then(|f| f.name.as_deref()).unwrap_or("").trim();
    if cx.certified {
        add("certified", Some(from_domain.clone()), 1);
    } else if let Some(addr) = address_in(name) {
        if domain_of(&addr).map(|d| base_domain(&d)) != Some(base_domain(&from_domain)) {
            add("name_address_mismatch", Some(addr), STRONG);
        }
    }
    if !cx.own && cx.own_name {
        add("your_name_other_address", Some(from.clone()), STRONG);
    }
    if !cx.own {
        if let Some(other) = &cx.same_name_other_address {
            if !other.eq_ignore_ascii_case(&from) {
                add("known_name_new_address", Some(other.clone()), STRONG);
            }
        }
        if !from_domain.is_empty() && !cx.known_domains.iter().any(|d| base_domain(d) == base_domain(&from_domain)) {
            if let Some(d) = cx.known_domains.iter().find(|d| looks_alike(&base_domain(d), &base_domain(&from_domain))) {
                add("lookalike_domain", Some(format!("{from_domain} ~ {d}")), STRONG);
            }
        }
    }
    if from_domain.split('.').any(|l| l.starts_with("xn--")) || !from_domain.is_ascii() {
        add("international_domain", Some(from_domain.clone()), MEDIUM);
    }
    if let Some(rt) = msg.reply_to.first().filter(|_| !cx.certified).map(|a| a.address.trim().to_lowercase()) {
        let rt_domain = domain_of(&rt).unwrap_or_default();
        if !rt_domain.is_empty() && !from_domain.is_empty() && base_domain(&rt_domain) != base_domain(&from_domain) {
            // Answers to an organisation going to a free mailbox instead.
            let w = if FREEMAIL.contains(&rt_domain.as_str()) && !FREEMAIL.contains(&from_domain.as_str()) {
                MEDIUM
            } else {
                WEAK
            };
            add("reply_to_differs", Some(rt), w);
        }
    }

    // Links.
    if let Some(html) = &msg.html_body {
        for (href, text) in links(html) {
            let href = unwrap_redirect(&href);
            let Some(host) = url_host(&href) else { continue };
            if is_ip(&host) {
                add("ip_link", Some(host.clone()), MEDIUM);
            }
            if SHORTENERS.contains(&host.as_str()) {
                add("shortened_link", Some(host.clone()), WEAK);
            }
            if let Some(shown) = shown_host(&text) {
                if base_domain(&shown) != base_domain(&host) {
                    // Newsletters wrap links in click trackers: weaker
                    // from a verified sender.
                    let w = if verified { WEAK } else { MEDIUM };
                    add("link_text_mismatch", Some(format!("{shown} → {host}")), w);
                }
            }
        }
    }

    // Attachments.
    for a in &msg.attachments {
        let Some(name) = a.filename.as_deref() else { continue };
        let lower = name.trim().trim_end_matches('.').to_lowercase();
        let parts: Vec<&str> = lower.rsplitn(3, '.').collect();
        let Some(ext) = parts.first().filter(|_| parts.len() > 1) else { continue };
        if RISKY_EXT.contains(ext) {
            if parts.len() == 3 && DOC_EXT.contains(&parts[1]) {
                add("double_extension", Some(name.to_string()), STRONG);
            } else {
                add("risky_attachment", Some(name.to_string()), STRONG);
            }
        }
    }

    // Context.
    // Mail from the user's own address: a copy of what they sent carries no
    // Authentication-Results, but where the server never adds one, neither
    // does a scam forging their address ("I hacked your account").
    let really_own = cx.own && (verified || (!cx.untrusted_auth_results && msg.authentication_results.is_empty()));
    if cx.own {
        if really_own || !cx.untrusted_auth_results {
            add("from_you", None, 1);
        }
    } else if cx.sent_to {
        add("known_correspondent", None, 1);
    } else if cx.earlier_received == 0 && !from.is_empty() {
        add("first_time_sender", None, WEAK);
    }

    let bad: i32 = r.iter().filter(|x| x.weight < 0).map(|x| -i32::from(x.weight)).sum();
    let strong = r.iter().any(|x| x.weight <= STRONG);
    let level = if strong || bad >= 4 {
        TrustLevel::Suspicious
    } else if bad >= 2 {
        TrustLevel::Caution
    } else if bad == 0 && ((cx.sent_to && verified) || really_own) {
        TrustLevel::Trusted
    } else {
        TrustLevel::Normal
    };
    r.sort_by_key(|x| (x.weight >= 0, x.weight));
    Trust { level, reasons: r }
}

/// SPF, DKIM and DMARC results of the topmost `Authentication-Results`
/// header (lowercase: `pass`, `fail`, `none`, ...).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AuthSummary {
    pub spf: Option<String>,
    pub dkim: Option<String>,
    pub dmarc: Option<String>,
}

impl ParsedMessage {
    pub fn auth_summary(&self) -> AuthSummary {
        let mut out = AuthSummary::default();
        let Some(top) = self.authentication_results.first() else { return out };
        for entry in strip_comments(top).split(';') {
            let Some((k, v)) = entry.split_whitespace().next().and_then(|w| w.split_once('=')) else { continue };
            let v = Some(v.to_ascii_lowercase());
            match k.to_ascii_lowercase().as_str() {
                "spf" if out.spf.is_none() => out.spf = v,
                // Several signatures: one pass is enough.
                "dkim" if out.dkim.as_deref() != Some("pass") => out.dkim = v,
                "dmarc" if out.dmarc.is_none() => out.dmarc = v,
                _ => {}
            }
        }
        out
    }
}

fn domain_of(addr: &str) -> Option<String> {
    addr.rsplit_once('@').map(|(_, d)| d.trim().trim_end_matches('.').to_lowercase()).filter(|d| !d.is_empty())
}

/// The registrable part of a host, roughly: the last two labels, or three
/// under a short second-level label of a country code (`co.uk`, `com.au`).
pub(crate) fn base_domain(host: &str) -> String {
    let labels: Vec<&str> = host.trim_end_matches('.').split('.').filter(|l| !l.is_empty()).collect();
    let n = labels.len();
    let take = if n >= 3 && labels[n - 1].len() == 2 && labels[n - 2].len() <= 3 { 3 } else { 2 };
    labels[n.saturating_sub(take)..].join(".").to_lowercase()
}

/// An email address written inside a display name ("paypal@paypal.com").
fn address_in(name: &str) -> Option<String> {
    name.split(|c: char| c.is_whitespace() || "<>()\"'[],;".contains(c))
        .find(|w| {
            w.split_once('@').is_some_and(|(l, d)| !l.is_empty() && d.contains('.') && !d.starts_with('.') && !d.ends_with('.'))
        })
        .map(str::to_lowercase)
}

/// Two different domains a reader could take for each other: the same
/// once common look-alike characters are folded, or, under the same
/// ending, names of six letters or more one edit apart (shorter names are
/// too often one letter from an unrelated real one: `unipd`, `uniud`).
fn looks_alike(known: &str, other: &str) -> bool {
    if known == other || known.len() < 5 {
        return false;
    }
    let fold = |s: &str| s.replace("rn", "m").replace("vv", "w").replace('0', "o").replace(['1', 'i'], "l");
    if fold(known) == fold(other) {
        return true;
    }
    let (Some((kn, kt)), Some((on, ot))) = (known.split_once('.'), other.split_once('.')) else { return false };
    kt == ot && kn.chars().count() >= 6 && edit_distance_is_one(kn, on)
}

/// One insertion, deletion, substitution or swap of neighbours.
fn edit_distance_is_one(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (la, lb) = (a.len(), b.len());
    if la.abs_diff(lb) > 1 {
        return false;
    }
    let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    if pre == la && pre == lb {
        return false;
    }
    let suf = |sa: usize, sb: usize| a[sa..].iter().rev().zip(b[sb..].iter().rev()).take_while(|(x, y)| x == y).count();
    if la == lb {
        let rest = la - pre;
        if suf(pre + 1, pre + 1) == rest - 1 {
            return true;
        }
        rest >= 2 && a[pre] == b[pre + 1] && a[pre + 1] == b[pre] && a[pre + 2..] == b[pre + 2..]
    } else if la > lb {
        a[pre + 1..] == b[pre..]
    } else {
        b[pre + 1..] == a[pre..]
    }
}

/// `(href, visible text)` of each `<a>` in the HTML. A forgiving scan, not
/// a parser: enough to compare what a link shows with where it goes.
pub(crate) fn links(html: &str) -> Vec<(String, String)> {
    let lower = html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = lower[at..].find("<a").map(|i| i + at) {
        at = i + 2;
        if !lower[at..].starts_with(|c: char| c.is_ascii_whitespace()) {
            continue;
        }
        let Some(end) = lower[at..].find('>').map(|e| e + at) else { break };
        let tag = &html[at..end];
        let close = lower[end..].find("</a").map(|c| c + end).unwrap_or(lower.len().min(end + 1 + 2000));
        let text = strip_tags(html.get(end + 1..close).unwrap_or(""));
        if let Some(href) = attr(tag, "href") {
            out.push((decode_entities(&href), decode_entities(&text)));
        }
        at = end;
        if out.len() >= 500 {
            break;
        }
    }
    out
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name).map(|i| i + from) {
        from = i + name.len();
        let before_ok = i == 0 || lower.as_bytes()[i - 1].is_ascii_whitespace();
        let rest = lower[from..].trim_start();
        if !before_ok || !rest.starts_with('=') {
            continue;
        }
        let vstart = tag.len() - rest.len() + 1;
        let v = tag[vstart..].trim_start();
        return Some(match v.chars().next() {
            Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or("").to_string(),
            _ => v.split(|c: char| c.is_whitespace() || c == '>').next().unwrap_or("").to_string(),
        });
    }
    None
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in s.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // In bytes: the limit may fall inside a character.
        let Some(semi) = rest.bytes().take(12).position(|b| b == b';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..semi];
        let c = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Host of an http(s) URL, lowercase, without credentials or port.
pub(crate) fn url_host(url: &str) -> Option<String> {
    let u = url.trim();
    let rest = u.get(..8).map(str::to_ascii_lowercase).and_then(|p| {
        if p.starts_with("https://") {
            Some(&u[8..])
        } else if p.starts_with("http://") {
            Some(&u[7..])
        } else {
            None
        }
    })?;
    let authority = rest.split(['/', '?', '#', '\\']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = if host.starts_with('[') {
        host.split(']').next().map(|h| format!("{h}]"))?
    } else {
        host.split(':').next()?.to_string()
    };
    let host = host.trim_end_matches('.').to_lowercase();
    (!host.is_empty()).then_some(host)
}

/// The real target of a link a mail provider rewrote for scanning
/// (Microsoft Safe Links, Google's `/url?q=` redirect).
pub(crate) fn unwrap_redirect(url: &str) -> String {
    let Some(host) = url_host(url) else { return url.to_string() };
    let param = if host.ends_with(".safelinks.protection.outlook.com") {
        "url"
    } else if matches!(host.as_str(), "google.com" | "www.google.com") && url.contains("/url?") {
        "q"
    } else {
        return url.to_string();
    };
    let Some(query) = url.split_once('?').map(|(_, q)| q.split('#').next().unwrap_or(q)) else { return url.to_string() };
    query
        .split('&')
        .find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == param).map(|(_, v)| percent_decode(v)))
        .filter(|u| url_host(u).is_some())
        .unwrap_or_else(|| url.to_string())
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match b[i] {
            b'%' if i + 2 < b.len() => match (hex(b[i + 1]), hex(b[i + 2])) {
                (Some(h), Some(l)) => {
                    out.push((h * 16 + l) as u8);
                    i += 3;
                    continue;
                }
                _ => out.push(b'%'),
            },
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn is_ip(host: &str) -> bool {
    host.starts_with('[') || (host.split('.').count() == 4 && host.split('.').all(|p| !p.is_empty() && p.parse::<u8>().is_ok()))
}

/// The host a link's text claims to go to, when the text is a URL or a
/// bare domain ("www.bank.com", "https://bank.com/login").
fn shown_host(text: &str) -> Option<String> {
    let t = text.trim().trim_end_matches(['.', ',', ')']);
    if t.is_empty() || t.contains(char::is_whitespace) || t.contains('@') {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return url_host(t);
    }
    let host = lower.split(['/', '?', '#']).next()?;
    let labels: Vec<&str> = host.split('.').collect();
    let tld = labels.last()?;
    let ok = labels.len() >= 2
        && labels.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        && tld.len() >= 2
        && tld.chars().all(|c| c.is_ascii_alphabetic())
        // "index.html", "report.pdf": file names, not hosts.
        && !["html", "htm", "php", "pdf", "png", "jpg", "gif", "zip", "doc", "txt"].contains(tld);
    ok.then(|| host.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(headers: &str, html: Option<&str>) -> ParsedMessage {
        let raw = match html {
            Some(h) => format!("{headers}MIME-Version: 1.0\r\nContent-Type: text/html\r\n\r\n{h}\r\n"),
            None => format!("{headers}\r\nbody\r\n"),
        };
        crate::parse(raw.as_bytes())
    }
    fn codes(t: &Trust) -> Vec<&'static str> {
        t.reasons.iter().map(|r| r.code).collect()
    }
    const GOOD_AUTH: &str = "Authentication-Results: mx.google.com; dkim=pass header.i=@bank.it; spf=pass smtp.mailfrom=bank.it; dmarc=pass (p=REJECT) header.from=bank.it\r\n";

    #[test]
    fn a_character_across_the_end_of_an_entity() {
        assert_eq!(decode_entities("&aaaaaaaaa€;"), "&aaaaaaaaa€;");
        assert_eq!(links("<a href=\"https://x.example/?a=1&b=1234567€\">50 &amp; 100€</a>")[0].1, "50 & 100€");
    }

    #[test]
    fn a_verified_correspondent_is_trusted() {
        let m = msg(&format!("{GOOD_AUTH}From: Bank <info@bank.it>\r\nSubject: hi\r\n"), None);
        let t = assess(&m, &TrustContext { sent_to: true, earlier_received: 3, ..Default::default() });
        assert_eq!(t.level, TrustLevel::Trusted);
        assert_eq!(codes(&t), ["dmarc_pass", "known_correspondent"]);
        // Never written to: normal, not trusted.
        let t = assess(&m, &TrustContext { earlier_received: 3, ..Default::default() });
        assert_eq!(t.level, TrustLevel::Normal);
    }

    #[test]
    fn a_first_time_sender_alone_is_normal() {
        let m = msg("From: someone@example.org\r\nSubject: hi\r\n", None);
        let t = assess(&m, &TrustContext::default());
        assert_eq!(t.level, TrustLevel::Normal);
        assert_eq!(codes(&t), ["first_time_sender"]);
    }

    #[test]
    fn dmarc_fail_is_suspicious() {
        let m = msg("Authentication-Results: mx.x; spf=fail smtp.mailfrom=bank.it; dmarc=fail (p=NONE) header.from=bank.it\r\nFrom: info@bank.it\r\nSubject: hi\r\n", None);
        let t = assess(&m, &TrustContext { earlier_received: 1, ..Default::default() });
        assert_eq!(t.level, TrustLevel::Suspicious);
        assert_eq!(codes(&t), ["dmarc_fail"]);
    }

    #[test]
    fn impersonation_is_suspicious() {
        let m = msg("From: \"support@paypal.com\" <x@evil.example>\r\nSubject: hi\r\n", None);
        let t = assess(&m, &TrustContext { earlier_received: 1, ..Default::default() });
        assert_eq!(t.level, TrustLevel::Suspicious);
        assert_eq!(t.reasons[0].code, "name_address_mismatch");

        let m = msg("From: Mario Rossi <mario.rossi.1980@gmail.com>\r\nSubject: hi\r\n", None);
        let cx = TrustContext {
            earlier_received: 1,
            same_name_other_address: Some("mario@rossi.it".into()),
            ..Default::default()
        };
        assert_eq!(codes(&assess(&m, &cx)), ["known_name_new_address"]);

        let m = msg("From: billing@arnazon.com\r\nSubject: hi\r\n", None);
        let cx = TrustContext { earlier_received: 1, known_domains: vec!["amazon.com".into()], ..Default::default() };
        let t = assess(&m, &cx);
        assert_eq!(codes(&t), ["lookalike_domain"]);
        assert_eq!(t.reasons[0].detail.as_deref(), Some("arnazon.com ~ amazon.com"));
        // A known domain itself, or a subdomain of one, is fine.
        let m = msg("From: x@mail.amazon.com\r\nSubject: hi\r\n", None);
        assert_eq!(assess(&m, &cx).level, TrustLevel::Normal);
    }

    #[test]
    fn links_that_lie_about_where_they_go() {
        let html = r#"<p>Log in at <a href="http://203.0.113.9/login">https://www.bank.it/login</a>
            or <A class=x HREF='https://bit.ly/abc'>here</A>, <a href="https://www.bank.it/a?x=1&amp;y=2">www.bank.it</a></p>"#;
        let m = msg("From: info@bank.it\r\nSubject: hi\r\n", Some(html));
        let t = assess(&m, &TrustContext { earlier_received: 1, ..Default::default() });
        assert_eq!(codes(&t), ["ip_link", "link_text_mismatch", "shortened_link"]);
        assert_eq!(t.level, TrustLevel::Suspicious);
        // A click tracker from a verified sender is only a weak sign.
        let html = r#"<a href="https://click.mailer.example/t/1">www.bank.it</a>"#;
        let m = msg(&format!("{GOOD_AUTH}From: info@bank.it\r\nSubject: hi\r\n"), Some(html));
        let t = assess(&m, &TrustContext { earlier_received: 1, ..Default::default() });
        assert_eq!(t.level, TrustLevel::Normal);
    }

    #[test]
    fn the_users_own_name_on_a_stranger_address() {
        let m = msg("Authentication-Results: mx.microsoft.com 1; spf=pass smtp.mailfrom=gmail.com; dkim=pass header.d=gmail.com;dmarc=pass action=none header.from=gmail.com\r\nFrom: Lucacraft <junk123@gmail.com>\r\nSubject: Order\r\n", None);
        let t = assess(&m, &TrustContext { own_name: true, ..Default::default() });
        assert_eq!(t.level, TrustLevel::Suspicious);
        assert_eq!(t.reasons[0].code, "your_name_other_address");
    }

    #[test]
    fn risky_attachments() {
        let raw = "From: a@b.example\r\nSubject: x\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n--b\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"Invoice.pdf.exe\"\r\n\r\nMZ\r\n--b\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"tool.ps1\"\r\n\r\nx\r\n--b\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"ok.pdf\"\r\n\r\nx\r\n--b--\r\n";
        let t = assess(&crate::parse(raw.as_bytes()), &TrustContext { earlier_received: 1, ..Default::default() });
        assert_eq!(codes(&t), ["double_extension", "risky_attachment"]);
    }

    #[test]
    fn own_mail_and_reply_to() {
        let m = msg("From: me@home.example\r\nSubject: hi\r\n", None);
        let t = assess(&m, &TrustContext { own: true, ..Default::default() });
        assert_eq!(t.level, TrustLevel::Trusted);
        // Reply-To elsewhere is weak on its own.
        let m = msg("From: a@shop.example\r\nReply-To: b@other.example\r\nSubject: hi\r\n", None);
        let t = assess(&m, &TrustContext { earlier_received: 2, ..Default::default() });
        assert_eq!((t.level, codes(&t)), (TrustLevel::Normal, vec!["reply_to_differs"]));
        // To a free mailbox from an organisation: stronger.
        let m = msg("From: info@police.example\r\nReply-To: police.office99@gmail.com\r\nSubject: hi\r\n", None);
        assert_eq!(assess(&m, &TrustContext::default()).level, TrustLevel::Caution);
        // Same organisation: fine.
        let m = msg("From: a@shop.co.uk\r\nReply-To: b@help.shop.co.uk\r\nSubject: hi\r\n", None);
        assert!(assess(&m, &TrustContext { earlier_received: 2, ..Default::default() }).reasons.is_empty());
    }

    #[test]
    fn helpers() {
        assert!(edit_distance_is_one("amazon.com", "amazom.com"));
        assert!(edit_distance_is_one("amazon.com", "amazn.com"));
        assert!(edit_distance_is_one("amazon.com", "maazon.com"));
        assert!(!edit_distance_is_one("amazon.com", "amazon.com"));
        assert!(!edit_distance_is_one("amazon.com", "ebay.com"));
        assert!(looks_alike("paypal.com", "paypa1.com"));
        assert!(looks_alike("amazon.com", "amazom.com"));
        assert!(!looks_alike("amazon.es", "amazon.de"));
        assert!(!looks_alike("unipd.it", "uniud.it"));
        assert!(looks_alike("google.com", "g00gle.com"));
        assert_eq!(url_host("HTTPS://user:pw@Bank.IT:443/x"), Some("bank.it".into()));
        assert_eq!(url_host("https://bank.it@evil.example/x"), Some("evil.example".into()));
        assert_eq!(url_host("mailto:a@b.c"), None);
        assert_eq!(
            unwrap_redirect("https://emea01.safelinks.protection.outlook.com/?url=https%3A%2F%2Fwww.bank.it%2Fx&data=05"),
            "https://www.bank.it/x"
        );
        assert_eq!(unwrap_redirect("https://www.google.com/url?q=https://bank.it/&sa=D"), "https://bank.it/");
        assert_eq!(unwrap_redirect("https://example.com/?url=https%3A%2F%2Fevil"), "https://example.com/?url=https%3A%2F%2Fevil");
        assert_eq!(percent_decode("a%2Fb%zz%4"), "a/b%zz%4");
        assert_eq!(shown_host("Click here"), None);
        assert_eq!(shown_host("report.pdf"), None);
        assert_eq!(shown_host("www.Bank.it."), Some("www.bank.it".into()));
        assert_eq!(base_domain("a.b.shop.co.uk"), "shop.co.uk");
        assert_eq!(base_domain("mail.google.com"), "google.com");
        assert_eq!(decode_entities("a&amp;b&#47;&#x2F;&bogus;"), "a&b//&bogus;");
        let m = msg("Authentication-Results: mx; spf=softfail x; dkim=fail; dkim=pass header.d=a; dmarc=none\r\nFrom: a@b.example\r\n", None);
        assert_eq!(
            m.auth_summary(),
            AuthSummary { spf: Some("softfail".into()), dkim: Some("pass".into()), dmarc: Some("none".into()) }
        );
    }

    #[test]
    fn a_forgeable_pass_is_ignored_and_our_own_check_counts() {
        let forged = "Authentication-Results: mx.google.com; dkim=pass header.i=@bank.it; spf=pass smtp.mailfrom=bank.it; dmarc=pass header.from=bank.it\r\nFrom: info@bank.it\r\nSubject: hi\r\n";
        let m = msg(forged, None);
        let cx = TrustContext { sent_to: true, untrusted_auth_results: true, ..Default::default() };
        let t = assess(&m, &cx);
        assert!(!codes(&t).contains(&"dmarc_pass"));
        assert_eq!(t.level, TrustLevel::Normal);
        let t = assess(&m, &TrustContext { dkim_domain: Some("bank.it".into()), ..cx });
        assert_eq!(codes(&t), ["dkim_verified", "known_correspondent"]);
        assert_eq!(t.level, TrustLevel::Trusted);
        // The user's own address, forged, on a server that stamps nothing.
        let own = msg("From: me@bank.it\r\nSubject: I hacked you\r\n", None);
        let t = assess(&own, &TrustContext { own: true, untrusted_auth_results: true, ..Default::default() });
        assert_eq!((t.level, codes(&t).len()), (TrustLevel::Normal, 0));
        assert_eq!(assess(&own, &TrustContext { own: true, ..Default::default() }).level, TrustLevel::Trusted);
        // A failure still counts, whoever wrote it.
        let m = msg("Authentication-Results: x; dmarc=fail header.from=bank.it\r\nFrom: info@bank.it\r\n", None);
        let t = assess(&m, &TrustContext { untrusted_auth_results: true, earlier_received: 1, ..Default::default() });
        assert_eq!(codes(&t), ["dmarc_fail"]);
    }

}
