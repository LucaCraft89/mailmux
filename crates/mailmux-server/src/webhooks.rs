//! The "call a webhook" action of rules: a POST with a few facts about the
//! message. To public https addresses, or to the hosts the admin lists in
//! `MAILMUX_WEBHOOK_HOSTS` (a home server's own network). The address often
//! holds a secret, so it is never logged.

use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use reqwest::Url;
use tokio::sync::watch;

use mailmux_store::webhooks::{self, Call};

use crate::avatars::PublicOnly;
use crate::state::AppState;

const EVERY: Duration = Duration::from_secs(5);
const BATCH: i64 = 50;
const AT_ONCE: usize = 8;

pub struct Webhooks {
    public: reqwest::Client,
    own: reqwest::Client,
    /// `host` or `host:port`, lowercase.
    hosts: Vec<String>,
}

impl Webhooks {
    pub fn new(hosts: &[String]) -> anyhow::Result<Self> {
        let base = || {
            reqwest::Client::builder()
                .user_agent("Mailmux")
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(10))
                // It could lead anywhere.
                .redirect(reqwest::redirect::Policy::none())
        };
        Ok(Self {
            public: base().dns_resolver(Arc::new(PublicOnly)).build()?,
            own: base().no_proxy().build()?,
            hosts: hosts.iter().map(|h| h.to_ascii_lowercase()).collect(),
        })
    }

    /// The address and the client that may reach it.
    fn allowed(&self, url: &str) -> Option<(Url, &reqwest::Client)> {
        let u = Url::parse(url).ok()?;
        if !matches!(u.scheme(), "http" | "https") || !u.username().is_empty() || u.password().is_some() {
            return None;
        }
        let host = u.host_str()?.to_ascii_lowercase();
        let port = u.port_or_known_default()?;
        if self.hosts.iter().any(|h| *h == host || *h == format!("{host}:{port}")) {
            return Some((u, &self.own));
        }
        // An address literal would skip the resolver's check.
        let public = u.scheme() == "https" && u.port().is_none() && matches!(u.host(), Some(url::Host::Domain(_)));
        public.then_some((u, &self.public))
    }

    pub fn may_call(&self, url: &str) -> bool {
        self.allowed(url).is_some()
    }

    /// Err: the status it answered with, or `blocked` or `unreachable`.
    pub async fn call(&self, url: &str, id: uuid::Uuid, body: &serde_json::Value) -> Result<(), String> {
        let (u, client) = self.allowed(url).ok_or("blocked")?;
        match client.post(u).header("X-Mailmux-Delivery", id.to_string()).json(body).send().await {
            Ok(r) if r.status().is_success() => Ok(()),
            Ok(r) => Err(r.status().as_u16().to_string()),
            Err(e) => {
                tracing::debug!(error = %e.without_url(), "webhook failed");
                Err("unreachable".into())
            }
        }
    }
}

/// Send what waits.
pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            _ = tokio::time::sleep(EVERY) => {}
            _ = shutdown.changed() => return,
        }
        if let Err(e) = round(&st).await {
            tracing::warn!(error = %e, "sending webhooks failed");
        }
    }
}

async fn round(st: &AppState) -> anyhow::Result<()> {
    let mut tx = st.store.system_tx().await?;
    let calls = webhooks::due(&mut tx, BATCH).await?;
    tx.commit().await?;
    let mut answers = futures::stream::iter(calls)
        .map(|c: Call| async move {
            let r = st.webhooks.call(&c.url, c.id, &c.payload).await;
            (c, r)
        })
        .buffer_unordered(AT_ONCE);
    while let Some((call, r)) = answers.next().await {
        let mut tx = st.store.system_tx().await?;
        webhooks::done(&mut tx, &call, r.err().as_deref()).await?;
        tx.commit().await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;
    use axum::routing::post;

    #[test]
    fn public_https_or_a_listed_host() {
        let w = Webhooks::new(&["n8n.lan:5678".into(), "192.168.1.5".into()]).unwrap();
        for ok in ["https://hooks.example/x?k=1", "http://N8N.lan:5678/webhook/a", "http://192.168.1.5/a", "https://192.168.1.5:8123/a"] {
            assert!(w.may_call(ok), "{ok}");
        }
        for bad in [
            "http://hooks.example/x",
            "https://hooks.example:8443/x",
            "https://10.0.0.1/",
            "http://n8n.lan/",
            "https://u:p@hooks.example/",
            "ftp://192.168.1.5/",
            "hooks.example",
        ] {
            assert!(!w.may_call(bad), "{bad}");
        }
    }

    #[tokio::test]
    async fn posts_json_and_follows_nothing() {
        let app = axum::Router::new()
            .route(
                "/ok",
                post(|h: HeaderMap, axum::Json(b): axum::Json<serde_json::Value>| async move {
                    if h.contains_key("x-mailmux-delivery") && b["a"] == 1 { "ok".into_response() } else { axum::http::StatusCode::BAD_REQUEST.into_response() }
                }),
            )
            .route("/moved", post(|| async { axum::response::Redirect::temporary("/ok") }));
        use axum::response::IntoResponse;
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await });
        let body = serde_json::json!({"a": 1});
        let id = uuid::Uuid::nil();
        let w = Webhooks::new(&[addr.to_string()]).unwrap();
        assert_eq!(w.call(&format!("http://{addr}/ok"), id, &body).await, Ok(()));
        assert_eq!(w.call(&format!("http://{addr}/moved"), id, &body).await, Err("307".into()));
        assert_eq!(w.call(&format!("http://{addr}/gone"), id, &body).await, Err("404".into()));
        let none = Webhooks::new(&[]).unwrap();
        assert_eq!(none.call(&format!("http://{addr}/ok"), id, &body).await, Err("blocked".into()));
        // A name that leads to this machine is no public address.
        assert_eq!(none.call("https://localhost/ok", id, &body).await, Err("unreachable".into()));
    }
}
