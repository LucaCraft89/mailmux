//! Durable queue of provider actions, one FIFO per account.

use mailmux_core::{AccountId, RemoteAction, UserId};
use sqlx::Row;
use sqlx::types::Json;

use crate::{Result, Tx};

#[derive(Debug, Clone)]
pub struct PendingAction {
    pub id: i64,
    pub action: RemoteAction,
    pub attempts: i32,
}

/// Queues `action`; call inside the transaction that made the local change.
pub async fn enqueue(tx: &mut Tx, user: UserId, account: AccountId, action: &RemoteAction) -> Result<i64> {
    let id = sqlx::query_scalar("INSERT INTO pending_actions (user_id, account_id, action) VALUES ($1, $2, $3) RETURNING id")
        .bind(user.0)
        .bind(account.0)
        .bind(Json(action))
        .fetch_one(&mut **tx)
        .await?;
    Ok(id)
}

/// Oldest action of `account`, if any. Rows that no longer parse (an action
/// kind from a newer version) are dropped with a warning. Those of the
/// messages in `not` have to wait.
pub async fn next(tx: &mut Tx, account: AccountId, not: &[String]) -> Result<Option<PendingAction>> {
    loop {
        let Some(r) = sqlx::query("SELECT id, action, attempts FROM pending_actions WHERE account_id = $1 AND action->>'remote_id' <> ALL($2) ORDER BY id LIMIT 1")
            .bind(account.0)
            .bind(not)
            .fetch_optional(&mut **tx)
            .await?
        else {
            return Ok(None);
        };
        let id: i64 = r.get("id");
        match serde_json::from_value::<RemoteAction>(r.get("action")) {
            Ok(action) => return Ok(Some(PendingAction { id, action, attempts: r.get("attempts") })),
            Err(e) => {
                tracing::warn!(id, error = %e, "dropping unreadable pending action");
                done(tx, id).await?;
            }
        }
    }
}

/// Up to `limit` actions queued right behind `id`, in order.
pub async fn following(tx: &mut Tx, account: AccountId, id: i64, limit: i64, not: &[String]) -> Result<Vec<PendingAction>> {
    let rows = sqlx::query("SELECT id, action, attempts FROM pending_actions WHERE account_id = $1 AND id > $2 AND action->>'remote_id' <> ALL($4) ORDER BY id LIMIT $3")
        .bind(account.0)
        .bind(id)
        .bind(limit)
        .bind(not)
        .fetch_all(&mut **tx)
        .await?;
    // Stops at one that cannot be read: `next` deals with it.
    Ok(rows
        .iter()
        .map_while(|r| {
            let action = serde_json::from_value(r.get("action")).ok()?;
            Some(PendingAction { id: r.get("id"), action, attempts: r.get("attempts") })
        })
        .collect())
}

pub async fn all_done(tx: &mut Tx, ids: &[i64]) -> Result<()> {
    sqlx::query("DELETE FROM pending_actions WHERE id = ANY($1)").bind(ids).execute(&mut **tx).await?;
    Ok(())
}

pub async fn done(tx: &mut Tx, id: i64) -> Result<()> {
    sqlx::query("DELETE FROM pending_actions WHERE id = $1").bind(id).execute(&mut **tx).await?;
    Ok(())
}

/// Records a failed attempt; returns the attempt count so far.
pub async fn failed(tx: &mut Tx, id: i64, error: &str) -> Result<i32> {
    let n = sqlx::query_scalar("UPDATE pending_actions SET attempts = attempts + 1, last_error = $2 WHERE id = $1 RETURNING attempts")
        .bind(id)
        .bind(error)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(n.unwrap_or(0))
}

pub async fn count(tx: &mut Tx, account: AccountId) -> Result<i64> {
    let n = sqlx::query_scalar("SELECT count(*) FROM pending_actions WHERE account_id = $1").bind(account.0).fetch_one(&mut **tx).await?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts;
    use crate::users::{NewUser, Role};
    use mailmux_core::{Flags, ProviderKind};

    #[tokio::test]
    #[ignore]
    async fn fifo_per_account_and_rls() {
        let store = crate::testutil::store().await;
        let mk = |email: String| NewUser { id: UserId::new(), email: Box::leak(email.into_boxed_str()), display_name: "U", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(mk(format!("a{}@example.com", uuid::Uuid::new_v4()))).await.unwrap();
        let o = store.create_user(mk(format!("b{}@example.com", uuid::Uuid::new_v4()))).await.unwrap();

        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "me@example.com", "Me", b"cfg").await.unwrap();
        let a1 = RemoteAction::SetFlags { remote_id: "INBOX\u{1F}1\u{1F}1".into(), flags: Flags { seen: true, ..Default::default() } };
        let a2 = RemoteAction::Delete { remote_id: "INBOX\u{1F}1\u{1F}2".into() };
        enqueue(&mut tx, u.id, acc.id, &a1).await.unwrap();
        enqueue(&mut tx, u.id, acc.id, &a2).await.unwrap();
        tx.commit().await.unwrap();

        // Another user sees nothing.
        let mut tx = store.user_tx(o.id).await.unwrap();
        assert!(next(&mut tx, acc.id, &[]).await.unwrap().is_none());
        drop(tx);

        let mut tx = store.user_tx(u.id).await.unwrap();
        let first = next(&mut tx, acc.id, &[]).await.unwrap().unwrap();
        assert_eq!(first.action, a1);
        assert_eq!(failed(&mut tx, first.id, "timeout").await.unwrap(), 1);
        assert_eq!(next(&mut tx, acc.id, &[]).await.unwrap().unwrap().attempts, 1);
        done(&mut tx, first.id).await.unwrap();
        assert_eq!(next(&mut tx, acc.id, &[]).await.unwrap().unwrap().action, a2);
        assert_eq!(count(&mut tx, acc.id).await.unwrap(), 1);

        let head = next(&mut tx, acc.id, &[]).await.unwrap().unwrap().id;
        enqueue(&mut tx, u.id, acc.id, &a1).await.unwrap();
        enqueue(&mut tx, u.id, acc.id, &a2).await.unwrap();
        let rest = following(&mut tx, acc.id, head, 10, &[]).await.unwrap();
        assert_eq!(rest.iter().map(|p| p.action.clone()).collect::<Vec<_>>(), [a1, a2]);
        assert_eq!(following(&mut tx, acc.id, head, 1, &[]).await.unwrap().len(), 1);
        // A message that has to wait does not hold up the others.
        let wait = [rest[1].action.remote_id().to_string()];
        assert_eq!(next(&mut tx, acc.id, &wait).await.unwrap().unwrap().id, rest[0].id);
        assert_eq!(following(&mut tx, acc.id, head, 10, &wait).await.unwrap().len(), 1);
        all_done(&mut tx, &[head, rest[0].id]).await.unwrap();
        assert_eq!(next(&mut tx, acc.id, &[]).await.unwrap().unwrap().id, rest[1].id);
    }
}
