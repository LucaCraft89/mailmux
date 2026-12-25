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
