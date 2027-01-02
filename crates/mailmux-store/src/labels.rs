//! Mailmux's own labels (the overlay): kept on the server, usable on mail of
//! any account. Membership is per message, keyed by Message-ID (see
//! migration 0020); a conversation has a label when any of its messages has.

use chrono::{DateTime, Utc};
use mailmux_core::{ThreadId, UserId};
use serde::Serialize;
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, StoreError, Tx};

#[derive(Debug, Clone, Serialize)]
pub struct Label {
    pub id: Uuid,
    pub name: String,
    pub color: Option<String>,
    pub created_at: DateTime<Utc>,
}

fn row(r: &sqlx::postgres::PgRow) -> Label {
    Label { id: r.get("id"), name: r.get("name"), color: r.get("color"), created_at: r.get("created_at") }
}

fn conflict(e: sqlx::Error) -> StoreError {
    match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => StoreError::Conflict("a label with this name exists".into()),
        _ => e.into(),
    }
}

pub async fn list(tx: &mut Tx) -> Result<Vec<Label>> {
    let rows = sqlx::query("SELECT id, name, color, created_at FROM labels ORDER BY lower(name), id")
        .fetch_all(&mut **tx)
        .await?;
    Ok(rows.iter().map(row).collect())
}

pub async fn create(tx: &mut Tx, user: UserId, name: &str, color: Option<&str>) -> Result<Label> {
    // Checked first: a failed insert would abort the caller's transaction.
    if find_by_name(tx, name).await?.is_some() {
        return Err(StoreError::Conflict("a label with this name exists".into()));
    }
    let r = sqlx::query(
        "INSERT INTO labels (id, user_id, name, color) VALUES ($1, $2, $3, $4)
         RETURNING id, name, color, created_at",
    )
    .bind(Uuid::now_v7())
    .bind(user.0)
    .bind(name)
    .bind(color)
    .fetch_one(&mut **tx)
    .await
    .map_err(conflict)?;
    Ok(row(&r))
}

/// Renames or recolours a label; `None` leaves that field as it is, and
/// `Some(None)` clears the colour.
pub async fn update(tx: &mut Tx, id: Uuid, name: Option<&str>, color: Option<Option<&str>>) -> Result<Label> {
    if let Some(n) = name {
        if find_by_name(tx, n).await?.is_some_and(|l| l.id != id) {
            return Err(StoreError::Conflict("a label with this name exists".into()));
        }
    }
    let before = sqlx::query("SELECT user_id, name FROM labels WHERE id = $1").bind(id).fetch_optional(&mut **tx).await?;
    let r = sqlx::query(
        "UPDATE labels SET name = coalesce($2, name),
                           color = CASE WHEN $3 THEN $4 ELSE color END
         WHERE id = $1 RETURNING id, name, color, created_at",
    )
    .bind(id)
    .bind(name)
    .bind(color.is_some())
    .bind(color.flatten())
    .fetch_optional(&mut **tx)
    .await
    .map_err(conflict)?;
    let now = r.as_ref().map(row).ok_or(StoreError::NotFound)?;
    if let Some(b) = before {
        let names = [(b.get("name"), now.name.clone())];
        crate::saved_queries::renamed(tx, UserId(b.get("user_id")), crate::saved_queries::Named::Label, &names).await?;
    }
    Ok(now)
}

