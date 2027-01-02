//! Shared domain types and the provider contract for Mailmux.
//!
//! Every mail provider (IMAP, Gmail API, Microsoft Graph, POP3, JMAP, ...)
//! implements [`provider::MailProvider`]. The sync engine only ever talks to
//! that trait, so providers stay swappable and testable in isolation.

pub mod ids;
pub mod mailbox;
pub mod provider;
pub mod words;
pub mod xml;

pub use ids::*;
pub use mailbox::*;
pub use provider::*;
