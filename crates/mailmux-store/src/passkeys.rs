//! Passkeys users log in with.

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::Serialize;
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, Store, StoreError};

#[derive(Debug, Clone, Serialize)]
pub struct Passkey {
    pub id: Uuid,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    /// The credential as the WebAuthn library stores it.
    #[serde(skip)]
    pub data: serde_json::Value,
}

fn row_to_passkey(r: &sqlx::postgres::PgRow) -> Passkey {
    Passkey {
        id: r.get("id"),
        name: r.get("name"),
        created_at: r.get("created_at"),
        last_used_at: r.get("last_used_at"),
        data: r.get("data"),
    }
}

impl Store {
    pub async fn passkeys(&self, user: UserId) -> Result<Vec<Passkey>> {
        let rows = sqlx::query("SELECT * FROM passkeys WHERE user_id = $1 ORDER BY created_at")
            .bind(user.0)
            .fetch_all(self.pool())
            .await?;
        Ok(rows.iter().map(row_to_passkey).collect())
    }

    /// Conflict when the credential is already registered, to anyone.
    pub async fn add_passkey(&self, user: UserId, credential_id: &[u8], name: &str, data: &serde_json::Value) -> Result<Passkey> {
        let row = sqlx::query(
            "INSERT INTO passkeys (id, user_id, credential_id, name, data) VALUES ($1,$2,$3,$4,$5)
             ON CONFLICT (credential_id) DO NOTHING RETURNING *",
        )
        .bind(Uuid::now_v7())
        .bind(user.0)
        .bind(credential_id)
        .bind(name)
        .bind(data)
        .fetch_optional(self.pool())
        .await?;
        row.as_ref().map(row_to_passkey).ok_or_else(|| StoreError::Conflict("this passkey is already registered".into()))
    }

    pub async fn passkey_by_credential(&self, user: UserId, credential_id: &[u8]) -> Result<Option<Passkey>> {
        let row = sqlx::query("SELECT * FROM passkeys WHERE user_id = $1 AND credential_id = $2")
            .bind(user.0)
            .bind(credential_id)
            .fetch_optional(self.pool())
            .await?;
        Ok(row.as_ref().map(row_to_passkey))
    }

    /// Records a login. False when the passkey was removed meanwhile.
    pub async fn passkey_used(&self, id: Uuid, data: &serde_json::Value) -> Result<bool> {
        let r = sqlx::query("UPDATE passkeys SET data = $2, last_used_at = now() WHERE id = $1")
            .bind(id)
            .bind(data)
            .execute(self.pool())
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn delete_passkey(&self, user: UserId, id: Uuid) -> Result<bool> {
        let r = sqlx::query("DELETE FROM passkeys WHERE id = $1 AND user_id = $2")
            .bind(id)
            .bind(user.0)
            .execute(self.pool())
            .await?;
        Ok(r.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::{NewUser, Role};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn passkeys_belong_to_one_user() {
        let store = crate::testutil::store().await;
        let mut users = Vec::new();
        for _ in 0..2 {
            let email = format!("pk{}@example.com", Uuid::new_v4());
            let new = NewUser { id: UserId::new(), email: &email, display_name: "P", password_hash: None, role: Role::User, wrapped_dek: b"k" };
            users.push(store.create_user(new).await.unwrap().id);
        }
        let (a, b) = (users[0], users[1]);
        let cred = Uuid::new_v4().as_bytes().to_vec();
        let k = store.add_passkey(a, &cred, "Phone", &serde_json::json!({"n": 1})).await.unwrap();
        assert!(matches!(store.add_passkey(b, &cred, "Stolen", &serde_json::json!({})).await, Err(StoreError::Conflict(_))));
        assert!(store.passkey_by_credential(b, &cred).await.unwrap().is_none());
        assert!(!store.delete_passkey(b, k.id).await.unwrap());
        assert!(store.passkey_used(k.id, &serde_json::json!({"n": 2})).await.unwrap());
        let got = store.passkey_by_credential(a, &cred).await.unwrap().unwrap();
        assert!(got.data["n"] == 2 && got.last_used_at.is_some());
        assert!(store.delete_passkey(a, k.id).await.unwrap());
        assert!(store.passkeys(a).await.unwrap().is_empty());
        assert!(!store.passkey_used(k.id, &serde_json::json!({})).await.unwrap());
    }
}
