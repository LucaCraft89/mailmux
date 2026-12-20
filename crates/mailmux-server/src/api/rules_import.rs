//! Import of Gmail filters (Settings › Filters › Export, an Atom XML file)
//! as Mailmux rules.

use mailmux_store::rules::RuleAction;

/// One Gmail filter turned into a rule's parts. The label is a name; the
/// caller finds the mailbox.
#[derive(Debug, Default, PartialEq)]
pub struct ImportedFilter {
    /// The filter's own name, where the format has one.
    pub name: Option<String>,
    pub query: String,
    pub label: Option<String>,
    /// The label stands for a move: once it is found, the mail also leaves
    /// the inbox (Thunderbird's "Move to folder").
    pub label_moves: bool,
    pub actions: Vec<RuleAction>,
    /// What could not be carried over (forwarding, categories, ...).
    pub dropped: Vec<String>,
}

/// Largest file accepted (Gmail caps filters at 1000; this is plenty).
pub const MAX_XML: usize = 2 * 1024 * 1024;

/// A Gmail value as one search term: kept as is when it is one word or
/// already grouped, else wrapped in parentheses.
fn group(v: &str) -> String {
    let v = v.trim();
    let grouped =
        (v.starts_with('(') && v.ends_with(')')) || (v.starts_with('{') && v.ends_with('}'));
    if grouped || !v.contains(char::is_whitespace) {
        v.to_string()
    } else {
        format!("({v})")
    }
}

pub fn parse_gmail_filters(xml: &str) -> Result<Vec<ImportedFilter>, String> {
    if xml.len() > MAX_XML {
        return Err("file too large".into());
    }
    let doc =
        roxmltree::Document::parse(xml).map_err(|e| format!("not a Gmail filters file: {e}"))?;
    let mut out = Vec::new();
    for entry in doc.descendants().filter(|n| n.has_tag_name("entry")) {
        let mut terms: Vec<String> = Vec::new();
        let mut f = ImportedFilter::default();
        let (mut size, mut size_op, mut size_unit) = (None, None, None);
        for p in entry
            .children()
            .filter(|n| n.tag_name().name() == "property")
        {
            let (Some(name), Some(value)) = (p.attribute("name"), p.attribute("value")) else {
                continue;
            };
            let yes = value == "true";
            match name {
                "from" => terms.push(format!("from:{}", group(value))),
                "to" => terms.push(format!("to:{}", group(value))),
                "subject" => terms.push(format!("subject:{}", group(value))),
                "hasTheWord" => terms.push(value.trim().to_string()),
                "doesNotHaveTheWord" => terms.push(format!("-{}", group(value))),
                "hasAttachment" if yes => terms.push("has:attachment".into()),
                "size" => size = value.parse::<u64>().ok(),
                "sizeOperator" => size_op = Some(value.to_string()),
                "sizeUnit" => size_unit = Some(value.to_string()),
                "label" => f.label = Some(value.to_string()),
                "shouldArchive" if yes => f.actions.push(RuleAction::Archive),
                "shouldMarkAsRead" if yes => f.actions.push(RuleAction::MarkRead),
                "shouldStar" if yes => f.actions.push(RuleAction::Star),
                "shouldTrash" if yes => f.actions.push(RuleAction::Trash),
                "forwardTo" => f.dropped.push(format!("forward to {value}")),
                "smartLabelToApply" => f.dropped.push(format!("category {value}")),
                "shouldNeverSpam" if yes => f.dropped.push("never send to spam".into()),
                "shouldAlwaysMarkAsImportant" | "shouldNeverMarkAsImportant" if yes => {
                    f.dropped.push("importance".into())
                }
                _ => {}
            }
        }
        if let Some(n) = size {
            let mult = match size_unit.as_deref() {
                Some("s_smb") => 1024 * 1024,
                Some("s_skb") => 1024,
                _ => 1,
            };
            let op = if size_op.as_deref() == Some("s_ss") {
                "smaller"
            } else {
                "larger"
            };
            terms.push(format!("{op}:{}", n.saturating_mul(mult)));
        }
        f.query = terms.join(" ");
        out.push(f);
    }
    Ok(out)
}

/// A Thunderbird value as one search term's value: quoted when it has
/// spaces or characters the search language treats specially.
fn quote(v: &str) -> String {
    let v = v.trim().replace('"', "");
    if v.chars().any(|c| c.is_whitespace() || "():{}-".contains(c)) {
        format!("\"{v}\"")
    } else {
        v
    }
}

