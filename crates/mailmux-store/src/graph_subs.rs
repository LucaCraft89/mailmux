//! Microsoft Graph change-notification subscriptions (`graph_subscriptions`).

use chrono::{DateTime, Utc};
use mailmux_core::{AccountId, UserId};
use sha2::{Digest, Sha256};
use sqlx::Row;

use crate::{Result, Tx};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphSub {
    pub account_id: AccountId,
    pub user_id: UserId,
    pub subscription_id: String,
    pub notification_url: String,
    pub expires_at: DateTime<Utc>,
    client_state_hash: Vec<u8>,
}

impl GraphSub {
    /// Whether `client_state` is the one this subscription was made with.
    pub fn client_state_matches(&self, client_state: &str) -> bool {
        let h = Sha256::digest(client_state.as_bytes());
        // Hashes of a secret: comparing them leaks nothing useful by timing.
        h.as_slice() == self.client_state_hash.as_slice()
    }
}

fn row(r: &sqlx::postgres::PgRow) -> GraphSub {
    GraphSub {
        account_id: AccountId(r.get("account_id")),
        user_id: UserId(r.get("user_id")),
        subscription_id: r.get("subscription_id"),
        notification_url: r.get("notification_url"),
        expires_at: r.get("expires_at"),
        client_state_hash: r.get("client_state_hash"),
    }
}

/// The account's subscription.
pub async fn get(tx: &mut Tx, account: AccountId) -> Result<Option<GraphSub>> {
    let r = sqlx::query("SELECT * FROM graph_subscriptions WHERE account_id = $1")
        .bind(account.0)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(r.as_ref().map(row))
}

/// The subscription a notification names (system transaction).
pub async fn find(tx: &mut Tx, subscription_id: &str) -> Result<Option<GraphSub>> {
    let r = sqlx::query("SELECT * FROM graph_subscriptions WHERE subscription_id = $1")
        .bind(subscription_id)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(r.as_ref().map(row))
}

/// Store a new subscription for the account, replacing an older one.
pub async fn put(
    tx: &mut Tx,
    user: UserId,
    account: AccountId,
    subscription_id: &str,
    client_state: &str,
    notification_url: &str,
    expires_at: DateTime<Utc>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO graph_subscriptions (account_id, user_id, subscription_id, client_state_hash, notification_url, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (account_id) DO UPDATE
           SET subscription_id = EXCLUDED.subscription_id, client_state_hash = EXCLUDED.client_state_hash,
               notification_url = EXCLUDED.notification_url, expires_at = EXCLUDED.expires_at, updated_at = now()",
    )
    .bind(account.0)
    .bind(user.0)
    .bind(subscription_id)
    .bind(Sha256::digest(client_state.as_bytes()).to_vec())
    .bind(notification_url)
    .bind(expires_at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Record a renewal.
pub async fn renewed(tx: &mut Tx, account: AccountId, expires_at: DateTime<Utc>) -> Result<()> {
    sqlx::query("UPDATE graph_subscriptions SET expires_at = $2, updated_at = now() WHERE account_id = $1")
        .bind(account.0)
        .bind(expires_at)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub async fn delete(tx: &mut Tx, account: AccountId) -> Result<()> {
    sqlx::query("DELETE FROM graph_subscriptions WHERE account_id = $1")
        .bind(account.0)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts;
    use crate::users::{NewUser, Role};
    use mailmux_core::ProviderKind;

    #[tokio::test]
    #[ignore]
    async fn subscriptions_are_found_by_id_and_check_the_client_state() {
        let store = crate::testutil::store().await;
        let email = format!("g{}@example.com", uuid::Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "U", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Graph, &email, "O", b"cfg").await.unwrap();
        assert_eq!(get(&mut tx, acc.id).await.unwrap(), None);
        let sid = format!("sub-{}", uuid::Uuid::new_v4());
        let t = Utc::now() + chrono::Duration::days(6);
        put(&mut tx, u.id, acc.id, &sid, "s3cret", "https://m.example/hook", t).await.unwrap();
        tx.commit().await.unwrap();

        // The webhook has no user: a system transaction finds it.
        let mut sys = store.system_tx().await.unwrap();
        let s = find(&mut sys, &sid).await.unwrap().unwrap();
        assert_eq!((s.account_id, s.user_id), (acc.id, u.id));
        assert!(s.client_state_matches("s3cret") && !s.client_state_matches("s3cre"));
        assert_eq!(find(&mut sys, "nope").await.unwrap(), None);
        sys.commit().await.unwrap();

        // Another user does not see it.
        let other = store
            .create_user(NewUser { id: UserId::new(), email: &format!("o{email}"), display_name: "O", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(other.id).await.unwrap();
        assert_eq!(find(&mut tx, &sid).await.unwrap(), None);
        tx.rollback().await.unwrap();

        // A new subscription replaces the old; renewals move the expiry.
        let mut tx = store.user_tx(u.id).await.unwrap();
        put(&mut tx, u.id, acc.id, "sub-2", "other", "https://m.example/hook", t).await.unwrap();
        let soon = Utc::now();
        renewed(&mut tx, acc.id, soon).await.unwrap();
        let s = get(&mut tx, acc.id).await.unwrap().unwrap();
        assert_eq!(s.subscription_id, "sub-2");
        assert!((s.expires_at - soon).num_seconds().abs() < 1);
        assert!(s.client_state_matches("other"));
        delete(&mut tx, acc.id).await.unwrap();
        assert_eq!(get(&mut tx, acc.id).await.unwrap(), None);
        tx.commit().await.unwrap();
    }
}
