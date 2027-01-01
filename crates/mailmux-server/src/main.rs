//! `mailmux` binary: `serve` (default), `gen-key`, `migrate`, `healthcheck`,
//! `backup`, `restore <file>` and `version`.

mod api;
mod auto_calendar;
mod avatars;
mod away;
mod follow_ups;
mod backup;
mod backup_copy;
mod clamav;
mod clock;
mod config;
mod disk;
mod dkim;
mod error;
mod extract;
mod file_index;
mod files;
mod graph_push;
mod keys;
mod ocr;
mod openpgp;
mod old_office;
mod meaning;
mod outbox;
mod providers;
mod signatures;
mod snooze;
mod later;
mod caldav;
mod outlook_calendar;
mod carddav;
mod categories;
mod trust;
mod updates;
mod push;
mod ratelimit;
mod refetch;
mod sanitize;
mod state;
mod spam;
mod sync;
mod threads;
mod vcard;
mod web;
mod webhooks;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use mailmux_crypto::{Keyring, MasterKey};
use mailmux_store::{FsBlobStore, Store};
use tokio::sync::{broadcast, watch};
use tracing_subscriber::EnvFilter;

use crate::config::Config;
use crate::keys::Keys;
use crate::ratelimit::RateLimiter;
use crate::state::{AppState, Event, Inner};

fn main() -> anyhow::Result<()> {
    // Reads one untrusted file and exits: before any thread, config or key.
    if std::env::args().nth(1).as_deref() == Some("extract-text") {
        return extract::child(std::env::args().nth(2).as_deref());
    }
    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(run())
}

async fn run() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn")))
        .init();

    match std::env::args().nth(1).as_deref().unwrap_or("serve") {
        "serve" => serve().await,
        "gen-key" => gen_key(),
        "version" | "--version" => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        // For install.sh: whether this version changes the database.
        "schema-version" => {
            println!("{}", Store::latest_migration());
            Ok(())
        }
        "healthcheck" => healthcheck().await,
        "migrate" => {
            let cfg = Config::load()?;
            Store::connect_with_password(&cfg.database_url, 2, cfg.database_password.as_deref()).await?.migrate().await?;
            println!("migrations applied");
            Ok(())
        }
        "backup" => backup_now().await,
        "restore" => {
            let file = std::env::args().nth(2).context("usage: mailmux restore <file>")?;
            restore(file.into()).await
        }
        other => anyhow::bail!("unknown command {other:?}; use serve, gen-key, migrate, healthcheck, backup, restore or version"),
    }
}

/// Print a new master key in recovery-key form. The same text works as the
/// key file content and as the offline recovery copy.
fn gen_key() -> anyhow::Result<()> {
    let k = MasterKey::generate();
    println!("{}", k.to_recovery_key().as_str());
    eprintln!("Save this key in the key file AND somewhere other than this server. Losing it means re-authenticating every account.");
    Ok(())
}

/// Exit 0 if the local server answers `/healthz`. For container
/// healthchecks: the runtime image has no curl or wget.
async fn healthcheck() -> anyhow::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let cfg = Config::load()?;
    let mut addr = cfg.listen;
    if addr.ip().is_unspecified() {
        addr.set_ip(if addr.is_ipv4() { std::net::Ipv4Addr::LOCALHOST.into() } else { std::net::Ipv6Addr::LOCALHOST.into() });
    }
    let check = async {
        let mut s = tokio::net::TcpStream::connect(addr).await?;
        s.write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").await?;
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).await?;
        anyhow::Ok(buf.starts_with(b"HTTP/1.1 200"))
    };
    match tokio::time::timeout(Duration::from_secs(5), check).await {
        Ok(Ok(true)) => Ok(()),
        Ok(Ok(false)) => anyhow::bail!("/healthz did not return 200"),
        Ok(Err(e)) => Err(e.context(format!("connecting to {addr}"))),
        Err(_) => anyhow::bail!("timed out"),
    }
}

fn load_master() -> anyhow::Result<MasterKey> {
    MasterKey::from_environment()
        .context("loading master key")?
        .context("no master key: set MAILMUX_MASTER_KEY_FILE (recommended) or MAILMUX_MASTER_KEY; create one with `mailmux gen-key`")
}

