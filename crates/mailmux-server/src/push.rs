//! Push notifications over Web Push (RFC 8030, RFC 8291 encryption, RFC 8292
//! VAPID). Browsers subscribe through their vendor's push service; Android
//! subscribes through a UnifiedPush distributor, which accepts the same
//! requests. An Android phone can also keep a connection to this server
//! itself; what is for it then waits in the database until it has it.
//! Nothing here depends on Google or Firebase.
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
use chrono::Utc;
use mailmux_store::push::{self, PushSubscription};
use mailmux_store::quiet::{self, Held};
use serde::Serialize;
use tokio::sync::{broadcast, mpsc, OnceCell};
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use web_push_native::{Auth, WebPushBuilder};

use crate::keys::setting_aad;
use crate::state::{AppState, Event};

const VAPID_KEY: &str = "push.vapid";
/// Wait this long after the first new mail before pushing, to coalesce bursts.
const COALESCE: Duration = Duration::from_secs(2);
/// How long a push service keeps an undelivered message (device offline).
const TTL: Duration = Duration::from_secs(24 * 3600);
/// Consecutive delivery failures after which a subscription is dropped.
const MAX_FAILURES: i32 = 10;

/// What a push says. Serialized as the (encrypted) payload.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PushEvent {
    NewMail { count: u64 },
    /// Snoozed conversations came back to the inbox.
    SnoozeEnded { count: u64 },
    /// Nobody answered messages the user wanted an answer to.
    NoAnswer { count: u64 },
    AccountNeedsReauth { account_id: uuid::Uuid },
    /// An assistant asks to send a message or to delete mail.
    ApprovalNeeded,
    /// The overview of the day's mail is there.
    DigestReady,
    /// A queued message was not sent and needs the user.
    NotSent,
    /// To admins: the server's disk is running out, or did (`full`).
    DiskSpace { full: bool },
    /// Someone signed in to the user's account.
    NewLogin,
    Test,
}

enum Cmd {
    /// How many, and how many of them a rule always notifies about.
    NewMail(UserId, u64, u64),
    Now(UserId, PushEvent),
}

/// Handle used by the rest of the server; cheap to clone.
#[derive(Clone)]
pub struct Pusher {
    tx: mpsc::UnboundedSender<Cmd>,
    vapid: Arc<OnceCell<Arc<SigningKey>>>,
    http: reqwest::Client,
    /// Users for whom something new waits, see `mailmux_store::push::queue`.
    waiting: broadcast::Sender<UserId>,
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
    let (waiting, _) = broadcast::channel(256);
    (Pusher { tx, vapid: Arc::new(OnceCell::new()), http, waiting }, PushWorker { rx })
}

impl Pusher {
    /// New mail arrived for `user` (coalesced); `loud` of it is notified
    /// about in quiet hours too.
    pub fn new_mail(&self, user: UserId, count: u64, loud: u64) {
        if count > 0 {
            tracing::debug!(count, "new mail to notify about");
            let _ = self.tx.send(Cmd::NewMail(user, count, loud));
        }
    }

    /// Send an event right away.
    pub fn send(&self, user: UserId, event: PushEvent) {
        let _ = self.tx.send(Cmd::Now(user, event));
    }

    /// Tells whom something new waits for that their phones fetch themselves.
    pub fn listen(&self) -> broadcast::Receiver<UserId> {
        self.waiting.subscribe()
    }

    /// The phones of `user` look whether they are still to listen.
    pub fn look(&self, user: UserId) {
        let _ = self.waiting.send(user);
    }

    /// Leaves `event` for a phone that keeps its own connection.
    async fn queue(&self, st: &AppState, sub: &PushSubscription, event: &PushEvent) -> anyhow::Result<bool> {
        let mut tx = st.store.user_tx(sub.user_id).await?;
        let live = push::queue(&mut tx, sub.id, &serde_json::to_value(event)?).await?;
        tx.commit().await?;
        let _ = self.waiting.send(sub.user_id);
        Ok(live)
    }

