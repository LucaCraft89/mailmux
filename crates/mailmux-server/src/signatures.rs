//! S/MIME and OpenPGP signatures on received mail: checked when a message is
//! opened, with nothing sent anywhere. An OpenPGP key must be known for that.
//! It is looked up when the user asks: at the address's own domain (Web Key
//! Directory), then at keys.openpgp.org, which mails an address before it
//! lists a key under it. Known keys are looked up again once a week, whoever
//! reads what, so that withdrawn ones are noticed.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use chrono::Utc;
use mailmux_core::UserId;
use mailmux_signature::{pgp, secret::Opened, smime::Roots, Check, Kind};
use mailmux_store::messages::MessageRow;
use mailmux_store::private_keys;
use mailmux_store::signing_keys::{self, SigningKey};
use reqwest::Url;
use serde::Serialize;
use sha1::{Digest, Sha1};
use tokio::sync::watch;

use crate::openpgp::Encryption;
use crate::state::AppState;

const HOUR: Duration = Duration::from_secs(3600);
const PER_ROUND: i64 = 50;

#[derive(Debug, Serialize)]
pub struct SignatureView {
    #[serde(flatten)]
    pub check: Check,
    /// Where the OpenPGP key came from: `domain`, `keyserver`, `user` or
    /// `earlier` (see `signing_keys`); `own` for the user's.
    pub key_source: Option<String>,
}

/// The authorities that vouch for S/MIME certificates.
pub fn roots(file: Option<&Path>) -> anyhow::Result<Roots> {
    let Some(file) = file else { return Ok(Roots::default()) };
    let pem = std::fs::read(file).with_context(|| format!("MAILMUX_SMIME_CA_FILE {}", file.display()))?;
    Roots::default().and(&pem).map_err(|e| anyhow::anyhow!("MAILMUX_SMIME_CA_FILE {}: {e}", file.display()))
}

/// Checks a message's signature; None when it has none. One inside an
/// encrypted message counts once that is opened (`raw` is, then).
pub async fn check(st: &AppState, user: UserId, row: &MessageRow, raw: &Arc<Vec<u8>>, encryption: Option<&Arc<Encryption>>) -> anyhow::Result<Option<SignatureView>> {
    check_with(st, user, row, raw, encryption, None).await
}

/// The key that came with the message, if it made the signature: the user
/// may want to take it for the sender's.
pub async fn enclosed(st: &AppState, user: UserId, row: &MessageRow, raw: &Arc<Vec<u8>>, encryption: Option<&Arc<Encryption>>) -> anyhow::Result<Option<pgp::Key>> {
    let (r, from) = (raw.clone(), row.from_addr.clone());
    let keys = tokio::task::spawn_blocking(move || {
        let files = mailmux_mime::enclosed_keys(&r, &from);
        files.iter().flat_map(|f| pgp::keys_for(f, &from)).take(5).collect::<Vec<_>>()
    });
    for k in keys.await? {
        let try_it = SigningKey { fingerprint: k.fingerprint.clone(), key: k.bytes.clone(), source: "user".into() };
        let view = check_with(st, user, row, raw, encryption, Some(try_it)).await?;
        if view.is_some_and(|v| v.check.status == mailmux_signature::Status::Valid && v.check.key.as_ref() == Some(&k.fingerprint)) {
            return Ok(Some(k));
        }
    }
    Ok(None)
}

async fn check_with(st: &AppState, user: UserId, row: &MessageRow, raw: &Arc<Vec<u8>>, encryption: Option<&Arc<Encryption>>, also: Option<SigningKey>) -> anyhow::Result<Option<SignatureView>> {
    let r = raw.clone();
    let inside = encryption.filter(|e| e.opened.as_ref().is_some_and(Opened::is_signed)).cloned();
    let p = tokio::task::spawn_blocking(move || mailmux_mime::protected(&r)).await?;
    if p.is_none() && inside.is_none() {
        return Ok(None);
    }
    let mut tx = st.store.user_tx(user).await?;
    let mut known = signing_keys::of(&mut tx, &row.from_addr).await?;
    known.extend(also);
    // The user's own mail is signed with their own key.
    for k in private_keys::list(&mut tx).await? {
        let half = pgp::keys_for(k.public_key.as_bytes(), &row.from_addr).into_iter().next();
        known.extend(half.map(|h| SigningKey { fingerprint: h.fingerprint, key: h.bytes, source: "own".into() }));
    }
    tx.commit().await?;
    let now = Utc::now();
    let (st, raw, received) = (st.clone(), raw.clone(), row.date.unwrap_or(now).min(now));
    let view = tokio::task::spawn_blocking(move || {
        let keys: Vec<Vec<u8>> = known.iter().map(|k| k.key.clone()).collect();
        // One From, or it is not clear whose signature it should be.
        let from = mailmux_mime::single_from(&raw).unwrap_or_default();
        let sealed = inside.as_ref().and_then(|e| e.opened.as_ref()?.check(&from, received, &keys));
        let check = sealed.or_else(|| Some(mailmux_signature::check(p.as_ref()?, &from, received, &keys, &st.smime_roots)))?;
        let source = known.into_iter().find(|k| check.kind == Kind::Openpgp && Some(&k.fingerprint) == check.key.as_ref());
        Some(SignatureView { check, key_source: source.map(|k| k.source) })
    });
    Ok(view.await?)
}

