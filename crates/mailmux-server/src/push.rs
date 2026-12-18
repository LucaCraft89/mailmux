//! Push notifications over Web Push (RFC 8030, RFC 8291 encryption, RFC 8292
//! VAPID). Browsers subscribe through their vendor's push service; Android
//! subscribes through a UnifiedPush distributor, which accepts the same
//! requests. Nothing here depends on Google or Firebase.
//!
//! Every push is a content-free wake-up (plan: "Every push is a content-free
//! wake-up"): an event type and counts, never senders or subjects. Clients
//! fetch details from the server. New-mail pushes are coalesced per user, so
//! a burst (or catching up after downtime) gives one "N new messages".

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use mailmux_core::UserId;
use mailmux_store::push::{self, PushSubscription};
use serde::Serialize;
use tokio::sync::{mpsc, OnceCell};
use web_push_native::jwt_simple::algorithms::{ECDSAP256PublicKeyLike, ES256KeyPair};
use web_push_native::{p256, Auth, WebPushBuilder};

use crate::keys::setting_aad;
use crate::state::AppState;

const VAPID_KEY: &str = "push.vapid";
/// Wait this long after the first new mail before pushing, to coalesce bursts.
const COALESCE: Duration = Duration::from_secs(5);
/// How long a push service keeps an undelivered message (device offline).
const TTL: Duration = Duration::from_secs(24 * 3600);
/// Consecutive delivery failures after which a subscription is dropped.
const MAX_FAILURES: i32 = 10;

/// What a push says. Serialized as the (encrypted) payload.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PushEvent {
    NewMail { count: u64 },
    AccountNeedsReauth { account_id: uuid::Uuid },
    Test,
}

enum Cmd {
    NewMail(UserId, u64),
    Now(UserId, PushEvent),
}

/// Handle used by the rest of the server; cheap to clone.
#[derive(Clone)]
pub struct Pusher {
    tx: mpsc::UnboundedSender<Cmd>,
    vapid: Arc<OnceCell<Arc<ES256KeyPair>>>,
    http: reqwest::Client,
}

pub struct PushWorker {
    rx: mpsc::UnboundedReceiver<Cmd>,
}

pub fn channel() -> (Pusher, PushWorker) {
    let (tx, rx) = mpsc::unbounded_channel();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(10))
        // Push services answer directly; never follow a redirect with our VAPID token.
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("mailmux/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("http client");
    (Pusher { tx, vapid: Arc::new(OnceCell::new()), http }, PushWorker { rx })
}

impl Pusher {
    /// New mail arrived for `user` (coalesced).
    pub fn new_mail(&self, user: UserId, count: u64) {
        if count > 0 {
            let _ = self.tx.send(Cmd::NewMail(user, count));
        }
    }

    /// Send an event right away.
    pub fn send(&self, user: UserId, event: PushEvent) {
        let _ = self.tx.send(Cmd::Now(user, event));
    }

    /// The server's VAPID key pair, created on first use and stored encrypted.
    pub async fn vapid(&self, st: &AppState) -> anyhow::Result<Arc<ES256KeyPair>> {
        let kp = self
            .vapid
            .get_or_try_init(|| async {
                let dek = st.keys.system_dek(&st.store).await?;
                let fresh = dek.encrypt(&ES256KeyPair::generate().to_bytes(), &setting_aad(VAPID_KEY))?;
                let stored = st.store.put_setting_if_absent(VAPID_KEY, &fresh).await?;
                let raw = dek.decrypt(&stored, &setting_aad(VAPID_KEY))?;
                let kp = ES256KeyPair::from_bytes(&raw).map_err(|e| anyhow::anyhow!("bad VAPID key: {e}"))?;
                Ok::<_, anyhow::Error>(Arc::new(kp))
            })
            .await?;
        Ok(kp.clone())
    }

    /// Public VAPID key as clients pass it to `pushManager.subscribe`
    /// (`applicationServerKey`): uncompressed P-256 point, base64url.
    pub async fn public_key(&self, st: &AppState) -> anyhow::Result<String> {
        let kp = self.vapid(st).await?;
        Ok(B64.encode(kp.public_key().public_key().to_bytes_uncompressed()))
    }

