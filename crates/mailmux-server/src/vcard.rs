//! Reads names and addresses out of vCard files (2.1, 3.0, 4.0), as Google
//! Contacts, Outlook, Apple Contacts and CardDAV servers export them.
//! Everything but FN, N and EMAIL is ignored. Also writes new cards, and
//! changes names and adds addresses in ones that are there.

/// One address found in a card, with the card's display name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub email: String,
    pub name: String,
}

/// The program new cards name as their maker.
const MAKER: &str = "-//Mailmux//EN";

/// A card's addresses, and its name: FN, or N's given and family names when
/// FN is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    pub emails: Vec<String>,
    /// Mailmux wrote it: its addresses were one contact.
    pub ours: bool,
}

/// Every EMAIL of every card, in file order, each with its card's name.
pub fn parse(text: &str) -> Vec<Entry> {
    cards(text).into_iter().flat_map(|c| c.emails.into_iter().map(move |email| Entry { email, name: c.name.clone() })).collect()
}

/// The cards in a file, those without an address too.
pub fn cards(text: &str) -> Vec<Card> {
    let mut out = Vec::new();
    let mut in_card = false;
    let mut ours = false;
    let (mut fn_name, mut n_name, mut emails) =
        (String::new(), String::new(), Vec::<String>::new());
    for line in unfold(text) {
        let Some((head, value)) = line.split_once(':') else {
            continue;
        };
        let mut params = head.split(';');
        let prop = params.next().unwrap_or("");
        // Apple writes "item1.EMAIL"; the group prefix means nothing here.
        let prop = prop.rsplit('.').next().unwrap_or(prop).to_ascii_uppercase();
        let params: Vec<String> = params.map(|p| p.to_ascii_uppercase()).collect();
        let value = decode(value, &params);
        match prop.as_str() {
            "BEGIN" if value.eq_ignore_ascii_case("VCARD") => {
                in_card = true;
                ours = false;
                fn_name.clear();
                n_name.clear();
                emails.clear();
            }
            "END" if value.eq_ignore_ascii_case("VCARD") && in_card => {
                in_card = false;
                let name = if fn_name.is_empty() {
                    n_name.clone()
                } else {
                    fn_name.clone()
                };
                out.push(Card { name, emails: std::mem::take(&mut emails), ours });
            }
            "PRODID" if in_card => ours = value.trim() == MAKER,
            "FN" if in_card => fn_name = clean(&unescape(&value)),
            "N" if in_card => {
                // family;given;additional;prefix;suffix
                let parts: Vec<String> = split_unescaped(&value)
                    .iter()
                    .map(|p| clean(&unescape(p)))
                    .collect();
                let given = parts.get(1).map(String::as_str).unwrap_or("");
                let family = parts.first().map(String::as_str).unwrap_or("");
                n_name = clean(&format!("{given} {family}"));
            }
            "EMAIL" if in_card => {
                let e = unescape(&value)
                    .trim()
                    .trim_start_matches("mailto:")
                    .to_lowercase();
                if valid(&e) && !emails.contains(&e) {
                    emails.push(e);
                }
            }
            _ => {}
        }
    }
    out
}

/// A new card (3.0, which every server takes).
pub fn new_card(uid: &str, name: &str, emails: &[String]) -> String {
    let mut out = format!("BEGIN:VCARD\r\nVERSION:3.0\r\nPRODID:{MAKER}\r\n");
    line(&mut out, &format!("UID:{uid}"));
    line(&mut out, &format!("FN:{}", escape(name)));
    line(&mut out, &n_of(name));
    for e in emails {
        line(&mut out, &format!("EMAIL;TYPE=INTERNET:{}", escape(e)));
    }
    out.push_str("END:VCARD\r\n");
    out
}