/// Write one backup now, into the configured backup folder.
async fn backup_now() -> anyhow::Result<()> {
    let cfg = Config::load()?;
    let keys = Keys::new(Keyring::new(load_master()?));
    let store = Store::connect_with_password(&cfg.database_url, 2, cfg.database_password.as_deref()).await?;
    let blobs = FsBlobStore::new(cfg.data_dir.join("blobs"));
    let dir = cfg.backup_dir();
    let b = backup::create(&store, &blobs, &keys, &dir, "manual").await?;
    println!("{}", dir.join(&b.name).display());
    Ok(())
}

/// Restore a backup into an empty database. Run it with the server stopped.
async fn restore(file: std::path::PathBuf) -> anyhow::Result<()> {
    let cfg = Config::load()?;
    let keys = Keys::new(Keyring::new(load_master()?));
    let store = Store::connect_with_password(&cfg.database_url, 2, cfg.database_password.as_deref()).await?;
    store.migrate().await.context("running migrations")?;
    let blobs = FsBlobStore::new(cfg.data_dir.join("blobs"));
    let (taken, report, files) = backup::restore(&store, &blobs, &keys, &file).await?;
    println!("restored the backup from {}", taken.format("%Y-%m-%d %H:%M UTC"));
    for (table, n) in &report.rows {
        println!("  {table}: {n}");
    }
    println!("  attachment files: {files}");
    for t in &report.skipped {
        println!("  skipped unknown table {t}");
    }
    println!("Start the server: every account syncs its mail again from the provider.");
    Ok(())
}

