//! Delayed and scheduled sends (`outbox`).

use chrono::{DateTime, Utc};
use mailmux_core::{AccountId, UserId};
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, Tx};

#[derive(Debug, Clone)]
pub struct OutboxRow {
    pub id: Uuid,
    pub user_id: UserId,
    pub account_id: AccountId,
    pub content_enc: Vec<u8>,
    pub send_at: DateTime<Utc>,
    pub status: String,
    pub attempts: i32,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
}

fn row(r: &sqlx::postgres::PgRow) -> OutboxRow {
    OutboxRow {
        id: r.get("id"),
        user_id: UserId(r.get("user_id")),
        account_id: AccountId(r.get("account_id")),
        content_enc: r.get("content_enc"),
        send_at: r.get("send_at"),
        status: r.get("status"),
        attempts: r.get("attempts"),
        last_error: r.get("last_error"),
        created_at: r.get("created_at"),
    }
}

/// `uploads` are the composer uploads the message attaches (kept from garbage collection).
pub async fn insert(tx: &mut Tx, id: Uuid, user: UserId, account: AccountId, content_enc: &[u8], send_at: DateTime<Utc>, uploads: &[Uuid]) -> Result<()> {
    sqlx::query("INSERT INTO outbox (id, user_id, account_id, content_enc, send_at, upload_ids) VALUES ($1, $2, $3, $4, $5, $6)")
        .bind(id)
        .bind(user.0)
        .bind(account.0)
        .bind(content_enc)
        .bind(send_at)
        .bind(uploads)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Notes that the client's message `client` became `id`. False when it was
/// already handed in.
pub async fn note_sent(tx: &mut Tx, user: UserId, client: Uuid, id: Uuid) -> Result<bool> {
    let n = sqlx::query("INSERT INTO send_keys (user_id, client_id, outbox_id) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
        .bind(user.0)
        .bind(client)
        .bind(id)
        .execute(&mut **tx)
        .await?
        .rows_affected();
    Ok(n == 1)
}

/// The outbox id one of these client messages got, if any was handed in.
pub async fn sent_as(tx: &mut Tx, clients: &[Uuid]) -> Result<Option<Uuid>> {
    Ok(sqlx::query_scalar("SELECT outbox_id FROM send_keys WHERE client_id = ANY($1) LIMIT 1").bind(clients).fetch_optional(&mut **tx).await?)
}

/// The user's outbox, soonest first.
pub async fn list(tx: &mut Tx) -> Result<Vec<OutboxRow>> {
    let rows = sqlx::query("SELECT * FROM outbox ORDER BY send_at, id").fetch_all(&mut **tx).await?;
    Ok(rows.iter().map(row).collect())
}

/// Takes a message back out (undo, or edit before it goes). `None` when it
/// does not exist or is being sent right now.
pub async fn take(tx: &mut Tx, id: Uuid) -> Result<Option<OutboxRow>> {
    let r = sqlx::query("DELETE FROM outbox WHERE id = $1 AND status <> 'sending' RETURNING *")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(r.as_ref().map(row))
}

/// Whether a row exists at all (to tell "already sending" from "unknown").
pub async fn exists(tx: &mut Tx, id: Uuid) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM outbox WHERE id = $1)").bind(id).fetch_one(&mut **tx).await?)
}

/// Send now: a pending or failed message becomes due immediately.
pub async fn send_now(tx: &mut Tx, id: Uuid) -> Result<bool> {
    let n = sqlx::query(
        "UPDATE outbox SET status = 'pending', send_at = now(), last_error = NULL
         WHERE id = $1 AND status <> 'sending'",
    )
    .bind(id)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    Ok(n == 1)
}

/// Claims up to `limit` due messages of any user (system transaction).
/// One message of an account at a time, and none of the `busy` accounts.
pub async fn claim_due(tx: &mut Tx, limit: i64, busy: &[Uuid]) -> Result<Vec<OutboxRow>> {
    let rows = sqlx::query(
        "UPDATE outbox SET status = 'sending', attempts = attempts + 1
         WHERE id IN (SELECT o.id FROM outbox o WHERE o.status = 'pending' AND o.send_at <= now() AND NOT o.account_id = ANY($2)
                        AND NOT EXISTS (SELECT 1 FROM outbox e WHERE e.account_id = o.account_id AND e.status = 'pending'
                                        AND (e.send_at, e.id) < (o.send_at, o.id))
                      ORDER BY o.send_at LIMIT $1 FOR UPDATE SKIP LOCKED)
         RETURNING *",
    )
    .bind(limit)
    .bind(busy)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.iter().map(row).collect())
}

pub async fn delete(tx: &mut Tx, id: Uuid) -> Result<()> {
    sqlx::query("DELETE FROM outbox WHERE id = $1").bind(id).execute(&mut **tx).await?;
    Ok(())
}

/// A failed attempt: try again at `retry_at`, or give up (`None`).
pub async fn failed(tx: &mut Tx, id: Uuid, error: &str, retry_at: Option<DateTime<Utc>>) -> Result<()> {
    sqlx::query(
        "UPDATE outbox SET status = CASE WHEN $3::timestamptz IS NULL THEN 'failed' ELSE 'pending' END,
                           send_at = coalesce($3, send_at), last_error = $2
         WHERE id = $1",
    )
    .bind(id)
    .bind(error)
    .bind(retry_at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub const LATE: &str = "the server was not running when it was due";

/// Messages more than `grace` overdue (the server was off, or an old backup
/// was restored) are not sent unasked: they may no longer be true, or have
/// gone out already. Marks them failed; returns whose they are.
pub async fn hold_late(tx: &mut Tx, grace: chrono::Duration) -> Result<Vec<(UserId, Uuid)>> {
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "UPDATE outbox SET status = 'failed', last_error = $1 WHERE status = 'pending' AND send_at < $2 RETURNING user_id, id",
    )
    .bind(LATE)
    .bind(Utc::now() - grace)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.into_iter().map(|(u, id)| (UserId(u), id)).collect())
}

