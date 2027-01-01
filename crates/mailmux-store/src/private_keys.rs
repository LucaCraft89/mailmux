//! The user's own OpenPGP keys.

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::Serialize;

use crate::{Result, StoreError, Tx};

/// Most keys a user can have: each one is tried on an encrypted message.
pub const MOST: i64 = 20;

#[derive(Debug, Clone, PartialEq, Serialize, sqlx::FromRow)]
pub struct PrivateKey {
    pub fingerprint: String,
    pub addresses: Vec<String>,
    /// The half for others, armoured.
    pub public_key: String,
    /// When the key was made, as it says itself.
    pub made_at: Option<DateTime<Utc>>,
    #[serde(skip)]
    pub key_enc: Vec<u8>,
}

/// All of the user's, the one added last first.
pub async fn list(tx: &mut Tx) -> Result<Vec<PrivateKey>> {
    Ok(sqlx::query_as("SELECT fingerprint, addresses, public_key, made_at, key_enc FROM private_keys ORDER BY created_at DESC, fingerprint")
        .fetch_all(&mut **tx)
        .await?)
}

/// Adds `k`, or puts it in place of an older copy of the same key.
pub async fn keep(tx: &mut Tx, user: UserId, k: &PrivateKey) -> Result<()> {
    let others: i64 = sqlx::query_scalar("SELECT count(*) FROM private_keys WHERE fingerprint <> $1").bind(&k.fingerprint).fetch_one(&mut **tx).await?;
    if others >= MOST {
        return Err(StoreError::Conflict("too many keys".into()));
    }
    sqlx::query(
        "INSERT INTO private_keys (user_id, fingerprint, addresses, public_key, made_at, key_enc) VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (user_id, fingerprint) DO UPDATE
         SET addresses = excluded.addresses, public_key = excluded.public_key, made_at = excluded.made_at, key_enc = excluded.key_enc",
    )
    .bind(user.0)
    .bind(&k.fingerprint)
    .bind(&k.addresses)
    .bind(&k.public_key)
    .bind(k.made_at)
    .bind(&k.key_enc)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn delete(tx: &mut Tx, fingerprint: &str) -> Result<()> {
    let n = sqlx::query("DELETE FROM private_keys WHERE fingerprint = $1").bind(fingerprint).execute(&mut **tx).await?.rows_affected();
    if n == 0 { Err(StoreError::NotFound) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;
    use crate::users::{NewUser, Role};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn nobody_else_sees_them() {
        let store = testutil::store().await;
        let mut ids = Vec::new();
        for _ in 0..2 {
            let email = format!("p{}@example.com", uuid::Uuid::new_v4());
            let u = NewUser { id: UserId::new(), email: &email, display_name: "P", password_hash: None, role: Role::User, wrapped_dek: b"k" };
            ids.push(store.create_user(u).await.unwrap().id);
        }
        let k = |f: &str, e: &[u8]| PrivateKey { fingerprint: f.into(), addresses: vec!["a@x.example".into()], public_key: "p".into(), made_at: None, key_enc: e.to_vec() };
        let mut tx = store.user_tx(ids[0]).await.unwrap();
        keep(&mut tx, ids[0], &k("AA", b"1")).await.unwrap();
        keep(&mut tx, ids[0], &k("AA", b"2")).await.unwrap();
        for i in 1..MOST {
            keep(&mut tx, ids[0], &k(&format!("B{i}"), b"1")).await.unwrap();
        }
        assert!(matches!(keep(&mut tx, ids[0], &k("CC", b"1")).await, Err(StoreError::Conflict(_))));
        keep(&mut tx, ids[0], &k("AA", b"3")).await.unwrap();
        assert_eq!(list(&mut tx).await.unwrap().iter().find(|k| k.fingerprint == "AA").unwrap().key_enc, b"3");
        tx.commit().await.unwrap();
        let mut tx = store.user_tx(ids[1]).await.unwrap();
        assert!(list(&mut tx).await.unwrap().is_empty());
        assert!(matches!(delete(&mut tx, "AA").await, Err(StoreError::NotFound)));
        tx.commit().await.unwrap();
        let mut tx = store.user_tx(ids[0]).await.unwrap();
        delete(&mut tx, "AA").await.unwrap();
        assert_eq!(list(&mut tx).await.unwrap().len() as i64, MOST - 1);
    }
}