async fn serve() -> anyhow::Result<()> {
    let cfg = Config::load()?;
    let master = load_master()?;
    tracing::info!(key_id = %master.id(), "master key loaded");

    let store = Store::connect_with_password(&cfg.database_url, cfg.db_max_connections, cfg.database_password.as_deref())
        .await.context("connecting to database")?;
    let keys = Keys::new(Keyring::new(master));
    let blobs: Arc<FsBlobStore> = Arc::new(FsBlobStore::new(cfg.data_dir.join("blobs")));
    let schema = store.schema_version().await?;
    if cfg.backup_interval_hours > 0 && schema > 0 && schema < Store::latest_migration() && store.has_users().await? {
        let b = backup::create(&store, blobs.as_ref(), &keys, &cfg.backup_dir(), "pre-migrate")
            .await
            .context("backup before upgrading the database failed; fix it, or set MAILMUX_BACKUP_INTERVAL_HOURS=0 to skip backups")?;
        tracing::info!(name = %b.name, "backup written before upgrading the database");
    }
    store.migrate().await.context("running migrations")?;
    let (trusted, wrong) = cfg.trusted_networks();
    for w in wrong {
        tracing::warn!("MAILMUX_TRUSTED_PROXIES: {w:?} is neither an address, a network nor `private`; it is ignored");
    }
    if trusted.is_empty() {
        tracing::warn!("MAILMUX_TRUSTED_PROXIES is empty: client IPs will be the reverse proxy's address");
    }

    let (events, _) = broadcast::channel(1024);
    let (sync_handle, sync_manager) = sync::channel();
    let (pusher, push_worker) = push::channel();
    let state = AppState(Arc::new(Inner {
        config: cfg.clone(),
        trusted,
        store,
        blobs,
        keys,
        events,
        exports: Default::default(),
        imports: Default::default(),
        passkeys: api::passkeys::Passkeys::new(cfg.public_url.as_deref()),
        sso: Default::default(),
        app_logins: Default::default(),
        mcp_auth: Default::default(),
        login_limiter: RateLimiter::new(10, Duration::from_secs(15 * 60)),
        agent_limiter: RateLimiter::new(api::mcp::PER_MINUTE, Duration::from_secs(60)),
        ai_limiter: RateLimiter::new(api::ai::PER_HOUR, Duration::from_secs(3600)),
        ai_turns: Box::leak(Box::new(tokio::sync::Semaphore::new(api::ai::AT_ONCE))),
        sync: sync_handle,
        push: pusher,
        avatars: if cfg.avatars { Some(avatars::Avatars::new(avatars::upstream()?)) } else { None },
        dkim: dkim::DkimChecker::system(),
        disk: disk::Disk::new(&cfg.data_dir, cfg.disk_reserve_mb),
        clock: Default::default(),
        updates: Default::default(),
        threads: Default::default(),
        backups: Default::default(),
        embedder: cfg.ai_url.as_deref().map(|u| meaning::Embedder::new(u, &cfg.embed_model)).transpose()?,
        web: web::Web::new()?,
        webhooks: webhooks::Webhooks::new(&cfg.webhook_hosts)?,
        smime_roots: signatures::roots(cfg.smime_ca_file.as_deref())?,
        virus_scanner: cfg.clamav.as_deref().map(clamav::Scanner::new),
    }));

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let sync_task = tokio::spawn(sync_manager.run(state.clone(), shutdown_rx.clone()));
    tokio::spawn(push_worker.run(state.clone(), shutdown_rx.clone()));
    keep(&state, &shutdown_rx, "disk::run", disk::run);
    keep(&state, &shutdown_rx, "backup_copy::run", backup_copy::run);
    keep(&state, &shutdown_rx, "updates::run", updates::run);
    keep(&state, &shutdown_rx, "clock::run", clock::run);
    keep(&state, &shutdown_rx, "outbox::run", outbox::run);
    keep(&state, &shutdown_rx, "webhooks::run", webhooks::run);
    keep(&state, &shutdown_rx, "signatures::run", signatures::run);
    keep(&state, &shutdown_rx, "snooze::run", snooze::run);
    keep(&state, &shutdown_rx, "later::run", later::run);
    keep(&state, &shutdown_rx, "api::digest::run", api::digest::run);
    keep(&state, &shutdown_rx, "categories::run", categories::run);
    keep(&state, &shutdown_rx, "trust::run", trust::run);
    keep(&state, &shutdown_rx, "carddav::run", carddav::run);
    keep(&state, &shutdown_rx, "spam::run", spam::run);
    keep(&state, &shutdown_rx, "auto_calendar::run", auto_calendar::run);
    keep(&state, &shutdown_rx, "follow_ups::run", follow_ups::run);
    keep(&state, &shutdown_rx, "api::activity::prune", api::activity::prune);
    keep(&state, &shutdown_rx, "push::end_quiet", push::end_quiet);
    keep(&state, &shutdown_rx, "away::run", away::run);
    keep(&state, &shutdown_rx, "file_index::run", file_index::run);
    keep(&state, &shutdown_rx, "files::run", files::run);
    keep(&state, &shutdown_rx, "meaning::run", meaning::run);
    keep(&state, &shutdown_rx, "ocr::run", ocr::run);
    keep(&state, &shutdown_rx, "backup::run", backup::run);
    keep(&state, &shutdown_rx, "api::uploads::gc_loop", api::uploads::gc_loop);

    let app = api::router(state.clone());
    let listener = tokio::net::TcpListener::bind(cfg.listen).await?;
    tracing::info!(addr = %cfg.listen, "listening");
    let st2 = state.clone();
    let (stopping_tx, stopping) = tokio::sync::oneshot::channel::<()>();
    let serve = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            tracing::info!("shutting down");
            // Clients show a "going down" banner and queue actions (fault matrix: planned reboot).
            for u in st2.store.list_users().await.unwrap_or_default() {
                st2.notify(u.id, Event::ServerGoingDown);
            }
            let _ = shutdown_tx.send(true);
            tokio::time::sleep(Duration::from_millis(300)).await;
            let _ = stopping_tx.send(());
        });
    tokio::select! {
        r = std::future::IntoFuture::into_future(serve) => r?,
        // A long answer or a stuck connection must not hold up the stop until
        // the service manager kills the process.
        _ = async { let _ = stopping.await; tokio::time::sleep(DRAIN).await } => tracing::warn!("closing connections still open"),
    }
    let _ = tokio::time::timeout(Duration::from_secs(15), sync_task).await;
    Ok(())
}

/// Runs a background job until the server stops. One that crashes starts again
/// a minute later: what it does must not be missing until the next restart.
fn keep<F>(state: &state::AppState, shutdown: &watch::Receiver<bool>, name: &'static str, job: impl Fn(state::AppState, watch::Receiver<bool>) -> F + Send + 'static)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let (state, shutdown) = (state.clone(), shutdown.clone());
    tokio::spawn(async move {
        while tokio::spawn(job(state.clone(), shutdown.clone())).await.is_err_and(|e| e.is_panic()) {
            tracing::error!(job = name, "a background job crashed; it starts again in a minute");
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
}

/// How long open requests may take to finish once the server stops.
const DRAIN: Duration = Duration::from_secs(4);

async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal handler");
        tokio::select! { _ = ctrl_c => {}, _ = term.recv() => {} }
    }
    #[cfg(not(unix))]
    {
        let _ = ctrl_c.await;
    }
}
