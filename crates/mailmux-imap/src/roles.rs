//! Mailbox role detection (RFC 6154 SPECIAL-USE with name heuristics) and
//! modified UTF-7 (RFC 3501 §5.1.3) decoding for display names.

use base64::Engine;
use mailmux_core::MailboxRole;

/// Role from SPECIAL-USE attributes (lowercased, with leading backslash), else from the name.
pub(crate) fn detect_role(raw_path: &str, delimiter: Option<&str>, attrs: &[String]) -> MailboxRole {
    if raw_path.eq_ignore_ascii_case("INBOX") {
        return MailboxRole::Inbox;
    }
    for a in attrs {
        let role = match a.as_str() {
            "\\all" => MailboxRole::All,
            "\\archive" => MailboxRole::Archive,
            "\\drafts" => MailboxRole::Drafts,
            "\\flagged" => MailboxRole::Starred,
            "\\junk" => MailboxRole::Spam,
            "\\sent" => MailboxRole::Sent,
            "\\trash" => MailboxRole::Trash,
            "\\important" => MailboxRole::Important,
            _ => continue,
        };
        return role;
    }
    let decoded = decode_mutf7(raw_path);
    role_from_name(&decoded, delimiter)
}

fn role_from_name(path: &str, delimiter: Option<&str>) -> MailboxRole {
    let lower = path.to_lowercase();
    let leaf = match delimiter {
        Some(d) if !d.is_empty() => lower.rsplit(d).next().unwrap_or(&lower).to_string(),
        _ => lower.clone(),
    };
    // Gmail's localized-English system folders when SPECIAL-USE is not reported.
    if let Some(rest) = lower.strip_prefix("[gmail]/").or_else(|| lower.strip_prefix("[google mail]/")) {
        match rest {
            "all mail" => return MailboxRole::All,
            "starred" => return MailboxRole::Starred,
            "important" => return MailboxRole::Important,
            _ => {}
        }
    }
    // Also accept "INBOX.Sent" / "INBOX/Sent" style children of INBOX.
    const SENT: &[&str] = &[
        "sent", "sent items", "sent mail", "sent messages", "sent-mail", "posta inviata", "inviata", "inviati",
        "gesendet", "gesendete elemente", "gesendete objekte", "envoyés", "éléments envoyés", "enviados",
        "elementos enviados", "verzonden", "verzonden items",
    ];
    const DRAFTS: &[&str] = &["drafts", "draft", "bozze", "entwürfe", "brouillons", "borradores", "concepten"];
    const TRASH: &[&str] = &[
        "trash", "deleted", "deleted items", "deleted messages", "bin", "cestino", "posta eliminata", "eliminati",
        "papierkorb", "gelöschte elemente", "corbeille", "éléments supprimés", "papelera", "elementos eliminados",
        "prullenbak",
    ];
    const SPAM: &[&str] = &[
        "junk", "spam", "junk e-mail", "junk email", "junk mail", "bulk mail", "posta indesiderata",
        "indesiderata", "courrier indésirable", "correo no deseado", "spamverdacht",
    ];
    const ARCHIVE: &[&str] = &["archive", "archives", "archivio", "archiv", "archivo", "archief"];
    let l = leaf.as_str();
    if SENT.contains(&l) {
        MailboxRole::Sent
    } else if DRAFTS.contains(&l) {
        MailboxRole::Drafts
    } else if TRASH.contains(&l) {
        MailboxRole::Trash
    } else if SPAM.contains(&l) {
        MailboxRole::Spam
    } else if ARCHIVE.contains(&l) {
        MailboxRole::Archive
    } else {
        MailboxRole::Custom
    }
}

