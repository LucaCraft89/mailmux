//! Mail encrypted to the user's own OpenPGP keys. It is opened when the user
//! reads it and never kept opened: search, rules, assistants and AI features
//! only know that it is encrypted.

use mailmux_core::{MessageId, UserId};
use mailmux_mime::Protected;
use mailmux_signature::secret::{self, OpenError, Opened};
use mailmux_store::messages::MessageRow;
use mailmux_store::private_keys;
use serde::Serialize;

use crate::api::mail::load_raw;
use crate::error::ApiResult;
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
            keys.push(zeroize::Zeroizing::new(dek.decrypt(&k.key_enc, &key_aad(user, &k.fingerprint)).map_err(anyhow::Error::from)?));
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

fn mentions_pgp(raw: &[u8]) -> bool {
    let raw = &raw[..raw.len().min(256 << 10)];
    let has = |what: &[u8]| raw.windows(what.len()).any(|w| w.eq_ignore_ascii_case(what));
    has(b"multipart/encrypted") || has(b"pgp-encrypted") || has(b"BEGIN PGP MESSAGE")
}