    /// The server's VAPID key pair, created on first use and stored encrypted.
    /// Stored as the raw 32-byte P-256 scalar.
    pub async fn vapid(&self, st: &AppState) -> anyhow::Result<Arc<SigningKey>> {
        let kp = self
            .vapid
            .get_or_try_init(|| async {
                let dek = st.keys.system_dek(&st.store).await?;
                let fresh = dek.encrypt(&random_scalar()?.to_bytes(), &setting_aad(VAPID_KEY))?;
                let stored = st.store.put_setting_if_absent(VAPID_KEY, &fresh).await?;
                let raw = dek.decrypt(&stored, &setting_aad(VAPID_KEY))?;
                let key = SigningKey::from_slice(&raw).map_err(|e| anyhow::anyhow!("bad VAPID key: {e}"))?;
                Ok::<_, anyhow::Error>(Arc::new(key))
            })
            .await?;
        Ok(kp.clone())
    }

    /// Public VAPID key as clients pass it to `pushManager.subscribe`
    /// (`applicationServerKey`): uncompressed P-256 point, base64url.
    pub async fn public_key(&self, st: &AppState) -> anyhow::Result<String> {
        let kp = self.vapid(st).await?;
        Ok(public_key_b64(&kp))
    }

    /// Deliver `event` to every subscription of `user`, and to the apps that
    /// are connected. Returns (delivered, failed) of the subscriptions.
    pub async fn deliver(&self, st: &AppState, user: UserId, event: &PushEvent) -> anyhow::Result<(usize, usize)> {
        st.notify(user, Event::Notice { notice: event.clone() });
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
            PushEvent::NewMail { .. } | PushEvent::SnoozeEnded { .. } | PushEvent::NoAnswer { .. } | PushEvent::DigestReady | PushEvent::Test => "normal",
            PushEvent::AccountNeedsReauth { .. } | PushEvent::ApprovalNeeded | PushEvent::NotSent | PushEvent::DiskSpace { .. } | PushEvent::NewLogin => "high",
        };
        let (mut ok, mut failed) = (0, 0);
        for sub in subs {
            let outcome = if sub.kind == push::APP {
                match self.queue(st, &sub, event).await {
                    Ok(true) => Outcome::Delivered,
                    Ok(false) => Outcome::Gone,
                    Err(e) => Outcome::Failed(e.to_string()),
                }
            } else {
                self.deliver_one(&sub, &kp, &contact, &body, urgency).await
            };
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

    async fn deliver_one(&self, sub: &PushSubscription, kp: &SigningKey, contact: &str, body: &[u8], urgency: &str) -> Outcome {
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

fn random_scalar() -> anyhow::Result<SigningKey> {
    // A random 32-byte string is a valid scalar with overwhelming probability.
    for _ in 0..8 {
        if let Ok(k) = SigningKey::from_slice(&rand::random::<[u8; 32]>()) {
            return Ok(k);
        }
    }
    anyhow::bail!("could not generate a VAPID key")
}

/// Uncompressed public key, base64url (`applicationServerKey`, VAPID `k=`).
fn public_key_b64(kp: &SigningKey) -> String {
    B64.encode(kp.verifying_key().to_sec1_point(false).as_bytes())
}

/// RFC 8292 `Authorization: vapid t=<ES256 JWT>, k=<public key>`.
fn vapid_header(endpoint: &http::Uri, kp: &SigningKey, contact: &str) -> anyhow::Result<String> {
    let scheme = endpoint.scheme_str().ok_or_else(|| anyhow::anyhow!("endpoint has no scheme"))?;
    let authority = endpoint.authority().ok_or_else(|| anyhow::anyhow!("endpoint has no host"))?;
    // Push services reject tokens valid for more than 24 h.
    let exp = chrono::Utc::now().timestamp() + 12 * 3600;
    let header = B64.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
    let claims = B64.encode(serde_json::to_vec(&serde_json::json!({
        "aud": format!("{scheme}://{authority}"),
        "exp": exp,
        "sub": contact,
    }))?);
    let signing_input = format!("{header}.{claims}");
    let sig: Signature = kp.sign(signing_input.as_bytes());
    Ok(format!("vapid t={signing_input}.{}, k={}", B64.encode(sig.to_bytes()), public_key_b64(kp)))
}

fn build_request(sub: &PushSubscription, kp: &SigningKey, contact: &str, body: &[u8]) -> anyhow::Result<http::Request<Vec<u8>>> {
    let ua_public = web_push_native::p256::PublicKey::from_sec1_bytes(&B64.decode(sub.p256dh.trim_end_matches('='))?)?;
    let auth = Auth::try_from(B64.decode(sub.auth.trim_end_matches('='))?.as_slice())?;
    let endpoint: http::Uri = sub.endpoint.parse()?;
    let mut req = WebPushBuilder::new(endpoint.clone(), ua_public, auth)
        .with_valid_duration(TTL)
        .build(body.to_vec())
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    req.headers_mut().insert(http::header::AUTHORIZATION, vapid_header(&endpoint, kp, contact)?.parse()?);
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
    web_push_native::p256::PublicKey::from_sec1_bytes(&key).map_err(|_| "p256dh is not a P-256 public key".to_string())?;
    let a = B64.decode(auth.trim_end_matches('=')).map_err(|_| "auth is not base64url".to_string())?;
    if a.len() != 16 {
        return Err("auth must be 16 bytes".into());
    }
    Ok(())
}

impl PushWorker {
    /// Coalesce new-mail notifications per user and deliver everything.
    pub async fn run(mut self, st: AppState, mut shutdown: tokio::sync::watch::Receiver<bool>) {
        let mut pending: HashMap<UserId, (u64, u64, tokio::time::Instant)> = HashMap::new();
        loop {
            let next_due = pending.values().map(|(_, _, t)| *t).min();
            let sleep = async {
                match next_due {
                    Some(t) => tokio::time::sleep_until(t).await,
                    None => std::future::pending::<()>().await,
                }
            };
            tokio::select! {
                cmd = self.rx.recv() => match cmd {
                    Some(Cmd::NewMail(u, n, loud)) => {
                        let e = pending.entry(u).or_insert((0, 0, tokio::time::Instant::now() + COALESCE));
                        e.0 += n;
                        e.1 += loud;
                    }
                    Some(Cmd::Now(u, ev)) => spawn_deliver(&st, u, ev, 0),
                    None => return,
                },
                _ = sleep => {
                    let now = tokio::time::Instant::now();
                    let due: Vec<UserId> = pending.iter().filter(|(_, (_, _, t))| *t <= now).map(|(u, _)| *u).collect();
                    for u in due {
                        if let Some((count, loud, _)) = pending.remove(&u) {
                            spawn_deliver(&st, u, PushEvent::NewMail { count }, loud);
                        }
                    }
                }
                _ = shutdown.changed() => return,
            }
        }
    }
}

/// What of `ev` can wait for the end of the quiet hours. The rest is for a
/// time the user chose, needs them now, or is what they are waiting for.
fn can_wait(ev: &PushEvent, loud: u64) -> Option<Held> {
    match ev {
        PushEvent::NewMail { count } => Some(Held { mail: count.saturating_sub(loud), ..Default::default() }),
        PushEvent::NoAnswer { count } => Some(Held { answers: *count, ..Default::default() }),
        PushEvent::AccountNeedsReauth { account_id } => Some(Held { reauth: vec![*account_id], ..Default::default() }),
        PushEvent::SnoozeEnded { .. }
        | PushEvent::ApprovalNeeded
        | PushEvent::DigestReady
        | PushEvent::NotSent
        | PushEvent::DiskSpace { .. }
        | PushEvent::NewLogin
        | PushEvent::Test => None,
    }
}

/// Whether it is quiet for `user` now, and `held` was kept for later.
async fn hold(st: &AppState, user: UserId, held: &Held) -> anyhow::Result<bool> {
    let mut tx = st.store.user_tx(user).await?;
    let quiet = quiet::hold(&mut tx, held, Utc::now()).await?;
    tx.commit().await?;
    Ok(quiet)
}

/// Lets apps see the messages of a notification that goes out now.
async fn show(st: &AppState, user: UserId, loud_only: bool) -> anyhow::Result<()> {
    let mut tx = st.store.user_tx(user).await?;
    let newest = mailmux_store::notices::show(&mut tx, loud_only).await?;
    tx.commit().await?;
    if let Some(date) = newest {
        // By the sender's clock. For whoever wonders where the time goes.
        tracing::info!(secs_since_sent = (Utc::now() - date).num_seconds(), "notification about new mail");
    }
    Ok(())
}

/// Sends what waited once the quiet hours are over.
pub async fn end_quiet(st: AppState, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    loop {
        if let Err(e) = release(&st).await {
            tracing::warn!(error = ?e, "notifications that waited for the end of quiet hours could not be sent");
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(30)) => {}
            _ = shutdown.changed() => return,
        }
    }
}

async fn release(st: &AppState) -> anyhow::Result<()> {
    let mut tx = st.store.system_tx().await?;
    let over = quiet::over(&mut tx, Utc::now()).await?;
    tx.commit().await?;
    for user in over {
        let mut tx = st.store.user_tx(user).await?;
        let held = quiet::release(&mut tx).await?;
        tx.commit().await?;
        if held.mail > 0 {
            st.push.send(user, PushEvent::NewMail { count: held.mail });
        }
        if held.answers > 0 {
            st.push.send(user, PushEvent::NoAnswer { count: held.answers });
        }
        for account_id in held.reauth {
            st.push.send(user, PushEvent::AccountNeedsReauth { account_id });
        }
    }
    Ok(())
}

fn spawn_deliver(st: &AppState, user: UserId, mut ev: PushEvent, loud: u64) {
    let st = st.clone();
    tokio::spawn(async move {
        let mut loud_only = false;
        if let Some(held) = can_wait(&ev, loud) {
            match hold(&st, user, &held).await {
                Ok(true) if loud == 0 => return,
                Ok(true) => {
                    ev = PushEvent::NewMail { count: loud };
                    loud_only = true;
                }
                Ok(false) => {}
                Err(e) => tracing::warn!(error = ?e, "cannot tell whether it is quiet; notifying"),
            }
        }
        if matches!(ev, PushEvent::NewMail { .. }) {
            if let Err(e) = show(&st, user, loud_only).await {
                tracing::warn!(error = ?e, "apps cannot tell what the notification is for");
            }
        }
        if let Err(e) = st.push.deliver(&st, user, &ev).await {
            tracing::error!(error = ?e, "push delivery failed");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn some_notifications_can_wait() {
        assert_eq!(can_wait(&PushEvent::NewMail { count: 3 }, 1).unwrap().mail, 2);
        assert_eq!(can_wait(&PushEvent::NoAnswer { count: 2 }, 0).unwrap().answers, 2);
        for ev in [PushEvent::SnoozeEnded { count: 1 }, PushEvent::NotSent, PushEvent::DigestReady, PushEvent::ApprovalNeeded] {
            assert!(can_wait(&ev, 0).is_none(), "{ev:?}");
        }
    }

    #[test]
    fn payloads_are_content_free() {
        assert_eq!(serde_json::to_string(&PushEvent::NewMail { count: 3 }).unwrap(), r#"{"type":"new_mail","count":3}"#);
        assert_eq!(serde_json::to_string(&PushEvent::Test).unwrap(), r#"{"type":"test"}"#);
    }

    #[test]
    fn subscription_validation() {
        let kp = web_push_native::p256::SecretKey::from_slice(&rand::random::<[u8; 32]>()).unwrap();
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
        let ua = web_push_native::p256::SecretKey::from_slice(&rand::random::<[u8; 32]>()).unwrap();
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
        let kp = random_scalar().unwrap();
        let req = build_request(&sub, &kp, "mailto:a@b.c", br#"{"type":"test"}"#).unwrap();
        let h = req.headers();
        assert_eq!(h["content-encoding"], "aes128gcm");
        // VAPID: the JWT verifies with the advertised key and names the push origin.
        let auth = h["authorization"].to_str().unwrap();
        let rest = auth.strip_prefix("vapid t=").unwrap();
        let (jwt, k) = rest.split_once(", k=").unwrap();
        assert_eq!(k, public_key_b64(&kp));
        let (signed, sig) = jwt.rsplit_once('.').unwrap();
        let sig = Signature::from_slice(&B64.decode(sig).unwrap()).unwrap();
        use p256::ecdsa::signature::Verifier;
        kp.verifying_key().verify(signed.as_bytes(), &sig).unwrap();
        let claims: serde_json::Value = serde_json::from_slice(&B64.decode(signed.split('.').nth(1).unwrap()).unwrap()).unwrap();
        assert_eq!(claims["aud"], "https://push.example");
        assert_eq!(claims["sub"], "mailto:a@b.c");
        assert!(h.contains_key("ttl"));
        // The plaintext never appears in the body.
        assert!(!req.body().windows(4).any(|w| w == b"test"));
        // And the subscriber can decrypt it.
        let plain = web_push_native::decrypt(req.body().clone(), &ua, &[9u8; 16]).unwrap();
        assert_eq!(plain, br#"{"type":"test"}"#);
    }
}
