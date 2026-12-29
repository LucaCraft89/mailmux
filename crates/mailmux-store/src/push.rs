//! Push subscriptions (Web Push and UnifiedPush endpoints).

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::Serialize;
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, StoreError, Tx};

#[derive(Debug, Clone, Serialize)]
pub struct PushSubscription {
    pub id: Uuid,
    #[serde(skip)]
    pub user_id: UserId,
    pub kind: String,
    /// Not returned to clients: the endpoint is a capability URL.
    #[serde(skip)]
    pub endpoint: String,
    #[serde(skip)]
    pub p256dh: String,
    #[serde(skip)]
    pub auth: String,
    pub device_name: String,
    pub created_at: DateTime<Utc>,
    pub last_success_at: Option<DateTime<Utc>>,
    pub failures: i32,
}

pub struct NewSubscription<'a> {
    pub kind: &'a str,
    pub endpoint: &'a str,
    pub p256dh: &'a str,
    pub auth: &'a str,
    pub device_name: &'a str,
    pub session: Uuid,
}

const COLS: &str = "id, user_id, kind, endpoint, p256dh, auth, device_name, created_at, last_success_at, failures";

fn row(r: &sqlx::postgres::PgRow) -> PushSubscription {
    PushSubscription {
        id: r.get("id"),
        user_id: UserId(r.get("user_id")),
        kind: r.get("kind"),
        endpoint: r.get("endpoint"),
        p256dh: r.get("p256dh"),
        auth: r.get("auth"),
        device_name: r.get("device_name"),
        created_at: r.get("created_at"),
        last_success_at: r.get("last_success_at"),
        failures: r.get("failures"),
    }
}

/// Register (or refresh, if the endpoint is known) a subscription.
pub async fn upsert(tx: &mut Tx, user: UserId, s: &NewSubscription<'_>) -> Result<PushSubscription> {
    let r = sqlx::query(&format!(
        "INSERT INTO push_subscriptions (id, user_id, kind, endpoint, p256dh, auth, device_name, session_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (user_id, endpoint) DO UPDATE
           SET kind = EXCLUDED.kind, p256dh = EXCLUDED.p256dh, auth = EXCLUDED.auth,
               device_name = EXCLUDED.device_name, session_id = EXCLUDED.session_id, failures = 0
         RETURNING {COLS}"
    ))
    .bind(Uuid::now_v7())
    .bind(user.0)
    .bind(s.kind)
    .bind(s.endpoint)
    .bind(s.p256dh)
    .bind(s.auth)
    .bind(s.device_name)
    .bind(s.session)
    .fetch_one(&mut **tx)
    .await?;
    Ok(row(&r))
}

pub async fn list(tx: &mut Tx) -> Result<Vec<PushSubscription>> {
    let rows = sqlx::query(&format!("SELECT {COLS} FROM push_subscriptions ORDER BY created_at"))
        .fetch_all(&mut **tx)
        .await?;
    Ok(rows.iter().map(row).collect())
}

pub async fn get(tx: &mut Tx, id: Uuid) -> Result<PushSubscription> {
    let r = sqlx::query(&format!("SELECT {COLS} FROM push_subscriptions WHERE id = $1"))
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(StoreError::NotFound)?;
    Ok(row(&r))
}

pub async fn delete(tx: &mut Tx, id: Uuid) -> Result<bool> {
    Ok(sqlx::query("DELETE FROM push_subscriptions WHERE id = $1").bind(id).execute(&mut **tx).await?.rows_affected() > 0)
}

/// Remove by endpoint: a client unsubscribing does not know our id.
pub async fn delete_endpoint(tx: &mut Tx, endpoint: &str) -> Result<bool> {
    Ok(sqlx::query("DELETE FROM push_subscriptions WHERE endpoint = $1")
        .bind(endpoint)
        .execute(&mut **tx)
        .await?
        .rows_affected()
        > 0)
}

/// Record a delivery result; a subscription that keeps failing is dropped.
pub async fn record_result(tx: &mut Tx, id: Uuid, ok: bool, max_failures: i32) -> Result<()> {
    if ok {
        sqlx::query("UPDATE push_subscriptions SET last_success_at = now(), failures = 0 WHERE id = $1")
            .bind(id)
            .execute(&mut **tx)
            .await?;
    } else {
        sqlx::query("DELETE FROM push_subscriptions WHERE id = $1 AND failures + 1 >= $2").bind(id).bind(max_failures).execute(&mut **tx).await?;
        sqlx::query("UPDATE push_subscriptions SET failures = failures + 1 WHERE id = $1").bind(id).execute(&mut **tx).await?;
    }
    Ok(())
}

/// The kind of a phone that keeps a connection of its own.
pub const APP: &str = "app";

/// Endpoint of such a phone: there is one for each sign-in.
pub fn app_endpoint(session: Uuid) -> String {
    format!("app:{session}")
}

