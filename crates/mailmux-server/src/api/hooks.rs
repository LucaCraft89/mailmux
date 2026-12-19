//! Webhooks called by mail providers (no user session).
//!
//! Microsoft Graph change notifications: Graph first checks the URL by
//! posting `?validationToken=…` and expects the token back as plain text
//! within 10 seconds; afterwards it posts notifications, each naming its
//! subscription and echoing the subscription's client state. Only
//! notifications with a known subscription and the matching client state
//! wake the account's sync; the body carries nothing else that is used.

use std::collections::BTreeSet;

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use mailmux_core::AccountId;
use mailmux_store::graph_subs;
use serde::Deserialize;

use crate::state::AppState;

/// Notifications handled from one request.
const MAX_NOTIFICATIONS: usize = 1000;

#[derive(Deserialize)]
pub struct Validation {
    #[serde(rename = "validationToken")]
    validation_token: Option<String>,
}

pub async fn graph(State(st): State<AppState>, Query(v): Query<Validation>, body: Bytes) -> Response {
    receive(&st, v, &body).await
}

pub async fn graph_lifecycle(State(st): State<AppState>, Query(v): Query<Validation>, body: Bytes) -> Response {
    receive(&st, v, &body).await
}

async fn receive(st: &AppState, v: Validation, body: &[u8]) -> Response {
    if let Some(token) = v.validation_token {
        if token.len() > 1024 {
            return StatusCode::BAD_REQUEST.into_response();
        }
        return ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], token).into_response();
    }
    let Ok(list) = mailmux_graph::push::parse_notifications(body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    match accounts_to_wake(&st.store, &list[..list.len().min(MAX_NOTIFICATIONS)]).await {
        Ok(accounts) => {
            for a in accounts {
                st.sync.sync_now(a);
            }
            StatusCode::ACCEPTED.into_response()
        }
        Err(e) => {
            // Graph retries on errors.
            tracing::error!(error = ?e, "cannot handle Outlook notifications");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// Accounts whose genuine notifications are in `list`; lifecycle events
/// also mark the subscription for renewal or recreation.
async fn accounts_to_wake(
    store: &mailmux_store::Store,
    list: &[mailmux_graph::push::Notification],
) -> anyhow::Result<BTreeSet<AccountId>> {
    let mut tx = store.system_tx().await?;
    let mut accounts = BTreeSet::new();
    for n in list {
        let Some(sub) = graph_subs::find(&mut tx, &n.subscription_id).await? else {
            tracing::debug!(subscription = %n.subscription_id, "notification for an unknown subscription");
            continue;
        };
        if !n.client_state.as_deref().is_some_and(|c| sub.client_state_matches(c)) {
            tracing::warn!(subscription = %n.subscription_id, "notification with a wrong client state ignored");
            continue;
        }
        match n.lifecycle_event.as_deref() {
            // Renew (or resubscribe) after the sync this triggers.
            Some("reauthorizationRequired") => graph_subs::renewed(&mut tx, sub.account_id, chrono::Utc::now()).await?,
            Some("subscriptionRemoved") => graph_subs::delete(&mut tx, sub.account_id).await?,
            // Changes, or "missed" ones: a sync catches up either way.
            _ => {}
        }
        accounts.insert(sub.account_id);
    }
    tx.commit().await?;
    Ok(accounts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailmux_core::{ProviderKind, UserId};
    use mailmux_graph::push::parse_notifications;
    use mailmux_store::accounts;
    use mailmux_store::users::{NewUser, Role};

    #[tokio::test]
    #[ignore = "needs Postgres"]
    async fn only_genuine_notifications_wake_an_account() {
        let url = std::env::var("MAILMUX_TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://mailmux:mailmux@localhost/mailmux".into());
        let store = mailmux_store::Store::connect(&url, 5).await.unwrap();
        store.migrate().await.unwrap();
        let email = format!("h{}@example.com", uuid::Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "U", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Graph, &email, "O", b"cfg").await.unwrap();
        let sid = format!("sub-{}", uuid::Uuid::new_v4());
        let later = chrono::Utc::now() + chrono::Duration::days(6);
        graph_subs::put(&mut tx, u.id, acc.id, &sid, "right", "https://m/h", later).await.unwrap();
        tx.commit().await.unwrap();

        let notes = |state: &str, event: Option<&str>| {
            let mut n = serde_json::json!({"subscriptionId": sid, "clientState": state});
            if let Some(e) = event {
                n["lifecycleEvent"] = e.into();
            }
            parse_notifications(serde_json::json!({"value": [n, {"subscriptionId": "unknown", "clientState": "right"}]}).to_string().as_bytes()).unwrap()
        };
        assert!(accounts_to_wake(&store, &notes("wrong", None)).await.unwrap().is_empty());
        assert_eq!(accounts_to_wake(&store, &notes("right", None)).await.unwrap(), BTreeSet::from([acc.id]));

        let expiry = |store: &mailmux_store::Store| {
            let store = store.clone();
            async move {
                let mut tx = store.user_tx(u.id).await.unwrap();
                graph_subs::get(&mut tx, acc.id).await.unwrap().map(|s| s.expires_at)
            }
        };
        // Reauthorization: due for renewal at once; removal: forgotten.
        accounts_to_wake(&store, &notes("right", Some("reauthorizationRequired"))).await.unwrap();
        assert!(expiry(&store).await.unwrap() <= chrono::Utc::now());
        accounts_to_wake(&store, &notes("right", Some("subscriptionRemoved"))).await.unwrap();
        assert_eq!(expiry(&store).await, None);
    }
}
