//! The user's own OpenPGP keys.

use axum::extract::{Path, State};
use axum::Json;
use mailmux_core::UserId;
use mailmux_signature::secret::{self, KeyError, SecretKey};
use mailmux_signature::pgp;
use mailmux_store::{accounts, private_keys, signing_keys};
use serde::Deserialize;
use serde_json::json;
use zeroize::Zeroizing;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::openpgp::key_aad;
use crate::state::AppState;

/// Shorter ones are soon guessed by whoever finds the file.
const MIN_PASSPHRASE: usize = 8;

pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<private_keys::PrivateKey>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let all = private_keys::list(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(all))
}

fn refused(e: KeyError) -> ApiError {
    ApiError::BadRequest(
        match e {
            KeyError::Unreadable => "key_unreadable",
            KeyError::PublicOnly => "key_public_only",
            KeyError::Passphrase => "key_passphrase",
            KeyError::CannotDecrypt => "key_cannot_decrypt",
        }
        .into(),
    )
}

#[derive(Deserialize)]
pub struct AddRequest {
    /// The file other programs save a private key in, armoured.
    key: String,
    #[serde(default)]
    passphrase: String,
}

pub async fn add(State(st): State<AppState>, user: AuthUser, Json(req): Json<AddRequest>) -> ApiResult<Json<private_keys::PrivateKey>> {
    let (file, pw) = (Zeroizing::new(req.key), Zeroizing::new(req.passphrase));
    // Takes a while on purpose: the passphrase is made hard to guess.
    let key = tokio::task::spawn_blocking(move || secret::read_key(file.as_bytes(), &pw)).await.map_err(anyhow::Error::from)?.map_err(refused)?;
    keep(&st, user.id, key, "pgp_key.added").await
}

#[derive(Deserialize)]
pub struct NewRequest {
    /// One of the user's addresses.
    address: String,
    #[serde(default)]
    name: String,
}

pub async fn create(State(st): State<AppState>, user: AuthUser, Json(req): Json<NewRequest>) -> ApiResult<Json<private_keys::PrivateKey>> {
    let address = req.address.trim().to_lowercase();
    let mut tx = st.store.user_tx(user.id).await?;
    let own = accounts::own_addresses(&mut tx).await?.contains(&address);
    tx.commit().await?;
    if !own {
        return Err(ApiError::BadRequest("not one of your addresses".into()));
    }
    let key = tokio::task::spawn_blocking(move || secret::new_key(&req.name, &address)).await.map_err(anyhow::Error::from)?.map_err(refused)?;
    keep(&st, user.id, key, "pgp_key.created").await
}

async fn keep(st: &AppState, user: UserId, key: SecretKey, what: &str) -> ApiResult<Json<private_keys::PrivateKey>> {
    let dek = st.keys.dek(&st.store, user).await?;
    let row = private_keys::PrivateKey {
        key_enc: dek.encrypt(&key.bytes, &key_aad(user, &key.fingerprint)).map_err(anyhow::Error::from)?,
        fingerprint: key.fingerprint,
        addresses: key.addresses,
        public_key: key.public,
        made_at: key.created_at,
    };
    let mut tx = st.store.user_tx(user).await?;
    private_keys::keep(&mut tx, user, &row).await?;
    tx.commit().await?;
    st.store.audit(Some(user), "user", what, json!({ "fingerprint": row.fingerprint }), None).await?;
    Ok(Json(row))
}

#[derive(Deserialize)]
pub struct ExportRequest {
    /// Locks the file.
    passphrase: String,
}

/// The whole key for another program, or to keep somewhere safe.
pub async fn export(State(st): State<AppState>, user: AuthUser, Path(fingerprint): Path<String>, Json(req): Json<ExportRequest>) -> ApiResult<Json<serde_json::Value>> {
    if req.passphrase.chars().count() < MIN_PASSPHRASE {
        return Err(ApiError::BadRequest(format!("the passphrase needs at least {MIN_PASSPHRASE} characters")));
    }
    let mut tx = st.store.user_tx(user.id).await?;
    let row = private_keys::list(&mut tx).await?.into_iter().find(|k| k.fingerprint == fingerprint).ok_or(ApiError::NotFound)?;
    tx.commit().await?;
    let dek = st.keys.dek(&st.store, user.id).await?;
    let bytes = Zeroizing::new(dek.decrypt(&row.key_enc, &key_aad(user.id, &row.fingerprint)).map_err(anyhow::Error::from)?);
    let pw = Zeroizing::new(req.passphrase);
    let file = tokio::task::spawn_blocking(move || secret::export(&bytes, &pw)).await.map_err(anyhow::Error::from)?.map_err(refused)?;
    st.store.audit(Some(user.id), "user", "pgp_key.exported", json!({ "fingerprint": fingerprint }), None).await?;
    Ok(Json(json!({ "key": file })))
}

pub async fn delete(State(st): State<AppState>, user: AuthUser, Path(fingerprint): Path<String>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    private_keys::delete(&mut tx, &fingerprint).await?;
    tx.commit().await?;
    st.store.audit(Some(user.id), "user", "pgp_key.deleted", json!({ "fingerprint": fingerprint }), None).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct PeopleRequest {
    addresses: Vec<String>,
}

/// Before an encrypted message is sent: whose keys are missing. Looks up
/// the ones not known yet.
pub async fn people(State(st): State<AppState>, user: AuthUser, Json(req): Json<PeopleRequest>) -> ApiResult<Json<serde_json::Value>> {
    if req.addresses.len() > 100 {
        return Err(ApiError::BadRequest("too many addresses".into()));
    }
    let bare: Vec<String> = req.addresses.iter().filter_map(|a| super::send::parse_recipient(a)).map(|(_, a)| a).collect();
    Ok(Json(json!({ "missing": crate::openpgp::missing(&st, user.id, &bare).await? })))
}

#[derive(Deserialize)]
pub struct GivenRequest {
    address: String,
    /// The public key file, armoured.
    key: String,
}

/// Takes somebody's public key from the user.
pub async fn give(State(st): State<AppState>, user: AuthUser, Json(req): Json<GivenRequest>) -> ApiResult<Json<serde_json::Value>> {
    let (_, address) = super::send::parse_recipient(&req.address).ok_or_else(|| ApiError::BadRequest("not an address".into()))?;
    let a = address.clone();
    let found = tokio::task::spawn_blocking(move || {
        // Text around the key is fine.
        let text = req.key;
        let at = text.find("-----BEGIN PGP PUBLIC KEY BLOCK-----").ok_or("key_unreadable")?;
        let keys = pgp::keys_for(&text.as_bytes()[at..], &a);
        if keys.is_empty() {
            return Err("key_other_address");
        }
        keys.into_iter().find(|k| pgp::can_encrypt_to(&k.bytes)).ok_or("key_cannot_encrypt")
    });
    let key = found.await.map_err(anyhow::Error::from)?.map_err(|e| ApiError::BadRequest(e.into()))?;
    keep_given(&st, user.id, &address, &key).await?;
    Ok(Json(json!({ "fingerprint": key.fingerprint })))
}

pub(crate) async fn keep_given(st: &AppState, user: UserId, address: &str, key: &pgp::Key) -> ApiResult<()> {
    let mut tx = st.store.user_tx(user).await?;
    signing_keys::given(&mut tx, user, address, &key.fingerprint, &key.bytes).await?;
    tx.commit().await?;
    st.store.audit(Some(user), "user", "pgp_key.accepted", json!({ "address": address, "fingerprint": key.fingerprint }), None).await?;
    Ok(())
}
