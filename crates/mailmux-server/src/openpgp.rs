//! Mail encrypted to the user's own OpenPGP keys. It is opened when the user
//! reads it and never kept opened: search, rules, assistants and AI features
//! only know that it is encrypted.

use mailmux_core::{MessageId, UserId};
use mailmux_mime::Protected;
use mailmux_signature::pgp;
use mailmux_signature::secret::{self, OpenError, Opened};
use mailmux_store::messages::MessageRow;
use mailmux_store::{private_keys, signing_keys};
use serde::Serialize;
use zeroize::Zeroizing;

use crate::api::mail::load_raw;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

pub fn key_aad(user: UserId, fingerprint: &str) -> Vec<u8> {
    format!("mailmux:private-key:{}:{fingerprint}", user.0).into_bytes()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Opened,
    /// The user has no key for it here.
    NoKey,
    /// Nothing protects it from being changed on the way.
    Unprotected,
    /// Changed on the way, or not complete.
    Damaged,
}

/// What became of an encrypted message (docs/dev/api.md, `Encryption`).
#[derive(Debug, Serialize)]
pub struct Encryption {
    pub status: Outcome,
    /// The subject, when the message only has a stand-in for it outside.
    pub subject: Option<String>,
    #[serde(skip)]
    pub opened: Option<Opened>,
}

/// [`load_raw`] for the user's own eyes: a message encrypted to one of their
/// keys comes opened, as if it had never been encrypted.
pub async fn load_open(st: &AppState, user: UserId, id: MessageId) -> ApiResult<(MessageRow, Vec<u8>, Option<Encryption>)> {
    let (row, raw) = load_raw(st, user, id).await?;
    // Cheap for the other 99.9%.
    if !mentions_pgp(&raw) {
        return Ok((row, raw, None));
    }
    let (raw, data) = tokio::task::spawn_blocking(move || {
        let data = match mailmux_mime::protected(&raw) {
            Some(Protected::PgpEncrypted { data }) => Some(data),
            _ => None,
        };
        (raw, data)
    })
    .await
    .map_err(anyhow::Error::from)?;
    let Some(data) = data else { return Ok((row, raw, None)) };
    let mut tx = st.store.user_tx(user).await?;
    let kept = private_keys::list(&mut tx).await?;
    tx.commit().await?;
    let mut keys = Vec::with_capacity(kept.len());
    if !kept.is_empty() {
        let dek = st.keys.dek(&st.store, user).await?;
        for k in &kept {
            keys.push(Zeroizing::new(dek.decrypt(&k.key_enc, &key_aad(user, &k.fingerprint)).map_err(anyhow::Error::from)?));
        }
    }
    let opened = tokio::task::spawn_blocking(move || {
        let keys: Vec<&[u8]> = keys.iter().map(|k| &k[..]).collect();
        let failed = |status| Encryption { status, subject: None, opened: None };
        if keys.is_empty() {
            return (raw, failed(Outcome::NoKey));
        }
        match secret::open(&data, &keys) {
            Ok(o) => match mailmux_mime::with_content(&raw, &o.content) {
                Some((whole, subject)) => (whole, Encryption { status: Outcome::Opened, subject, opened: Some(o) }),
                None => (raw, failed(Outcome::Damaged)),
            },
            Err(OpenError::NoKey) => (raw, failed(Outcome::NoKey)),
            Err(OpenError::Unprotected) => (raw, failed(Outcome::Unprotected)),
            Err(OpenError::Damaged) => (raw, failed(Outcome::Damaged)),
        }
    })
    .await
    .map_err(anyhow::Error::from)?;
    Ok((row, opened.0, Some(opened.1)))
}

/// What it takes to encrypt one message.
pub struct Sealing {
    to: Vec<Vec<u8>>,
    /// Hidden recipients: the message does not name their keys.
    hidden: Vec<Vec<u8>>,
    /// Signs, if the key is for the address that is written from.
    signer: Option<Zeroizing<Vec<u8>>>,
    /// The user's public key, for answers.
    pub autocrypt: String,
}

/// The public half of one of the user's keys, as [`pgp::keys_for`] has it.
fn half(k: &private_keys::PrivateKey) -> Option<Vec<u8>> {
    let address = k.addresses.first()?;
    pgp::keys_for(k.public_key.as_bytes(), address).into_iter().next().map(|k| k.bytes).filter(|k| pgp::can_encrypt_to(k))
}

fn is_for(k: &private_keys::PrivateKey, address: &str) -> bool {
    k.addresses.iter().any(|a| a.eq_ignore_ascii_case(address))
}

