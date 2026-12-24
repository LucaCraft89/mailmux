//! Cross-account conversation threading for Mailmux.
//!
//! A pure, in-memory, deterministic engine. Messages from *all* accounts of
//! one user go into a single [`Engine`]; conversations are built JWZ-style
//! from `Message-ID`, `References` and `In-Reply-To` (with phantom
//! containers for missing parents), plus a guarded subject fallback.
//! Provider thread ids are tie-breaking hints only, and user split/merge
//! decisions ([`Override`]) are applied on top.
//!
//! # Model
//!
//! * A **container** is one logical message, keyed by its `Message-ID`. The
//!   same `Message-ID` seen in several accounts or folders is the same
//!   logical message ([`Engine::logical_copies`]).
//! * A **cluster** is a monotone superset of related messages (everything
//!   that *could* end up threaded together). Inserting recomputes only the
//!   cluster the new message lands in, so incremental results equal a full
//!   [`Engine::rebuild`].
//! * Inside a cluster, threads are computed by a canonical, order-independent
//!   function: reference links first (direct parent, then ancestor chain),
//!   then subject joins between reference groups, never crossing an
//!   [`Override::Apart`] constraint.

mod engine;
mod partition;
mod uf;

pub use engine::{Engine, InsertOutcome, ThreadChanges, ThreadMerge};

use chrono::{DateTime, Duration, Utc};
use mailmux_core::{AccountId, MessageId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Threading input for one stored message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageInput {
    /// Internal message id (unique per stored copy).
    pub id: MessageId,
    pub account: AccountId,
    /// `Message-ID` header without angle brackets.
    pub message_id: Option<String>,
    pub in_reply_to: Vec<String>,
    pub references: Vec<String>,
    /// Subject with reply/forward prefixes and list tags removed.
    pub normalized_subject: String,
    /// True when the raw subject carried a reply/forward prefix.
    #[serde(default)]
    pub subject_is_reply: bool,
    /// Lowercased addresses of everyone on the message.
    pub participants: BTreeSet<String>,
    pub date: Option<DateTime<Utc>>,
    /// Provider conversation id (Gmail threadId, Graph conversationId):
    /// a tie-breaker hint, never a reason to merge on its own.
    pub provider_thread: Option<String>,
}

impl MessageInput {
    /// Minimal input; fill the remaining fields as needed.
    pub fn new(id: MessageId, account: AccountId) -> Self {
        Self {
            id,
            account,
            message_id: None,
            in_reply_to: Vec::new(),
            references: Vec::new(),
            normalized_subject: String::new(),
            subject_is_reply: false,
            participants: BTreeSet::new(),
            date: None,
            provider_thread: None,
        }
    }

    pub(crate) fn has_reply_marker(&self) -> bool {
        self.subject_is_reply || !self.in_reply_to.is_empty() || !self.references.is_empty()
    }
}

/// A persistent user decision applied on top of automatic threading. The
/// messages are named by [`Engine::key`] (their Message-ID), so a decision
/// holds before they arrive and after they are gone.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Override {
    /// These two messages must share a thread.
    Together(String, String),
    /// These two messages must be in different threads. Wins over every
    /// automatic link and over `Together` constraints that would violate it.
    /// Cannot separate two copies of the same logical message.
    Apart(String, String),
}

impl Override {
    pub fn pair(&self) -> (&str, &str) {
        match self {
            Override::Together(a, b) | Override::Apart(a, b) => (a, b),
        }
    }

    pub(crate) fn same_pair(&self, other: &Override) -> bool {
        let (a, b) = self.pair();
        let (c, d) = other.pair();
        (a == c && b == d) || (a == d && b == c)
    }
}

/// Engine configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreadingConfig {
    /// Maximum distance in time for a subject-fallback join.
    pub subject_window: Duration,
    /// The user's own addresses (lowercased). Shared participants that are
    /// only the user do not count as overlap for the subject fallback.
    pub own_addresses: BTreeSet<String>,
    /// Subjects (lowercased, normalised) too generic to thread on.
    pub generic_subjects: BTreeSet<String>,
    /// Subjects shorter than this (in characters) never thread on subject.
    pub min_subject_chars: usize,
    /// Only the last N references of a message are used (hostile input guard).
    pub max_references: usize,
}

impl Default for ThreadingConfig {
    fn default() -> Self {
        let generic = [
            "", "(no subject)", "no subject", "(nessun oggetto)", "nessun oggetto",
            "(kein betreff)", "kein betreff", "(senza oggetto)", "senza oggetto", "hi", "hello",
            "hey", "ciao", "salve", "buongiorno", "buonasera", "hallo", "test", "fyi", "info",
            "question", "domanda", "update", "thanks", "thank you", "grazie", "danke", "untitled",
        ];
        Self {
            subject_window: Duration::days(7),
            own_addresses: BTreeSet::new(),
            generic_subjects: generic.iter().map(|s| s.to_string()).collect(),
            min_subject_chars: 3,
            max_references: 256,
        }
    }
}

impl ThreadingConfig {
    /// Lowercased, whitespace-collapsed subject key, or `None` if the subject
    /// is empty or generic and must not be used for threading.
    pub fn subject_key(&self, normalized_subject: &str) -> Option<String> {
        let key = normalized_subject
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let trimmed = key.trim_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace());
        if trimmed.chars().count() < self.min_subject_chars
            || self.generic_subjects.contains(&key)
            || self.generic_subjects.contains(trimmed)
        {
            None
        } else {
            Some(key)
        }
    }

    /// Whether two participant sets overlap enough for a subject join: at
    /// least one shared address that is not the user's own; when no own
    /// addresses are configured, at least two shared addresses.
    pub fn participants_overlap(&self, a: &BTreeSet<String>, b: &BTreeSet<String>) -> bool {
        let shared = a.intersection(b);
        if self.own_addresses.is_empty() {
            shared.take(2).count() >= 2
        } else {
            shared.into_iter().any(|x| !self.own_addresses.contains(x))
        }
    }
}
