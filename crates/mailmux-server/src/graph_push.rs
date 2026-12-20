//! Outlook push: keeps one Graph change-notification subscription per
//! Outlook account while the server has a public HTTPS address, so a change
//! wakes the account's sync at once (see `api::hooks`). Polling continues as
//! a slow safety net; without an HTTPS address it is the only mechanism.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::Utc;
use mailmux_core::{AccountId, MailProvider, ProviderKind, PushRequest};
use mailmux_store::accounts::Account;
use mailmux_store::graph_subs;
use rand::RngCore;

use crate::config::Config;
use crate::state::AppState;

/// Poll interval for accounts with a live subscription.
pub const SAFETY_POLL: Duration = Duration::from_secs(15 * 60);
/// A subscription with less than this left is renewed.
const RENEW_WITHIN: chrono::Duration = chrono::Duration::days(3);
/// After a failed create or renew, wait this long before trying again.
const RETRY_AFTER: Duration = Duration::from_secs(60 * 60);

/// Where Graph posts notifications and lifecycle events, if anywhere.
pub fn webhook_urls(cfg: &Config) -> Option<(String, String)> {
    let base = cfg.public_url.as_deref()?.trim().trim_end_matches('/');
    if !base.starts_with("https://") {
        return None;
    }
    Some((format!("{base}/api/v1/hooks/graph"), format!("{base}/api/v1/hooks/graph/lifecycle")))
}

fn backoff() -> &'static Mutex<HashMap<AccountId, Instant>> {
    static B: OnceLock<Mutex<HashMap<AccountId, Instant>>> = OnceLock::new();
    B.get_or_init(Default::default)
}

/// Make sure an Outlook account has a live subscription. Returns whether
/// push is active for it. Failures are logged and leave polling in charge.
pub async fn ensure(st: &AppState, acc: &Account, provider: &dyn MailProvider) -> bool {
    if acc.provider != ProviderKind::Graph {
        return false;
    }
    if backoff().lock().expect("backoff").get(&acc.id).is_some_and(|t| *t > Instant::now()) {
        return false;
    }
    match ensure_inner(st, acc, provider).await {
        Ok(active) => active,
        Err(e) => {
            tracing::warn!(account = %acc.id, error = %e, "Outlook push unavailable; polling instead");
            backoff().lock().expect("backoff").insert(acc.id, Instant::now() + RETRY_AFTER);
            false
        }
    }
}

async fn ensure_inner(st: &AppState, acc: &Account, provider: &dyn MailProvider) -> anyhow::Result<bool> {
    let mut tx = st.store.user_tx(acc.user_id).await?;
    let existing = graph_subs::get(&mut tx, acc.id).await?;
    tx.commit().await?;
    let now = Utc::now();
    let expires = now + chrono::Duration::minutes(mailmux_graph::push::MAX_LIFETIME_MINUTES);

    let Some((url, lifecycle)) = webhook_urls(&st.config) else {
        if let Some(old) = existing {
            let _ = provider.push_unsubscribe(&old.subscription_id).await;
            forget(st, acc).await?;
        }
        return Ok(false);
    };

    if let Some(s) = &existing {
        if s.notification_url == url && s.expires_at > now + RENEW_WITHIN {
            return Ok(true);
        }
        if s.notification_url == url && s.expires_at > now + chrono::Duration::minutes(5) {
            match provider.push_renew(&s.subscription_id, expires).await {
                Ok(r) => {
                    let mut tx = st.store.user_tx(acc.user_id).await?;
                    graph_subs::renewed(&mut tx, acc.id, r.expires).await?;
                    tx.commit().await?;
                    tracing::info!(account = %acc.id, expires = %r.expires, "renewed Outlook push subscription");
                    return Ok(true);
                }
                Err(e) => tracing::info!(account = %acc.id, error = %e, "renewal failed; subscribing again"),
            }
        }
        let _ = provider.push_unsubscribe(&s.subscription_id).await;
    }

    let mut secret = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut secret);
    let client_state = hex::encode(secret);
    let req = PushRequest { notification_url: &url, lifecycle_url: &lifecycle, client_state: &client_state, expires };
    let Some(sub) = provider.push_subscribe(&req).await? else {
        return Ok(false);
    };
    let mut tx = st.store.user_tx(acc.user_id).await?;
    graph_subs::put(&mut tx, acc.user_id, acc.id, &sub.id, &client_state, &url, sub.expires).await?;
    tx.commit().await?;
    tracing::info!(account = %acc.id, expires = %sub.expires, "subscribed to Outlook change notifications");
    Ok(true)
}

async fn forget(st: &AppState, acc: &Account) -> anyhow::Result<()> {
    let mut tx = st.store.user_tx(acc.user_id).await?;
    graph_subs::delete(&mut tx, acc.id).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webhooks_need_https() {
        let mut c = Config::default();
        assert_eq!(webhook_urls(&c), None);
        c.public_url = Some("http://mail.example.com".into());
        assert_eq!(webhook_urls(&c), None);
        c.public_url = Some("https://mail.example.com/".into());
        assert_eq!(
            webhook_urls(&c),
            Some((
                "https://mail.example.com/api/v1/hooks/graph".into(),
                "https://mail.example.com/api/v1/hooks/graph/lifecycle".into()
            ))
        );
    }
}
