//! Passkey login (WebAuthn). A passkey is tied to the server's domain and
//! only works after the device checked its owner (fingerprint, face or
//! PIN), so it replaces both the password and the second factor.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Path, State};
use axum::http::HeaderMap;
use axum::Json;
use mailmux_core::UserId;
use mailmux_store::passkeys::Passkey as StoredPasskey;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;
use webauthn_rs::prelude::{
    DiscoverableAuthentication, Passkey, PasskeyRegistration, PublicKeyCredential, RegisterPublicKeyCredential, Url,
};
use webauthn_rs::{Webauthn, WebauthnBuilder};

use super::auth::{client_ip, open_session, reauth_full, AuthUser, LoginResponse};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

/// How long a started registration or login can be finished.
const LIFETIME: Duration = Duration::from_secs(300);
/// Most started ones kept: starting a login needs no account.
const MAX_PENDING: usize = 10_000;
const MAX_PER_USER: usize = 20;

enum Pending {
    Add(UserId, Box<PasskeyRegistration>),
    Login(Box<DiscoverableAuthentication>),
}

pub struct Passkeys {
    webauthn: Option<Webauthn>,
    /// Challenges handed out, each good for one answer. In memory: a
    /// restart only means trying again.
    pending: Mutex<HashMap<Uuid, (Instant, Pending)>>,
}

impl Passkeys {
    /// Off unless `public_url` has a domain name reached over HTTPS
    /// (browsers allow plain HTTP for localhost only).
    pub fn new(public_url: Option<&str>) -> Self {
        let webauthn = public_url.and_then(|u| Url::parse(u.trim()).ok()).and_then(|url| {
            let domain = url.domain()?.to_string();
            if url.scheme() != "https" && domain != "localhost" {
                return None;
            }
            WebauthnBuilder::new(&domain, &url).ok()?.rp_name("Mailmux").build().ok()
        });
        Self { webauthn, pending: Mutex::default() }
    }

    pub fn available(&self) -> bool {
        self.webauthn.is_some()
    }

    fn webauthn(&self) -> ApiResult<&Webauthn> {
        self.webauthn.as_ref().ok_or_else(|| ApiError::BadRequest("passkeys need public_url to be an https address".into()))
    }

    fn put(&self, p: Pending) -> ApiResult<Uuid> {
        let now = Instant::now();
        let mut map = self.pending.lock().unwrap();
        if map.len() >= MAX_PENDING {
            map.retain(|_, (at, _)| now.duration_since(*at) < LIFETIME);
            if map.len() >= MAX_PENDING {
                return Err(ApiError::TooManyRequests);
            }
        }
        let id = Uuid::new_v4();
        map.insert(id, (now, p));
        Ok(id)
    }

    /// Takes a challenge out: a second answer to it finds nothing.
    fn take(&self, id: Uuid) -> Option<Pending> {
        let (at, p) = self.pending.lock().unwrap().remove(&id)?;
        (at.elapsed() < LIFETIME).then_some(p)
    }
}

#[derive(Serialize)]
pub struct Challenge {
    id: Uuid,
    /// `PublicKeyCredentialCreationOptions` or `...RequestOptions` as JSON,
    /// with binary fields in base64url.
    options: serde_json::Value,
}

pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<StoredPasskey>>> {
    Ok(Json(st.store.passkeys(user.id).await?))
}

#[derive(Deserialize)]
pub struct AddRequest {
    password: String,
    /// Required when two-factor login is on.
    #[serde(default)]
    code: String,
}

/// Starts adding a passkey. Asks for the password again: a stolen session
/// must not be able to leave itself a way back in.
pub async fn add_start(State(st): State<AppState>, user: AuthUser, Json(req): Json<AddRequest>) -> ApiResult<Json<Challenge>> {
    let webauthn = st.passkeys.webauthn()?;
    let u = st.store.user_by_id(user.id).await?;
    reauth_full(&st, &u, &req.password, &req.code).await?;
    let have = stored(&st, user.id).await?;
    if have.len() >= MAX_PER_USER {
        return Err(ApiError::Conflict(format!("at most {MAX_PER_USER} passkeys")));
    }
    let exclude = have.iter().map(|k| k.cred_id().clone()).collect();
    let name = if u.display_name.is_empty() { &u.email } else { &u.display_name };
    let (options, state) =
        webauthn.start_passkey_registration(user.id.0, &u.email, name, Some(exclude)).map_err(anyhow::Error::from)?;
    let mut options = serde_json::to_value(options).map_err(anyhow::Error::from)?["publicKey"].take();
    // Kept on the device with the user's id, so login needs no email.
    options["authenticatorSelection"]["residentKey"] = json!("required");
    options["authenticatorSelection"]["requireResidentKey"] = json!(true);
    let id = st.passkeys.put(Pending::Add(user.id, Box::new(state)))?;
    Ok(Json(Challenge { id, options }))
}

async fn stored(st: &AppState, user: UserId) -> ApiResult<Vec<Passkey>> {
    let rows = st.store.passkeys(user).await?;
    Ok(rows.into_iter().filter_map(|r| serde_json::from_value(r.data).ok()).collect())
}

