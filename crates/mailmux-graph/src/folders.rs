//! Outlook mail folders ↔ Mailmux mailboxes.
//!
//! The v1.0 `mailFolder` resource has no `wellKnownName` property (only beta
//! does), so well-known folders are resolved once per provider by asking for
//! them by name (`GET /me/mailFolders/inbox?$select=id`, …) and matched by id.
//! A `wellKnownName` in the listing is honoured when present (beta base URL).

use std::collections::{HashMap, HashSet, VecDeque};

use mailmux_core::{Flags, MailboxRole, RemoteMailbox, RemoteMessageRef};

use crate::api::{seg, DeltaMessage, Folder, Page};
use crate::error::GraphError;
use crate::GraphProvider;

/// Well-known folder names resolved by id. The last three are never mirrored.
pub(crate) const WELL_KNOWN: &[&str] = &[
    "inbox",
    "sentitems",
    "drafts",
    "deleteditems",
    "junkemail",
    "archive",
    "outbox",
    "syncissues",
    "conversationhistory",
];

pub(crate) const DELETED_ITEMS: &str = "deleteditems";
pub(crate) const JUNK: &str = "junkemail";

pub(crate) const FOLDER_SELECT: &str = "id,displayName,childFolderCount,totalItemCount";

/// Role of a well-known folder name.
pub fn role_for_well_known(name: &str) -> Option<MailboxRole> {
    Some(match name.to_ascii_lowercase().as_str() {
        "inbox" => MailboxRole::Inbox,
        "sentitems" => MailboxRole::Sent,
        "drafts" => MailboxRole::Drafts,
        "deleteditems" => MailboxRole::Trash,
        "junkemail" => MailboxRole::Spam,
        "archive" => MailboxRole::Archive,
        _ => return None,
    })
}

/// Folders holding no user mail (queued outgoing items, sync conflict
/// reports, Teams/Skype history): skipped with their subfolders.
fn never_mirrored(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "outbox" | "syncissues" | "conversationhistory"
    )
}

/// A mirrored folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FolderInfo {
    pub id: String,
    /// Display path, `Parent/Child` for nested folders.
    pub name: String,
    pub role: MailboxRole,
    /// `totalItemCount`, for import progress estimates.
    pub total: u64,
}

/// Result of a folder listing: only folders that are mirrored.
#[derive(Debug, Clone, Default)]
pub(crate) struct FolderList {
    pub synced: Vec<FolderInfo>,
}

/// Outlook categories are reported as label mailboxes with this remote-id
/// prefix followed by the category name. Graph folder ids never contain `:`.
pub const CATEGORY_PREFIX: &str = "category:";

/// The category name of a category mailbox's remote id.
pub fn category_name(remote_id: &str) -> Option<&str> {
    remote_id.strip_prefix(CATEGORY_PREFIX)
}

pub(crate) fn category_mailbox(name: &str) -> RemoteMailbox {
    RemoteMailbox {
        remote_id: format!("{CATEGORY_PREFIX}{name}"),
        name: name.to_string(),
        role: MailboxRole::Custom,
        delimiter: None,
        selectable: true,
    }
}

impl FolderList {
    pub(crate) fn mailboxes(&self) -> Vec<RemoteMailbox> {
        let mut out: Vec<RemoteMailbox> = self
            .synced
            .iter()
            .map(|f| RemoteMailbox {
                remote_id: f.id.clone(),
                name: f.name.clone(),
                role: f.role,
                delimiter: None,
                selectable: true,
            })
            .collect();
        out.sort_by(|a, b| a.remote_id.cmp(&b.remote_id));
        out
    }

    pub(crate) fn ids(&self) -> HashSet<String> {
        self.synced.iter().map(|f| f.id.clone()).collect()
    }

    /// Sync order: Inbox first (what users look at during a first import),
    /// then Sent, Drafts, Archive, custom folders, and Junk/Trash last.
    pub(crate) fn sync_order(&self) -> Vec<String> {
        let rank = |r: MailboxRole| match r {
            MailboxRole::Inbox => 0,
            MailboxRole::Sent => 1,
            MailboxRole::Drafts => 2,
            MailboxRole::Archive => 3,
            MailboxRole::Spam => 5,
            MailboxRole::Trash => 6,
            _ => 4,
        };
        let mut v: Vec<&FolderInfo> = self.synced.iter().collect();
        v.sort_by_key(|f| rank(f.role)); // stable: listing order within a rank
        v.into_iter().map(|f| f.id.clone()).collect()
    }
}

/// Flags from Graph message properties. Outlook's "complete" flag counts as
/// not flagged; Graph exposes no answered state without extended properties.
pub(crate) fn flags_of(m: &DeltaMessage) -> Flags {
    Flags {
        seen: m.is_read.unwrap_or(false),
        flagged: m
            .flag
            .as_ref()
            .and_then(|f| f.flag_status.as_deref())
            .is_some_and(|s| s.eq_ignore_ascii_case("flagged")),
        answered: false,
        draft: m.is_draft.unwrap_or(false),
        keywords: Vec::new(),
    }
}

pub(crate) fn to_ref(m: &DeltaMessage, mailbox: &str) -> RemoteMessageRef {
    RemoteMessageRef {
        remote_id: m.id.clone(),
        mailboxes: std::iter::once(mailbox.to_string())
            .chain(
                m.categories
                    .iter()
                    .flatten()
                    .map(|c| format!("{CATEGORY_PREFIX}{c}")),
            )
            .collect(),
        flags: flags_of(m),
        thread_hint: m.conversation_id.clone(),
    }
}

