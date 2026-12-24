//! Accounts at an identity provider that users sign in with.

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::Serialize;
use sqlx::Row;

use crate::{Result, Store, StoreError};

#[derive(Debug, Clone, Serialize)]
pub struct SsoLink {
    #[serde(skip)]
    pub issuer: String,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
}

impl Store {
    pub async fn sso_link(&self, user: UserId) -> Result<Option<SsoLink>> {
        let row = sqlx::query("SELECT * FROM sso_links WHERE user_id = $1").bind(user.0).fetch_optional(self.pool()).await?;
        Ok(row.map(|r| SsoLink {
            issuer: r.get("issuer"),
            name: r.get("name"),
            created_at: r.get("created_at"),
            last_used_at: r.get("last_used_at"),
        }))
    }

    /// Replaces the user's earlier link. Conflict when another user has
    /// this one.
    pub async fn set_sso_link(&self, user: UserId, issuer: &str, subject: &str, name: &str) -> Result<()> {
        let taken = |e: sqlx::Error| match &e {
            sqlx::Error::Database(d) if d.is_unique_violation() => StoreError::Conflict("sso_taken".into()),
            _ => e.into(),
        };
        sqlx::query(
            "INSERT INTO sso_links (user_id, issuer, subject, name) VALUES ($1,$2,$3,$4)
             ON CONFLICT (user_id) DO UPDATE SET issuer = EXCLUDED.issuer, subject = EXCLUDED.subject,
                 name = EXCLUDED.name, created_at = now(), last_used_at = NULL",
        )
        .bind(user.0)
        .bind(issuer)
        .bind(subject)
        .bind(name)
        .execute(self.pool())
        .await
        .map_err(taken)?;
        Ok(())
    }

    pub async fn delete_sso_link(&self, user: UserId) -> Result<bool> {
        let r = sqlx::query("DELETE FROM sso_links WHERE user_id = $1").bind(user.0).execute(self.pool()).await?;
        Ok(r.rows_affected() > 0)
    }

    /// The enabled user who signs in with this account; records the login.
    pub async fn sso_login(&self, issuer: &str, subject: &str) -> Result<Option<UserId>> {
        let row = sqlx::query(
            "UPDATE sso_links l SET last_used_at = now() FROM users u
             WHERE l.issuer = $1 AND l.subject = $2 AND u.id = l.user_id AND NOT u.disabled RETURNING l.user_id",
        )
        .bind(issuer)
        .bind(subject)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.map(|r| UserId(r.get("user_id"))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::{NewUser, Role};
    use uuid::Uuid;

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn a_link_belongs_to_one_user() {
        let store = crate::testutil::store().await;
        let mut users = Vec::new();
        for _ in 0..2 {
            let email = format!("sso{}@example.com", Uuid::new_v4());
            let new = NewUser { id: UserId::new(), email: &email, display_name: "S", password_hash: None, role: Role::User, wrapped_dek: b"k" };
            users.push(store.create_user(new).await.unwrap().id);
        }
        let (a, b) = (users[0], users[1]);
        let sub = Uuid::new_v4().to_string();
        let (iss, other) = ("https://id.example.com", "https://evil.example.com");
        store.set_sso_link(a, iss, &sub, "a@id").await.unwrap();
        assert!(matches!(store.set_sso_link(b, iss, &sub, "b@id").await, Err(StoreError::Conflict(_))));
        assert_eq!(store.sso_login(iss, &sub).await.unwrap(), Some(a));
        assert_eq!(store.sso_login(other, &sub).await.unwrap(), None);
        assert!(store.sso_link(a).await.unwrap().unwrap().last_used_at.is_some());
        // Linking another account replaces the first.
        store.set_sso_link(a, iss, &format!("{sub}2"), "a2@id").await.unwrap();
        assert_eq!(store.sso_login(iss, &sub).await.unwrap(), None);
        sqlx::query("UPDATE users SET disabled = true WHERE id = $1").bind(a.0).execute(store.pool()).await.unwrap();
        assert_eq!(store.sso_login(iss, &format!("{sub}2")).await.unwrap(), None);
        assert!(store.delete_sso_link(a).await.unwrap() && !store.delete_sso_link(a).await.unwrap());
    }
}
