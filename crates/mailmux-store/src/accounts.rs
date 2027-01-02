use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use mailmux_core::{AccountId, MailboxId, ProviderKind, RemoteMailbox, SendAddress, SyncCursor, UserId};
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
    /// Further addresses that reach this mailbox, lower case.
    pub aliases: Vec<String>,
    /// The names to send with from some of them, by address.
    pub alias_names: BTreeMap<String, String>,
    pub missing: Missing,
}

/// What the mail server lists but refuses to hand over.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Missing {
    pub messages: u64,
    pub folders: Vec<String>,
}

impl Account {
    pub fn is_me(&self, address: &str) -> bool {
        let a = address.trim();
        self.email.eq_ignore_ascii_case(a) || self.aliases.iter().any(|x| x.eq_ignore_ascii_case(a))
    }

    /// The same account writing from another of its addresses.
    pub fn writing_as(mut self, address: &str) -> Self {
        if let Some(a) = self.aliases.iter().find(|x| x.eq_ignore_ascii_case(address.trim())) {
            self.email = a.clone();
            if let Some(name) = self.alias_names.get(a) {
                self.display_name = name.clone();
            }
        }
        self
    }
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
        aliases: r.get::<Option<Vec<String>>, _>("aliases").unwrap_or_default(),
        alias_names: serde_json::from_value(r.get("alias_names")).unwrap_or_default(),
        missing: serde_json::from_value(r.get("missing")).unwrap_or_default(),
    }
}

pub const MAX_ALIASES: usize = 50;

pub async fn set_aliases(tx: &mut Tx, id: AccountId, aliases: &[String], names: &BTreeMap<String, String>) -> Result<()> {
    sqlx::query("UPDATE accounts SET aliases = $2, alias_names = $3 WHERE id = $1")
        .bind(id.0)
        .bind(aliases)
        .bind(sqlx::types::Json(names))
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Adds the addresses the provider names to the account, each only once: one
/// the user took out stays out. Says whether there were any.
pub async fn adopt_aliases(tx: &mut Tx, id: AccountId, named: &[SendAddress]) -> Result<bool> {
    let row = sqlx::query("SELECT aliases, aliases_offered, alias_names FROM accounts WHERE id = $1 FOR UPDATE").bind(id.0).fetch_one(&mut **tx).await?;
    let mut aliases: Vec<String> = row.get::<Option<_>, _>("aliases").unwrap_or_default();
    let mut offered: Vec<String> = row.get("aliases_offered");
    let mut names: BTreeMap<String, String> = serde_json::from_value(row.get("alias_names")).unwrap_or_default();
    let own = own_addresses(tx).await?;
    let before = offered.len();
    let mut changed = false;
    for SendAddress { address: a, name } in named {
        if offered.contains(a) || aliases.len() >= MAX_ALIASES {
            continue;
        }
        offered.push(a.clone());
        if !own.contains(a) {
            aliases.push(a.clone());
            changed = true;
        }
        if aliases.contains(a) && !name.is_empty() && !names.contains_key(a) {
            names.insert(a.clone(), name.clone());
            changed = true;
        }
    }
    if offered.len() != before {
        sqlx::query("UPDATE accounts SET aliases = $2, aliases_offered = $3, alias_names = $4 WHERE id = $1")
            .bind(id.0)
            .bind(&aliases)
            .bind(&offered)
            .bind(sqlx::types::Json(&names))
            .execute(&mut **tx).await?;
    }
    Ok(changed)
}

/// Addresses that mail in the account's Sent folder came from and that mail
/// was sent to as well, lower case, the most used first, the user's known
/// ones left out. The second condition is for mail of others filed in Sent.
pub async fn sent_from(tx: &mut Tx, id: AccountId) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "WITH sent AS MATERIALIZED (
             SELECT m.id, lower(m.from_addr) AS a FROM messages m
             JOIN message_mailboxes mm ON mm.message_id = m.id
             JOIN mailboxes mb ON mb.id = mm.mailbox_id AND mb.role = 'sent'
             WHERE mb.account_id = $1
         ), got AS MATERIALIZED (
             SELECT DISTINCT lower(substring(t FROM '([^<>[:space:]]+@[^<>[:space:]]+)')) AS a
             FROM messages m, unnest(m.to_addrs || m.cc_addrs) t
             WHERE m.account_id = $1 AND m.id NOT IN (SELECT id FROM sent)
         )
         SELECT a FROM sent JOIN got USING (a) WHERE a NOT IN (SELECT email FROM own_addresses)
         GROUP BY a ORDER BY count(*) DESC, a LIMIT 10",
    )
    .bind(id.0)
    .fetch_all(&mut **tx)
    .await?)
}

