//! OpenPGP keys of people who sign their mail.

use mailmux_core::UserId;
use uuid::Uuid;

use crate::{Result, Tx};

/// Most keys kept for one address; the ones checked longest ago go first.
const MOST: i64 = 10;

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct SigningKey {
    pub fingerprint: String,
    pub key: Vec<u8>,
    /// `domain`, `keyserver`, `user` (given by them), or `earlier` for one
    /// they gave before that.
    pub source: String,
}

/// The keys known for `address`, the one the user gave first.
pub async fn of(tx: &mut Tx, address: &str) -> Result<Vec<SigningKey>> {
    Ok(sqlx::query_as("SELECT fingerprint, key, source FROM signing_keys WHERE address = lower($1) ORDER BY source = 'user' DESC, checked_at DESC")
        .bind(address)
        .fetch_all(&mut **tx)
        .await?)
}

/// Keeps `k` for `address`, in place of what was known of the same key.
pub async fn keep(tx: &mut Tx, user: UserId, address: &str, k: &SigningKey) -> Result<()> {
    sqlx::query(
        "INSERT INTO signing_keys (user_id, address, fingerprint, key, source) VALUES ($1, lower($2), $3, $4, $5)
         ON CONFLICT (user_id, address, fingerprint)
         DO UPDATE SET key = excluded.key, checked_at = now(),
             source = CASE WHEN signing_keys.source = 'user' THEN 'user' ELSE excluded.source END",
    )
    .bind(user.0)
    .bind(address)
    .bind(&k.fingerprint)
    .bind(&k.key)
    .bind(&k.source)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "DELETE FROM signing_keys WHERE address = lower($1) AND user_id = $2 AND fingerprint NOT IN (
             SELECT fingerprint FROM signing_keys WHERE address = lower($1) AND user_id = $2 ORDER BY source = 'user' DESC, checked_at DESC, fingerprint = $3 DESC LIMIT $4)",
    )
    .bind(address)
    .bind(user.0)
    .bind(&k.fingerprint)
    .bind(MOST)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Keeps a key that the user gave for `address`: the one to encrypt to.
pub async fn given(tx: &mut Tx, user: UserId, address: &str, fingerprint: &str, key: &[u8]) -> Result<()> {
    sqlx::query("UPDATE signing_keys SET source = 'earlier' WHERE address = lower($1) AND user_id = $2 AND source = 'user'")
        .bind(address)
        .bind(user.0)
        .execute(&mut **tx)
        .await?;
    keep(tx, user, address, &SigningKey { fingerprint: fingerprint.into(), key: key.to_vec(), source: "user".into() }).await
}

/// Addresses whose keys were last looked at over a week ago, marked as
/// looked at now (system transaction).
pub async fn stale(tx: &mut Tx, limit: i64) -> Result<Vec<(Uuid, String)>> {
    let mut all: Vec<(Uuid, String)> = sqlx::query_as(
        "UPDATE signing_keys SET checked_at = now() WHERE (user_id, address) IN (
             SELECT user_id, address FROM signing_keys WHERE checked_at < now() - interval '7 days' LIMIT $1)
         RETURNING user_id, address",
    )
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    all.sort();
    all.dedup();
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;
    use crate::users::{NewUser, Role};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn kept_per_user_and_looked_at_weekly() {
        let store = testutil::store().await;
        let mut ids = Vec::new();
        for _ in 0..2 {
            let email = format!("k{}@example.com", Uuid::new_v4());
            let u = NewUser { id: UserId::new(), email: &email, display_name: "K", password_hash: None, role: Role::User, wrapped_dek: b"k" };
            ids.push(store.create_user(u).await.unwrap().id);
        }
        let k = |f: &str, b: &[u8]| SigningKey { fingerprint: f.into(), key: b.to_vec(), source: "domain".into() };
        let mut tx = store.user_tx(ids[0]).await.unwrap();
        keep(&mut tx, ids[0], "Anna@X.example", &k("AA", b"1")).await.unwrap();
        keep(&mut tx, ids[0], "anna@x.example", &k("AA", b"2")).await.unwrap();
        assert_eq!(of(&mut tx, "ANNA@x.example").await.unwrap(), [k("AA", b"2")]);
        for i in 0..12 {
            keep(&mut tx, ids[0], "anna@x.example", &k(&format!("B{i}"), b"3")).await.unwrap();
        }
        assert_eq!(of(&mut tx, "anna@x.example").await.unwrap().len(), MOST as usize);
        // What the user gave stays first, whatever is found later.
        for f in ["B1", "C1"] {
            given(&mut tx, ids[0], "anna@x.example", f, b"4").await.unwrap();
        }
        keep(&mut tx, ids[0], "anna@x.example", &k("C1", b"5")).await.unwrap();
        keep(&mut tx, ids[0], "anna@x.example", &k("C2", b"5")).await.unwrap();
        let all = of(&mut tx, "anna@x.example").await.unwrap();
        assert_eq!((&*all[0].fingerprint, &*all[0].source, &*all[0].key), ("C1", "user", &b"5"[..]));
        assert_eq!(all.iter().filter(|k| k.source == "user").count(), 1);
        sqlx::query("UPDATE signing_keys SET checked_at = now() - interval '8 days'").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        let mut tx = store.user_tx(ids[1]).await.unwrap();
        assert!(of(&mut tx, "anna@x.example").await.unwrap().is_empty());
        tx.commit().await.unwrap();
        let mut tx = store.system_tx().await.unwrap();
        let mine = (ids[0].0, "anna@x.example".to_string());
        assert_eq!(stale(&mut tx, 1000).await.unwrap().iter().filter(|s| **s == mine).count(), 1);
        assert!(!stale(&mut tx, 1000).await.unwrap().contains(&mine));
        tx.commit().await.unwrap();
    }
}
