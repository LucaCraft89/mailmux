//! The mail folders of an account.

use std::collections::HashMap;

use mailmux_core::{MailboxRole, RemoteMailbox};
use roxmltree::Node;

use crate::error::EwsError;
use crate::soap::{answers, child, id, parse, text, Api};

/// Folders Exchange has a name of its own for, whatever they are called. The
/// last ones hold no mail to show.
const KNOWN: &[(&str, Option<MailboxRole>)] = &[
    ("inbox", Some(MailboxRole::Inbox)),
    ("sentitems", Some(MailboxRole::Sent)),
    ("drafts", Some(MailboxRole::Drafts)),
    ("deleteditems", Some(MailboxRole::Trash)),
    ("junkemail", Some(MailboxRole::Spam)),
    ("msgfolderroot", None),
    ("outbox", None),
];
/// Known only since Exchange 2016, and left out before.
const KNOWN_LATER: &[&str] = &["syncissues", "conversationhistory"];
/// Outlook makes this one, under the name in the user's language.
const ARCHIVE: &[&str] = &["archive", "archives", "archivio", "archiv", "archivo", "archief"];
const PAGE: usize = 500;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Folder {
    pub id: String,
    /// `Parent/Child` for nested ones.
    pub name: String,
    pub role: MailboxRole,
    /// Messages in it.
    pub total: u64,
}

struct Raw {
    id: String,
    parent: String,
    name: String,
    class: String,
    total: u64,
}

fn read(n: Node<'_, '_>) -> Option<Raw> {
    Some(Raw {
        id: id(n, "FolderId")?.to_string(),
        parent: id(n, "ParentFolderId").unwrap_or_default().to_string(),
        name: text(n, "DisplayName").unwrap_or_default().to_string(),
        // Calendars, contacts, tasks and searches have other elements.
        class: if n.tag_name().name() == "Folder" { text(n, "FolderClass").unwrap_or_default().to_string() } else { "other".into() },
        total: text(n, "TotalCount").and_then(|t| t.parse().ok()).unwrap_or(0),
    })
}

/// Inbox first, as that is what people look at; Junk and Trash last.
fn rank(r: MailboxRole) -> u8 {
    match r {
        MailboxRole::Inbox => 0,
        MailboxRole::Sent => 1,
        MailboxRole::Drafts => 2,
        MailboxRole::Archive => 3,
        MailboxRole::Spam => 5,
        MailboxRole::Trash => 6,
        _ => 4,
    }
}

fn sort_out(all: &[Raw], known: &HashMap<String, Option<MailboxRole>>) -> Vec<Folder> {
    let by_id: HashMap<&str, &Raw> = all.iter().map(|f| (f.id.as_str(), f)).collect();
    let mut out: Vec<Folder> = Vec::new();
    for f in all {
        // No class is a mail folder too: some programs make them so.
        if !(f.class.is_empty() || f.class.starts_with("IPF.Note")) {
            continue;
        }
        let mut name = f.name.clone();
        let mut hidden = known.get(&f.id) == Some(&None);
        let mut up = by_id.get(f.parent.as_str());
        let top = up.is_none();
        for _ in 0..50 {
            let Some(p) = up else { break };
            name = format!("{}/{name}", p.name);
            hidden |= known.get(&p.id) == Some(&None);
            up = by_id.get(p.parent.as_str());
        }
        if hidden {
            continue;
        }
        let named = || top && ARCHIVE.contains(&f.name.to_lowercase().as_str());
        let role = known.get(&f.id).copied().flatten().unwrap_or(if named() { MailboxRole::Archive } else { MailboxRole::Custom });
        let role = if role == MailboxRole::Archive && out.iter().any(|o| o.role == role) { MailboxRole::Custom } else { role };
        out.push(Folder { id: f.id.clone(), name, role, total: f.total });
    }
    out.sort_by(|a, b| (rank(a.role), &a.name, &a.id).cmp(&(rank(b.role), &b.name, &b.id)));
    out
}

pub(crate) fn mailboxes(l: &[Folder]) -> Vec<RemoteMailbox> {
    l.iter().map(|f| RemoteMailbox { remote_id: f.id.clone(), name: f.name.clone(), role: f.role, delimiter: None, selectable: true }).collect()
}

