//! Reads names and addresses out of vCard files (2.1, 3.0, 4.0), as Google
//! Contacts, Outlook, Apple Contacts and CardDAV servers export them.
//! Everything but FN, N and EMAIL is ignored.

/// One address found in a card, with the card's display name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub email: String,
    pub name: String,
}

/// Every EMAIL of every card, in file order, each with its card's name
/// (FN, or N's given and family names when FN is missing).
pub fn parse(text: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut in_card = false;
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
                for e in emails.drain(..) {
                    out.push(Entry {
                        email: e,
                        name: name.clone(),
                    });
                }
            }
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

/// Undoes vCard 2.1 quoted-printable; everything else is taken as UTF-8.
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
    String::from_utf8_lossy(&out).into_owned()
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
