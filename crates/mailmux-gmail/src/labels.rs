//! Gmail label ↔ Mailmux mailbox and flag mapping.
//!
//! No synthetic "All Mail"/Archive mailbox is reported: the store keeps a
//! provider copy per `(account, remote_id)` whatever its memberships, so an
//! archived Gmail message (no INBOX, no user label) is simply a copy with an
//! empty mailbox list, and "All Mail" is every copy of the account. A fake
//! mailbox would need to be added/removed client-side on every label change
//! and could never be written back.

use mailmux_core::{Flags, MailboxRole, RemoteMailbox, RemoteMessageRef};

use crate::api::{Label, Message};

pub const INBOX: &str = "INBOX";
pub const SENT: &str = "SENT";
pub const DRAFT: &str = "DRAFT";
pub const TRASH: &str = "TRASH";
pub const SPAM: &str = "SPAM";
pub const STARRED: &str = "STARRED";
pub const IMPORTANT: &str = "IMPORTANT";
pub const UNREAD: &str = "UNREAD";

/// Role and display name of a system label that is presented as a mailbox.
pub fn system_role(id: &str) -> Option<(MailboxRole, &'static str)> {
    Some(match id {
        INBOX => (MailboxRole::Inbox, "Inbox"),
        SENT => (MailboxRole::Sent, "Sent"),
        DRAFT => (MailboxRole::Drafts, "Drafts"),
        TRASH => (MailboxRole::Trash, "Trash"),
        SPAM => (MailboxRole::Spam, "Spam"),
        STARRED => (MailboxRole::Starred, "Starred"),
        IMPORTANT => (MailboxRole::Important, "Important"),
        _ => return None,
    })
}

/// System label ids are all upper-case (`INBOX`, `CATEGORY_SOCIAL`, `UNREAD`);
/// user label ids look like `Label_12`.
fn looks_system(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// True when a label id on a message denotes a mailbox (mapped system label or user label).
/// `UNREAD`, `CHAT`, `CATEGORY_*` and other unmapped system labels are not mailboxes.
pub fn is_mailbox_id(id: &str) -> bool {
    system_role(id).is_some() || !looks_system(id)
}

/// Map `labels.list` output to mailboxes.
pub(crate) fn to_mailboxes(labels: &[Label]) -> Vec<RemoteMailbox> {
    let mut out: Vec<RemoteMailbox> = labels
        .iter()
        .filter_map(|l| {
            let (role, name) = match system_role(&l.id) {
                Some((role, name)) => (role, name.to_string()),
                None if l.kind.as_deref() == Some("system") || !is_mailbox_id(&l.id) => {
                    return None
                }
                None => (MailboxRole::Custom, l.name.clone()),
            };
            Some(RemoteMailbox {
                remote_id: l.id.clone(),
                name,
                role,
                delimiter: None,
                selectable: true,
            })
        })
        .collect();
    out.sort_by(|a, b| a.remote_id.cmp(&b.remote_id));
    out
}

/// Flags from label ids: seen = !UNREAD, flagged = STARRED, draft = DRAFT.
/// `CATEGORY_*` labels are passed as keywords (inbox tabs). Gmail exposes no
/// answered state.
pub fn flags_from_labels(labels: &[String]) -> Flags {
    let has = |x: &str| labels.iter().any(|l| l == x);
    Flags {
        seen: !has(UNREAD),
        flagged: has(STARRED),
        answered: false,
        draft: has(DRAFT),
        keywords: labels
            .iter()
            .filter(|l| l.starts_with("CATEGORY_"))
            .cloned()
            .collect(),
    }
}

pub(crate) fn to_ref(m: &Message) -> RemoteMessageRef {
    RemoteMessageRef {
        remote_id: m.id.clone(),
        mailboxes: m
            .label_ids
            .iter()
            .filter(|l| is_mailbox_id(l))
            .cloned()
            .collect(),
        flags: flags_from_labels(&m.label_ids),
        thread_hint: m.thread_id.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(id: &str, name: &str, kind: &str) -> Label {
        Label {
            id: id.into(),
            name: name.into(),
            kind: Some(kind.into()),
        }
    }

    #[test]
    fn mailbox_mapping() {
        let labels = vec![
            label("INBOX", "INBOX", "system"),
            label("SENT", "SENT", "system"),
            label("DRAFT", "DRAFT", "system"),
            label("TRASH", "TRASH", "system"),
            label("SPAM", "SPAM", "system"),
            label("STARRED", "STARRED", "system"),
            label("IMPORTANT", "IMPORTANT", "system"),
            label("UNREAD", "UNREAD", "system"),
            label("CHAT", "CHAT", "system"),
            label("CATEGORY_SOCIAL", "CATEGORY_SOCIAL", "system"),
            label("Label_7", "Work/Projects", "user"),
        ];
        let m = to_mailboxes(&labels);
        let find = |id: &str| m.iter().find(|x| x.remote_id == id).cloned();
        assert_eq!(m.len(), 8);
        assert_eq!(find("INBOX").unwrap().role, MailboxRole::Inbox);
        assert_eq!(find("INBOX").unwrap().name, "Inbox");
        assert_eq!(find("SENT").unwrap().role, MailboxRole::Sent);
        assert_eq!(find("DRAFT").unwrap().role, MailboxRole::Drafts);
        assert_eq!(find("TRASH").unwrap().role, MailboxRole::Trash);
        assert_eq!(find("SPAM").unwrap().role, MailboxRole::Spam);
        assert_eq!(find("STARRED").unwrap().role, MailboxRole::Starred);
        assert_eq!(find("IMPORTANT").unwrap().role, MailboxRole::Important);
        let w = find("Label_7").unwrap();
        assert_eq!(
            (w.role, w.name.as_str(), w.selectable),
            (MailboxRole::Custom, "Work/Projects", true)
        );
        assert!(
            find("UNREAD").is_none() && find("CHAT").is_none() && find("CATEGORY_SOCIAL").is_none()
        );
    }

    #[test]
    fn message_mapping() {
        let msg = Message {
            id: "m1".into(),
            thread_id: Some("t1".into()),
            label_ids: [
                "INBOX",
                "UNREAD",
                "STARRED",
                "CATEGORY_UPDATES",
                "Label_3",
                "CHAT",
            ]
            .map(String::from)
            .to_vec(),
            raw: None,
        };
        let r = to_ref(&msg);
        assert_eq!(r.remote_id, "m1");
        assert_eq!(r.thread_hint.as_deref(), Some("t1"));
        assert_eq!(r.mailboxes, vec!["INBOX", "STARRED", "Label_3"]);
        assert!(!r.flags.seen && r.flags.flagged && !r.flags.draft);
        assert_eq!(r.flags.keywords, vec!["CATEGORY_UPDATES"]);
        let d = flags_from_labels(&["DRAFT".to_string()]);
        assert!(d.seen && d.draft && !d.flagged);
    }
}
