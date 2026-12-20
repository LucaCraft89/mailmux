//! `mailmux` binary: `serve` (default), `gen-key`, `migrate`, `healthcheck`.

mod api;
mod avatars;
mod config;
mod error;
mod graph_push;
mod keys;
mod outbox;
mod providers;
mod snooze;
mod categories;
mod push;
mod ratelimit;
mod sanitize;
mod state;
mod sync;
mod threads;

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

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn")))
        .init();

    match std::env::args().nth(1).as_deref().unwrap_or("serve") {
        "serve" => serve().await,
        "gen-key" => gen_key(),
        "healthcheck" => healthcheck().await,
        "migrate" => {
            let cfg = Config::load()?;
            Store::connect_with_password(&cfg.database_url, 2, cfg.database_password.as_deref()).await?.migrate().await?;
            println!("migrations applied");
            Ok(())
        }
        other => anyhow::bail!("unknown command {other:?}; use serve, gen-key, migrate or healthcheck"),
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

async fn serve() -> anyhow::Result<()> {
    let cfg = Config::load()?;
    let master = MasterKey::from_environment()
        .context("loading master key")?
        .context("no master key: set MAILMUX_MASTER_KEY_FILE (recommended) or MAILMUX_MASTER_KEY; create one with `mailmux gen-key`")?;
    tracing::info!(key_id = %master.id(), "master key loaded");

    let store = Store::connect_with_password(&cfg.database_url, cfg.db_max_connections, cfg.database_password.as_deref())
        .await.context("connecting to database")?;
    store.migrate().await.context("running migrations")?;
    if cfg.trusted_proxies.is_empty() {
        tracing::warn!("MAILMUX_TRUSTED_PROXIES is empty: client IPs will be the reverse proxy's address");
    }

    let blobs = Arc::new(FsBlobStore::new(cfg.data_dir.join("blobs")));
    let (events, _) = broadcast::channel(1024);
    let (sync_handle, sync_manager) = sync::channel();
    let (pusher, push_worker) = push::channel();
    let state = AppState(Arc::new(Inner {
        config: cfg.clone(),
        store,
        blobs,
        keys: Keys::new(Keyring::new(master)),
        events,
        login_limiter: RateLimiter::new(10, Duration::from_secs(15 * 60)),
        sync: sync_handle,
        push: pusher,
        avatars: if cfg.avatars { Some(avatars::Avatars::new(avatars::upstream()?)) } else { None },
    }));

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let sync_task = tokio::spawn(sync_manager.run(state.clone(), shutdown_rx.clone()));
    tokio::spawn(push_worker.run(state.clone(), shutdown_rx.clone()));
    tokio::spawn(outbox::run(state.clone(), shutdown_rx.clone()));
    tokio::spawn(snooze::run(state.clone(), shutdown_rx.clone()));
    tokio::spawn(categories::run(state.clone(), shutdown_rx.clone()));
    tokio::spawn(api::uploads::gc_loop(state.clone(), shutdown_rx.clone()));

    let app = api::router(state.clone());
    let listener = tokio::net::TcpListener::bind(cfg.listen).await?;
    tracing::info!(addr = %cfg.listen, "listening");
    let st2 = state.clone();
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            tracing::info!("shutting down");
            // Clients show a "going down" banner and queue actions (fault matrix: planned reboot).
            for u in st2.store.list_users().await.unwrap_or_default() {
                st2.notify(u.id, Event::ServerGoingDown);
            }
            let _ = shutdown_tx.send(true);
            tokio::time::sleep(Duration::from_millis(300)).await;
        })
        .await?;
    let _ = tokio::time::timeout(Duration::from_secs(15), sync_task).await;
    Ok(())
}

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
