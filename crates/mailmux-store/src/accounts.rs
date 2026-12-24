use chrono::{DateTime, Utc};
use mailmux_core::{AccountId, MailboxId, ProviderKind, RemoteMailbox, SyncCursor, UserId};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::{Result, StoreError, Tx};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountStatus {
    Active,
    NeedsReauth,
    Degraded,
    Disabled,
}

impl AccountStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            AccountStatus::Active => "active",
            AccountStatus::NeedsReauth => "needs_reauth",
            AccountStatus::Degraded => "degraded",
            AccountStatus::Disabled => "disabled",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "needs_reauth" => Self::NeedsReauth,
            "degraded" => Self::Degraded,
            "disabled" => Self::Disabled,
            _ => Self::Active,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Account {
    pub id: AccountId,
    pub user_id: UserId,
    pub provider: ProviderKind,
    pub email: String,
    pub display_name: String,
    #[serde(skip)]
    pub config_enc: Vec<u8>,
    pub status: AccountStatus,
    pub status_detail: Option<String>,
    #[serde(skip)]
    pub sync_cursor: Option<SyncCursor>,
    pub import_done: bool,
    pub import_progress: serde_json::Value,
    pub last_sync_at: Option<DateTime<Utc>>,
    pub color: Option<String>,
    /// New mail goes through the filter in `spam.rs`.
    pub spam_filter: bool,
}

fn row_to_account(r: &sqlx::postgres::PgRow) -> Account {
    let provider: String = r.get("provider");
    Account {
        id: AccountId(r.get("id")),
        user_id: UserId(r.get("user_id")),
        provider: serde_json::from_value(serde_json::Value::String(provider)).unwrap_or(ProviderKind::Imap),
        email: r.get("email"),
        display_name: r.get("display_name"),
        config_enc: r.get("config_enc"),
        status: AccountStatus::parse(r.get::<&str, _>("status")),
        status_detail: r.get("status_detail"),
        sync_cursor: r.get::<Option<serde_json::Value>, _>("sync_cursor").map(SyncCursor),
        import_done: r.get("import_done"),
        import_progress: r.get("import_progress"),
        last_sync_at: r.get("last_sync_at"),
        color: r.get("color"),
        spam_filter: r.get("spam_filter"),
    }
}

fn provider_str(p: ProviderKind) -> String {
    match serde_json::to_value(p) {
        Ok(serde_json::Value::String(s)) => s,
        _ => "imap".into(),
    }
}

pub async fn create_account(
    tx: &mut Tx,
    user: UserId,
    provider: ProviderKind,
    email: &str,
    display_name: &str,
    config_enc: &[u8],
) -> Result<Account> {
    let row = sqlx::query(
        "INSERT INTO accounts (id, user_id, provider, email, display_name, config_enc)
         VALUES ($1,$2,$3,$4,$5,$6) RETURNING *",
    )
    .bind(AccountId::new().0)
    .bind(user.0)
    .bind(provider_str(provider))
    .bind(email)
    .bind(display_name)
    .bind(config_enc)
    .fetch_one(&mut **tx)
    .await?;
    Ok(row_to_account(&row))
}

pub async fn list_accounts(tx: &mut Tx) -> Result<Vec<Account>> {
    let rows = sqlx::query("SELECT * FROM accounts ORDER BY created_at").fetch_all(&mut **tx).await?;
    Ok(rows.iter().map(row_to_account).collect())
}

pub async fn get_account(tx: &mut Tx, id: AccountId) -> Result<Account> {
    let row = sqlx::query("SELECT * FROM accounts WHERE id = $1").bind(id.0).fetch_optional(&mut **tx).await?;
    row.as_ref().map(row_to_account).ok_or(StoreError::NotFound)
}

pub async fn delete_account(tx: &mut Tx, id: AccountId) -> Result<bool> {
    let r = sqlx::query("DELETE FROM accounts WHERE id = $1").bind(id.0).execute(&mut **tx).await?;
    Ok(r.rows_affected() > 0)
}

