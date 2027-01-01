//! Trust badges: worked out from the message and the address book when it
//! arrives (stored, for the list, search and rules) and again when it is
//! opened (with what is known then). Mail stored before badges existed is
//! filled in here in the background.

use std::collections::BTreeSet;
use std::time::Duration;

use mailmux_core::{AccountId, BlobHash, UserId};
use mailmux_store::{accounts, contacts, messages, Tx};
use tokio::sync::watch;

use crate::keys::blob_aad;
use crate::state::{AppState, Event};

/// Who may vouch for a message's sender, worked out once per message.
#[derive(Debug, Clone, Default)]
pub struct AuthFacts {
    /// The topmost Authentication-Results header is the receiving server's.
    pub auth_results_trusted: bool,
    /// Mailmux's own DKIM check, when it arrived.
    pub dkim_domain: Option<String>,
    /// Certified mail with a valid signature of its provider (see
    /// [`vouched`](Self::vouched)).
    pub certified: bool,
}

impl AuthFacts {
    /// Takes the signature of certified mail into account; costs nothing for
    /// other mail. Blocks for a moment.
    pub fn vouched(mut self, parsed: &mailmux_mime::ParsedMessage, raw: &[u8], roots: &mailmux_signature::smime::Roots) -> Self {
        if parsed.certified.is_some() {
            let from = mailmux_mime::single_from(raw).unwrap_or_default();
            let now = chrono::Utc::now();
            let sent = parsed.date.unwrap_or(now).min(now);
            self.certified = mailmux_mime::protected(raw)
                .map(|p| mailmux_signature::check(&p, &from, sent, &[], roots))
                .is_some_and(|c| c.status == mailmux_signature::Status::Valid);
        }
        self
    }

    /// For a message of `account` (user transaction).
    pub async fn load(
        tx: &mut Tx,
        account: AccountId,
        parsed: &mailmux_mime::ParsedMessage,
        dkim_domain: Option<String>,
    ) -> anyhow::Result<Self> {
        let acc = accounts::get_account(tx, account).await?;
        Ok(Self {
            auth_results_trusted: crate::dkim::auth_results_trusted(
                acc.provider,
                &acc.email,
                parsed.authserv_id().as_deref(),
            ),
            dkim_domain,
            certified: false,
        })
    }

    /// The sender is verified: brand logos may be shown.
    pub fn sender_verified(&self, parsed: &mailmux_mime::ParsedMessage) -> bool {
        (self.auth_results_trusted && parsed.dmarc_pass()) || self.dkim_domain.is_some()
    }

    /// Our own DKIM check is only needed when the header cannot vouch.
    pub fn needs_own_check(&self, parsed: &mailmux_mime::ParsedMessage) -> bool {
        !(self.auth_results_trusted && parsed.dmarc_pass())
    }
}

/// Badge for a parsed message, in the user's transaction.
pub async fn assess(
    tx: &mut Tx,
    parsed: &mailmux_mime::ParsedMessage,
    auth: &AuthFacts,
) -> anyhow::Result<mailmux_mime::Trust> {
    let from = parsed.from.as_ref();
    let addr = from.map(|f| f.address.as_str()).unwrap_or("");
    let name = from.and_then(|f| f.name.as_deref()).unwrap_or("");
    let facts = contacts::sender_facts(tx, addr, name).await?;
    let cx = mailmux_mime::TrustContext {
        own: facts.own,
        sent_to: facts.sent_count > 0,
        // The count includes this message once it is stored.
        earlier_received: (facts.recv_count - 1).max(0),
        same_name_other_address: facts.same_name_other_address,
        known_domains: facts.known_domains,
        own_name: facts.own_name,
        untrusted_auth_results: !auth.auth_results_trusted,
        dkim_domain: auth.dkim_domain.clone(),
        certified: auth.certified,
    };
    Ok(mailmux_mime::assess_trust(parsed, &cx))
}

pub fn level_str(t: &mailmux_mime::Trust) -> &'static str {
    match t.level {
        mailmux_mime::TrustLevel::Suspicious => "suspicious",
        mailmux_mime::TrustLevel::Caution => "caution",
        mailmux_mime::TrustLevel::Normal => "normal",
        mailmux_mime::TrustLevel::Trusted => "trusted",
    }
}

const BATCH: i64 = 100;
const BUSY_PAUSE: Duration = Duration::from_millis(200);
const IDLE: Duration = Duration::from_secs(600);

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    loop {
        let pause = match batch(&st).await {
            Ok(n) if n > 0 => BUSY_PAUSE,
            Ok(_) => IDLE,
            Err(e) => {
                tracing::warn!(error = ?e, "trust badges for older mail failed");
                IDLE
            }
        };
        tokio::select! {
            _ = tokio::time::sleep(pause) => {}
            _ = shutdown.changed() => return,
        }
    }
}

async fn batch(st: &AppState) -> anyhow::Result<usize> {
    let mut tx = st.store.system_tx().await?;
    let todo = messages::untrusted(&mut tx, BATCH).await?;
    tx.commit().await?;
    let mut users = BTreeSet::new();
    for m in &todo {
        let raw = match read(st, m.user, &BlobHash(m.blob_hash.clone())).await {
            Ok(raw) => Some(raw),
            Err(e) => {
                tracing::debug!(message = %m.id.0, error = ?e, "blob unreadable; badge left normal");
                None
            }
        };
        let (level, verified, dkim) = match raw {
            Some(raw) => {
                let raw = std::sync::Arc::new(raw);
                let r2 = raw.clone();
                let parsed = tokio::task::spawn_blocking(move || mailmux_mime::parse(&r2)).await?;
                let mut tx = st.store.user_tx(m.user).await?;
                let mut auth = AuthFacts::load(&mut tx, m.account, &parsed, m.dkim_domain.clone()).await?.vouched(&parsed, &raw, &st.smime_roots);
                // No transaction stays open across the DNS lookups.
                tx.commit().await?;
                // Older mail never had our own check: try it now (a key
                // rotated since only means no answer, never a failure).
                if auth.dkim_domain.is_none() && auth.needs_own_check(&parsed) {
                    let from = parsed.from.as_ref().map(|f| f.address.clone()).unwrap_or_default();
                    auth.dkim_domain = st.dkim.aligned_pass(&raw, &from).await;
                }
                let mut tx = st.store.user_tx(m.user).await?;
                let t = assess(&mut tx, &parsed, &auth).await?;
                tx.commit().await?;
                (level_str(&t), auth.sender_verified(&parsed), auth.dkim_domain)
            }
            None => ("normal", false, None),
        };
        let mut tx = st.store.user_tx(m.user).await?;
        let shows = messages::set_auth(&mut tx, m.id, level, verified, dkim.as_deref()).await?;
        tx.commit().await?;
        if shows {
            users.insert(m.user);
        }
    }
    for user in users {
        st.notify(user, Event::Changed { seq_hint: None });
    }
    Ok(todo.len())
}

pub(crate) async fn read(st: &AppState, user: UserId, hash: &BlobHash) -> anyhow::Result<Vec<u8>> {
    let ct = st.blobs.get(user, hash).await?;
    let dek = st.keys.dek(&st.store, user).await?;
    Ok(dek.decrypt(&ct, &blob_aad(user, hash))?)
}