    /// Deliver `event` to every subscription of `user`. Returns (delivered, failed).
    pub async fn deliver(&self, st: &AppState, user: UserId, event: &PushEvent) -> anyhow::Result<(usize, usize)> {
        let subs = {
            let mut tx = st.store.user_tx(user).await?;
            let s = push::list(&mut tx).await?;
            tx.commit().await?;
            s
        };
        if subs.is_empty() {
            return Ok((0, 0));
        }
        let kp = self.vapid(st).await?;
        let contact = vapid_contact(st);
        let body = serde_json::to_vec(event)?;
        let urgency = match event {
            PushEvent::NewMail { .. } | PushEvent::Test => "normal",
            PushEvent::AccountNeedsReauth { .. } => "high",
        };
        let (mut ok, mut failed) = (0, 0);
        for sub in subs {
            let outcome = self.deliver_one(&sub, &kp, &contact, &body, urgency).await;
            let delivered = matches!(outcome, Outcome::Delivered);
            match &outcome {
                Outcome::Delivered => ok += 1,
                Outcome::Gone => {
                    tracing::info!(subscription = %sub.id, "push subscription expired; removing");
                    failed += 1
                }
                Outcome::Failed(why) => {
                    tracing::warn!(subscription = %sub.id, %why, "push delivery failed");
                    failed += 1
                }
            }
            let r: anyhow::Result<()> = async {
                let mut tx = st.store.user_tx(user).await?;
                if matches!(outcome, Outcome::Gone) {
                    push::delete(&mut tx, sub.id).await?;
                } else {
                    push::record_result(&mut tx, sub.id, delivered, MAX_FAILURES).await?;
                }
                tx.commit().await?;
                Ok(())
            }
            .await;
            if let Err(e) = r {
                tracing::error!(error = ?e, "could not record push result");
            }
        }
        Ok((ok, failed))
    }

    async fn deliver_one(&self, sub: &PushSubscription, kp: &ES256KeyPair, contact: &str, body: &[u8], urgency: &str) -> Outcome {
        let req = match build_request(sub, kp, contact, body) {
            Ok(r) => r,
            // A subscription whose keys do not parse can never work.
            Err(e) => return Outcome::Failed(format!("invalid subscription: {e}")),
        };
        let (parts, body) = req.into_parts();
        let mut rb = self.http.post(parts.uri.to_string()).body(body).header("Urgency", urgency);
        for (k, v) in &parts.headers {
            rb = rb.header(k.as_str(), v.as_bytes());
        }
        match rb.send().await {
            Ok(r) if r.status().is_success() => Outcome::Delivered,
            // RFC 8030 §7.3: the subscription is gone for good.
            Ok(r) if r.status() == 404 || r.status() == 410 => Outcome::Gone,
            Ok(r) => Outcome::Failed(format!("push service answered {}", r.status())),
            Err(e) => Outcome::Failed(e.without_url().to_string()),
        }
    }
}

enum Outcome {
    Delivered,
    Gone,
    Failed(String),
}

fn build_request(sub: &PushSubscription, kp: &ES256KeyPair, contact: &str, body: &[u8]) -> anyhow::Result<http::Request<Vec<u8>>> {
    let ua_public = p256::PublicKey::from_sec1_bytes(&B64.decode(sub.p256dh.trim_end_matches('='))?)?;
    let auth = Auth::try_from(B64.decode(sub.auth.trim_end_matches('='))?.as_slice())?;
    let req = WebPushBuilder::new(sub.endpoint.parse()?, ua_public, auth)
        .with_valid_duration(TTL)
        .with_vapid(kp, contact)
        .build(body.to_vec())
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(req)
}

/// VAPID `sub` claim: how a push service can reach the operator.
fn vapid_contact(st: &AppState) -> String {
    match &st.config.public_url {
        Some(u) if u.starts_with("https://") => u.trim_end_matches('/').to_string(),
        _ => "mailto:postmaster@localhost".to_string(),
    }
}

/// Check what a client wants to subscribe before storing it.
pub fn validate_subscription(endpoint: &str, p256dh: &str, auth: &str) -> Result<(), String> {
    let url = reqwest::Url::parse(endpoint).map_err(|_| "endpoint is not a URL".to_string())?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if url.scheme() != "https" && !(url.scheme() == "http" && local) {
        return Err("endpoint must use https".into());
    }
    if endpoint.len() > 2048 {
        return Err("endpoint is too long".into());
    }
    let key = B64.decode(p256dh.trim_end_matches('=')).map_err(|_| "p256dh is not base64url".to_string())?;
    p256::PublicKey::from_sec1_bytes(&key).map_err(|_| "p256dh is not a P-256 public key".to_string())?;
    let a = B64.decode(auth.trim_end_matches('=')).map_err(|_| "auth is not base64url".to_string())?;
    if a.len() != 16 {
        return Err("auth must be 16 bytes".into());
    }
    Ok(())
}

