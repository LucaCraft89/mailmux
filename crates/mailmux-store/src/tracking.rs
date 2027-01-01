//! Whether mail the user sent was opened, as far as the picture in it tells.

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::Serialize;
use uuid::Uuid;

use crate::messages::record_change;
use crate::{Result, Tx};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Opens {
    pub sent_at: DateTime<Utc>,
    /// First and latest time it was opened, and how often.
    pub opened_at: Option<DateTime<Utc>>,
    pub last_opened_at: Option<DateTime<Utc>>,
    pub opened_by: Option<String>,
    pub opens: i32,
    /// First time a program loaded the picture on its own.
    pub auto_at: Option<DateTime<Utc>>,
    pub auto_by: Option<String>,
}

/// Loads closer together than this are one opening.
const SAME_OPENING: &str = "10 minutes";

pub async fn add(tx: &mut Tx, user: UserId, token: &str, message_id: &str) -> Result<()> {
    sqlx::query("INSERT INTO sent_tracking (token, user_id, message_id_hdr) VALUES ($1, $2, $3)")
        .bind(token)
        .bind(user.0)
        .bind(message_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The message was not sent after all.
pub async fn remove(tx: &mut Tx, token: &str) -> Result<()> {
    sqlx::query("DELETE FROM sent_tracking WHERE token = $1").bind(token).execute(&mut **tx).await?;
    Ok(())
}

/// Whose message the picture is in, and when it was sent. Needs
/// [`crate::Store::system_tx`]: nobody is signed in who loads it.
pub async fn find(tx: &mut Tx, token: &str) -> Result<Option<(UserId, DateTime<Utc>)>> {
    let row: Option<(Uuid, DateTime<Utc>)> =
        sqlx::query_as("SELECT user_id, sent_at FROM sent_tracking WHERE token = $1").bind(token).fetch_optional(&mut **tx).await?;
    Ok(row.map(|(user, at)| (UserId(user), at)))
}

/// Notes that the picture was loaded. True when that is news: the first
/// opening, or the first load without one.
pub async fn loaded(tx: &mut Tx, user: UserId, token: &str, auto: bool, by: &str) -> Result<bool> {
    let sql = if auto {
        "UPDATE sent_tracking SET auto_at = now(), auto_by = $2 WHERE token = $1 AND auto_at IS NULL RETURNING message_id_hdr, opened_at IS NULL".to_string()
    } else {
        format!(
            "UPDATE sent_tracking SET opens = opens + 1, last_opened_at = now(), opened_at = coalesce(opened_at, now()), opened_by = coalesce(opened_by, $2)
             WHERE token = $1 AND (last_opened_at IS NULL OR last_opened_at < now() - interval '{SAME_OPENING}') RETURNING message_id_hdr, opens = 1"
        )
    };
    let row: Option<(String, bool)> = sqlx::query_as(&sql).bind(token).bind(by).fetch_optional(&mut **tx).await?;
    let Some((message_id, news)) = row else { return Ok(false) };
    let message: Option<Uuid> = sqlx::query_scalar("SELECT id FROM messages WHERE user_id = $1 AND message_id_hdr = $2")
        .bind(user.0)
        .bind(message_id)
        .fetch_optional(&mut **tx)
        .await?;
    if let Some(id) = message {
        record_change(tx, user, "message", id, "upsert").await?;
    }
    Ok(news)
}

/// None when the message was sent without a picture.
pub async fn of(tx: &mut Tx, message_id: &str) -> Result<Option<Opens>> {
    Ok(sqlx::query_as(
        "SELECT sent_at, opened_at, last_opened_at, opened_by, opens, auto_at, auto_by FROM sent_tracking WHERE message_id_hdr = $1 LIMIT 1",
    )
    .bind(message_id)
    .fetch_optional(&mut **tx)
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::{NewUser, Role};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn openings_are_counted_apart_from_programs() {
        let store = crate::testutil::store().await;
        let mut ids = Vec::new();
        for _ in 0..2 {
            let email = format!("o{}@x.example", Uuid::now_v7());
            let new = NewUser { id: UserId::new(), email: &email, display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
            ids.push(store.create_user(new).await.unwrap().id);
        }
        let token = Uuid::now_v7().simple().to_string();
        let mut tx = store.user_tx(ids[0]).await.unwrap();
        add(&mut tx, ids[0], &token, "1@x").await.unwrap();
        assert!(of(&mut tx, "2@x").await.unwrap().is_none());
        tx.commit().await.unwrap();

        let mut tx = store.system_tx().await.unwrap();
        assert_eq!(find(&mut tx, &token).await.unwrap().unwrap().0, ids[0]);
        assert!(find(&mut tx, "no").await.unwrap().is_none());
        assert!(loaded(&mut tx, ids[0], &token, true, "apple").await.unwrap());
        assert!(!loaded(&mut tx, ids[0], &token, true, "scanner").await.unwrap());
        assert!(loaded(&mut tx, ids[0], &token, false, "gmail").await.unwrap());
        // Right after: the same opening.
        assert!(!loaded(&mut tx, ids[0], &token, false, "other").await.unwrap());
        sqlx::query("UPDATE sent_tracking SET last_opened_at = now() - interval '1 hour' WHERE token = $1").bind(&token).execute(&mut *tx).await.unwrap();
        assert!(!loaded(&mut tx, ids[0], &token, false, "other").await.unwrap());
        tx.commit().await.unwrap();

        let mut tx = store.user_tx(ids[0]).await.unwrap();
        let o = of(&mut tx, "1@x").await.unwrap().unwrap();
        assert_eq!((o.opens, o.opened_by.as_deref(), o.auto_by.as_deref()), (2, Some("gmail"), Some("apple")));
        remove(&mut tx, &token).await.unwrap();
        assert!(of(&mut tx, "1@x").await.unwrap().is_none());
        drop(tx);
        let mut tx = store.user_tx(ids[1]).await.unwrap();
        assert!(of(&mut tx, "1@x").await.unwrap().is_none());
    }
}