/// The card with another name, or with more addresses. Everything else in
/// it stays as it is. `None` when it is not one card, or nothing changes.
pub fn edited(text: &str, name: Option<&str>, add: &[String]) -> Option<String> {
    let is = |l: &str, prop: &str| {
        let head = l.split([':', ';']).next().unwrap_or("");
        head.rsplit('.').next().unwrap_or(head).eq_ignore_ascii_case(prop)
    };
    // Each line with what it was folded into.
    let mut lines: Vec<Vec<&str>> = Vec::new();
    for raw in text.lines().filter(|l| !l.is_empty()) {
        let folded = lines.last().is_some_and(|last| {
            let quoted = last[0].to_ascii_uppercase().contains("QUOTED-PRINTABLE") && last[last.len() - 1].ends_with('=');
            raw.starts_with([' ', '\t']) || quoted
        });
        match lines.last_mut() {
            Some(last) if folded => last.push(raw),
            _ => lines.push(vec![raw]),
        }
    }
    let one = |prop: &str| lines.iter().filter(|l| is(l[0], prop)).count() == 1;
    if !one("BEGIN") || !one("END") || !is(lines.first()?[0], "BEGIN") || !is(lines.last()?[0], "END") {
        return None;
    }
    let have: Vec<String> = parse(text).into_iter().map(|e| e.email).collect();
    let more: Vec<&String> = add.iter().filter(|a| !have.contains(a)).collect();
    let mut changed = !more.is_empty();
    let mut named = false;
    let mut out = String::new();
    for l in &lines {
        if let Some(name) = name {
            if is(l[0], "FN") {
                // Cards may hold it in several languages: one is right now.
                if !std::mem::replace(&mut named, true) {
                    line(&mut out, &format!("FN:{}", escape(name)));
                }
                changed = true;
                continue;
            }
            // A company's card leaves the parts of the name empty.
            let filled = |l: &str| l.split_once(':').is_some_and(|(_, v)| v.chars().any(|c| c != ';' && !c.is_whitespace()));
            if is(l[0], "N") && (filled(l[0]) || l.len() > 1) {
                line(&mut out, &n_of(name));
                changed = true;
                continue;
            }
        }
        if is(l[0], "END") {
            if let Some(name) = name.filter(|_| !named) {
                line(&mut out, &format!("FN:{}", escape(name)));
                changed = true;
            }
            for e in &more {
                line(&mut out, &format!("EMAIL:{}", escape(e)));
            }
        }
        for raw in l {
            out.push_str(raw);
            out.push_str("\r\n");
        }
    }
    changed.then_some(out)
}

/// The name in parts: the last word is taken for the family name.
fn n_of(name: &str) -> String {
    let (given, family) = name.rsplit_once(' ').unwrap_or((name, ""));
    format!("N:{};{};;;", escape(family), escape(given))
}

fn escape(v: &str) -> String {
    let v = v.replace('\\', "\\\\").replace(',', "\\,").replace(';', "\\;");
    v.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// Adds a line, folded at 75 bytes.
fn line(out: &mut String, l: &str) {
    let mut room = 75;
    for c in l.chars() {
        if c.len_utf8() > room {
            out.push_str("\r\n ");
            room = 74;
        }
        out.push(c);
        room -= c.len_utf8();
    }
    out.push_str("\r\n");
}

/// Joins folded lines: a line starting with a space or tab continues the
/// previous one; a quoted-printable line ending in `=` runs on to the next.
fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut qp_open = false;
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(last) = lines.last_mut() {
            if qp_open {
                last.pop(); // the soft break's '='
                last.push_str(raw);
                qp_open = raw.ends_with('=');
                continue;
            }
            if raw.starts_with(' ') || raw.starts_with('\t') {
                last.push_str(&raw[1..]);
                continue;
            }
        }
        qp_open = raw.ends_with('=') && raw.to_ascii_uppercase().contains("QUOTED-PRINTABLE");
        lines.push(raw.to_string());
    }
    lines
}