/// One `(field,op,value)` of a Thunderbird condition as a search term.
fn thunderbird_term(field: &str, op: &str, value: &str, dropped: &mut Vec<String>) -> Option<String> {
    let v = quote(value);
    if v.is_empty() {
        return None;
    }
    let base = match field.to_ascii_lowercase().as_str() {
        "from" => format!("from:{v}"),
        "to" => format!("to:{v}"),
        "cc" => format!("cc:{v}"),
        "subject" => format!("subject:{v}"),
        "body" => v.clone(),
        "to or cc" => format!("(to:{v} OR cc:{v})"),
        "all addresses" => format!("(from:{v} OR to:{v} OR cc:{v})"),
        other => {
            dropped.push(format!("condition on {other}"));
            return None;
        }
    };
    match op {
        "contains" | "is" | "begins with" | "ends with" => {
            if op != "contains" {
                dropped.push(format!("\"{op}\" matched as \"contains\""));
            }
            Some(base)
        }
        "doesn't contain" | "isn't" => Some(format!("-{base}")),
        other => {
            dropped.push(format!("condition \"{other}\""));
            None
        }
    }
}

/// Splits a Thunderbird condition such as
/// `AND (from,contains,a@b.c) AND (subject,contains,"x, y")` into
/// (joiner, field, op, value).
fn thunderbird_clauses(cond: &str) -> Vec<(String, String, String, String)> {
    let mut out = Vec::new();
    let mut rest = cond.trim();
    while let Some(open) = rest.find('(') {
        let joiner = rest[..open].trim().to_ascii_uppercase();
        let body = &rest[open + 1..];
        let mut parts: Vec<String> = Vec::new();
        let mut cur = String::new();
        let mut chars = body.char_indices().peekable();
        let mut end = body.len();
        let mut in_quote = false;
        while let Some((idx, c)) = chars.next() {
            match c {
                '\\' if in_quote => {
                    if let Some((_, n)) = chars.next() {
                        cur.push(n);
                    }
                }
                '"' if parts.len() == 2 && cur.is_empty() && !in_quote => in_quote = true,
                '"' if in_quote => in_quote = false,
                ',' if !in_quote && parts.len() < 2 => parts.push(std::mem::take(&mut cur)),
                ')' if !in_quote => {
                    end = idx + 1;
                    break;
                }
                _ => cur.push(c),
            }
        }
        parts.push(cur);
        if parts.len() == 3 {
            let mut it = parts.into_iter();
            let (f, o, v) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap());
            out.push((joiner, f.trim().to_string(), o.trim().to_string(), v));
        }
        rest = &body[end.min(body.len())..];
    }
    out
}