pub const INTERRUPTED: &str = "interrupted while sending: check Sent before retrying";

/// After a restart, messages caught mid-send may or may not have gone out:
/// mark them failed so the user checks Sent before retrying, rather than
/// risk sending twice. Returns the affected users and messages.
pub async fn recover_interrupted(tx: &mut Tx) -> Result<Vec<(UserId, Uuid)>> {
    let rows: Vec<(Uuid, Uuid)> =
        sqlx::query_as("UPDATE outbox SET status = 'failed', last_error = $1 WHERE status = 'sending' RETURNING user_id, id")
            .bind(INTERRUPTED)
            .fetch_all(&mut **tx)
            .await?;
    Ok(rows.into_iter().map(|(u, id)| (UserId(u), id)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts;
    use crate::users::{NewUser, Role};
    use mailmux_core::ProviderKind;

    #[tokio::test]
    #[ignore]
    async fn lifecycle() {
        let store = crate::testutil::store().await;
        let email = format!("o{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "U", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "me@example.com", "Me", b"cfg").await.unwrap();
        let (due, later, undo) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        insert(&mut tx, due, u.id, acc.id, b"a", Utc::now() - chrono::Duration::seconds(1), &[]).await.unwrap();
        insert(&mut tx, later, u.id, acc.id, b"b", Utc::now() + chrono::Duration::hours(1), &[]).await.unwrap();
        insert(&mut tx, undo, u.id, acc.id, b"c", Utc::now() + chrono::Duration::seconds(10), &[]).await.unwrap();
        tx.commit().await.unwrap();

        // Undo before it is due.
        let mut tx = store.user_tx(u.id).await.unwrap();
        assert_eq!(take(&mut tx, undo).await.unwrap().unwrap().content_enc, b"c");
        tx.commit().await.unwrap();

        // The sender claims only what is due (other users' rows may be due too).
        let mut sys = store.system_tx().await.unwrap();
        let claimed: Vec<Uuid> = claim_due(&mut sys, 100, &[]).await.unwrap().into_iter().map(|r| r.id).collect();
        sys.commit().await.unwrap();
        assert!(claimed.contains(&due) && !claimed.contains(&later));

        // Being sent: cannot be taken back or re-queued.
        let mut tx = store.user_tx(u.id).await.unwrap();
        assert!(take(&mut tx, due).await.unwrap().is_none());
        assert!(exists(&mut tx, due).await.unwrap());
        assert!(!send_now(&mut tx, due).await.unwrap());
        failed(&mut tx, due, "smtp down", None).await.unwrap();
        let rows = list(&mut tx).await.unwrap();
        let f = rows.iter().find(|r| r.id == due).unwrap();
        assert_eq!((f.status.as_str(), f.attempts, f.last_error.as_deref()), ("failed", 1, Some("smtp down")));
        assert!(send_now(&mut tx, due).await.unwrap());
        assert!(send_now(&mut tx, later).await.unwrap());

        // The same message handed in twice.
        let client = Uuid::new_v4();
        assert_eq!(sent_as(&mut tx, &[client]).await.unwrap(), None);
        assert!(note_sent(&mut tx, u.id, client, due).await.unwrap());
        assert!(!note_sent(&mut tx, u.id, client, later).await.unwrap());
        assert_eq!(sent_as(&mut tx, &[Uuid::new_v4(), client]).await.unwrap(), Some(due));
        tx.commit().await.unwrap();

        let mut sys = store.system_tx().await.unwrap();
        // One after the other: both are of the same account.
        assert!(!claim_due(&mut sys, 100, &[acc.id.0]).await.unwrap().iter().any(|r| r.user_id == u.id));
        for _ in 0..2 {
            assert_eq!(claim_due(&mut sys, 100, &[]).await.unwrap().iter().filter(|r| r.user_id == u.id).count(), 1);
        }
        assert!(recover_interrupted(&mut sys).await.unwrap().iter().any(|(who, _)| *who == u.id));
        sys.commit().await.unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        assert!(list(&mut tx).await.unwrap().iter().all(|r| r.status == "failed"));

        // Overdue: a little is sent, a lot is held until the user says so.
        let (little, lot) = (Uuid::new_v4(), Uuid::new_v4());
        insert(&mut tx, little, u.id, acc.id, b"d", Utc::now() - chrono::Duration::minutes(50), &[]).await.unwrap();
        insert(&mut tx, lot, u.id, acc.id, b"e", Utc::now() - chrono::Duration::minutes(70), &[]).await.unwrap();
        tx.commit().await.unwrap();
        let mut sys = store.system_tx().await.unwrap();
        let held = hold_late(&mut sys, chrono::Duration::hours(1)).await.unwrap();
        assert!(held.contains(&(u.id, lot)) && !held.iter().any(|(_, id)| *id == little));
        sys.commit().await.unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        assert!(send_now(&mut tx, lot).await.unwrap());
        tx.commit().await.unwrap();
        let mut sys = store.system_tx().await.unwrap();
        assert!(!hold_late(&mut sys, chrono::Duration::hours(1)).await.unwrap().iter().any(|(who, _)| *who == u.id));
    }
}