/// Keep `notice` for a phone with its own connection, for a day as push
/// services do. False: it is signed out.
pub async fn queue(tx: &mut Tx, sub: Uuid, notice: &serde_json::Value) -> Result<bool> {
    let live = sqlx::query(
        "INSERT INTO push_waiting (user_id, subscription_id, notice)
         SELECT p.user_id, p.id, $2 FROM push_subscriptions p
         JOIN sessions s ON s.id = p.session_id AND NOT s.revoked AND s.expires_at > now()
         WHERE p.id = $1",
    )
    .bind(sub)
    .bind(notice)
    .execute(&mut **tx)
    .await?
    .rows_affected()
        > 0;
    sqlx::query(
        "DELETE FROM push_waiting WHERE subscription_id = $1 AND (created_at < now() - interval '1 day'
           OR id <= (SELECT id FROM push_waiting WHERE subscription_id = $1 ORDER BY id DESC OFFSET 50 LIMIT 1))",
    )
    .bind(sub)
    .execute(&mut **tx)
    .await?;
    Ok(live)
}

/// A notice with its number and when it was queued.
pub type Waiting = (i64, serde_json::Value, DateTime<Utc>);

/// What waits for the phone signed in as `session` after the notice `after`,
/// oldest first. None: it gets none (any more).
pub async fn waiting(tx: &mut Tx, session: Uuid, after: i64) -> Result<Option<Vec<Waiting>>> {
    let sub: Option<Uuid> = sqlx::query_scalar(
        "SELECT p.id FROM push_subscriptions p JOIN sessions s ON s.id = p.session_id AND NOT s.revoked AND s.expires_at > now()
         WHERE p.session_id = $1 AND p.kind = 'app'",
    )
    .bind(session)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(sub) = sub else { return Ok(None) };
    let rows = sqlx::query("SELECT id, notice, created_at FROM push_waiting WHERE subscription_id = $1 AND id > $2 AND created_at > now() - interval '1 day' ORDER BY id")
        .bind(sub)
        .bind(after)
        .fetch_all(&mut **tx)
        .await?;
    Ok(Some(rows.iter().map(|r| (r.get("id"), r.get("notice"), r.get("created_at"))).collect()))
}

/// The phone has everything up to `last`.
pub async fn got(tx: &mut Tx, session: Uuid, last: i64) -> Result<()> {
    sqlx::query("DELETE FROM push_waiting w USING push_subscriptions p WHERE p.id = w.subscription_id AND p.session_id = $1 AND w.id <= $2")
        .bind(session)
        .bind(last)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;
    use serde_json::json;

    use super::*;
    use crate::users::{NewUser, Role};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn notices_wait_for_a_phone_until_it_has_them() {
        let store = crate::testutil::store().await;
        let n = Uuid::new_v4().simple().to_string();
        let new = NewUser { id: UserId::new(), email: &format!("w{n}@example.com"), display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(new).await.unwrap().id;
        let s = store.create_session(u, n.as_bytes(), "phone", Utc::now() + TimeDelta::days(1)).await.unwrap();
        let mut tx = store.user_tx(u).await.unwrap();
        assert!(waiting(&mut tx, s, 0).await.unwrap().is_none());
        let sub = upsert(&mut tx, u, &NewSubscription { kind: APP, endpoint: &app_endpoint(s), p256dh: "", auth: "", device_name: "phone", session: s }).await.unwrap();
        for i in 0..60 {
            assert!(queue(&mut tx, sub.id, &json!({ "type": "new_mail", "count": i })).await.unwrap());
        }
        // Not without end.
        let all = waiting(&mut tx, s, 0).await.unwrap().unwrap();
        assert_eq!((all.len(), &all[0].1["count"], &all[49].1["count"]), (50, &json!(10), &json!(59)));
        assert_eq!(waiting(&mut tx, s, all[47].0).await.unwrap().unwrap().len(), 2);
        got(&mut tx, s, all[48].0).await.unwrap();
        assert_eq!(waiting(&mut tx, s, 0).await.unwrap().unwrap(), [all[49].clone()]);
        sqlx::query("UPDATE push_waiting SET created_at = now() - interval '25 hours'").execute(&mut *tx).await.unwrap();
        assert!(waiting(&mut tx, s, 0).await.unwrap().unwrap().is_empty());
        tx.commit().await.unwrap();

        // Someone else's phone cannot be asked about.
        let other = store.create_user(NewUser { id: UserId::new(), email: &format!("x{n}@example.com"), display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" }).await.unwrap().id;
        let mut tx = store.user_tx(other).await.unwrap();
        assert!(waiting(&mut tx, s, 0).await.unwrap().is_none());
        assert!(!queue(&mut tx, sub.id, &json!({})).await.unwrap());
        drop(tx);

        // Signed in no longer.
        sqlx::query("UPDATE sessions SET expires_at = now() WHERE id = $1").bind(s).execute(store.pool()).await.unwrap();
        let mut tx = store.user_tx(u).await.unwrap();
        assert!(!queue(&mut tx, sub.id, &json!({ "type": "test" })).await.unwrap());
        assert!(waiting(&mut tx, s, 0).await.unwrap().is_none());
    }
}
