//! Dump and restore of the data that cannot be rebuilt from the mail
//! providers. The mail mirror (mailboxes, messages, threads, blobs of
//! received mail) is left out: it re-syncs after a restore.
//!
//! Rows travel as JSON (`json_agg` of each table), so a backup taken on an
//! older schema restores into a newer one: columns the backup lacks get
//! their defaults, and columns the server no longer has are dropped.

use std::collections::BTreeSet;

use crate::{Result, Store, StoreError};

/// Tables in the backup, in restore order (parents before children), each
/// with the rows it keeps.
pub const TABLES: &[(&str, &str)] = &[
    ("users", "TRUE"),
    ("passkeys", "TRUE"),
    ("sso_links", "TRUE"),
    ("settings", "TRUE"),
    ("accounts", "TRUE"),
    ("account_groups", "TRUE"),
    ("labels", "TRUE"),
    ("label_members", "TRUE"),
    ("thread_notes", "TRUE"),
    ("inbox_tabs", "TRUE"),
    ("tab_senders", "TRUE"),
    ("tab_moves", "TRUE"),
    ("quiet_tabs", "TRUE"),
    ("quiet_accounts", "TRUE"),
    ("contacts", "TRUE"),
    ("contact_groups", "TRUE"),
    ("carddav_sources", "TRUE"),
    ("carddav_entries", "TRUE"),
    ("calendar_targets", "TRUE"),
    ("calendar_places", "TRUE"),
    ("sender_lists", "TRUE"),
    ("away", "TRUE"),
    ("away_replies", "TRUE"),
    ("follow_ups", "TRUE"),
    ("read_receipts", "TRUE"),
    ("receipt_answers", "TRUE"),
    ("unsubscribed", "TRUE"),
    ("rules", "TRUE"),
    ("signing_keys", "TRUE"),
    ("private_keys", "TRUE"),
    ("thread_overrides", "TRUE"),
    ("ui_prefs", "TRUE"),
    ("theme_files", "TRUE"),
    ("digests", "TRUE"),
    ("ai_private", "TRUE"),
    ("push_subscriptions", "TRUE"),
    ("quiet_hours", "TRUE"),
    // Only attachments that a draft or a pending send still needs.
    ("uploads", "id IN (SELECT unnest(upload_ids) FROM drafts UNION SELECT unnest(upload_ids) FROM outbox)"),
    ("drafts", "TRUE"),
    ("outbox", "TRUE"),
    ("send_keys", "TRUE"),
];

/// One table's rows as a JSON array.
pub struct TableDump {
    pub table: String,
    pub rows: serde_json::Value,
}

/// What a restore wrote, per table.
#[derive(Debug, Default)]
pub struct RestoreReport {
    pub rows: Vec<(String, u64)>,
    /// Tables in the backup that this server does not know.
    pub skipped: Vec<String>,
}

impl Store {
    /// Newest migration this build carries.
    pub fn latest_migration() -> i64 {
        sqlx::migrate!("./migrations").iter().map(|m| m.version).max().unwrap_or(0)
    }

    /// Newest migration applied to the database; 0 on an empty database.
    pub async fn schema_version(&self) -> Result<i64> {
        let exists: bool = sqlx::query_scalar("SELECT to_regclass('_sqlx_migrations') IS NOT NULL")
            .fetch_one(&self.pool)
            .await?;
        if !exists {
            return Ok(0);
        }
        Ok(sqlx::query_scalar("SELECT coalesce(max(version), 0) FROM _sqlx_migrations WHERE success")
            .fetch_one(&self.pool)
            .await?)
    }

    /// Whether the database holds any user (a restore needs an empty one).
    pub async fn has_users(&self) -> Result<bool> {
        let exists: bool = sqlx::query_scalar("SELECT to_regclass('users') IS NOT NULL").fetch_one(&self.pool).await?;
        if !exists {
            return Ok(false);
        }
        Ok(sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users)").fetch_one(&self.pool).await?)
    }