impl GraphProvider {
    /// Folder id → well-known name, resolved once and cached (folder ids are stable).
    pub(crate) async fn well_known(&self) -> Result<HashMap<String, String>, GraphError> {
        let mut guard = self.well_known.lock().await;
        if let Some(m) = guard.as_ref() {
            return Ok(m.clone());
        }
        let lookups = WELL_KNOWN.iter().map(|name| async move {
            let r: Result<crate::api::IdOnly, GraphError> = self
                .api
                .get(
                    &format!("me/mailFolders/{name}"),
                    &[("$select", "id".into())],
                    None,
                )
                .await;
            match r {
                Ok(f) => Ok(Some((f.id, name.to_string()))),
                // Not every mailbox has every folder (Archive, Conversation History).
                Err(GraphError::NotFound(_)) => Ok(None),
                Err(e) => Err(e),
            }
        });
        let found = futures::future::try_join_all(lookups).await?;
        let map: HashMap<String, String> = found.into_iter().flatten().collect();
        *guard = Some(map.clone());
        Ok(map)
    }

    pub(crate) async fn well_known_id(&self, name: &str) -> Result<Option<String>, GraphError> {
        Ok(self
            .well_known()
            .await?
            .into_iter()
            .find_map(|(id, n)| (n == name).then_some(id)))
    }

    /// List the mirrored folders recursively and cache the result.
    pub(crate) async fn list_folders(&self) -> Result<FolderList, GraphError> {
        let wk = self.well_known().await?;
        let include_spam_trash = self.config().include_spam_trash;
        let top = self.config().page().min(250).to_string();
        let mut out = Vec::new();
        // (path to list, display path of the parent)
        let mut queue: VecDeque<(String, Option<String>)> = VecDeque::new();
        queue.push_back(("me/mailFolders".to_string(), None));
        while let Some((path, parent)) = queue.pop_front() {
            let mut page: Page<Folder> = self
                .api
                .get(
                    &path,
                    &[("$select", FOLDER_SELECT.into()), ("$top", top.clone())],
                    None,
                )
                .await?;
            loop {
                for f in &page.value {
                    let name = f.display_name.clone().unwrap_or_else(|| f.id.clone());
                    let known = f
                        .well_known_name
                        .clone()
                        .or_else(|| wk.get(&f.id).cloned())
                        .map(|n| n.to_ascii_lowercase());
                    if let Some(k) = known.as_deref() {
                        if never_mirrored(k)
                            || (!include_spam_trash && (k == DELETED_ITEMS || k == JUNK))
                        {
                            continue; // and its subtree
                        }
                    }
                    let display = match &parent {
                        Some(p) => format!("{p}/{name}"),
                        None => name,
                    };
                    let role = known
                        .as_deref()
                        .and_then(role_for_well_known)
                        .unwrap_or(MailboxRole::Custom);
                    if f.child_folder_count.unwrap_or(0) > 0 {
                        queue.push_back((
                            format!("me/mailFolders/{}/childFolders", seg(&f.id)?),
                            Some(display.clone()),
                        ));
                    }
                    out.push(FolderInfo {
                        id: f.id.clone(),
                        name: display,
                        role,
                        total: f.total_item_count.unwrap_or(0),
                    });
                }
                match page.next_link.take() {
                    Some(l) => page = self.api.get_link(&l, None).await?,
                    None => break,
                }
            }
        }
        let list = FolderList { synced: out };
        *self.folders.lock().expect("folders lock") = Some(list.clone());
        Ok(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::FollowupFlag;

    #[test]
    fn roles() {
        assert_eq!(role_for_well_known("inbox"), Some(MailboxRole::Inbox));
        assert_eq!(role_for_well_known("SentItems"), Some(MailboxRole::Sent));
        assert_eq!(
            role_for_well_known("deleteditems"),
            Some(MailboxRole::Trash)
        );
        assert_eq!(role_for_well_known("junkemail"), Some(MailboxRole::Spam));
        assert_eq!(role_for_well_known("archive"), Some(MailboxRole::Archive));
        assert_eq!(role_for_well_known("outbox"), None);
        assert!(never_mirrored("outbox") && !never_mirrored("inbox"));
    }

    #[test]
    fn message_mapping() {
        let m = DeltaMessage {
            id: "m1".into(),
            is_read: Some(true),
            is_draft: None,
            flag: Some(FollowupFlag {
                flag_status: Some("flagged".into()),
            }),
            parent_folder_id: Some("f".into()),
            conversation_id: Some("c".into()),
            categories: Some(vec!["Red category".into()]),
            internet_message_id: Some("<m1@x>".into()),
            removed: None,
        };
        let r = to_ref(&m, "f");
        assert_eq!(r.mailboxes, vec!["f", "category:Red category"]);
        assert_eq!(category_name(&r.mailboxes[1]), Some("Red category"));
        assert_eq!(category_name("f"), None);
        assert!(r.flags.seen && r.flags.flagged && !r.flags.draft);
        assert_eq!(r.thread_hint.as_deref(), Some("c"));
        let mut done = m.clone();
        done.flag = Some(FollowupFlag {
            flag_status: Some("complete".into()),
        });
        assert!(!flags_of(&done).flagged);
    }
}
