//! Mail rules (`rules`): a search query plus actions, run on new incoming
//! mail. Matching and acting live in the server; this is storage.

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, Tx};

/// What a rule does to a matching message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuleAction {
    /// Skip the inbox.
    Archive,
    MarkRead,
    Star,
    /// Add a label, or move to a folder (whatever the mailbox is).
    Label { mailbox_id: Uuid },
    /// Add a Mailmux label (kept on the server; any account).
    AddLabel { label_id: Uuid },
    /// Show in another inbox tab: a built-in one or the id of an own one.
    Tab { tab: String },
    Trash,
    Spam,
    /// Ring the phone, even if it skips the inbox or another rule says not to.
    Notify,
    /// Do not ring the phone.
    Silent,
    /// Tell another server. Only for mail that arrives.
    Webhook { url: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Rule {
    pub id: Uuid,
    pub name: String,
    pub enabled: bool,
    pub query: String,
    pub account_id: Option<Uuid>,
    /// Only mail from or to this address of the account.
    pub address: Option<String>,
    pub actions: Vec<RuleAction>,
    pub hits: i64,
    pub last_hit_at: Option<DateTime<Utc>>,
    /// Why its last webhook call failed, if it did.
    pub webhook_error: Option<String>,
}

/// The editable part of a rule.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RuleInput {
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    pub query: String,
    #[serde(default)]
    pub account_id: Option<Uuid>,
    #[serde(default)]
    pub address: Option<String>,
    pub actions: Vec<RuleAction>,
}

fn yes() -> bool {
    true
}

const SELECT: &str = "SELECT id, name, enabled, query, account_id, address, actions, hits, last_hit_at, webhook_error FROM rules";

fn row(r: &sqlx::postgres::PgRow) -> Rule {
    let actions: serde_json::Value = r.get("actions");
    Rule {
        id: r.get("id"),
        name: r.get("name"),
        enabled: r.get("enabled"),
        query: r.get("query"),
        account_id: r.get("account_id"),
        address: r.get("address"),
        // Unknown action types (from a newer server) are dropped, not fatal.
        actions: actions
            .as_array()
            .map(|a| a.iter().filter_map(|v| serde_json::from_value(v.clone()).ok()).collect())
            .unwrap_or_default(),
        hits: r.get("hits"),
        last_hit_at: r.get("last_hit_at"),
        webhook_error: r.get("webhook_error"),
    }
}

/// All rules, in the order they run.
pub async fn list(tx: &mut Tx) -> Result<Vec<Rule>> {
    let rows = sqlx::query(&format!("{SELECT} ORDER BY position, created_at")).fetch_all(&mut **tx).await?;
    Ok(rows.iter().map(row).collect())
}

pub async fn get(tx: &mut Tx, id: Uuid) -> Result<Option<Rule>> {
    let r = sqlx::query(&format!("{SELECT} WHERE id = $1")).bind(id).fetch_optional(&mut **tx).await?;
    Ok(r.as_ref().map(row))
}

pub async fn create(tx: &mut Tx, user: UserId, input: &RuleInput) -> Result<Rule> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO rules (id, user_id, name, enabled, query, account_id, address, actions, position)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, (SELECT coalesce(max(position) + 1, 0) FROM rules))",
    )
    .bind(id)
    .bind(user.0)
    .bind(&input.name)
    .bind(input.enabled)
    .bind(&input.query)
    .bind(input.account_id)
    .bind(&input.address)
    .bind(serde_json::to_value(&input.actions).unwrap_or_default())
    .execute(&mut **tx)
    .await?;
    Ok(get(tx, id).await?.expect("just inserted"))
}

pub async fn update(tx: &mut Tx, id: Uuid, input: &RuleInput) -> Result<Option<Rule>> {
    let n = sqlx::query(
        "UPDATE rules SET name = $2, enabled = $3, query = $4, account_id = $5, address = $6, actions = $7,
             webhook_error = CASE WHEN actions = $7 THEN webhook_error END WHERE id = $1",
    )
    .bind(id)
    .bind(&input.name)
    .bind(input.enabled)
    .bind(&input.query)
    .bind(input.account_id)
    .bind(&input.address)
    .bind(serde_json::to_value(&input.actions).unwrap_or_default())
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if n == 0 {
        return Ok(None);
    }
    get(tx, id).await
}

pub async fn delete(tx: &mut Tx, id: Uuid) -> Result<bool> {
    Ok(sqlx::query("DELETE FROM rules WHERE id = $1").bind(id).execute(&mut **tx).await?.rows_affected() > 0)
}

/// Set the running order: `ids` first, in that order; others keep theirs after.
pub async fn reorder(tx: &mut Tx, ids: &[Uuid]) -> Result<()> {
    sqlx::query(
        "UPDATE rules r SET position = s.pos
         FROM (SELECT id, (row_number() OVER (
                   ORDER BY coalesce(array_position($1::uuid[], id), 1000000 + position), created_at))::int AS pos
               FROM rules) s
         WHERE r.id = s.id",
    )
    .bind(ids)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Which of `ids` match a search filter from mailmux-search, whose
/// placeholders start at `$2` (`$1` is `ids`).
pub async fn matching(
    tx: &mut Tx,
    where_sql: &str,
    bind: impl FnOnce(
        sqlx::query::QueryScalar<'_, sqlx::Postgres, Uuid, sqlx::postgres::PgArguments>,
    ) -> sqlx::query::QueryScalar<'_, sqlx::Postgres, Uuid, sqlx::postgres::PgArguments>,
    ids: &[Uuid],
) -> Result<Vec<Uuid>> {
    let sql = format!("SELECT m.id FROM messages m WHERE m.id = ANY($1) AND ({where_sql})");
    let q = sqlx::query_scalar::<_, Uuid>(&sql).bind(ids);
    Ok(bind(q).fetch_all(&mut **tx).await?)
}

/// Count `n` more matches for a rule.
pub async fn record_hits(tx: &mut Tx, id: Uuid, n: i64) -> Result<()> {
    sqlx::query("UPDATE rules SET hits = hits + $2, last_hit_at = now() WHERE id = $1")
        .bind(id)
        .bind(n)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
