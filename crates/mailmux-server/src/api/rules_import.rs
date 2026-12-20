//! Import of Gmail filters (Settings › Filters › Export, an Atom XML file)
//! as Mailmux rules.

use mailmux_store::rules::RuleAction;

/// One Gmail filter turned into a rule's parts. The label is a name; the
/// caller finds the mailbox.
#[derive(Debug, Default, PartialEq)]
pub struct ImportedFilter {
    pub query: String,
    pub label: Option<String>,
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
}
