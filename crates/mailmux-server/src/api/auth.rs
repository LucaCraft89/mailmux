//! First-run setup, login (password + optional TOTP), sessions.
//! Passkeys and OIDC come in Phase 2.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::http::HeaderMap;
use axum::Json;
use base64::Engine;
use chrono::{Duration, Utc};
use mailmux_core::UserId;
use mailmux_crypto::{hash_password, verify_password, TotpSecret};
use mailmux_store::users::{NewUser, Role, User};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::keys::totp_aad;
use crate::state::AppState;

/// Authenticated caller, resolved from `Authorization: Bearer <token>`.
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub id: UserId,
    pub role: Role,
    pub session_id: Uuid,
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let token = bearer(&parts.headers)
            .or_else(|| query_token(parts.uri.query()))
            .ok_or(ApiError::Unauthorized)?;
        let session = state.store.session_by_token_hash(&token_hash(&token)).await?.ok_or(ApiError::Unauthorized)?;
        let user = state.store.user_by_id(session.user_id).await?;
        Ok(AuthUser { id: user.id, role: user.role, session_id: session.id })
    }
}

/// Admin-only extractor. Admins manage the server but cannot read mail:
/// no mail endpoint accepts this type.
pub struct AdminUser(pub AuthUser);

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let u = AuthUser::from_request_parts(parts, state).await?;
        if u.role != Role::Admin {
            return Err(ApiError::Forbidden);
        }
        Ok(AdminUser(u))
    }
}

fn bearer(h: &HeaderMap) -> Option<String> {
    let v = h.get(axum::http::header::AUTHORIZATION)?.to_str().ok()?;
    v.strip_prefix("Bearer ").map(|s| s.trim().to_string())
}

/// EventSource cannot set headers, so SSE accepts `?access_token=`.
fn query_token(q: Option<&str>) -> Option<String> {
    q?.split('&').find_map(|kv| kv.strip_prefix("access_token=").map(|s| s.to_string()))
}

pub fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

fn new_token() -> String {
    let mut b = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut b);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// Client IP, honouring X-Forwarded-For only from configured trusted proxies.
pub fn client_ip(state: &AppState, peer: SocketAddr, headers: &HeaderMap) -> String {
    let peer_ip = peer.ip().to_string();
    if state.config.trusted_proxies.iter().any(|p| p == &peer_ip) {
        if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            // Right-most entry not belonging to a trusted proxy is the client.
            for hop in xff.rsplit(',').map(str::trim) {
                if !state.config.trusted_proxies.iter().any(|p| p == hop) {
                    return hop.to_string();
                }
            }
        }
    }
    peer_ip
}

#[derive(Serialize)]
pub struct MeResponse {
    id: UserId,
    email: String,
    display_name: String,
    role: Role,
    totp_enabled: bool,
}

fn me_of(u: &User) -> MeResponse {
    MeResponse {
        id: u.id,
        email: u.email.clone(),
        display_name: u.display_name.clone(),
        role: u.role,
        totp_enabled: u.totp_secret_enc.is_some(),
    }
}

#[derive(Serialize)]
pub struct SetupStatus {
    needs_setup: bool,
}

pub async fn setup_status(State(st): State<AppState>) -> ApiResult<Json<SetupStatus>> {
    Ok(Json(SetupStatus { needs_setup: st.store.user_count().await? == 0 }))
}

#[derive(Deserialize)]
pub struct SetupRequest {
    email: String,
    password: String,
    #[serde(default)]
    display_name: String,
}

pub(crate) fn check_password_policy(p: &str) -> ApiResult<()> {
    if p.chars().count() < 12 {
        return Err(ApiError::BadRequest("password must be at least 12 characters".into()));
    }
    Ok(())
}

pub(crate) async fn create_user(st: &AppState, email: &str, password: &str, display_name: &str, role: Role) -> ApiResult<User> {
    if !email.contains('@') {
        return Err(ApiError::BadRequest("invalid email".into()));
    }
    check_password_policy(password)?;
    let id = UserId::new();
    let pw = password.to_string();
    let hash = tokio::task::spawn_blocking(move || hash_password(&pw)).await.map_err(anyhow::Error::from)?.map_err(anyhow::Error::from)?;
    let wrapped = st.keys.new_user_dek(id)?;
    Ok(st
        .store
        .create_user(NewUser { id, email, display_name, password_hash: Some(&hash), role, wrapped_dek: &wrapped })
        .await?)
}

/// Create the first admin. Only works while no user exists.
pub async fn setup(State(st): State<AppState>, Json(req): Json<SetupRequest>) -> ApiResult<Json<MeResponse>> {
    if st.store.user_count().await? > 0 {
        return Err(ApiError::Forbidden);
    }
    let u = create_user(&st, &req.email, &req.password, &req.display_name, Role::Admin).await?;
    st.store.audit(Some(u.id), "system", "setup.admin_created", json!({}), None).await?;
    Ok(Json(me_of(&u)))
}

#[derive(Deserialize)]
pub struct LoginRequest {
    email: String,
    password: String,
    totp: Option<String>,
    #[serde(default)]
    device_name: String,
}

#[derive(Serialize)]
pub struct LoginResponse {
    token: String,
    expires_at: chrono::DateTime<Utc>,
    user: MeResponse,
}