/// Every address of the user, lower case.
pub async fn own_addresses(tx: &mut Tx) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar("SELECT email FROM own_addresses").fetch_all(&mut **tx).await?)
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
    // An address with an account of its own is no longer another's alias.
    sqlx::query("UPDATE accounts SET aliases = array_remove(aliases, lower($1)), alias_names = alias_names - lower($1) WHERE lower($1) = ANY(aliases)")
        .bind(email)
        .execute(&mut **tx)
        .await?;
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
    let mut list: Vec<Account> = rows.iter().map(row_to_account).collect();
    for (id, n) in crate::left_out::counts(tx).await? {
        if let Some(a) = list.iter_mut().find(|a| a.id.0 == id) {
            a.missing.messages += n as u64;
        }
    }
    Ok(list)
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

/// Gives whether that is news.
pub async fn set_missing(tx: &mut Tx, id: AccountId, missing: &Missing) -> Result<bool> {
    let r = sqlx::query("UPDATE accounts SET missing = $2 WHERE id = $1 AND missing IS DISTINCT FROM $2")
        .bind(id.0)
        .bind(sqlx::types::Json(missing))
        .execute(&mut **tx)
        .await?;
    Ok(r.rows_affected() > 0)
}

/// Accounts the sync scheduler should run. Requires a system transaction.
/// `refused`: also those whose password or certificate was refused, which may
/// have been the server's fault. (A revoked Google or Microsoft sign-in never
/// comes back.)
pub async fn syncable_accounts(tx: &mut Tx, refused: bool) -> Result<Vec<Account>> {
    let rows = sqlx::query(
        "SELECT a.* FROM accounts a JOIN users u ON u.id = a.user_id
         WHERE (a.status IN ('active', 'degraded') OR $1 AND a.status = 'needs_reauth' AND a.provider NOT IN ('gmail', 'graph'))
           AND NOT u.disabled",
    )
    .bind(refused)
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
///
/// Rules and saved searches follow a folder that has another name now: the
/// result is that of `saved_queries::renamed`.
pub async fn sync_mailboxes(tx: &mut Tx, user: UserId, account: AccountId, list: &[RemoteMailbox]) -> Result<Option<i64>> {
    let before: Vec<(String, String)> =
        sqlx::query_as("SELECT remote_id, name FROM mailboxes WHERE account_id = $1").bind(account.0).fetch_all(&mut **tx).await?;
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
    let names: Vec<(String, String)> = before
        .into_iter()
        .filter_map(|(id, old)| {
            let now = list.iter().find(|m| m.remote_id == id)?;
            (now.name != old).then(|| (old, now.name.clone()))
        })
        .collect();
    crate::saved_queries::renamed(tx, user, crate::saved_queries::Named::Folder, &names).await
}

/// A folder has another path at the provider now, and so have those inside
/// it: they stay the same here, with the rules and settings that name them.
pub async fn move_mailbox(tx: &mut Tx, account: AccountId, from: &str, to: &str) -> Result<()> {
    if from == to {
        return Ok(());
    }
    sqlx::query(
        "UPDATE mailboxes SET remote_id = $3 || substr(remote_id, length($2) + 1)
         WHERE account_id = $1 AND (remote_id = $2 OR (delimiter <> '' AND starts_with(remote_id, $2 || delimiter)))",
    )
    .bind(account.0)
    .bind(from)
    .bind(to)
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

#[cfg(test)]
mod alias_tests {
    use super::*;
    use crate::messages::{ingest, NewMessage};
    use crate::users::{NewUser, Role};
    use mailmux_core::{Flags, MailboxRole, RemoteMailbox};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn a_renamed_folder_stays_the_same() {
        let store = crate::testutil::store().await;
        let email = format!("mv{}@example.com", uuid::Uuid::new_v4().simple());
        let new = NewUser { id: UserId::new(), email: &email, display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(new).await.unwrap().id;
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = create_account(&mut tx, u, ProviderKind::Imap, &email, "", b"c").await.unwrap().id;
        let boxes = |names: &[&str]| -> Vec<RemoteMailbox> {
            let mk = |n: &&str| RemoteMailbox { remote_id: n.to_string(), name: n.to_string(), role: MailboxRole::Custom, delimiter: Some("/".into()), selectable: true };
            names.iter().map(mk).collect()
        };
        sync_mailboxes(&mut tx, u, acc, &boxes(&["Work", "Work/A_%", "Workshop"])).await.unwrap();
        let ids = |l: Vec<Mailbox>| { let mut l: Vec<_> = l.into_iter().map(|b| (b.id.0, b.remote_id)).collect(); l.sort(); l };
        let old = ids(list_mailboxes(&mut tx, Some(acc)).await.unwrap());
        move_mailbox(&mut tx, acc, "Work", "Job/x").await.unwrap();
        sync_mailboxes(&mut tx, u, acc, &boxes(&["Job/x", "Job/x/A_%", "Workshop"])).await.unwrap();
        let new = ids(list_mailboxes(&mut tx, Some(acc)).await.unwrap());
        let want: Vec<_> = old.into_iter().map(|(i, n)| (i, if n == "Workshop" { n } else { n.replacen("Work", "Job/x", 1) })).collect();
        assert_eq!(new, want);
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn mail_from_an_alias_is_the_users_own() {
        let store = crate::testutil::store().await;
        let n = uuid::Uuid::new_v4().simple().to_string();
        let mut users = Vec::new();
        for i in 0..2 {
            let email = format!("al{i}{n}@example.com");
            let new = NewUser { id: UserId::new(), email: &email, display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
            users.push(store.create_user(new).await.unwrap().id);
        }
        let u = users[0];
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = create_account(&mut tx, u, ProviderKind::Imap, &format!("Me{n}@example.com"), "", b"c").await.unwrap();
        assert_eq!(own_addresses(&mut tx).await.unwrap(), [format!("me{n}@example.com")]);
        let alias = format!("shop{n}@example.com");
        set_aliases(&mut tx, acc.id, std::slice::from_ref(&alias), &BTreeMap::new()).await.unwrap();
        let acc = get_account(&mut tx, acc.id).await.unwrap();
        assert!(acc.is_me(&format!(" SHOP{n}@example.com")) && !acc.is_me("x@example.com"));
        assert_eq!(own_addresses(&mut tx).await.unwrap().len(), 2);

        // What the provider names comes by itself, but not twice.
        let (me, new) = (format!("me{n}@example.com"), format!("new{n}@example.com"));
        let named = [&me, &alias, &new].map(|a| SendAddress { address: a.clone(), name: format!("N {a}") });
        assert!(adopt_aliases(&mut tx, acc.id, &named).await.unwrap());
        let got = get_account(&mut tx, acc.id).await.unwrap();
        assert_eq!(got.aliases, [alias.clone(), new.clone()]);
        assert_eq!(got.writing_as(&new).display_name, format!("N {new}"));
        set_aliases(&mut tx, acc.id, std::slice::from_ref(&alias), &BTreeMap::new()).await.unwrap();
        assert!(!adopt_aliases(&mut tx, acc.id, &named).await.unwrap());
        assert_eq!(get_account(&mut tx, acc.id).await.unwrap().aliases, std::slice::from_ref(&alias));

        let inbox = RemoteMailbox { remote_id: "INBOX".into(), name: "INBOX".into(), role: MailboxRole::Inbox, delimiter: None, selectable: true };
        sync_mailboxes(&mut tx, u, acc.id, &[inbox]).await.unwrap();
        let m = NewMessage { blob_hash: n.clone(), from_addr: alias.clone(), to_addrs: vec!["friend@x.example".into()], ..Default::default() };
        ingest(&mut tx, u, acc.id, "INBOX/1", &["INBOX".into()], &Flags::default(), &m).await.unwrap();
        assert!(crate::contacts::is_known(&mut tx, "friend@x.example").await.unwrap());
        assert!(crate::contacts::sender_facts(&mut tx, &alias, "").await.unwrap().own);
        let sent = RemoteMailbox { remote_id: "Sent".into(), name: "Sent".into(), role: MailboxRole::Sent, delimiter: None, selectable: true };
        let inbox = RemoteMailbox { remote_id: "INBOX".into(), name: "INBOX".into(), role: MailboxRole::Inbox, delimiter: None, selectable: true };
        sync_mailboxes(&mut tx, u, acc.id, &[inbox, sent]).await.unwrap();
        for (i, (from, folder)) in [(alias.as_str(), "Sent"), ("Other@example.com", "Sent"), ("misfiled@example.com", "Sent"), ("stranger@example.com", "INBOX")].iter().enumerate() {
            let m = NewMessage { blob_hash: format!("{n}{i}"), from_addr: from.to_string(), to_addrs: vec![if *folder == "Sent" { "misfiled@example.com" } else { "Me <other@Example.com>" }.into()], ..Default::default() };
            ingest(&mut tx, u, acc.id, &format!("{folder}/{i}9"), &[folder.to_string()], &Flags::default(), &m).await.unwrap();
        }
        assert_eq!(sent_from(&mut tx, acc.id).await.unwrap(), ["other@example.com"]);
        assert_eq!(acc.clone().writing_as("nobody@x.example").email, acc.email);
        assert_eq!(acc.writing_as(&alias).email, alias);
        tx.commit().await.unwrap();

        let mut tx = store.user_tx(users[1]).await.unwrap();
        assert!(own_addresses(&mut tx).await.unwrap().is_empty(), "nobody else's");
    }
}