pub async fn delete(tx: &mut Tx, id: Uuid) -> Result<()> {
    let n = sqlx::query("DELETE FROM labels WHERE id = $1").bind(id).execute(&mut **tx).await?.rows_affected();
    if n == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

pub async fn find_by_name(tx: &mut Tx, name: &str) -> Result<Option<Label>> {
    let r = sqlx::query("SELECT id, name, color, created_at FROM labels WHERE lower(name) = lower($1)")
        .bind(name)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(r.as_ref().map(row))
}

/// Puts `label` on every message of these conversations (`add`), or takes
/// it off (`!add`). Returns the conversations that changed.
pub async fn set_on_threads(tx: &mut Tx, user: UserId, label: Uuid, threads: &[ThreadId], add: bool) -> Result<Vec<ThreadId>> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM labels WHERE id = $1)")
        .bind(label)
        .fetch_one(&mut **tx)
        .await?;
    if !exists {
        return Err(StoreError::NotFound);
    }
    let ids: Vec<Uuid> = threads.iter().map(|t| t.0).collect();
    let changed: Vec<Uuid> = if add {
        sqlx::query_scalar(
            "WITH ins AS (
                 INSERT INTO label_members (user_id, label_id, msg_key)
                 SELECT DISTINCT $1::uuid, $2::uuid, mm_msg_key(m.message_id_hdr, m.blob_hash)
                 FROM messages m WHERE m.thread_id = ANY($3)
                 ON CONFLICT DO NOTHING RETURNING msg_key)
             SELECT DISTINCT m.thread_id FROM messages m JOIN ins ON ins.msg_key = mm_msg_key(m.message_id_hdr, m.blob_hash)
             WHERE m.thread_id = ANY($3)",
        )
        .bind(user.0)
        .bind(label)
        .bind(&ids)
        .fetch_all(&mut **tx)
        .await?
    } else {
        sqlx::query_scalar(
            "WITH del AS (
                 DELETE FROM label_members lm USING messages m
                 WHERE lm.label_id = $1 AND m.thread_id = ANY($2)
                   AND lm.msg_key = mm_msg_key(m.message_id_hdr, m.blob_hash)
                 RETURNING lm.msg_key)
             SELECT DISTINCT m.thread_id FROM messages m JOIN del ON del.msg_key = mm_msg_key(m.message_id_hdr, m.blob_hash)
             WHERE m.thread_id = ANY($2)",
        )
        .bind(label)
        .bind(&ids)
        .fetch_all(&mut **tx)
        .await?
    };
    for id in &changed {
        crate::messages::record_change(tx, user, "thread", *id, "update").await?;
    }
    Ok(changed.into_iter().map(ThreadId).collect())
}

/// Puts `label` on these messages (a rule's action). Returns how many
/// were new.
pub async fn add_to_messages(tx: &mut Tx, user: UserId, label: Uuid, messages: &[Uuid]) -> Result<u64> {
    let threads: Vec<Uuid> = sqlx::query_scalar(
        "WITH ins AS (
             INSERT INTO label_members (user_id, label_id, msg_key)
             SELECT DISTINCT $1::uuid, l.id, mm_msg_key(m.message_id_hdr, m.blob_hash)
             FROM messages m JOIN labels l ON l.id = $2
             WHERE m.id = ANY($3)
             ON CONFLICT DO NOTHING RETURNING msg_key)
         SELECT DISTINCT m.thread_id FROM messages m JOIN ins ON ins.msg_key = mm_msg_key(m.message_id_hdr, m.blob_hash)
         WHERE m.id = ANY($3) AND m.thread_id IS NOT NULL",
    )
    .bind(user.0)
    .bind(label)
    .bind(messages)
    .fetch_all(&mut **tx)
    .await?;
    for id in &threads {
        crate::messages::record_change(tx, user, "thread", *id, "update").await?;
    }
    Ok(threads.len() as u64)
}

/// Takes `label` off these messages. Returns how many conversations changed.
pub async fn remove_from_messages(tx: &mut Tx, user: UserId, label: Uuid, messages: &[Uuid]) -> Result<u64> {
    let threads: Vec<Uuid> = sqlx::query_scalar(
        "WITH del AS (
             DELETE FROM label_members lm USING messages m
             WHERE lm.label_id = $1 AND m.id = ANY($2)
               AND lm.msg_key = mm_msg_key(m.message_id_hdr, m.blob_hash)
             RETURNING lm.msg_key)
         SELECT DISTINCT m.thread_id FROM messages m JOIN del ON del.msg_key = mm_msg_key(m.message_id_hdr, m.blob_hash)
         WHERE m.id = ANY($2) AND m.thread_id IS NOT NULL",
    )
    .bind(label)
    .bind(messages)
    .fetch_all(&mut **tx)
    .await?;
    for id in &threads {
        crate::messages::record_change(tx, user, "thread", *id, "update").await?;
    }
    Ok(threads.len() as u64)
}

/// Unread conversations per label (any mailbox, snoozed ones left out).
pub async fn unread_counts(tx: &mut Tx) -> Result<Vec<(Uuid, i64)>> {
    Ok(sqlx::query_as(
        "SELECT lm.label_id, count(DISTINCT m.thread_id)
         FROM label_members lm
         JOIN messages m ON mm_msg_key(m.message_id_hdr, m.blob_hash) = lm.msg_key AND m.user_id = lm.user_id
         JOIN threads t ON t.id = m.thread_id
         WHERE NOT m.is_seen AND (t.snoozed_until IS NULL OR t.snoozed_until <= now())
         GROUP BY lm.label_id",
    )
    .fetch_all(&mut **tx)
    .await?)
}
