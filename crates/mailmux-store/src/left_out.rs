//! Messages that the mail server lists but cannot hand over.

use mailmux_core::{AccountId, RemoteMessageRef, UserId};
use sqlx::types::Json;

use crate::{Result, Tx};

/// Asking failed once more; gives how often it has. Waits longer each time
/// from the third on, six hours at most.
pub async fn failed(tx: &mut Tx, user: UserId, account: AccountId, m: &RemoteMessageRef) -> Result<i32> {
    Ok(sqlx::query_scalar(
        "INSERT INTO left_out AS l (account_id, user_id, remote_id, message) VALUES ($1, $2, $3, $4)
         ON CONFLICT (account_id, remote_id) DO UPDATE SET message = excluded.message, tries = l.tries + 1,
            next_try = now() + least(interval '6 hours', interval '5 minutes' * 2 ^ least(l.tries, 10))
         RETURNING tries",
    )
    .bind(account.0)
    .bind(user.0)
    .bind(&m.remote_id)
    .bind(Json(m))
    .fetch_one(&mut **tx)
    .await?)
}

/// It came, or is gone.
pub async fn settled(tx: &mut Tx, account: AccountId, remote_id: &str) -> Result<()> {
    sqlx::query("DELETE FROM left_out WHERE account_id = $1 AND remote_id = $2")
        .bind(account.0)
        .bind(remote_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// How many each account goes without for now.
pub async fn counts(tx: &mut Tx) -> Result<Vec<(uuid::Uuid, i64)>> {
    Ok(sqlx::query_as("SELECT account_id, count(*) FROM left_out WHERE tries >= 3 GROUP BY account_id").fetch_all(&mut **tx).await?)
}

/// Those to ask for again now.
pub async fn due(tx: &mut Tx, account: AccountId) -> Result<Vec<RemoteMessageRef>> {
    let l: Vec<Json<RemoteMessageRef>> =
        sqlx::query_scalar("SELECT message FROM left_out WHERE account_id = $1 AND next_try <= now() ORDER BY next_try LIMIT 20")
            .bind(account.0)
            .fetch_all(&mut **tx)
            .await?;
    Ok(l.into_iter().map(|m| m.0).collect())
}
