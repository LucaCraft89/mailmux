//! Mail an assistant asks to move to Trash, until the user decides.

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use sqlx::Row;
use uuid::Uuid;

use crate::messages::{row_to_message, MessageRow, MESSAGE_COLS};
use crate::{Result, Tx};

pub struct TrashRequest {
    pub id: Uuid,
    /// The assistant's name.
    pub asked_by: String,
    pub created_at: DateTime<Utc>,
    pub message_ids: Vec<Uuid>,
}

pub async fn create(tx: &mut Tx, user: UserId, agent: Uuid, message_ids: &[Uuid]) -> Result<Uuid> {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO trash_requests (id, user_id, agent_id, message_ids) VALUES ($1, $2, $3, $4)")
        .bind(id)
        .bind(user.0)
        .bind(agent)
        .bind(message_ids)
        .execute(&mut **tx)
        .await?;
    Ok(id)
}

/// Oldest first.
pub async fn list(tx: &mut Tx) -> Result<Vec<TrashRequest>> {
    let rows = sqlx::query("SELECT r.*, a.name FROM trash_requests r JOIN agents a ON a.id = r.agent_id ORDER BY r.created_at, r.id")
        .fetch_all(&mut **tx)
        .await?;
    let one = |r: &sqlx::postgres::PgRow| TrashRequest {
        id: r.get("id"),
        asked_by: r.get("name"),
        created_at: r.get("created_at"),
        message_ids: r.get("message_ids"),
    };
    Ok(rows.iter().map(one).collect())
}

/// Takes a request out: each is decided once. Its messages, or None if it is
/// gone.
pub async fn take(tx: &mut Tx, id: Uuid) -> Result<Option<Vec<Uuid>>> {
    Ok(sqlx::query_scalar("DELETE FROM trash_requests WHERE id = $1 RETURNING message_ids").bind(id).fetch_optional(&mut **tx).await?)
}

/// Those of the messages that still exist outside Trash, newest first.
pub async fn left(tx: &mut Tx, ids: &[Uuid]) -> Result<Vec<MessageRow>> {
    let rows = sqlx::query(&format!(
        "SELECT {MESSAGE_COLS} FROM messages m WHERE m.id = ANY($1) AND NOT EXISTS (
           SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id WHERE mm.message_id = m.id AND mb.role = 'trash')
         ORDER BY m.date DESC NULLS LAST, m.id"
    ))
    .bind(ids)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.iter().map(row_to_message).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::{NewUser, Role};
    use crate::{agents, testutil};

    #[tokio::test]
    #[ignore = "needs MAILMUX_TEST_DATABASE_URL"]
    async fn decided_once_by_its_user_and_gone_with_the_assistant() {
        let store = testutil::store().await;
        let mut users = vec![];
        for _ in 0..2 {
            let email = format!("q{}@example.com", Uuid::new_v4());
            let new = NewUser { id: UserId::new(), email: &email, display_name: "T", password_hash: None, role: Role::User, wrapped_dek: b"k" };
            users.push(store.create_user(new).await.unwrap().id);
        }
        let mut tx = store.user_tx(users[0]).await.unwrap();
        let a = agents::create(&mut tx, users[0], "Claude", Uuid::new_v4().as_bytes(), Default::default()).await.unwrap();
        let msgs = [Uuid::new_v4()];
        let first = create(&mut tx, users[0], a.id, &msgs).await.unwrap();
        create(&mut tx, users[0], a.id, &msgs).await.unwrap();
        tx.commit().await.unwrap();

        let mut other = store.user_tx(users[1]).await.unwrap();
        assert!(list(&mut other).await.unwrap().is_empty());
        assert!(take(&mut other, first).await.unwrap().is_none());
        other.commit().await.unwrap();

        let mut tx = store.user_tx(users[0]).await.unwrap();
        let l = list(&mut tx).await.unwrap();
        assert_eq!((l.len(), l[0].id, l[0].asked_by.as_str()), (2, first, "Claude"));
        assert_eq!(take(&mut tx, first).await.unwrap().as_deref(), Some(&msgs[..]));
        assert!(take(&mut tx, first).await.unwrap().is_none());
        assert!(left(&mut tx, &msgs).await.unwrap().is_empty());
        tx.commit().await.unwrap();
        store.remove_agents(users[0]).await.unwrap();
        let mut tx = store.user_tx(users[0]).await.unwrap();
        assert!(list(&mut tx).await.unwrap().is_empty());
    }
}
