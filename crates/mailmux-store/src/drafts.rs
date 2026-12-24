//! Drafts kept by Mailmux. The store only sees encrypted content.

use chrono::{DateTime, Utc};
use mailmux_core::{AccountId, UserId};
use sqlx::Row;
use uuid::Uuid;

use crate::messages::record_change;
use crate::{Result, StoreError, Tx};

#[derive(Debug, Clone)]
pub struct DraftRow {
    pub id: Uuid,
    pub account_id: Option<AccountId>,
    pub content_enc: Vec<u8>,
    pub revision: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const COLS: &str = "id, account_id, content_enc, revision, created_at, updated_at";

fn row(r: &sqlx::postgres::PgRow) -> DraftRow {
    DraftRow {
        id: r.get("id"),
        account_id: r.get::<Option<Uuid>, _>("account_id").map(AccountId),
        content_enc: r.get("content_enc"),
        revision: r.get("revision"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
    }
}

/// Create a draft with a caller-chosen id (it is part of the encryption AAD).
/// `uploads` are the composer uploads the draft refers to (kept from garbage collection);
/// `asked`: an assistant asks to send it. Saving over it ends that.
pub async fn create(
    tx: &mut Tx,
    user: UserId,
    id: Uuid,
    account: Option<AccountId>,
    content_enc: &[u8],
    uploads: &[Uuid],
    asked: bool,
) -> Result<DraftRow> {
    let r = sqlx::query(&format!(
        "INSERT INTO drafts (id, user_id, account_id, content_enc, upload_ids, asked) VALUES ($1, $2, $3, $4, $5, NULLIF($6, false)) RETURNING {COLS}"
    ))
    .bind(id)
    .bind(user.0)
    .bind(account.map(|a| a.0))
    .bind(content_enc)
    .bind(uploads)
    .bind(asked)
    .fetch_one(&mut **tx)
    .await?;
    record_change(tx, user, "draft", id, "upsert").await?;
    Ok(row(&r))
}

/// Save over a draft if it is still at `expected_revision`; otherwise
/// [`StoreError::Conflict`] (another device saved it meanwhile).
pub async fn update(
    tx: &mut Tx,
    user: UserId,
    id: Uuid,
    expected_revision: i64,
    account: Option<AccountId>,
    content_enc: &[u8],
    uploads: &[Uuid],
) -> Result<DraftRow> {
    let r = sqlx::query(&format!(
        "UPDATE drafts SET content_enc = $3, account_id = $4, upload_ids = $5, asked = NULL, revision = revision + 1, updated_at = now()
         WHERE id = $1 AND revision = $2 RETURNING {COLS}"
    ))
    .bind(id)
    .bind(expected_revision)
    .bind(content_enc)
    .bind(account.map(|a| a.0))
    .bind(uploads)
    .fetch_optional(&mut **tx)
    .await?;
    match r {
        Some(r) => {
            record_change(tx, user, "draft", id, "upsert").await?;
            Ok(row(&r))
        }
        None => {
            let exists: Option<i64> = sqlx::query_scalar("SELECT revision FROM drafts WHERE id = $1").bind(id).fetch_optional(&mut **tx).await?;
            match exists {
                Some(rev) => Err(StoreError::Conflict(format!("draft is at revision {rev}"))),
                None => Err(StoreError::NotFound),
            }
        }
    }
}

pub async fn get(tx: &mut Tx, id: Uuid) -> Result<DraftRow> {
    let r = sqlx::query(&format!("SELECT {COLS} FROM drafts WHERE id = $1"))
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(StoreError::NotFound)?;
    Ok(row(&r))
}

/// Newest first; with `asked` only those an assistant asks to send.
pub async fn list(tx: &mut Tx, asked: bool, limit: i64) -> Result<Vec<DraftRow>> {
    let rows = sqlx::query(&format!("SELECT {COLS} FROM drafts WHERE asked OR NOT $2 ORDER BY updated_at DESC LIMIT $1"))
        .bind(limit.clamp(1, 500))
        .bind(asked)
        .fetch_all(&mut **tx)
        .await?;
    Ok(rows.iter().map(row).collect())
}

pub async fn delete(tx: &mut Tx, user: UserId, id: Uuid) -> Result<bool> {
    let n = sqlx::query("DELETE FROM drafts WHERE id = $1").bind(id).execute(&mut **tx).await?.rows_affected();
    if n > 0 {
        record_change(tx, user, "draft", id, "delete").await?;
    }
    Ok(n > 0)
}