pub async fn login(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<LoginRequest>,
) -> ApiResult<Json<LoginResponse>> {
    let ip = client_ip(&st, peer, &headers);
    let email = req.email.trim().to_lowercase();
    if !st.login_limiter.check(&format!("ip:{ip}")) || !st.login_limiter.check(&format!("user:{email}")) {
        st.store.audit(None, "user", "login.rate_limited", json!({ "email": email }), Some(&ip)).await?;
        return Err(ApiError::TooManyRequests);
    }

    let user = st.store.user_by_email(&email).await?;
    // Always run a hash verification so timing does not reveal whether the account exists.
    let (phc, user) = match user {
        Some(u) if !u.disabled && u.password_hash.is_some() => (u.password_hash.clone().unwrap(), Some(u)),
        _ => (DUMMY_HASH.clone(), None),
    };
    let pw = req.password.clone();
    let ok = tokio::task::spawn_blocking(move || verify_password(&pw, &phc).unwrap_or(false))
        .await
        .map_err(anyhow::Error::from)?;
    let Some(user) = user.filter(|_| ok) else {
        st.store.audit(None, "user", "login.failed", json!({ "email": email }), Some(&ip)).await?;
        return Err(ApiError::Unauthorized);
    };

    if let Some(enc) = &user.totp_secret_enc {
        let dek = st.keys.dek(&st.store, user.id).await?;
        let secret = TotpSecret::from_bytes(&dek.decrypt(enc, &totp_aad(user.id)).map_err(anyhow::Error::from)?)
            .map_err(anyhow::Error::from)?;
        let code = req.totp.as_deref().unwrap_or("");
        if code.is_empty() {
            return Err(ApiError::BadRequest("totp_required".into()));
        }
        if secret.verify_now(code).is_none() {
            st.store.audit(Some(user.id), "user", "login.totp_failed", json!({}), Some(&ip)).await?;
            return Err(ApiError::Unauthorized);
        }
    }

    st.login_limiter.reset(&format!("user:{email}"));
    let token = new_token();
    let expires_at = Utc::now() + Duration::days(st.config.session_days);
    let device = if req.device_name.is_empty() { "unknown device".to_string() } else { req.device_name.chars().take(100).collect() };
    let sid = st.store.create_session(user.id, &token_hash(&token), &device, expires_at).await?;
    st.store
        .audit(Some(user.id), "user", "login.success", json!({ "session": sid, "device": device }), Some(&ip))
        .await?;
    Ok(Json(LoginResponse { token, expires_at, user: me_of(&user) }))
}

/// Argon2id hash of a random string, used to equalise timing for unknown users.
static DUMMY_HASH: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| hash_password(&new_token()).expect("argon2 available"));

pub async fn me(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<MeResponse>> {
    Ok(Json(me_of(&st.store.user_by_id(user.id).await?)))
}

pub async fn logout(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<serde_json::Value>> {
    st.store.revoke_session(user.id, user.session_id).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Serialize)]
pub struct SessionInfo {
    id: Uuid,
    device_name: String,
    created_at: chrono::DateTime<Utc>,
    last_seen: chrono::DateTime<Utc>,
    current: bool,
}

pub async fn list_sessions(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<SessionInfo>>> {
    let s = st.store.list_sessions(user.id).await?;
    Ok(Json(
        s.into_iter()
            .map(|s| SessionInfo {
                current: s.id == user.session_id,
                id: s.id,
                device_name: s.device_name,
                created_at: s.created_at,
                last_seen: s.last_seen,
            })
            .collect(),
    ))
}

pub async fn revoke_session(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    if !st.store.revoke_session(user.id, id).await? {
        return Err(ApiError::NotFound);
    }
    st.store.audit(Some(user.id), "user", "session.revoked", json!({ "session": id }), None).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Serialize)]
pub struct TotpEnroll {
    secret: String,
    otpauth_uri: String,
}

/// Start TOTP enrolment: returns a secret; it is stored only once confirmed.
pub async fn totp_begin(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<TotpEnroll>> {
    let u = st.store.user_by_id(user.id).await?;
    let secret = TotpSecret::generate();
    Ok(Json(TotpEnroll {
        otpauth_uri: secret.otpauth_uri("Mailmux", &u.email).map_err(anyhow::Error::from)?,
        secret: secret.to_base32(),
    }))
}

#[derive(Deserialize)]
pub struct TotpConfirm {
    secret: String,
    code: String,
}

pub async fn totp_confirm(State(st): State<AppState>, user: AuthUser, Json(req): Json<TotpConfirm>) -> ApiResult<Json<serde_json::Value>> {
    let secret = TotpSecret::from_base32(&req.secret).map_err(|_| ApiError::BadRequest("invalid secret".into()))?;
    if secret.verify_now(&req.code).is_none() {
        return Err(ApiError::BadRequest("code does not match".into()));
    }
    let dek = st.keys.dek(&st.store, user.id).await?;
    let enc = dek.encrypt(secret.as_bytes(), &totp_aad(user.id)).map_err(anyhow::Error::from)?;
    st.store.set_totp(user.id, Some(&enc)).await?;
    st.store.audit(Some(user.id), "user", "totp.enabled", json!({}), None).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct CreateUserRequest {
    email: String,
    password: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    admin: bool,
}

pub async fn admin_create_user(
    State(st): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<CreateUserRequest>,
) -> ApiResult<Json<MeResponse>> {
    let role = if req.admin { Role::Admin } else { Role::User };
    let u = create_user(&st, &req.email, &req.password, &req.display_name, role).await?;
    st.store
        .audit(Some(admin.id), "admin", "user.created", json!({ "user": u.id, "role": role }), None)
        .await?;
    Ok(Json(me_of(&u)))
}

pub async fn admin_list_users(State(st): State<AppState>, _a: AdminUser) -> ApiResult<Json<Vec<MeResponse>>> {
    Ok(Json(st.store.list_users().await?.iter().map(me_of).collect()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn dummy_hash_parses() {
        // verify_password must return Ok(false), not an error, so timing stays equal.
        assert_eq!(mailmux_crypto::verify_password("x", &super::DUMMY_HASH).ok(), Some(false));
    }
}
