use std::sync::Arc;

use mailmux_core::UserId;
use mailmux_store::{BlobStore, Store};
use serde::Serialize;
use tokio::sync::broadcast;

use crate::config::Config;
use crate::keys::Keys;
use crate::ratelimit::RateLimiter;
use crate::sync::SyncHandle;

/// Live notification pushed to connected clients over SSE. Content-free by
/// design: clients fetch details through the API (same rule as push).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Changed { seq_hint: Option<i64> },
    AccountStatus { account_id: uuid::Uuid, status: String },
    ImportProgress { account_id: uuid::Uuid, done: u64, total: Option<u64> },
    /// The user's UI preferences changed (from any client).
    PrefsChanged { revision: i64 },
    /// A queued message was sent (`sent`), will be tried again (`retrying`)
    /// or needs the user (`failed`, with the provider's error).
    OutboxStatus { outbox_id: uuid::Uuid, status: &'static str, error: Option<String> },
    /// The mail server would not move or delete messages, which are back
    /// where they were.
    ChangesRefused { account_id: uuid::Uuid, messages: u64, error: String },
    /// What push messages say, for apps that notify by themselves while they
    /// run (Linux, Windows).
    Notice { notice: crate::push::PushEvent },
    ServerGoingDown,
    /// Little space on the server's disk (`low`: admins only); `full` stops
    /// new mail.
    Disk { level: crate::disk::Level, free_mb: u64 },
    /// To admins: how far ahead the server's clock is; 0 when it is right.
    Clock { ahead_secs: i64 },
    /// To admins: a newer version there is; null when there is none.
    Update { version: Option<String> },
    /// The newest apps there are.
    Apps(crate::updates::Apps),
    /// To admins: backups fail, or copying them elsewhere does.
    Backup { failing: bool, copy_failing: bool },
}

#[derive(Debug, Clone)]
pub struct UserEvent {
    pub user: UserId,
    pub event: Event,
}

#[derive(Clone)]
pub struct AppState(pub Arc<Inner>);

pub struct Inner {
    pub config: Config,
    /// `Config::trusted_networks`
    pub trusted: Vec<ipnet::IpNet>,
    pub store: Store,
    pub blobs: Arc<dyn BlobStore>,
    pub keys: Keys,
    pub events: broadcast::Sender<UserEvent>,
    pub login_limiter: RateLimiter,
    /// Requests of AI assistants.
    pub agent_limiter: RateLimiter,
    /// Requests to the language model.
    pub ai_limiter: RateLimiter,
    pub ai_turns: &'static tokio::sync::Semaphore,
    pub passkeys: crate::api::passkeys::Passkeys,
    pub sso: crate::api::sso::Sso,
    pub app_logins: crate::api::app_login::AppLogins,
    pub exports: crate::api::export::Exports,
    pub imports: crate::api::import::Imports,
    pub mcp_auth: crate::api::mcp_auth::McpAuth,
    pub sync: SyncHandle,
    /// Which message belongs to which conversation.
    pub threads: crate::threads::Threader,
    pub push: crate::push::Pusher,
    /// None when `config.avatars` is off.
    pub avatars: Option<crate::avatars::Avatars>,
    pub dkim: crate::dkim::DkimChecker,
    pub disk: crate::disk::Disk,
    pub clock: crate::clock::Clock,
    pub updates: crate::updates::Updates,
    pub backups: crate::backup_copy::Health,
    /// None when `config.ai_url` is unset.
    pub embedder: Option<crate::meaning::Embedder>,
    /// Fetches addresses found in mail.
    pub web: crate::web::Web,
    /// Calls that rules make.
    pub webhooks: crate::webhooks::Webhooks,
    /// Who may vouch for S/MIME signatures.
    pub smime_roots: mailmux_signature::smime::Roots,
    /// None when `config.clamav` is unset.
    pub virus_scanner: Option<crate::clamav::Scanner>,
}

impl std::ops::Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl Inner {
    pub fn notify(&self, user: UserId, event: Event) {
        let _ = self.events.send(UserEvent { user, event });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_event_shape() {
        let v = serde_json::to_string(&Event::Notice { notice: crate::push::PushEvent::NewMail { count: 2 } }).unwrap();
        assert_eq!(v, r#"{"type":"notice","notice":{"type":"new_mail","count":2}}"#);
    }

    #[test]
    fn outbox_status_event_shape() {
        let id = uuid::Uuid::nil();
        let v = serde_json::to_value(Event::OutboxStatus { outbox_id: id, status: "failed", error: Some("smtp down".into()) }).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"type": "outbox_status", "outbox_id": id, "status": "failed", "error": "smtp down"})
        );
    }
}