/// Decode IMAP modified UTF-7. Invalid input is returned unchanged.
pub(crate) fn decode_mutf7(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let Some(end) = after.find('-') else { return s.to_string() };
        let chunk = &after[..end];
        if chunk.is_empty() {
            out.push('&');
        } else {
            let b64 = chunk.replace(',', "/");
            let Ok(bytes) = base64::engine::general_purpose::STANDARD_NO_PAD.decode(b64.as_bytes()) else {
                return s.to_string();
            };
            if bytes.len() % 2 != 0 {
                return s.to_string();
            }
            let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            match String::from_utf16(&units) {
                Ok(t) => out.push_str(&t),
                Err(_) => return s.to_string(),
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The other way round (RFC 3501, 5.1.3).
pub(crate) fn encode_mutf7(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut other: Vec<u8> = Vec::new();
    let flush = |other: &mut Vec<u8>, out: &mut String| {
        if !other.is_empty() {
            out.push('&');
            out.push_str(&base64::engine::general_purpose::STANDARD_NO_PAD.encode(&other[..]).replace('/', ","));
            out.push('-');
            other.clear();
        }
    };
    for c in s.chars() {
        if (' '..='~').contains(&c) {
            flush(&mut other, &mut out);
            out.push(c);
            if c == '&' {
                out.push('-');
            }
        } else {
            for u in c.encode_utf16(&mut [0; 2]) {
                other.extend(u.to_be_bytes());
            }
        }
    }
    flush(&mut other, &mut out);
    out
}

/// Display name: last hierarchy component, decoded.
pub(crate) fn display_name(raw_path: &str, delimiter: Option<&str>) -> String {
    let decoded = decode_mutf7(raw_path);
    match delimiter {
        Some(d) if !d.is_empty() => decoded.rsplit(d).next().unwrap_or(&decoded).to_string(),
        _ => decoded,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutf7() {
        assert_eq!(decode_mutf7("&AMk-l&AOk-ments envoy&AOk-s"), "Éléments envoyés");
        assert_eq!(decode_mutf7("A&-B"), "A&B");
        assert_eq!(decode_mutf7("&ZeVnLIqe-"), "日本語");
        assert_eq!(decode_mutf7("plain"), "plain");
        assert_eq!(encode_mutf7("Éléments envoyés"), "&AMk-l&AOk-ments envoy&AOk-s");
        for s in ["A&B", "日本語", "plain", "📧 posta è&", ""] {
            assert_eq!(decode_mutf7(&encode_mutf7(s)), s);
        }
    }

    #[test]
    fn roles() {
        let none: &[String] = &[];
        assert_eq!(detect_role("inbox", Some("/"), none), MailboxRole::Inbox);
        assert_eq!(detect_role("X", Some("/"), &["\\sent".into()]), MailboxRole::Sent);
        assert_eq!(detect_role("Sent Items", Some("/"), none), MailboxRole::Sent);
        assert_eq!(detect_role("INBOX.Posta inviata", Some("."), none), MailboxRole::Sent);
        assert_eq!(detect_role("Bozze", Some("/"), none), MailboxRole::Drafts);
        assert_eq!(detect_role("Cestino", Some("/"), none), MailboxRole::Trash);
        assert_eq!(detect_role("Deleted Items", Some("/"), none), MailboxRole::Trash);
        assert_eq!(detect_role("Posta indesiderata", Some("/"), none), MailboxRole::Spam);
        assert_eq!(detect_role("Junk", Some("/"), none), MailboxRole::Spam);
        assert_eq!(detect_role("Archivio", Some("/"), none), MailboxRole::Archive);
        assert_eq!(detect_role("[Gmail]/All Mail", Some("/"), none), MailboxRole::All);
        assert_eq!(detect_role("[Gmail]/Sent Mail", Some("/"), none), MailboxRole::Sent);
        assert_eq!(detect_role("[Gmail]/Starred", Some("/"), none), MailboxRole::Starred);
        assert_eq!(detect_role("&AMk-l&AOk-ments envoy&AOk-s", Some("/"), none), MailboxRole::Sent);
        assert_eq!(detect_role("Projects/Work", Some("/"), none), MailboxRole::Custom);
        assert_eq!(display_name("Projects/Work", Some("/")), "Work");
    }
}