    /// Every backed-up table as JSON, read in one snapshot.
    pub async fn dump(&self) -> Result<Vec<TableDump>> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY").execute(&mut *tx).await?;
        sqlx::query("SELECT set_config('mailmux.system', 'on', true)").execute(&mut *tx).await?;
        let mut out = Vec::with_capacity(TABLES.len());
        for (table, filter) in TABLES {
            // Before an upgrade the database may not have a newer table yet.
            let exists: bool = sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL").bind(table).fetch_one(&mut *tx).await?;
            if !exists {
                continue;
            }
            let sql = format!("SELECT coalesce(json_agg(t), '[]')::text FROM {table} t WHERE {filter}");
            let text: String = sqlx::query_scalar(&sql).fetch_one(&mut *tx).await?;
            let rows = serde_json::from_str(&text).map_err(|e| StoreError::Io(std::io::Error::other(format!("{table}: {e}"))))?;
            out.push(TableDump { table: table.to_string(), rows });
        }
        tx.commit().await?;
        Ok(out)
    }

    /// Writes a dump into a database that has no users yet. Settings in the
    /// backup replace any the new server made on its first start. Accounts
    /// start a full sync again, and a send that was in flight waits for the
    /// user instead of going out twice.
    pub async fn restore(&self, dump: &[TableDump]) -> Result<RestoreReport> {
        let mut tx = self.system_tx().await?;
        let users: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users)").fetch_one(&mut *tx).await?;
        if users {
            return Err(StoreError::Conflict("the database already has users; restore needs an empty one".into()));
        }
        let mut report = RestoreReport::default();
        for d in dump {
            if !TABLES.iter().any(|(t, _)| *t == d.table) {
                report.skipped.push(d.table.clone());
            }
        }
        for (table, _) in TABLES {
            let Some(d) = dump.iter().find(|d| d.table == *table) else { continue };
            let rows = d.rows.as_array().map(Vec::as_slice).unwrap_or_default();
            if *table == "settings" {
                sqlx::query("DELETE FROM settings").execute(&mut *tx).await?;
            }
            if rows.is_empty() {
                report.rows.push((table.to_string(), 0));
                continue;
            }
            let present: BTreeSet<&str> = rows.iter().filter_map(|r| r.as_object()).flat_map(|o| o.keys().map(String::as_str)).collect();
            let columns: Vec<String> = sqlx::query_scalar(
                "SELECT column_name::text FROM information_schema.columns
                 WHERE table_schema = current_schema() AND table_name = $1 ORDER BY ordinal_position",
            )
            .bind(table)
            .fetch_all(&mut *tx)
            .await?;
            let cols: Vec<String> = columns
                .iter()
                .filter(|c| present.contains(c.as_str()))
                .map(|c| format!("\"{}\"", c.replace('"', "\"\"")))
                .collect();
            if cols.is_empty() {
                report.rows.push((table.to_string(), 0));
                continue;
            }
            let cols = cols.join(", ");
            let sql = format!("INSERT INTO {table} ({cols}) SELECT {cols} FROM json_populate_recordset(NULL::{table}, $1::json)");
            let n = sqlx::query(&sql).bind(d.rows.to_string()).execute(&mut *tx).await?.rows_affected();
            report.rows.push((table.to_string(), n));
        }
        sqlx::query(
            "UPDATE accounts SET sync_cursor = NULL, import_done = false, import_progress = '{}', last_sync_at = NULL",
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE outbox SET status = 'failed', last_error = 'interrupted by a restore' WHERE status = 'sending'")
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;
    use uuid::Uuid;

    /// Dumps the shared test database and restores it into a fresh schema.
    #[tokio::test]
    #[ignore]
    async fn dump_restores_into_an_empty_database() {
        let src = testutil::store().await;
        let user = Uuid::new_v4();
        let account = Uuid::new_v4();
        let upload = Uuid::new_v4();
        let mut tx = src.system_tx().await.unwrap();
        sqlx::query("INSERT INTO users (id, email, wrapped_dek) VALUES ($1, $2, '\\x0102ff')")
            .bind(user).bind(format!("{user}@backup.test")).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO accounts (id, user_id, provider, email, config_enc, sync_cursor, import_done)
                     VALUES ($1, $2, 'imap', 'a@b.test', '\\xdead', '{\"uid\": 9}', true)")
            .bind(account).bind(user).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO rules (id, user_id, name, query, account_id, actions) VALUES ($1, $2, 'r', 'from:x', $3, '[{\"type\":\"star\"}]')")
            .bind(Uuid::new_v4()).bind(user).bind(account).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO uploads (id, user_id, blob_hash, filename, content_type, size) VALUES ($1, $2, 'h', 'f.txt', 'text/plain', 1)")
            .bind(upload).bind(user).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO drafts (id, user_id, account_id, content_enc, upload_ids) VALUES ($1, $2, $3, '\\xbeef', $4)")
            .bind(Uuid::new_v4()).bind(user).bind(account).bind(vec![upload]).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO outbox (id, user_id, account_id, content_enc, send_at, status) VALUES ($1, $2, $3, '\\x00', now(), 'sending')")
            .bind(Uuid::new_v4()).bind(user).bind(account).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();

        let dump = src.dump().await.unwrap();
        let count = |t: &str| dump.iter().find(|d| d.table == t).unwrap().rows.as_array().unwrap().len() as u64;

        let schema = format!("bk_{}", Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE SCHEMA {schema}")).execute(src.pool()).await.unwrap();
        let url = std::env::var("MAILMUX_TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://mailmux:mailmux@localhost/mailmux".into());
        let opts: sqlx::postgres::PgConnectOptions = url.parse().unwrap();
        let path = format!("{schema},public");
        let opts = opts.options([("search_path", path.as_str())]);
        let dst = Store::from_pool(sqlx::postgres::PgPoolOptions::new().max_connections(2).connect_with(opts).await.unwrap());
        dst.migrate().await.unwrap();
        assert!(!dst.has_users().await.unwrap());
        assert_eq!(dst.schema_version().await.unwrap(), Store::latest_migration());

        let report = dst.restore(&dump).await.unwrap();
        for (table, n) in &report.rows {
            assert_eq!(*n, count(table), "{table}");
        }
        let mut tx = dst.system_tx().await.unwrap();
        let (cursor, done): (Option<String>, bool) =
            sqlx::query_as("SELECT sync_cursor::text, import_done FROM accounts WHERE id = $1").bind(account).fetch_one(&mut *tx).await.unwrap();
        assert_eq!((cursor, done), (None, false));
        let ids: Vec<Uuid> = sqlx::query_scalar("SELECT upload_ids[1] FROM drafts WHERE user_id = $1").bind(user).fetch_all(&mut *tx).await.unwrap();
        assert_eq!(ids, vec![upload]);
        let dek: Vec<u8> = sqlx::query_scalar("SELECT wrapped_dek FROM users WHERE id = $1").bind(user).fetch_one(&mut *tx).await.unwrap();
        assert_eq!(dek, vec![1, 2, 255]);
        let status: String = sqlx::query_scalar("SELECT status FROM outbox WHERE user_id = $1").bind(user).fetch_one(&mut *tx).await.unwrap();
        assert_eq!(status, "failed");
        tx.commit().await.unwrap();

        assert!(matches!(dst.restore(&dump).await, Err(StoreError::Conflict(_))));

        sqlx::query(&format!("DROP SCHEMA {schema} CASCADE")).execute(src.pool()).await.unwrap();
        sqlx::query("DELETE FROM users WHERE id = $1").bind(user).execute(src.pool()).await.unwrap();
    }
}
