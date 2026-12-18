use mailmux_core::UserId;
use sqlx::Row;

use crate::{Result, Store};

#[derive(Debug, Clone)]
pub struct Setting {
    pub value: serde_json::Value,
    pub secret_enc: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct OAuthState {
    pub user_id: UserId,
    pub provider: String,
    pub pkce_verifier: String,
    pub redirect_after: Option<String>,
}

impl Store {
    pub async fn get_setting(&self, key: &str) -> Result<Option<Setting>> {
        let row = sqlx::query("SELECT value, secret_enc FROM settings WHERE key = $1")
            .bind(key)
            .fetch_optional(self.pool())
            .await?;
        Ok(row.map(|r| Setting { value: r.get("value"), secret_enc: r.get("secret_enc") }))
    }

    pub async fn put_setting(&self, key: &str, value: &serde_json::Value, secret_enc: Option<&[u8]>) -> Result<()> {
        sqlx::query(
            "INSERT INTO settings (key, value, secret_enc) VALUES ($1,$2,$3)
             ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, secret_enc = EXCLUDED.secret_enc, updated_at = now()",
        )
        .bind(key)
        .bind(value)
        .bind(secret_enc)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// Insert only if absent; returns the stored value (used for the system data key).
    pub async fn put_setting_if_absent(&self, key: &str, secret_enc: &[u8]) -> Result<Vec<u8>> {
        sqlx::query("INSERT INTO settings (key, secret_enc) VALUES ($1,$2) ON CONFLICT (key) DO NOTHING")
            .bind(key)
            .bind(secret_enc)
            .execute(self.pool())
            .await?;
        let v: Option<Vec<u8>> = sqlx::query_scalar("SELECT secret_enc FROM settings WHERE key = $1")
            .bind(key)
            .fetch_one(self.pool())
            .await?;
        Ok(v.unwrap_or_default())
    }

    pub async fn create_oauth_state(&self, state: &str, s: &OAuthState) -> Result<()> {
        sqlx::query("DELETE FROM oauth_states WHERE created_at < now() - interval '30 minutes'")
            .execute(self.pool())
            .await?;
        sqlx::query(
            "INSERT INTO oauth_states (state, user_id, provider, pkce_verifier, redirect_after) VALUES ($1,$2,$3,$4,$5)",
        )
        .bind(state)
        .bind(s.user_id.0)
        .bind(&s.provider)
        .bind(&s.pkce_verifier)
        .bind(&s.redirect_after)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// Consume a state (single use, valid for 30 minutes).
    pub async fn take_oauth_state(&self, state: &str) -> Result<Option<OAuthState>> {
        let row = sqlx::query(
            "DELETE FROM oauth_states WHERE state = $1 AND created_at > now() - interval '30 minutes' RETURNING *",
        )
        .bind(state)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.map(|r| OAuthState {
            user_id: UserId(r.get("user_id")),
            provider: r.get("provider"),
            pkce_verifier: r.get("pkce_verifier"),
            redirect_after: r.get("redirect_after"),
        }))
    }
}