impl PushWorker {
    /// Coalesce new-mail notifications per user and deliver everything.
    pub async fn run(mut self, st: AppState, mut shutdown: tokio::sync::watch::Receiver<bool>) {
        let mut pending: HashMap<UserId, (u64, tokio::time::Instant)> = HashMap::new();
        loop {
            let next_due = pending.values().map(|(_, t)| *t).min();
            let sleep = async {
                match next_due {
                    Some(t) => tokio::time::sleep_until(t).await,
                    None => std::future::pending::<()>().await,
                }
            };
            tokio::select! {
                cmd = self.rx.recv() => match cmd {
                    Some(Cmd::NewMail(u, n)) => {
                        let e = pending.entry(u).or_insert((0, tokio::time::Instant::now() + COALESCE));
                        e.0 += n;
                    }
                    Some(Cmd::Now(u, ev)) => spawn_deliver(&st, u, ev),
                    None => return,
                },
                _ = sleep => {
                    let now = tokio::time::Instant::now();
                    let due: Vec<UserId> = pending.iter().filter(|(_, (_, t))| *t <= now).map(|(u, _)| *u).collect();
                    for u in due {
                        if let Some((count, _)) = pending.remove(&u) {
                            spawn_deliver(&st, u, PushEvent::NewMail { count });
                        }
                    }
                }
                _ = shutdown.changed() => return,
            }
        }
    }
}

fn spawn_deliver(st: &AppState, user: UserId, ev: PushEvent) {
    let st = st.clone();
    tokio::spawn(async move {
        if let Err(e) = st.push.deliver(&st, user, &ev).await {
            tracing::error!(error = ?e, "push delivery failed");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payloads_are_content_free() {
        assert_eq!(serde_json::to_string(&PushEvent::NewMail { count: 3 }).unwrap(), r#"{"type":"new_mail","count":3}"#);
        assert_eq!(serde_json::to_string(&PushEvent::Test).unwrap(), r#"{"type":"test"}"#);
    }

    #[test]
    fn subscription_validation() {
        let kp = p256::SecretKey::from_slice(&rand::random::<[u8; 32]>()).unwrap();
        let pubkey = B64.encode(kp.public_key().to_sec1_bytes());
        let auth = B64.encode([7u8; 16]);
        assert!(validate_subscription("https://push.example/abc", &pubkey, &auth).is_ok());
        assert!(validate_subscription("http://push.example/abc", &pubkey, &auth).is_err());
        assert!(validate_subscription("http://localhost:9/x", &pubkey, &auth).is_ok());
        assert!(validate_subscription("https://push.example/abc", "AAAA", &auth).is_err());
        assert!(validate_subscription("https://push.example/abc", &pubkey, &B64.encode([1u8; 8])).is_err());
    }

    #[test]
    fn encrypted_request_has_vapid_and_ece_headers() {
        let ua = p256::SecretKey::from_slice(&rand::random::<[u8; 32]>()).unwrap();
        let sub = PushSubscription {
            id: uuid::Uuid::now_v7(),
            user_id: UserId::new(),
            kind: "webpush".into(),
            endpoint: "https://push.example/sub/1".into(),
            p256dh: B64.encode(ua.public_key().to_sec1_bytes()),
            auth: B64.encode([9u8; 16]),
            device_name: String::new(),
            created_at: chrono::Utc::now(),
            last_success_at: None,
            failures: 0,
        };
        let kp = ES256KeyPair::generate();
        let req = build_request(&sub, &kp, "mailto:a@b.c", br#"{"type":"test"}"#).unwrap();
        let h = req.headers();
        assert_eq!(h["content-encoding"], "aes128gcm");
        assert!(h["authorization"].to_str().unwrap().starts_with("vapid t="));
        assert!(h.contains_key("ttl"));
        // The plaintext never appears in the body.
        assert!(!req.body().windows(4).any(|w| w == b"test"));
        // And the subscriber can decrypt it.
        let plain = web_push_native::decrypt(req.body().clone(), &ua, &[9u8; 16]).unwrap();
        assert_eq!(plain, br#"{"type":"test"}"#);
    }
}