#[derive(Deserialize)]
pub struct AddConfirm {
    id: Uuid,
    name: String,
    credential: RegisterPublicKeyCredential,
}

pub async fn add_finish(State(st): State<AppState>, user: AuthUser, Json(req): Json<AddConfirm>) -> ApiResult<Json<StoredPasskey>> {
    let refused = || ApiError::BadRequest("passkey_refused".into());
    let state = match st.passkeys.take(req.id) {
        Some(Pending::Add(owner, state)) if owner == user.id => state,
        _ => return Err(refused()),
    };
    let key = st.passkeys.webauthn()?.finish_passkey_registration(&req.credential, &state).map_err(|e| {
        tracing::info!(error = %e, "passkey not registered");
        refused()
    })?;
    let name: String = req.name.trim().chars().filter(|c| !c.is_control()).take(100).collect();
    let name = if name.is_empty() { "Passkey".to_string() } else { name };
    let data = serde_json::to_value(&key).map_err(anyhow::Error::from)?;
    let row = st.store.add_passkey(user.id, key.cred_id(), &name, &data).await?;
    st.store.audit(Some(user.id), "user", "passkey.added", json!({ "passkey": row.id, "name": name }), None).await?;
    Ok(Json(row))
}

pub async fn remove(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    if !st.store.delete_passkey(user.id, id).await? {
        return Err(ApiError::NotFound);
    }
    st.store.audit(Some(user.id), "user", "passkey.removed", json!({ "passkey": id }), None).await?;
    Ok(Json(json!({ "ok": true })))
}

/// Starts a login. Says nothing about who has an account.
pub async fn login_start(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> ApiResult<Json<Challenge>> {
    let webauthn = st.passkeys.webauthn()?;
    if !st.login_limiter.check(&format!("passkey:{}", client_ip(&st, peer, &headers))) {
        return Err(ApiError::TooManyRequests);
    }
    let (options, state) = webauthn.start_discoverable_authentication().map_err(anyhow::Error::from)?;
    let options = serde_json::to_value(options).map_err(anyhow::Error::from)?["publicKey"].take();
    let id = st.passkeys.put(Pending::Login(Box::new(state)))?;
    Ok(Json(Challenge { id, options }))
}

#[derive(Deserialize)]
pub struct LoginConfirm {
    id: Uuid,
    credential: PublicKeyCredential,
    #[serde(default)]
    device_name: String,
}

pub async fn login_finish(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<LoginConfirm>,
) -> ApiResult<Json<LoginResponse>> {
    let ip = client_ip(&st, peer, &headers);
    // Unknown challenges are not logged, or anyone could fill the log.
    let Some(Pending::Login(state)) = st.passkeys.take(req.id) else { return Err(ApiError::Unauthorized) };
    let Some((user, key)) = check_login(&st, *state, &req.credential).await? else {
        st.store.audit(None, "user", "login.passkey_failed", json!({}), Some(&ip)).await?;
        return Err(ApiError::Unauthorized);
    };
    st.login_limiter.reset(&format!("passkey:{ip}"));
    open_session(&st, user, &req.device_name, json!({ "passkey": key }), &ip).await.map(Json)
}

/// The user and passkey behind an answer, or None when it does not hold.
async fn check_login(
    st: &AppState,
    state: DiscoverableAuthentication,
    answer: &PublicKeyCredential,
) -> ApiResult<Option<(UserId, Uuid)>> {
    let webauthn = st.passkeys.webauthn()?;
    let Ok((user, credential)) = webauthn.identify_discoverable_authentication(answer) else { return Ok(None) };
    let user = UserId(user);
    let Some(row) = st.store.passkey_by_credential(user, credential).await? else { return Ok(None) };
    let mut key: Passkey = serde_json::from_value(row.data).map_err(anyhow::Error::from)?;
    // Also refuses a signature counter that went back (a copied key).
    let result = match webauthn.finish_discoverable_authentication_v2(answer, state, &key) {
        Ok(r) if r.user_verified() => r,
        Ok(_) => return Ok(None),
        Err(e) => {
            tracing::info!(error = %e, "passkey login refused");
            return Ok(None);
        }
    };
    if st.store.user_by_id(user).await?.disabled {
        return Ok(None);
    }
    key.update_credential(&result);
    let data = serde_json::to_value(&key).map_err(anyhow::Error::from)?;
    Ok(st.store.passkey_used(row.id, &data).await?.then_some((user, row.id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_a_domain_over_https() {
        let on = |u| Passkeys::new(u).available();
        assert!(on(Some("https://mail.example.com/")));
        assert!(on(Some("http://localhost:8080")));
        for u in [None, Some(""), Some("http://mail.example.com"), Some("https://192.168.1.4"), Some("mail.example.com")] {
            assert!(!on(u), "{u:?}");
        }
    }

    #[test]
    fn a_challenge_works_once() {
        let p = Passkeys::new(Some("https://mail.example.com"));
        let (_, state) = p.webauthn().ok().unwrap().start_discoverable_authentication().unwrap();
        let id = p.put(Pending::Login(Box::new(state))).ok().unwrap();
        assert!(p.take(Uuid::new_v4()).is_none());
        assert!(p.take(id).is_some());
        assert!(p.take(id).is_none());
    }
}
