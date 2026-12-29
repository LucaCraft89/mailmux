//! Which new messages notifications went out for, and what an app needs to
//! show them. The pushes themselves say nothing but how many there are.

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::Serialize;
use uuid::Uuid;

use crate::{Result, Tx};

/// Keeps `ids` for their notification; `loud` of them do not wait for the
/// end of quiet hours.
pub async fn add(tx: &mut Tx, user: UserId, ids: &[Uuid], loud: &[Uuid]) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO mail_notices (message_id, user_id, loud) SELECT id, $1, id = ANY($3) FROM messages WHERE id = ANY($2)
         ON CONFLICT DO NOTHING",
    )
    .bind(user.0)
    .bind(ids)
    .bind(loud)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The notifications go out now: all that wait, or only the loud ones. Gives
/// the date of the newest of these messages.
pub async fn show(tx: &mut Tx, loud_only: bool) -> Result<Option<DateTime<Utc>>> {
    sqlx::query("DELETE FROM mail_notices WHERE shown_at < now() - interval '7 days'").execute(&mut **tx).await?;
    Ok(sqlx::query_scalar(
        "WITH now_shown AS (UPDATE mail_notices SET shown_at = now() WHERE shown_at IS NULL AND (loud OR NOT $1) RETURNING message_id)
         SELECT max(m.date) FROM messages m JOIN now_shown n ON n.message_id = m.id",
    )
    .bind(loud_only)
    .fetch_one(&mut **tx)
    .await?)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Notice {
    pub message_id: Uuid,
    pub thread_id: Uuid,
    pub account_id: Uuid,
    /// What the account goes by.
    pub account: String,
    pub from_addr: String,
    pub from_name: String,
    /// The sender passed DMARC: a brand logo may be shown.
    pub sender_verified: bool,
    /// Suspicious, or to be careful with.
    pub risky: bool,
    pub subject: String,
    pub snippet: String,
    pub date: Option<DateTime<Utc>>,
    /// Its first attached picture (not those in the text), as a part number.
    pub picture: Option<i32>,
}

/// What notifications are for, one per conversation, newest first: only what
/// is still unread and where it was.
pub async fn list(tx: &mut Tx, limit: i64) -> Result<Vec<Notice>> {
    Ok(sqlx::query_as(
        "SELECT * FROM (
             SELECT DISTINCT ON (m.thread_id) m.id AS message_id, m.thread_id, m.account_id,
                 coalesce(nullif(a.display_name, ''), a.email) AS account, m.from_addr, m.from_name,
                 m.sender_verified, coalesce(mm_trust_rank(m.trust) < 2, false) AS risky, m.subject, m.snippet, m.date,
                 (SELECT (f->>'part')::int FROM jsonb_array_elements(m.files) WITH ORDINALITY AS x(f, n)
                  WHERE f->>'kind' = 'image' ORDER BY n LIMIT 1) AS picture
             FROM mail_notices k JOIN messages m ON m.id = k.message_id JOIN threads t ON t.id = m.thread_id
                 JOIN accounts a ON a.id = m.account_id
             WHERE k.shown_at IS NOT NULL AND NOT m.is_seen
               AND (t.snoozed_until IS NULL OR t.snoozed_until <= now())
               AND NOT EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                               WHERE mm.message_id = m.id AND mb.role IN ('spam', 'trash'))
               AND (k.loud OR EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                                      WHERE mm.message_id = m.id AND mb.role = 'inbox'))
             ORDER BY m.thread_id, m.date DESC NULLS LAST) x
         ORDER BY date DESC NULLS LAST LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?)
}
