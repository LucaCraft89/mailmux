use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::{Result, Store, StoreError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Admin,
    User,
}

impl Role {
    fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::User => "user",
        }
    }
    fn parse(s: &str) -> Role {
        if s == "admin" { Role::Admin } else { Role::User }
    }
}

#[derive(Debug, Clone)]
pub struct User {
    pub id: UserId,
    pub email: String,
    pub display_name: String,
    pub password_hash: Option<String>,
    pub totp_secret_enc: Option<Vec<u8>>,
    /// Recovery codes not yet used (hashes only).
    pub recovery_codes_left: usize,
    pub role: Role,
    pub wrapped_dek: Vec<u8>,
    pub disabled: bool,
    pub created_at: DateTime<Utc>,
}

pub struct NewUser<'a> {
    /// Chosen by the caller so the data key can be wrapped with the id as context.
    pub id: UserId,
    pub email: &'a str,
    pub display_name: &'a str,
    pub password_hash: Option<&'a str>,
    pub role: Role,
    pub wrapped_dek: &'a [u8],
}

fn row_to_user(r: &sqlx::postgres::PgRow) -> User {
    User {
        id: UserId(r.get("id")),
        email: r.get("email"),
        display_name: r.get("display_name"),
        password_hash: r.get("password_hash"),
        totp_secret_enc: r.get("totp_secret_enc"),
        recovery_codes_left: r.get::<Vec<Vec<u8>>, _>("recovery_codes").len(),
        role: Role::parse(r.get::<&str, _>("role")),
        wrapped_dek: r.get("wrapped_dek"),
        disabled: r.get("disabled"),
        created_at: r.get("created_at"),
    }
}

impl Store {
    pub async fn create_user(&self, u: NewUser<'_>) -> Result<User> {
        let id = u.id;
        let row = sqlx::query(
            "INSERT INTO users (id, email, display_name, password_hash, role, wrapped_dek)
             VALUES ($1, lower($2), $3, $4, $5, $6) RETURNING *",
        )
        .bind(id.0)
        .bind(u.email)
        .bind(u.display_name)
        .bind(u.password_hash)
        .bind(u.role.as_str())
        .bind(u.wrapped_dek)
        .fetch_one(self.pool())
        .await
        .map_err(|e| match &e {
            sqlx::Error::Database(d) if d.is_unique_violation() => StoreError::Conflict("email already registered".into()),
            _ => e.into(),
        })?;
        Ok(row_to_user(&row))
    }

    pub async fn user_count(&self) -> Result<i64> {
        Ok(sqlx::query_scalar("SELECT count(*) FROM users").fetch_one(self.pool()).await?)
    }

    pub async fn user_by_email(&self, email: &str) -> Result<Option<User>> {
        let row = sqlx::query("SELECT * FROM users WHERE email = lower($1)")
            .bind(email)
            .fetch_optional(self.pool())
            .await?;
        Ok(row.as_ref().map(row_to_user))
    }

    pub async fn user_by_id(&self, id: UserId) -> Result<User> {
        let row = sqlx::query("SELECT * FROM users WHERE id = $1").bind(id.0).fetch_optional(self.pool()).await?;
        row.as_ref().map(row_to_user).ok_or(StoreError::NotFound)
    }

    pub async fn list_users(&self) -> Result<Vec<User>> {
        let rows = sqlx::query("SELECT * FROM users ORDER BY created_at").fetch_all(self.pool()).await?;
        Ok(rows.iter().map(row_to_user).collect())
    }

    /// Turn TOTP on: store the encrypted secret, the step of the code that
    /// confirmed it (so that code cannot be replayed at login) and the
    /// recovery code hashes. Fails with Conflict if TOTP is already on.
    pub async fn enable_totp(&self, id: UserId, secret_enc: &[u8], step: i64, recovery_hashes: &[Vec<u8>]) -> Result<()> {
        let r = sqlx::query(
            "UPDATE users SET totp_secret_enc = $2, totp_last_step = $3, recovery_codes = $4
             WHERE id = $1 AND totp_secret_enc IS NULL",
        )
        .bind(id.0)
        .bind(secret_enc)
        .bind(step)
        .bind(recovery_hashes)
        .execute(self.pool())
        .await?;
        if r.rows_affected() == 0 {
            return Err(StoreError::Conflict("two-factor login is already on".into()));
        }
        Ok(())
    }

    /// Turn TOTP off and drop the recovery codes.
    pub async fn disable_totp(&self, id: UserId) -> Result<bool> {
        let r = sqlx::query(
            "UPDATE users SET totp_secret_enc = NULL, totp_last_step = NULL, recovery_codes = '{}'
             WHERE id = $1 AND totp_secret_enc IS NOT NULL",
        )
        .bind(id.0)
        .execute(self.pool())
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Record a TOTP step as used. Returns false if this step or a later one
    /// was already used (a replayed code). Atomic, so two concurrent logins
    /// with the same code cannot both pass.
    pub async fn claim_totp_step(&self, id: UserId, step: i64) -> Result<bool> {
        let r = sqlx::query(
            "UPDATE users SET totp_last_step = $2
             WHERE id = $1 AND totp_secret_enc IS NOT NULL AND (totp_last_step IS NULL OR totp_last_step < $2)",
        )
        .bind(id.0)
        .bind(step)
        .execute(self.pool())
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Consume a recovery code by hash. Returns false if it is not (or no
    /// longer) one of the user's codes. Atomic: each code works once.
    pub async fn consume_recovery_code(&self, id: UserId, hash: &[u8]) -> Result<bool> {
        let r = sqlx::query(
            "UPDATE users SET recovery_codes = array_remove(recovery_codes, $2)
             WHERE id = $1 AND totp_secret_enc IS NOT NULL AND $2 = ANY(recovery_codes)",
        )
        .bind(id.0)
        .bind(hash)
        .execute(self.pool())
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Replace the recovery codes (TOTP must be on).
    pub async fn replace_recovery_codes(&self, id: UserId, hashes: &[Vec<u8>]) -> Result<bool> {
        let r = sqlx::query("UPDATE users SET recovery_codes = $2 WHERE id = $1 AND totp_secret_enc IS NOT NULL")
            .bind(id.0)
            .bind(hashes)
            .execute(self.pool())
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn set_password_hash(&self, id: UserId, hash: &str) -> Result<()> {
        sqlx::query("UPDATE users SET password_hash = $2 WHERE id = $1")
            .bind(id.0)
            .bind(hash)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    pub async fn set_user_disabled(&self, id: UserId, disabled: bool) -> Result<()> {
        sqlx::query("UPDATE users SET disabled = $2 WHERE id = $1")
            .bind(id.0)
            .bind(disabled)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// Deletes a user with everything in the database that is theirs; their
    /// files are the blob store's. A large mailbox takes a while.
    pub async fn delete_user(&self, id: UserId) -> Result<bool> {
        let mut tx = self.user_tx(id).await?;
        let gone = sqlx::query("DELETE FROM users WHERE id = $1").bind(id.0).execute(&mut *tx).await?.rows_affected();
        tx.commit().await?;
        Ok(gone > 0)
    }
}
