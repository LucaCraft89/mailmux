//! A saved query names labels, folders and groups by their name. When one gets
//! another name, the query has to follow.

use crate::lexer::{tokenize_spans, Tok};

/// A name that is another one now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renamed {
    pub old: String,
    pub new: String,
    /// Something else still has the old name: the query then finds both.
    pub keep_old: bool,
}

/// `input` with the values of the operators `fields` renamed, everything else
/// as it was written. `None` when nothing in it changes.
pub fn rename_values(input: &str, fields: &[&str], renamed: &[Renamed]) -> Option<String> {
    let chars: Vec<char> = input.chars().collect();
    let toks = tokenize_spans(&chars);
    let mut out = String::new();
    let mut done = 0;
    // The operator in front of each open bracket: `label:(a b)`.
    let mut open: Vec<Option<String>> = Vec::new();
    for (i, (tok, span)) in toks.iter().enumerate() {
        let ctx = open.last().cloned().flatten();
        let (field, value, quoted, prefix) = match tok {
            Tok::LParen | Tok::LBrace => {
                open.push(match i.checked_sub(1).map(|b| &toks[b].0) {
                    Some(Tok::FieldGroup(name)) => Some(name.clone()),
                    _ => ctx,
                });
                continue;
            }
            Tok::RParen | Tok::RBrace => {
                open.pop();
                continue;
            }
            Tok::Field { name, value, quoted } => (name.clone(), value, *quoted, true),
            Tok::Word(w) => match ctx {
                Some(f) => (f, w, false, false),
                None => continue,
            },
            Tok::Quoted(w) => match ctx {
                Some(f) => (f, w, true, false),
                None => continue,
            },
            _ => continue,
        };
        if !fields.contains(&field.as_str()) {
            continue;
        }
        let value = if quoted { value.trim() } else { value.trim().trim_end_matches('*') }.to_lowercase();
        let Some(r) = renamed.iter().find(|r| r.old.trim().to_lowercase() == value) else { continue };
        let Some(new) = written(&r.new) else { continue };
        let prefix = if prefix { format!("{field}:") } else { String::new() };
        out.extend(&chars[done..span.start]);
        if r.keep_old {
            let old: String = chars[span.clone()].iter().collect();
            out.push_str(&format!("{{{old} {prefix}{new}}}"));
        } else {
            out.push_str(&format!("{prefix}{new}"));
        }
        done = span.end;
    }
    if done == 0 {
        return None;
    }
    out.extend(&chars[done..]);
    Some(out)
}

/// The name as a value, in quotes where it needs them. A name with a quote in
/// it cannot be written in a query.
fn written(name: &str) -> Option<String> {
    if name.contains(['"', '\u{201C}', '\u{201D}', '\u{201E}']) {
        return None;
    }
    let plain = name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
        && name.starts_with(char::is_alphanumeric)
        && !matches!(name, "OR" | "AND" | "NOT");
    Some(if plain { name.to_string() } else { format!("\"{name}\"") })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn run(q: &str, keep_old: bool) -> Option<String> {
        let r = [
            Renamed { old: "Work".into(), new: "Big Work".into(), keep_old },
            Renamed { old: "Big Work".into(), new: "Work".into(), keep_old },
        ];
        rename_values(q, &["label"], &r)
    }

    #[test]
    fn only_the_name_changes() {
        for (q, now) in [
            ("label:work", "label:\"Big Work\""),
            ("from:ann  -Label:WORK  OR è 🎉", "from:ann  -label:\"Big Work\"  OR è 🎉"),
            ("label:\"big work\" x", "label:Work x"),
            ("label:(work other) work", "label:(\"Big Work\" other) work"),
            ("label:{a (work)} (label:work) ", "label:{a (\"Big Work\")} (label:\"Big Work\") "),
            ("label:\"work", "label:\"Big Work\""),
        ] {
            assert_eq!(run(q, false).as_deref(), Some(now), "{q}");
            parse(now).unwrap();
        }
        for q in ["", "work", "from:work", "label:works", "label:", "\"label:work\"", "subject:(label work)"] {
            assert_eq!(run(q, false), None, "{q}");
        }
    }

    #[test]
    fn both_where_the_old_name_is_still_in_use() {
        let now = run("x -label:work", true).unwrap();
        assert_eq!(now, "x -{label:work label:\"Big Work\"}");
        assert_eq!(parse(&now).unwrap(), parse("x -(label:work OR label:\"Big Work\")").unwrap());
        assert_eq!(run("label:(work b)", true).unwrap(), "label:({work \"Big Work\"} b)");
    }

    #[test]
    fn a_name_no_query_can_hold_changes_nothing() {
        let r = [Renamed { old: "a".into(), new: "b \" c".into(), keep_old: false }];
        assert_eq!(rename_values("label:a", &["label"], &r), None);
    }
}