pub async fn update_account_config(tx: &mut Tx, id: AccountId, config_enc: &[u8]) -> Result<()> {
    sqlx::query("UPDATE accounts SET config_enc = $2 WHERE id = $1")
        .bind(id.0)
        .bind(config_enc)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub async fn set_status(tx: &mut Tx, id: AccountId, status: AccountStatus, detail: Option<&str>) -> Result<()> {
    sqlx::query("UPDATE accounts SET status = $2, status_detail = $3 WHERE id = $1")
        .bind(id.0)
        .bind(status.as_str())
        .bind(detail)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub async fn save_cursor(tx: &mut Tx, id: AccountId, cursor: &SyncCursor) -> Result<()> {
    sqlx::query("UPDATE accounts SET sync_cursor = $2, last_sync_at = now() WHERE id = $1")
        .bind(id.0)
        .bind(&cursor.0)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub async fn set_import_progress(tx: &mut Tx, id: AccountId, progress: serde_json::Value, done: bool) -> Result<()> {
    sqlx::query("UPDATE accounts SET import_progress = $2, import_done = import_done OR $3 WHERE id = $1")
        .bind(id.0)
        .bind(progress)
        .bind(done)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Accounts the sync scheduler should run. Requires a system transaction.
pub async fn syncable_accounts(tx: &mut Tx) -> Result<Vec<Account>> {
    let rows = sqlx::query(
        "SELECT a.* FROM accounts a JOIN users u ON u.id = a.user_id
         WHERE a.status IN ('active', 'degraded') AND NOT u.disabled",
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.iter().map(row_to_account).collect())
}

#[derive(Debug, Clone, Serialize)]
pub struct Mailbox {
    pub id: MailboxId,
    pub account_id: AccountId,
    pub remote_id: String,
    pub name: String,
    pub role: String,
    pub selectable: bool,
}

/// Replace the account's mailbox list with what the provider reports.
pub async fn sync_mailboxes(tx: &mut Tx, user: UserId, account: AccountId, list: &[RemoteMailbox]) -> Result<()> {
    for mb in list {
        let role = match serde_json::to_value(mb.role) {
            Ok(serde_json::Value::String(s)) => s,
            _ => "custom".into(),
        };
        sqlx::query(
            "INSERT INTO mailboxes (id, user_id, account_id, remote_id, name, role, delimiter, selectable)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
             ON CONFLICT (account_id, remote_id) DO UPDATE
               SET name = EXCLUDED.name, role = EXCLUDED.role, delimiter = EXCLUDED.delimiter,
                   selectable = EXCLUDED.selectable",
        )
        .bind(MailboxId::new().0)
        .bind(user.0)
        .bind(account.0)
        .bind(&mb.remote_id)
        .bind(&mb.name)
        .bind(role)
        .bind(&mb.delimiter)
        .bind(mb.selectable)
        .execute(&mut **tx)
        .await?;
    }
    let keep: Vec<String> = list.iter().map(|m| m.remote_id.clone()).collect();
    sqlx::query("DELETE FROM mailboxes WHERE account_id = $1 AND NOT (remote_id = ANY($2))")
        .bind(account.0)
        .bind(&keep)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub async fn list_mailboxes(tx: &mut Tx, account: Option<AccountId>) -> Result<Vec<Mailbox>> {
    let rows = sqlx::query(
        "SELECT * FROM mailboxes WHERE ($1::uuid IS NULL OR account_id = $1) ORDER BY account_id, role <> 'inbox', name",
    )
    .bind(account.map(|a| a.0))
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .iter()
        .map(|r| Mailbox {
            id: MailboxId(r.get("id")),
            account_id: AccountId(r.get("account_id")),
            remote_id: r.get("remote_id"),
            name: r.get("name"),
            role: r.get("role"),
            selectable: r.get("selectable"),
        })
        .collect())
}
