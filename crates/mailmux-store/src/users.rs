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

    pub async fn set_totp(&self, id: UserId, secret_enc: Option<&[u8]>) -> Result<()> {
        sqlx::query("UPDATE users SET totp_secret_enc = $2 WHERE id = $1")
            .bind(id.0)
            .bind(secret_enc)
            .execute(self.pool())
            .await?;
        Ok(())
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
}
