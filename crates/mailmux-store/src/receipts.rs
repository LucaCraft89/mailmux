//! Read receipts: those that came for the user's own mail, and what the user
//! answered to others who asked for one.

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::Serialize;

use crate::{Result, Tx};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct ReadBy {
    pub reader: String,
    pub read_at: DateTime<Utc>,
}

/// Most readers kept for one message.
const MOST: i64 = 500;

/// The first receipt of a reader counts. Whether the message is the user's
/// is not checked here: its sent copy may still be on its way.
pub async fn add(tx: &mut Tx, user: UserId, message_id: &str, reader: &str, at: DateTime<Utc>) -> Result<()> {
    sqlx::query(
        "INSERT INTO read_receipts (user_id, message_id_hdr, reader, read_at)
         SELECT $1, $2, $3, $4 WHERE (SELECT count(*) FROM read_receipts WHERE user_id = $1 AND message_id_hdr = $2) < $5
         ON CONFLICT DO NOTHING",
    )
    .bind(user.0)
    .bind(message_id)
    .bind(reader)
    .bind(at)
    .bind(MOST)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn readers(tx: &mut Tx, message_id: &str) -> Result<Vec<ReadBy>> {
    Ok(sqlx::query_as("SELECT reader, read_at FROM read_receipts WHERE message_id_hdr = $1 ORDER BY read_at, reader")
        .bind(message_id)
        .fetch_all(&mut **tx)
        .await?)
}

pub async fn is_answered(tx: &mut Tx, message_id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM receipt_answers WHERE message_id_hdr = $1)")
        .bind(message_id)
        .fetch_one(&mut **tx)
        .await?)
}

/// False when it was answered before.
pub async fn answer(tx: &mut Tx, user: UserId, message_id: &str, sent: bool) -> Result<bool> {
    let done = sqlx::query("INSERT INTO receipt_answers (user_id, message_id_hdr, sent) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
        .bind(user.0)
        .bind(message_id)
        .bind(sent)
        .execute(&mut **tx)
        .await?;
    Ok(done.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::{NewUser, Role};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn first_receipt_and_first_answer_count() {
        let store = crate::testutil::store().await;
        let mut ids = Vec::new();
        for _ in 0..2 {
            let email = format!("r{}@x.example", uuid::Uuid::now_v7());
            let new = NewUser { id: UserId::new(), email: &email, display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
            ids.push(store.create_user(new).await.unwrap().id);
        }
        let mut tx = store.user_tx(ids[0]).await.unwrap();
        let at = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        add(&mut tx, ids[0], "1@x", "a@y.example", at).await.unwrap();
        add(&mut tx, ids[0], "1@x", "a@y.example", at + chrono::TimeDelta::days(1)).await.unwrap();
        assert_eq!(readers(&mut tx, "1@x").await.unwrap(), [ReadBy { reader: "a@y.example".into(), read_at: at }]);
        assert!(readers(&mut tx, "2@x").await.unwrap().is_empty());
        assert!(!is_answered(&mut tx, "3@y").await.unwrap());
        assert!(answer(&mut tx, ids[0], "3@y", false).await.unwrap());
        assert!(!answer(&mut tx, ids[0], "3@y", true).await.unwrap());
        assert!(is_answered(&mut tx, "3@y").await.unwrap());
        tx.commit().await.unwrap();
        let mut tx = store.user_tx(ids[1]).await.unwrap();
        assert!(readers(&mut tx, "1@x").await.unwrap().is_empty());
        assert!(!is_answered(&mut tx, "3@y").await.unwrap());
    }
}
