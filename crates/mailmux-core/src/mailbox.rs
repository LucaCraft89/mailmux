use serde::{Deserialize, Serialize};

/// Well-known role of a folder or label, normalised across providers
/// (IMAP SPECIAL-USE, Gmail system labels, Graph well-known folders).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailboxRole {
    Inbox,
    Sent,
    Drafts,
    Trash,
    Spam,
    Archive,
    All,
    Important,
    Starred,
    Custom,
}

/// A folder (IMAP, Graph) or label (Gmail) as the provider reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteMailbox {
    /// Provider's stable identifier: IMAP folder path, Gmail label id, Graph folder id.
    pub remote_id: String,
    /// Display name (last path component for IMAP).
    pub name: String,
    pub role: MailboxRole,
    /// Hierarchy delimiter for IMAP, `None` elsewhere.
    pub delimiter: Option<String>,
    /// False for IMAP `\Noselect` containers.
    pub selectable: bool,
}

/// Standard message flags plus free-form keywords.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flags {
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
    pub draft: bool,
    /// IMAP keywords or non-system labels that are not mailboxes.
    pub keywords: Vec<String>,
}
