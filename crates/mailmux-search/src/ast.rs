//! Query AST produced by [`crate::parse`].

use chrono::NaiveDate;

/// A parsed search query. An empty query is `Node::And(vec![])` (matches everything).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    /// All children must match. Empty = match everything.
    And(Vec<Node>),
    /// At least one child must match. Empty = match nothing.
    Or(Vec<Node>),
    /// Child must not match.
    Not(Box<Node>),
    /// A single search criterion.
    Term(Term),
}

impl Node {
    /// The empty query (matches everything).
    pub fn empty() -> Self {
        Node::And(Vec::new())
    }

    /// True for a query with no criteria at all.
    pub fn is_empty(&self) -> bool {
        matches!(self, Node::And(v) if v.is_empty())
    }

    /// Flatten nested And/Or, unwrap single-child groups and remove double negation.
    pub fn normalize(self) -> Node {
        match self {
            Node::Term(t) => Node::Term(t),
            Node::Not(inner) => match inner.normalize() {
                Node::Not(x) => *x,
                other => Node::Not(Box::new(other)),
            },
            Node::And(children) => flatten(children, true),
            Node::Or(children) => flatten(children, false),
        }
    }
}

fn flatten(children: Vec<Node>, is_and: bool) -> Node {
    let mut out = Vec::with_capacity(children.len());
    for c in children {
        match (c.normalize(), is_and) {
            (Node::And(v), true) => out.extend(v),
            (Node::Or(v), false) if !v.is_empty() => out.extend(v),
            (n, _) => out.push(n),
        }
    }
    if out.len() == 1 {
        return out.pop().expect("len checked");
    }
    if is_and {
        Node::And(out)
    } else {
        Node::Or(out)
    }
}

/// A single search criterion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Term {
    /// Bare word (full-text).
    Text(String),
    /// `word*`: words that start with it.
    Begins(String),
    /// Quoted phrase (full-text, word order matters).
    Phrase(String),
    From(String),
    To(String),
    Cc(String),
    Bcc(String),
    Subject(String),
    Filename(String),
    Label(String),
    Account(String),
    /// `group:` an account group by name.
    Group(String),
    /// `category:` an inbox category (`primary`, `updates`, `promotions`,
    /// `social`, `forums`), lowercased.
    Category(String),
    /// `trust:` a trust badge (`suspicious`, `caution`, `normal`,
    /// `trusted`), lowercased.
    Trust(String),
    HasAttachment,
    /// `has:note`: in a conversation the user wrote a note on.
    HasNote,
    /// `note:` words of that note.
    Note(String),
    In(Mailbox),
    Is(Flag),
    /// `before:` — strictly before the start of this day.
    Before(NaiveDate),
    /// `after:` — on or after the start of this day.
    After(NaiveDate),
    OlderThan(RelativeAge),
    NewerThan(RelativeAge),
    /// Size in bytes, strictly larger.
    Larger(u64),
    /// Size in bytes, strictly smaller.
    Smaller(u64),
}

/// Target of `in:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mailbox {
    Inbox,
    Sent,
    Drafts,
    Trash,
    Spam,
    Archive,
    /// No location restriction (includes trash and spam).
    Anywhere,
    /// A user folder, matched by role or case-insensitive name.
    Named(String),
}

impl Mailbox {
    /// Canonical role string as stored in `mailboxes.role`, `None` for Anywhere.
    pub fn role(&self) -> Option<&str> {
        Some(match self {
            Mailbox::Inbox => "inbox",
            Mailbox::Sent => "sent",
            Mailbox::Drafts => "drafts",
            Mailbox::Trash => "trash",
            Mailbox::Spam => "spam",
            Mailbox::Archive => "archive",
            Mailbox::Anywhere => return None,
            Mailbox::Named(n) => n.as_str(),
        })
    }
}

/// Target of `is:`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flag {
    Unread,
    Read,
    Starred,
    Important,
    Muted,
    Snoozed,
}

/// `older_than:` / `newer_than:` amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelativeAge {
    pub amount: u32,
    pub unit: AgeUnit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgeUnit {
    Day,
    Week,
    Month,
    Year,
}

/// The query with words that begin like those asked for, in place of them
/// alone; None if it has no plain word of at least three letters.
pub fn widened(node: &Node) -> Option<Node> {
    fn walk(n: &Node, wider: &mut bool) -> Node {
        match n {
            Node::And(v) => Node::And(v.iter().map(|c| walk(c, wider)).collect()),
            Node::Or(v) => Node::Or(v.iter().map(|c| walk(c, wider)).collect()),
            Node::Term(Term::Text(s)) if s.chars().filter(|c| c.is_alphanumeric()).count() > 2 => {
                *wider = true;
                Node::Term(Term::Begins(s.clone()))
            }
            // Excluded words stay as they are.
            n => n.clone(),
        }
    }
    let mut wider = false;
    let n = walk(node, &mut wider);
    wider.then_some(n)
}

/// Positive (non-negated) free-text words and phrases, deduplicated, for highlighting.
pub fn highlight_terms(node: &Node) -> Vec<String> {
    fn walk(n: &Node, negated: bool, out: &mut Vec<String>) {
        match n {
            Node::And(v) | Node::Or(v) => v.iter().for_each(|c| walk(c, negated, out)),
            Node::Not(c) => walk(c, !negated, out),
            Node::Term(Term::Text(s) | Term::Begins(s) | Term::Phrase(s)) if !negated => {
                if !out.iter().any(|o| o == s) {
                    out.push(s.clone());
                }
            }
            Node::Term(_) => {}
        }
    }
    let mut out = Vec::new();
    walk(node, false, &mut out);
    out
}

/// True if the query constrains location with `in:` (anywhere included), so callers
/// can decide whether to apply their default "exclude trash and spam" scope.
pub fn has_location_filter(node: &Node) -> bool {
    match node {
        Node::And(v) | Node::Or(v) => v.iter().any(has_location_filter),
        Node::Not(c) => has_location_filter(c),
        Node::Term(t) => matches!(t, Term::In(_)),
    }
}

/// Whether the query asks about the user's notes.
pub fn asks_notes(node: &Node) -> bool {
    match node {
        Node::And(v) | Node::Or(v) => v.iter().any(asks_notes),
        Node::Not(c) => asks_notes(c),
        Node::Term(t) => matches!(t, Term::HasNote | Term::Note(_)),
    }
}

/// Splits a query for search by meaning: its plain words, which say what the
/// mail is about, and the rest, which stays a filter. Quoted phrases,
/// excluded words and `from:` and the like are part of the rest.
pub fn split_words(node: &Node) -> (String, Node) {
    fn words(n: &Node) -> Option<String> {
        match n {
            Node::Term(Term::Text(s) | Term::Begins(s)) => Some(s.clone()),
            Node::Or(v) if !v.is_empty() => Some(v.iter().map(words).collect::<Option<Vec<_>>>()?.join(" ")),
            _ => None,
        }
    }
    let children = match node {
        Node::And(v) => v.as_slice(),
        n => std::slice::from_ref(n),
    };
    let (mut about, mut rest) = (Vec::new(), Vec::new());
    for c in children {
        match words(c) {
            Some(w) => about.push(w),
            None => rest.push(c.clone()),
        }
    }
    (about.join(" "), Node::And(rest).normalize())
}