impl Api {
    /// The folders Exchange knows by name; None for the ones not to show.
    pub async fn known_folders(&self) -> Result<HashMap<String, Option<MailboxRole>>, EwsError> {
        let ask = |names: Vec<&str>| {
            let ids: String = names.iter().map(|n| format!("<t:DistinguishedFolderId Id=\"{n}\"/>")).collect();
            format!("<m:GetFolder><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape></m:FolderShape><m:FolderIds>{ids}</m:FolderIds></m:GetFolder>")
        };
        let folder = |n: Node<'_, '_>| child(n, "Folders").and_then(|f| f.first_element_child()).and_then(|f| id(f, "FolderId")).map(str::to_string);
        let mut out = HashMap::new();
        let xml = self.call(|_| ask(KNOWN.iter().map(|k| k.0).collect())).await?;
        for (a, (name, role)) in answers(&parse(&xml)?)?.into_iter().zip(KNOWN) {
            match a {
                Ok(n) => out.extend(folder(n).map(|id| (id, *role))),
                // A mailbox nobody has opened yet may lack some.
                Err(EwsError::NotFound(_)) if *name != "inbox" => {}
                Err(e) => return Err(e),
            }
        }
        for name in KNOWN_LATER {
            // An older server refuses a request with a name it does not know.
            let Ok(xml) = self.once(&ask(vec![name])).await else { continue };
            for n in answers(&parse(&xml)?)?.into_iter().flatten() {
                out.extend(folder(n).map(|id| (id, None)));
            }
        }
        Ok(out)
    }

    pub async fn folders(&self, known: &HashMap<String, Option<MailboxRole>>) -> Result<Vec<Folder>, EwsError> {
        let mut all: Vec<Raw> = Vec::new();
        loop {
            let from = all.len();
            let xml = self
                .call(|_| {
                    format!(
                        "<m:FindFolder Traversal=\"Deep\"><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties>\
                         <t:FieldURI FieldURI=\"folder:ParentFolderId\"/><t:FieldURI FieldURI=\"folder:FolderClass\"/>\
                         <t:FieldURI FieldURI=\"folder:DisplayName\"/><t:FieldURI FieldURI=\"folder:TotalCount\"/>\
                         </t:AdditionalProperties></m:FolderShape>\
                         <m:IndexedPageFolderView MaxEntriesReturned=\"{PAGE}\" Offset=\"{from}\" BasePoint=\"Beginning\"/>\
                         <m:ParentFolderIds><t:DistinguishedFolderId Id=\"msgfolderroot\"/></m:ParentFolderIds></m:FindFolder>"
                    )
                })
                .await?;
            let d = parse(&xml)?;
            let first = answers(&d)?.into_iter().next().ok_or_else(|| EwsError::Permanent("the server gave no folders".into()))??;
            let root = child(first, "RootFolder").ok_or_else(|| EwsError::Permanent("the server gave no folders".into()))?;
            let page = child(root, "Folders").into_iter().flat_map(|f| f.children()).filter(Node::is_element);
            let before = all.len();
            all.extend(page.filter_map(read));
            if root.attribute("IncludesLastItemInRange") != Some("false") || all.len() == before {
                return Ok(sort_out(&all, known));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_folders_are_shown() {
        let f = |id: &str, parent: &str, name: &str, class: &str| Raw { id: id.into(), parent: parent.into(), name: name.into(), class: class.into(), total: 1 };
        let all = [
            f("t", "root", "Posta eliminata", "IPF.Note"),
            f("a", "root", "Archivio", "IPF.Note"),
            f("w", "root", "Work", ""),
            f("w2", "w", "2026", "IPF.Note"),
            f("w3", "w", "Archive", "IPF.Note"),
            f("c", "root", "Calendar", "IPF.Appointment"),
            f("o", "root", "Outbox", "IPF.Note"),
            f("s", "root", "Sync Issues", "IPF.Note"),
            f("s1", "s", "Conflicts", "IPF.Note"),
            f("i", "root", "Posta in arrivo", "IPF.Note"),
            f("x", "x", "loop", "IPF.Note.Custom"),
        ];
        let known = HashMap::from([
            ("i".to_string(), Some(MailboxRole::Inbox)),
            ("t".into(), Some(MailboxRole::Trash)),
            ("o".into(), None),
            ("s".into(), None),
        ]);
        let got = sort_out(&all, &known);
        let names: Vec<_> = got.iter().filter(|f| f.id != "x").map(|f| (f.name.as_str(), f.role)).collect();
        assert_eq!(
            names,
            [
                ("Posta in arrivo", MailboxRole::Inbox),
                ("Archivio", MailboxRole::Archive),
                ("Work", MailboxRole::Custom),
                ("Work/2026", MailboxRole::Custom),
                ("Work/Archive", MailboxRole::Custom),
                ("Posta eliminata", MailboxRole::Trash)
            ]
        );
    }
}
