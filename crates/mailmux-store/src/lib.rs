//! PostgreSQL persistence and blob storage for Mailmux.
//!
//! All per-user access goes through [`Store::user_tx`], which scopes the
//! transaction to one user via row-level security. The store never sees
//! plaintext credentials or raw mail: callers encrypt before handing bytes over.

pub mod accounts;
pub mod actions;
pub mod agents;
pub mod audit;
pub mod avatars;
pub mod away;
pub mod backup;
pub mod blob;
pub mod calendar;
pub mod carddav;
pub mod contact_groups;
pub mod contacts;
pub mod drafts;
pub mod files;
pub mod follow_ups;
pub mod newsletters;
pub mod graph_subs;
pub mod groups;
pub mod labels;
pub mod left_out;
pub mod senders;
pub mod storage;
pub mod messages;
pub mod notes;
pub mod notices;
pub mod outbox;
pub mod push;
pub mod private_keys;
pub mod quiet;
pub mod receipts;
pub mod rules;
pub mod passkeys;
pub mod saved_queries;
pub mod sessions;
pub mod settings;
pub mod signing_keys;
pub mod tabs;
pub mod theme_files;
pub mod ui_prefs;
pub mod uploads;
pub mod spam;
pub mod sso;
pub mod thread_overrides;
pub mod tracking;
pub mod trash_requests;
pub mod ai_private;
pub mod ask;
pub mod digests;
pub mod users;
pub mod vectors;
pub mod webhooks;

use mailmux_core::UserId;
use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::{Postgres, Transaction};

pub use blob::{BlobStore, FsBlobStore};

pub type Tx = Transaction<'static, Postgres>;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),
    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("blob storage error: {0}")]
    Io(#[from] std::io::Error),
    #[error("not found")]
    NotFound,
    #[error("conflict: {0}")]
    Conflict(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Clone)]
pub struct Store {
    pool: PgPool,
}

impl Store {
    pub async fn connect(url: &str, max_connections: u32) -> Result<Self> {
        Self::connect_with_password(url, max_connections, None).await
    }

    /// Like [`Store::connect`], with the password kept out of the URL (read
    /// from a secret file, so it never shows up in `docker inspect` or logs).
    pub async fn connect_with_password(url: &str, max_connections: u32, password: Option<&str>) -> Result<Self> {
        let mut opts: sqlx::postgres::PgConnectOptions = url.parse()?;
        if let Some(pw) = password {
            opts = opts.password(pw);
        }
        // Postgres guesses too high what the row-level security checks cost and
        // compiles the query: a second for what runs in 20 ms.
        let options = PgPoolOptions::new()
            .max_connections(max_connections)
            // People wait for it when the database is away.
            .acquire_timeout(std::time::Duration::from_secs(10))
            .after_connect(move |c, _| Box::pin(async move { sqlx::query("SET jit = off").execute(c).await.map(drop) }));
        // At the start of a machine the database may take a little longer.
        let mut tries = 1;
        loop {
            match options.clone().connect_with(opts.clone()).await {
                Ok(pool) => return Ok(Self { pool }),
                Err(sqlx::Error::PoolTimedOut) if tries < 3 => tries += 1,
                Err(e) => return Err(e.into()),
            }
        }
    }

    pub fn from_pool(pool: PgPool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Apply pending migrations. Refuses to run as a superuser, because
    /// superusers bypass row-level security and isolation would silently vanish.
    pub async fn migrate(&self) -> Result<()> {
        let is_super: bool = sqlx::query_scalar("SELECT rolsuper FROM pg_roles WHERE rolname = current_user")
            .fetch_one(&self.pool)
            .await?;
        if is_super {
            return Err(StoreError::Conflict(
                "database role is a superuser; row-level security would be bypassed. Use a non-superuser role".into(),
            ));
        }
        sqlx::migrate!("./migrations").run(&self.pool).await?;
        Ok(())
    }

    /// Begin a transaction scoped to one user by row-level security.
    pub async fn user_tx(&self, user: UserId) -> Result<Tx> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SELECT set_config('mailmux.user_id', $1, true)")
            .bind(user.0.to_string())
            .execute(&mut *tx)
            .await?;
        Ok(tx)
    }

    /// Like [`Store::user_tx`], for what somebody waits for and may have asked
    /// in a way that takes forever: each statement ends after 20 seconds.
    pub async fn search_tx(&self, user: UserId) -> Result<Tx> {
        let mut tx = self.user_tx(user).await?;
        sqlx::query("SET LOCAL statement_timeout = '20s'").execute(&mut *tx).await?;
        Ok(tx)
    }

    /// Begin a cross-user transaction for background jobs (sync scheduler).
    /// Never call from a request handler.
    pub async fn system_tx(&self) -> Result<Tx> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SELECT set_config('mailmux.system', 'on', true)").execute(&mut *tx).await?;
        Ok(tx)
    }

    /// Transaction for tables without RLS (users, sessions, audit log).
    pub async fn tx(&self) -> Result<Tx> {
        Ok(self.pool.begin().await?)
    }
}

#[cfg(test)]
pub(crate) mod testutil {
    use super::*;

    /// Connects to `MAILMUX_TEST_DATABASE_URL` (default local dev DB) and
    /// migrates. Tests using it are `#[ignore]` so `cargo test` stays offline.
    pub async fn store() -> Store {
        let url = std::env::var("MAILMUX_TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://mailmux:mailmux@localhost/mailmux".into());
        let s = Store::connect(&url, 5).await.expect("connect");
        s.migrate().await.expect("migrate");
        s
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn a_search_ends() {
        let store = super::testutil::store().await;
        let mut tx = store.search_tx(mailmux_core::UserId::new()).await.unwrap();
        let limit: String = sqlx::query_scalar("SHOW statement_timeout").fetch_one(&mut *tx).await.unwrap();
        assert_eq!(limit, "20s");
        tx.rollback().await.unwrap();
        // The next to use the connection has none.
        let limit: String = sqlx::query_scalar("SHOW statement_timeout").fetch_one(store.pool()).await.unwrap();
        assert_eq!(limit, "0");
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn queries_are_not_compiled() {
        let store = super::testutil::store().await;
        let jit: String = sqlx::query_scalar("SHOW jit").fetch_one(store.pool()).await.unwrap();
        assert_eq!(jit, "off");
    }
}