/// Looks up the keys of `address` and keeps them. False when none is
/// published.
pub async fn look_up(st: &AppState, user: UserId, address: &str) -> anyhow::Result<bool> {
    for (source, url) in places(address) {
        let Some(file) = st.web.key(url).await else { continue };
        let a = address.to_string();
        let keys = tokio::task::spawn_blocking(move || pgp::keys_for(&file, &a)).await?;
        if keys.is_empty() {
            continue;
        }
        let mut tx = st.store.user_tx(user).await?;
        for k in keys {
            let k = SigningKey { fingerprint: k.fingerprint, key: k.bytes, source: source.into() };
            signing_keys::keep(&mut tx, user, address, &k).await?;
        }
        tx.commit().await?;
        return Ok(true);
    }
    Ok(false)
}

/// Where a key for `address` may be published, best first.
fn places(address: &str) -> Vec<(&'static str, Url)> {
    let Some((local, domain)) = address.trim().rsplit_once('@').filter(|(l, d)| !l.is_empty() && !d.is_empty()) else {
        return Vec::new();
    };
    // Through the parser, so that nothing but a host name can be meant.
    let Some(domain) = Url::parse(&format!("https://{domain}/")).ok().filter(|u| u.path() == "/" && u.query().is_none()).and_then(|u| u.domain().map(str::to_string))
    else {
        return Vec::new();
    };
    let hash = zbase32(&Sha1::digest(local.to_ascii_lowercase().as_bytes()));
    let mut out = Vec::new();
    for base in [
        format!("https://openpgpkey.{domain}/.well-known/openpgpkey/{domain}/hu/{hash}"),
        format!("https://{domain}/.well-known/openpgpkey/hu/{hash}"),
    ] {
        if let Ok(mut u) = Url::parse(&base) {
            u.query_pairs_mut().append_pair("l", local);
            out.push(("domain", u));
        }
    }
    if let Ok(mut u) = Url::parse("https://keys.openpgp.org/vks/v1/by-email") {
        if let Ok(mut p) = u.path_segments_mut() {
            p.push(&format!("{local}@{domain}"));
        }
        out.push(("keyserver", u));
    }
    out
}

/// z-base-32, as Web Key Directories name their files.
fn zbase32(b: &[u8]) -> String {
    const LETTERS: &[u8; 32] = b"ybndrfg8ejkmcpqxot1uwisza345h769";
    let bit = |i: usize| b.get(i / 8).map_or(0, |x| (x >> (7 - i % 8)) & 1);
    (0..b.len() * 8).step_by(5).map(|i| LETTERS[(0..5).fold(0, |n, k| n << 1 | bit(i + k)) as usize] as char).collect()
}

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            _ = tokio::time::sleep(HOUR) => {}
            _ = shutdown.changed() => return,
        }
        if let Err(e) = round(&st).await {
            tracing::warn!(error = ?e, "looking up signing keys again failed");
        }
    }
}

async fn round(st: &AppState) -> anyhow::Result<()> {
    let mut tx = st.store.system_tx().await?;
    let due = signing_keys::stale(&mut tx, PER_ROUND).await?;
    tx.commit().await?;
    for (user, address) in due {
        look_up(st, UserId(user), &address).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_keys_are_published() {
        // The example of the Web Key Directory draft.
        let p = places("Joe.Doe@Example.ORG");
        assert_eq!(p[0].1.as_str(), "https://openpgpkey.example.org/.well-known/openpgpkey/example.org/hu/iy9q119eutrkn8s1mk4r39qejnbu3n5q?l=Joe.Doe");
        assert_eq!(p[1].1.as_str(), "https://example.org/.well-known/openpgpkey/hu/iy9q119eutrkn8s1mk4r39qejnbu3n5q?l=Joe.Doe");
        assert_eq!(p[2].1.as_str(), "https://keys.openpgp.org/vks/v1/by-email/Joe.Doe@example.org");
        for bad in ["", "joe", "@example.org", "joe@example.org/x", "joe@example.org?x", "joe@127.0.0.1"] {
            assert!(places(bad).is_empty(), "{bad}");
        }
        assert!(places("a/../b&c@example.org").iter().all(|(_, u)| !u.path().contains("..") || u.host_str() == Some("keys.openpgp.org")));
    }
}
