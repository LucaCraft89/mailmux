//! JMAP mailboxes and messages as Mailmux knows them (RFC 8621).

use std::collections::HashMap;

use mailmux_core::{Flags, MailboxRole, RemoteMailbox, RemoteMessageRef};
use serde::Deserialize;
use serde_json::Value;

use crate::error::JmapError;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Mailbox {
    id: String,
    name: String,
    #[serde(default)]
    parent_id: Option<String>,
    #[serde(default)]
    role: Option<String>,
}

fn role(r: Option<&str>) -> MailboxRole {
    match r.unwrap_or_default().to_ascii_lowercase().as_str() {
        "inbox" => MailboxRole::Inbox,
        "sent" => MailboxRole::Sent,
        "drafts" => MailboxRole::Drafts,
        "trash" => MailboxRole::Trash,
        "junk" => MailboxRole::Spam,
        "archive" => MailboxRole::Archive,
        "all" => MailboxRole::All,
        "important" => MailboxRole::Important,
        "flagged" => MailboxRole::Starred,
        _ => MailboxRole::Custom,
    }
}

/// The answer to `Mailbox/get`; nested ones are named `Parent/Child`.
pub(crate) fn mailboxes(answer: &Value) -> Result<Vec<RemoteMailbox>, JmapError> {
    let list: Vec<Mailbox> =
        serde_json::from_value(answer["list"].clone()).map_err(|e| JmapError::Permanent(format!("unexpected mailbox list: {e}")))?;
    let by_id: HashMap<&str, &Mailbox> = list.iter().map(|m| (m.id.as_str(), m)).collect();
    let mut out: Vec<RemoteMailbox> = list
        .iter()
        .map(|m| {
            let mut name = m.name.clone();
            let mut up = m.parent_id.as_deref();
            for _ in 0..20 {
                let Some(p) = up.and_then(|id| by_id.get(id)) else { break };
                name = format!("{}/{name}", p.name);
                up = p.parent_id.as_deref();
            }
            RemoteMailbox { remote_id: m.id.clone(), name, role: role(m.role.as_deref()), delimiter: None, selectable: true }
        })
        .collect();
    out.sort_by(|a, b| a.remote_id.cmp(&b.remote_id));
    Ok(out)
}

/// What is asked of each message.
pub(crate) const PROPERTIES: [&str; 6] = ["id", "blobId", "threadId", "mailboxIds", "keywords", "receivedAt"];

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Email {
    pub id: String,
    pub blob_id: String,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub mailbox_ids: HashMap<String, bool>,
    #[serde(default)]
    pub keywords: HashMap<String, bool>,
    #[serde(default)]
    pub received_at: Option<String>,
}

impl Email {
    pub fn to_ref(&self) -> RemoteMessageRef {
        let mut mailboxes: Vec<String> = self.mailbox_ids.iter().filter(|(_, on)| **on).map(|(id, _)| id.clone()).collect();
        mailboxes.sort();
        let on = |k: &str| self.keywords.iter().any(|(n, on)| *on && n.eq_ignore_ascii_case(k));
        let mut keywords: Vec<String> = self.keywords.iter().filter(|(k, on)| **on && !k.starts_with('$')).map(|(k, _)| k.clone()).collect();
        keywords.sort();
        RemoteMessageRef {
            remote_id: self.id.clone(),
            mailboxes,
            flags: Flags { seen: on("$seen"), flagged: on("$flagged"), answered: on("$answered"), draft: on("$draft"), keywords },
            thread_hint: self.thread_id.clone(),
        }
    }
}

/// The messages in an `Email/get` answer.
pub(crate) fn emails(answer: &Value) -> Result<Vec<Email>, JmapError> {
    serde_json::from_value(answer["list"].clone()).map_err(|e| JmapError::Permanent(format!("unexpected message list: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_roles_and_flags() {
        let l = mailboxes(&json!({ "list": [
            { "id": "c", "name": "2026", "parentId": "b" },
            { "id": "b", "name": "Work", "parentId": null, "role": null },
            { "id": "a", "name": "Junk Mail", "role": "junk" },
            { "id": "x", "name": "loop", "parentId": "x" },
        ]}))
        .unwrap();
        let got: Vec<_> = l.iter().take(3).map(|m| (m.name.as_str(), m.role)).collect();
        assert_eq!(got, [("Junk Mail", MailboxRole::Spam), ("Work", MailboxRole::Custom), ("Work/2026", MailboxRole::Custom)]);

        let e = emails(&json!({ "list": [{ "id": "m", "blobId": "B", "threadId": "t", "mailboxIds": { "b": true, "a": true },
            "keywords": { "$seen": true, "$Flagged": true, "todo": true, "$forwarded": true } }] }))
        .unwrap();
        let r = e[0].to_ref();
        assert_eq!((r.remote_id.as_str(), r.mailboxes.as_slice()), ("m", &["a".to_string(), "b".into()][..]));
        assert_eq!(r.flags, Flags { seen: true, flagged: true, keywords: vec!["todo".into()], ..Default::default() });
    }
}
