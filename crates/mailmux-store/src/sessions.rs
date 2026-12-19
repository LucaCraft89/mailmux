use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, Store};

#[derive(Debug, Clone)]
pub struct Session {
    pub id: Uuid,
    pub user_id: UserId,
    pub device_name: String,
    pub created_at: DateTime<Utc>,
    pub last_seen: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

impl Store {
    /// Store a session by the SHA-256 of its bearer token (the token itself is never stored).
    pub async fn create_session(
        &self,
        user: UserId,
        token_hash: &[u8],
        device_name: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<Uuid> {
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO sessions (id, user_id, token_hash, device_name, expires_at) VALUES ($1,$2,$3,$4,$5)")
            .bind(id)
            .bind(user.0)
            .bind(token_hash)
            .bind(device_name)
            .bind(expires_at)
            .execute(self.pool())
            .await?;
        Ok(id)
    }

    /// Resolve a live session and bump `last_seen`.
    pub async fn session_by_token_hash(&self, token_hash: &[u8]) -> Result<Option<Session>> {
        let row = sqlx::query(
            "UPDATE sessions s SET last_seen = now()
             FROM users u
             WHERE s.token_hash = $1 AND NOT s.revoked AND s.expires_at > now()
               AND u.id = s.user_id AND NOT u.disabled
             RETURNING s.*",
        )
        .bind(token_hash)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.map(|r| Session {
            id: r.get("id"),
            user_id: UserId(r.get("user_id")),
            device_name: r.get("device_name"),
            created_at: r.get("created_at"),
            last_seen: r.get("last_seen"),
            expires_at: r.get("expires_at"),
        }))
    }

    pub async fn list_sessions(&self, user: UserId) -> Result<Vec<Session>> {
        let rows = sqlx::query(
            "SELECT * FROM sessions WHERE user_id = $1 AND NOT revoked AND expires_at > now() ORDER BY last_seen DESC",
        )
        .bind(user.0)
        .fetch_all(self.pool())
        .await?;
        Ok(rows
            .iter()
            .map(|r| Session {
                id: r.get("id"),
                user_id: UserId(r.get("user_id")),
                device_name: r.get("device_name"),
                created_at: r.get("created_at"),
                last_seen: r.get("last_seen"),
                expires_at: r.get("expires_at"),
            })
            .collect())
    }

    /// Revoke every session of `user` except `keep`. Returns how many.
    pub async fn revoke_other_sessions(&self, user: UserId, keep: Option<Uuid>) -> Result<u64> {
        let r = sqlx::query("UPDATE sessions SET revoked = true WHERE user_id = $1 AND NOT revoked AND id IS DISTINCT FROM $2")
            .bind(user.0)
            .bind(keep)
            .execute(self.pool())
            .await?;
        Ok(r.rows_affected())
    }

    pub async fn revoke_session(&self, user: UserId, id: Uuid) -> Result<bool> {
        let r = sqlx::query("UPDATE sessions SET revoked = true WHERE id = $1 AND user_id = $2")
            .bind(id)
            .bind(user.0)
            .execute(self.pool())
            .await?;
        Ok(r.rows_affected() > 0)
    }
}