/// The key to encrypt to for `address`, among those known here.
async fn known(st: &AppState, user: UserId, own: &[private_keys::PrivateKey], address: &str) -> anyhow::Result<Option<Vec<u8>>> {
    if let Some(k) = own.iter().filter(|k| is_for(k, address)).find_map(half) {
        return Ok(Some(k));
    }
    let mut tx = st.store.user_tx(user).await?;
    let all = signing_keys::of(&mut tx, address).await?;
    tx.commit().await?;
    Ok(all.into_iter().map(|k| k.key).find(|k| pgp::can_encrypt_to(k)))
}

async fn reachable(st: &AppState, user: UserId, own: &[private_keys::PrivateKey], address: &str) -> anyhow::Result<bool> {
    if known(st, user, own, address).await?.is_some() {
        return Ok(true);
    }
    Ok(crate::signatures::look_up(st, user, address).await? && known(st, user, own, address).await?.is_some())
}

/// Which of `addresses` mail cannot be encrypted to. Keys that are not known
/// yet are looked up, which the user asked for by choosing to encrypt.
pub async fn missing(st: &AppState, user: UserId, addresses: &[String]) -> anyhow::Result<Vec<String>> {
    let mut tx = st.store.user_tx(user).await?;
    let own = private_keys::list(&mut tx).await?;
    tx.commit().await?;
    let mut out = Vec::new();
    for some in addresses.chunks(8) {
        let found = futures::future::join_all(some.iter().map(|a| reachable(st, user, &own, a))).await;
        for (a, ok) in some.iter().zip(found) {
            if !ok? {
                out.push(a.clone());
            }
        }
    }
    Ok(out)
}

/// Gathers the keys for a message from `from`. Fails with `pgp_own_key` when
/// the user has none (they could not read their own copy), and with
/// `pgp_no_key: addresses` when somebody else's is missing.
pub async fn sealing(st: &AppState, user: UserId, from: &str, to: &[String], hidden: &[String]) -> ApiResult<Sealing> {
    let everyone: Vec<String> = to.iter().chain(hidden).cloned().collect();
    let without = missing(st, user, &everyone).await?;
    if !without.is_empty() {
        return Err(ApiError::BadRequest(format!("pgp_no_key: {}", without.join(", "))));
    }
    let mut tx = st.store.user_tx(user).await?;
    let own = private_keys::list(&mut tx).await?;
    tx.commit().await?;
    let no_own = || ApiError::BadRequest("pgp_own_key".into());
    let (mine, public) = own.iter().filter(|k| is_for(k, from)).chain(&own).find_map(|k| Some((k, half(k)?))).ok_or_else(no_own)?;
    let signer = if is_for(mine, from) {
        let dek = st.keys.dek(&st.store, user).await?;
        Some(Zeroizing::new(dek.decrypt(&mine.key_enc, &key_aad(user, &mine.fingerprint)).map_err(anyhow::Error::from)?))
    } else {
        None
    };
    let mut keys = (Vec::new(), Vec::new());
    for (list, out) in [(to, &mut keys.0), (hidden, &mut keys.1)] {
        for a in list {
            out.extend(known(st, user, &own, a).await?);
        }
    }
    let autocrypt = if signer.is_some() { autocrypt(from, &public) } else { String::new() };
    keys.0.push(public);
    Ok(Sealing { to: keys.0, hidden: keys.1, signer, autocrypt })
}

impl Sealing {
    /// `content`, a MIME part with its headers, as an armoured message.
    pub async fn seal(self, content: Vec<u8>) -> ApiResult<String> {
        let sealed = tokio::task::spawn_blocking(move || secret::seal(content, &self.to, &self.hidden, self.signer.as_ref().map(|k| &k[..])));
        sealed.await.map_err(anyhow::Error::from)?.ok_or_else(|| anyhow::anyhow!("a message could not be encrypted").into())
    }
}

/// Header that hands the recipients the key to answer with (autocrypt.org);
/// empty for a key too large to travel in a header.
fn autocrypt(address: &str, key: &[u8]) -> String {
    use base64::Engine;
    if key.len() > 6000 {
        return String::new();
    }
    let data = base64::engine::general_purpose::STANDARD.encode(key);
    let mut out = format!("Autocrypt: addr={address}; prefer-encrypt=mutual; keydata=");
    for line in data.as_bytes().chunks(74) {
        out.push_str("\r\n ");
        out.push_str(&String::from_utf8_lossy(line));
    }
    out + "\r\n"
}

fn mentions_pgp(raw: &[u8]) -> bool {
    let raw = &raw[..raw.len().min(256 << 10)];
    let has = |what: &[u8]| raw.windows(what.len()).any(|w| w.eq_ignore_ascii_case(what));
    has(b"multipart/encrypted") || has(b"pgp-encrypted") || has(b"BEGIN PGP MESSAGE")
}