/// Parses Thunderbird's `msgFilterRules.dat` (in the profile's mail folder
/// for each account). Folder names come from the move action's folder URL.
pub fn parse_thunderbird_filters(text: &str) -> Result<Vec<ImportedFilter>, String> {
    if text.len() > MAX_XML {
        return Err("file too large".into());
    }
    if !text.trim_start().starts_with("version=") {
        return Err("not a Thunderbird msgFilterRules.dat file".into());
    }
    let mut out = Vec::new();
    let mut cur: Option<(ImportedFilter, bool, Option<String>)> = None;
    let finish = |c: Option<(ImportedFilter, bool, Option<String>)>, out: &mut Vec<ImportedFilter>| {
        if let Some((f, enabled, _)) = c {
            if enabled {
                out.push(f);
            }
        }
    };
    for line in text.lines() {
        let Some((key, raw)) = line.split_once('=') else { continue };
        let val = raw.trim().trim_matches('"').replace("\\\"", "\"");
        match key.trim() {
            "name" => {
                finish(cur.take(), &mut out);
                let f = ImportedFilter { name: Some(val), ..Default::default() };
                cur = Some((f, true, None));
            }
            "enabled" => {
                if let Some(c) = cur.as_mut() {
                    c.1 = val == "yes";
                }
            }
            "action" => {
                let Some((f, _, pending)) = cur.as_mut() else { continue };
                *pending = Some(val.clone());
                match val.as_str() {
                    "Mark read" => f.actions.push(RuleAction::MarkRead),
                    "Mark flagged" => f.actions.push(RuleAction::Star),
                    "Delete" => f.actions.push(RuleAction::Trash),
                    "Move to folder" | "JunkScore" | "Copy to folder" | "AddTag" => {}
                    "Stop execution" => {}
                    other => f.dropped.push(other.to_lowercase()),
                }
            }
            "actionValue" => {
                let Some((f, _, pending)) = cur.as_mut() else { continue };
                match pending.take().as_deref() {
                    Some("Move to folder") => {
                        let leaf = val.rsplit('/').next().unwrap_or("");
                        let name = percent_decode(leaf);
                        if name.eq_ignore_ascii_case("trash") {
                            f.actions.push(RuleAction::Trash);
                        } else if name.eq_ignore_ascii_case("junk") || name.eq_ignore_ascii_case("spam") {
                            f.actions.push(RuleAction::Spam);
                        } else if name.eq_ignore_ascii_case("archive") || name.eq_ignore_ascii_case("archives") {
                            f.actions.push(RuleAction::Archive);
                        } else if !name.is_empty() {
                            f.label = Some(name);
                            f.label_moves = true;
                        }
                    }
                    Some("JunkScore") if val.trim() == "100" => f.actions.push(RuleAction::Spam),
                    Some("Copy to folder") => f.dropped.push(format!("copy to {}", percent_decode(&val))),
                    Some("AddTag") => f.dropped.push(format!("tag {val}")),
                    _ => {}
                }
            }
            "condition" => {
                let Some((f, _, _)) = cur.as_mut() else { continue };
                if val.trim().eq_ignore_ascii_case("ALL") {
                    continue;
                }
                let clauses = thunderbird_clauses(&val);
                let any = clauses.iter().any(|c| c.0 == "OR");
                let terms: Vec<String> = clauses
                    .iter()
                    .filter_map(|(_, field, op, v)| thunderbird_term(field, op, v, &mut f.dropped))
                    .collect();
                f.query = match (any, terms.len()) {
                    (_, 0) => String::new(),
                    (true, n) if n > 1 => format!("({})", terms.join(" OR ")),
                    _ => terms.join(" "),
                };
            }
            _ => {}
        }
    }
    finish(cur, &mut out);
    for f in &mut out {
        f.dropped.dedup();
    }
    Ok(out)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(n) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(n);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version='1.0' encoding='UTF-8'?>
<feed xmlns='http://www.w3.org/2005/Atom' xmlns:apps='http://schemas.google.com/apps/2006'>
 <title>Mail Filters</title>
 <entry>
  <category term='filter'></category>
  <title>Mail Filter</title>
  <apps:property name='from' value='news@shop.com'/>
  <apps:property name='label' value='Shopping'/>
  <apps:property name='shouldArchive' value='true'/>
  <apps:property name='sizeOperator' value='s_sl'/>
  <apps:property name='sizeUnit' value='s_smb'/>
 </entry>
 <entry>
  <apps:property name='subject' value='weekly report'/>
  <apps:property name='hasTheWord' value='{invoice receipt}'/>
  <apps:property name='doesNotHaveTheWord' value='draft copy'/>
  <apps:property name='hasAttachment' value='true'/>
  <apps:property name='size' value='2'/>
  <apps:property name='sizeOperator' value='s_sl'/>
  <apps:property name='sizeUnit' value='s_smb'/>
  <apps:property name='shouldMarkAsRead' value='true'/>
  <apps:property name='shouldStar' value='true'/>
  <apps:property name='forwardTo' value='x@y.z'/>
 </entry>
</feed>"#;

    #[test]
    fn gmail_export_becomes_rules() {
        let f = parse_gmail_filters(SAMPLE).unwrap();
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].query, "from:news@shop.com");
        assert_eq!(f[0].label.as_deref(), Some("Shopping"));
        assert_eq!(f[0].actions, vec![RuleAction::Archive]);
        assert_eq!(
            f[1].query,
            "subject:(weekly report) {invoice receipt} -(draft copy) has:attachment larger:2097152"
        );
        assert_eq!(f[1].actions, vec![RuleAction::MarkRead, RuleAction::Star]);
        assert_eq!(f[1].dropped, vec!["forward to x@y.z".to_string()]);
        // The queries are valid searches.
        for x in &f {
            mailmux_search::parse(&x.query).unwrap();
        }
    }

    #[test]
    fn garbage_is_refused() {
        assert!(parse_gmail_filters("not xml").is_err());
        assert!(parse_gmail_filters("<feed></feed>").unwrap().is_empty());
    }

    const TB: &str = r#"version="9"
logging="no"
name="Shop"
enabled="yes"
type="17"
action="Move to folder"
actionValue="imap://me%40example.com@imap.example.com/INBOX/Shopping%20stuff"
action="Mark read"
condition="OR (from,contains,news@shop.com) OR (subject,contains,\"big, sale\")"
name="Off"
enabled="no"
type="17"
action="Delete"
condition="AND (from,contains,x@y.z)"
name="Junk"
enabled="yes"
type="17"
action="JunkScore"
actionValue="100"
action="Forward"
actionValue="a@b.c"
condition="AND (to or cc,is,list@lists.org) AND (body,doesn't contain,unsubscribe me)"
"#;

    #[test]
    fn thunderbird_filters_become_rules() {
        let f = parse_thunderbird_filters(TB).unwrap();
        assert_eq!(f.len(), 2, "the disabled filter is left out");
        assert_eq!(f[0].name.as_deref(), Some("Shop"));
        assert_eq!(f[0].query, r#"(from:news@shop.com OR subject:"big, sale")"#);
        assert_eq!(f[0].label.as_deref(), Some("Shopping stuff"));
        assert!(f[0].label_moves);
        assert_eq!(f[0].actions, vec![RuleAction::MarkRead]);
        assert_eq!(f[1].query, r#"(to:list@lists.org OR cc:list@lists.org) -"unsubscribe me""#);
        assert_eq!(f[1].actions, vec![RuleAction::Spam]);
        assert!(f[1].dropped.iter().any(|d| d == "forward"));
        assert!(f[1].dropped.iter().any(|d| d.contains("\"is\"")));
        for x in &f {
            mailmux_search::parse(&x.query).unwrap();
        }
        assert!(parse_thunderbird_filters("<feed/>").is_err());
    }
}