/// Undoes vCard 2.1 quoted-printable, in the charset it names.
fn decode(value: &str, params: &[String]) -> String {
    if !params
        .iter()
        .any(|p| p == "ENCODING=QUOTED-PRINTABLE" || p == "QUOTED-PRINTABLE")
    {
        return value.to_string();
    }
    let b = value.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'=' && i + 2 < b.len() && value.is_char_boundary(i + 3) {
            if let Ok(v) = u8::from_str_radix(&value[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    mailmux_mime::decode_as(&out, params.iter().find_map(|p| p.strip_prefix("CHARSET=")))
}

/// Splits a structured value on `;` that is not escaped.
fn split_unescaped(v: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut esc = false;
    for c in v.chars() {
        if esc {
            parts.last_mut().unwrap().push('\\');
            parts.last_mut().unwrap().push(c);
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == ';' {
            parts.push(String::new());
        } else {
            parts.last_mut().unwrap().push(c);
        }
    }
    parts
}

fn unescape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut it = v.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n' | 'N') => out.push(' '),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Roughly an address: something@domain.tld, no spaces or separators.
pub fn valid(e: &str) -> bool {
    let Some((local, domain)) = e.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && e.len() <= 254
        && !e
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '<' | '>' | ',' | ';' | '"'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_cards() {
        let name = "Zoë, the very long name of someone; who has \\ and a great many words in it Łukasiewicz";
        let card = new_card("u1", name, &["a@x.example".into(), "b@x.example".into()]);
        assert!(card.lines().all(|l| l.len() <= 75), "{card}");
        assert_eq!(parse(&card).iter().map(|e| (e.email.as_str(), e.name.as_str())).collect::<Vec<_>>(), [("a@x.example", name), ("b@x.example", name)]);

        let old = "BEGIN:VCARD\nVERSION:3.0\nUID:7\nFN:Anna\n  Rossi\nN:Rossi;Anna;;Dr.;\nPHOTO;ENCODING=b:AAAA\n BBBB\nitem1.TEL:+39 1\nitem1.X-ABLabel:FN:x\nEMAIL:a@x.example\nEND:VCARD\n";
        let new = edited(old, Some("Anna Bianchi"), &["A@x.example".to_lowercase(), "c@x.example".into()]).unwrap();
        assert_eq!(new, "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:7\r\nFN:Anna Bianchi\r\nN:Bianchi;Anna;;;\r\nPHOTO;ENCODING=b:AAAA\r\n BBBB\r\nitem1.TEL:+39 1\r\nitem1.X-ABLabel:FN:x\r\nEMAIL:a@x.example\r\nEMAIL:c@x.example\r\nEND:VCARD\r\n");
        // Only addresses: the name is not touched.
        assert!(edited(old, None, &["c@x.example".into()]).unwrap().contains("FN:Anna\r\n  Rossi\r\nN:Rossi;Anna;;Dr.;\r\n"));
        assert_eq!(edited(old, None, &["a@x.example".into()]), None);
        // A company, and a card without a name.
        assert!(edited("BEGIN:VCARD\nN:;;;;\nFN:Acme\nORG:Acme\nEND:VCARD", Some("Acme Ltd"), &[]).unwrap().contains("\nN:;;;;\r\nFN:Acme Ltd\r\n"));
        assert!(edited("BEGIN:VCARD\nEMAIL:a@x.example\nEND:VCARD", Some("A"), &[]).unwrap().ends_with("EMAIL:a@x.example\r\nFN:A\r\nEND:VCARD\r\n"));
        // Not one card.
        assert_eq!(edited(&format!("{old}{old}"), Some("X"), &[]), None);
        assert_eq!(edited("nothing", Some("X"), &[]), None);
    }

    #[test]
    fn google_export() {
        let v = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Anna Rossi\r\nN:Rossi;Anna;;;\r\n\
                 EMAIL;TYPE=INTERNET;TYPE=HOME:anna@example.com\r\n\
                 EMAIL;TYPE=INTERNET:Anna.Rossi@Work.example\r\nEND:VCARD\r\n\
                 BEGIN:VCARD\r\nVERSION:3.0\r\nN:Bianchi;Marco;;;\r\nitem1.EMAIL:marco@example.org\r\nEND:VCARD\r\n";
        assert_eq!(
            parse(v),
            vec![
                Entry {
                    email: "anna@example.com".into(),
                    name: "Anna Rossi".into()
                },
                Entry {
                    email: "anna.rossi@work.example".into(),
                    name: "Anna Rossi".into()
                },
                Entry {
                    email: "marco@example.org".into(),
                    name: "Marco Bianchi".into()
                },
            ]
        );
    }

    #[test]
    fn folding_escapes_and_qp() {
        let v = "BEGIN:VCARD\nVERSION:4.0\nFN:Studio Verdi\\, Associati\n  e Soci\nEMAIL:info@\n studio.example\nEND:VCARD\n\
                 BEGIN:VCARD\nVERSION:2.1\nFN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:Nicol=C3=B2 =\nFerri\nEMAIL;INTERNET:nf@example.it\nEND:VCARD\n";
        assert_eq!(
            parse(v),
            vec![
                Entry {
                    email: "info@studio.example".into(),
                    name: "Studio Verdi, Associati e Soci".into()
                },
                Entry {
                    email: "nf@example.it".into(),
                    name: "Nicolò Ferri".into()
                },
            ]
        );
    }

    #[test]
    fn old_charsets() {
        let v = "BEGIN:VCARD\nVERSION:2.1\nFN;CHARSET=ISO-8859-1;ENCODING=QUOTED-PRINTABLE:Nicol=F2 Ferri\nEMAIL:nf@x.example\nEND:VCARD\n\
                 BEGIN:VCARD\nVERSION:2.1\nFN;ENCODING=QUOTED-PRINTABLE;CHARSET=windows-1250:=A3ukasz\nEMAIL:l@x.example\nEND:VCARD\n";
        assert_eq!(parse(v).into_iter().map(|e| e.name).collect::<Vec<_>>(), ["Nicolò Ferri", "Łukasz"]);
    }

    #[test]
    fn own_cards_are_told_apart() {
        let both = ["a@x.example".to_string(), "b@x.example".to_string()];
        let theirs = "BEGIN:VCARD\nPRODID:-//Other//EN\nFN:B\nEMAIL:a@x.example\nEMAIL:b@x.example\nEND:VCARD\n";
        let all = cards(&format!("{}{theirs}", new_card("1", "Anna; B", &both)));
        assert_eq!(all[0], Card { name: "Anna; B".into(), emails: both.to_vec(), ours: true });
        assert_eq!(all[1], Card { name: "B".into(), emails: both.to_vec(), ours: false });
    }

    #[test]
    fn skips_junk() {
        let v = "EMAIL:outside@card.example\nBEGIN:VCARD\nFN:X\nEMAIL:not an address\nEMAIL:x@nodot\nEMAIL:mailto:ok@fine.example\nEND:VCARD";
        assert_eq!(
            parse(v),
            vec![Entry {
                email: "ok@fine.example".into(),
                name: "X".into()
            }]
        );
    }
}
