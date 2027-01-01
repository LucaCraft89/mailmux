//! First-run setup, login (password + optional TOTP), sessions.
//! Passkeys are in `passkeys.rs`, single sign-on in `sso.rs`.

use std::net::{IpAddr, SocketAddr};

use axum::extract::{ConnectInfo, FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::http::HeaderMap;
use axum::Json;
use base64::Engine;
use chrono::{Duration, Utc};
use mailmux_core::UserId;
use mailmux_crypto::{hash_password, verify_password, TotpSecret};
use mailmux_store::accounts;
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

pub(super) fn bearer(h: &HeaderMap) -> Option<String> {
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

pub(super) fn new_token() -> String {
    let mut b = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut b);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// Client IP, honouring X-Forwarded-For only from configured trusted proxies.
pub fn client_ip(state: &AppState, peer: SocketAddr, headers: &HeaderMap) -> String {
    let forwarded = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok());
    behind_proxies(&state.trusted, peer.ip(), forwarded).to_string()
}

fn behind_proxies(trusted: &[ipnet::IpNet], peer: IpAddr, forwarded: Option<&str>) -> IpAddr {
    let trusts = |ip: IpAddr| trusted.iter().any(|n| n.contains(&ip));
    let mut ip = peer.to_canonical();
    // Each proxy adds the address it was called from on the right. Go left
    // for as long as a trusted one says who called it.
    for hop in forwarded.into_iter().flat_map(|f| f.rsplit(',')).map(str::trim) {
        if !trusts(ip) {
            break;
        }
        let Some(next) = hop.parse().ok().or_else(|| hop.parse::<SocketAddr>().ok().map(|a| a.ip())) else { break };
        ip = IpAddr::to_canonical(&next);
    }
    ip
}

#[derive(Serialize)]
pub struct MeResponse {
    id: UserId,
    email: String,
    display_name: String,
    role: Role,
    totp_enabled: bool,
    /// Unused recovery codes (0 when two-factor login is off).
    recovery_codes_left: usize,
    /// Messages can be sent with `track_opens`.
    track_opens: bool,
}

fn me_of(st: &AppState, u: &User) -> MeResponse {
    MeResponse {
        id: u.id,
        email: u.email.clone(),
        display_name: u.display_name.clone(),
        role: u.role,
        totp_enabled: u.totp_secret_enc.is_some(),
        recovery_codes_left: u.recovery_codes_left,
        track_opens: super::tracking::available(&st.config),
    }
}

#[derive(Serialize)]
pub struct SetupStatus {
    needs_setup: bool,
    /// Whether this server can take passkeys (`public_url` is set).
    passkeys: bool,
    /// The provider users can sign in through.
    sso: Option<String>,
    /// Apps can sign in through the browser.
    app_login: bool,
}

pub async fn setup_status(State(st): State<AppState>) -> ApiResult<Json<SetupStatus>> {
    Ok(Json(SetupStatus { needs_setup: st.store.user_count().await? == 0, passkeys: st.passkeys.available(), sso: super::sso::name(&st).await?, app_login: true }))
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
    Ok(Json(me_of(&st, &u)))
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

    let mut recovery_used = false;
    if user.totp_secret_enc.is_some() {
        let code = req.totp.as_deref().unwrap_or("").trim();
        if code.is_empty() {
            return Err(ApiError::BadRequest("totp_required".into()));
        }
        match check_second_factor(&st, &user, code).await? {
            Some(Factor::Totp) => {}
            Some(Factor::Recovery) => recovery_used = true,
            None => {
                st.store.audit(Some(user.id), "user", "login.totp_failed", json!({}), Some(&ip)).await?;
                return Err(ApiError::Unauthorized);
            }
        }
    }

    st.login_limiter.reset(&format!("user:{email}"));
    open_session(&st, user.id, &req.device_name, json!({ "recovery_code": recovery_used }), &ip).await.map(Json)
}

/// Starts a session for a user who has proved who they are.
pub(crate) async fn open_session(
    st: &AppState,
    user: UserId,
    device_name: &str,
    mut detail: serde_json::Value,
    ip: &str,
) -> ApiResult<LoginResponse> {
    let token = new_token();
    let expires_at = Utc::now() + Duration::days(st.config.session_days);
    let device = if device_name.is_empty() { "unknown device".to_string() } else { device_name.chars().take(100).collect() };
    let sid = st.store.create_session(user, &token_hash(&token), &device, expires_at).await?;
    detail["session"] = json!(sid);
    detail["device"] = json!(device);
    st.store.audit(Some(user), "user", "login.success", detail, Some(ip)).await?;
    st.push.send(user, crate::push::PushEvent::NewLogin);
    // Read now, so recovery_codes_left reflects a code just used.
    let user = st.store.user_by_id(user).await?;
    Ok(LoginResponse { token, expires_at, user: me_of(st, &user) })
}

/// Argon2id hash of a random string, used to equalise timing for unknown users.
static DUMMY_HASH: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| hash_password(&new_token()).expect("argon2 available"));

pub async fn me(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<MeResponse>> {
    Ok(Json(me_of(&st, &st.store.user_by_id(user.id).await?)))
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

/// Signs out every device but this one. Assistants stay.
pub async fn revoke_others(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<serde_json::Value>> {
    let n = st.store.revoke_other_sessions(user.id, Some(user.session_id)).await?;
    st.store.audit(Some(user.id), "user", "session.others_revoked", json!({ "sessions_revoked": n }), None).await?;
    Ok(Json(json!({ "revoked": n })))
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

/// Start TOTP enrolment: returns a fresh secret. Nothing is stored until
/// [`totp_confirm`] proves the authenticator app has it.
pub async fn totp_begin(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<TotpEnroll>> {
    let u = st.store.user_by_id(user.id).await?;
    if u.totp_secret_enc.is_some() {
        return Err(ApiError::Conflict("two-factor login is already on".into()));
    }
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
    password: String,
}

#[derive(Serialize)]
pub struct RecoveryCodes {
    /// Shown once; only hashes are stored.
    recovery_codes: Vec<String>,
}

/// Turn TOTP on. Needs the account password (a stolen session alone cannot
/// enrol its own authenticator), returns the recovery codes, and signs out
/// every other session.
pub async fn totp_confirm(State(st): State<AppState>, user: AuthUser, Json(req): Json<TotpConfirm>) -> ApiResult<Json<RecoveryCodes>> {
    let u = st.store.user_by_id(user.id).await?;
    reauth(&st, &u, &req.password).await?;
    let secret = TotpSecret::from_base32(&req.secret).map_err(|_| ApiError::BadRequest("invalid secret".into()))?;
    let step = secret.verify_now(&req.code).ok_or_else(|| ApiError::BadRequest("wrong_code".into()))?;
    let dek = st.keys.dek(&st.store, user.id).await?;
    let enc = dek.encrypt(secret.as_bytes(), &totp_aad(user.id)).map_err(anyhow::Error::from)?;
    let codes = new_recovery_codes();
    let hashes: Vec<Vec<u8>> = codes.iter().map(|c| recovery_hash(user.id, &normalize_recovery(c).expect("generated code is valid"))).collect();
    st.store.enable_totp(user.id, &enc, step as i64, &hashes).await?;
    let revoked = st.store.revoke_other_sessions(user.id, Some(user.session_id)).await?;
    st.store.audit(Some(user.id), "user", "totp.enabled", json!({ "sessions_revoked": revoked }), None).await?;
    Ok(Json(RecoveryCodes { recovery_codes: codes }))
}

#[derive(Deserialize)]
pub struct TotpReauth {
    password: String,
    /// A current authenticator code or an unused recovery code.
    code: String,
}

/// Turn TOTP off. Needs the password and a second-factor code.
pub async fn totp_disable(State(st): State<AppState>, user: AuthUser, Json(req): Json<TotpReauth>) -> ApiResult<Json<serde_json::Value>> {
    let u = st.store.user_by_id(user.id).await?;
    if u.totp_secret_enc.is_none() {
        return Err(ApiError::Conflict("two-factor login is off".into()));
    }
    reauth(&st, &u, &req.password).await?;
    check_second_factor(&st, &u, req.code.trim()).await?.ok_or_else(|| ApiError::BadRequest("wrong_code".into()))?;
    st.store.disable_totp(user.id).await?;
    st.store.audit(Some(user.id), "user", "totp.disabled", json!({}), None).await?;
    Ok(Json(json!({ "ok": true })))
}

/// Replace the recovery codes. Needs the password and a second-factor code.
pub async fn recovery_codes_regenerate(
    State(st): State<AppState>,
    user: AuthUser,
    Json(req): Json<TotpReauth>,
) -> ApiResult<Json<RecoveryCodes>> {
    let u = st.store.user_by_id(user.id).await?;
    if u.totp_secret_enc.is_none() {
        return Err(ApiError::Conflict("two-factor login is off".into()));
    }
    reauth(&st, &u, &req.password).await?;
    check_second_factor(&st, &u, req.code.trim()).await?.ok_or_else(|| ApiError::BadRequest("wrong_code".into()))?;
    let codes = new_recovery_codes();
    let hashes: Vec<Vec<u8>> = codes.iter().map(|c| recovery_hash(user.id, &normalize_recovery(c).expect("generated code is valid"))).collect();
    st.store.replace_recovery_codes(user.id, &hashes).await?;
    st.store.audit(Some(user.id), "user", "totp.recovery_codes_regenerated", json!({}), None).await?;
    Ok(Json(RecoveryCodes { recovery_codes: codes }))
}

/// Admin: turn off two-factor login for a user who lost both their
/// authenticator and their recovery codes. Their password still applies;
/// their sessions are signed out so they log in again under the new state.
pub async fn admin_reset_totp(
    State(st): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let target = UserId(id);
    st.store.user_by_id(target).await?;
    if !st.store.disable_totp(target).await? {
        return Err(ApiError::Conflict("two-factor login is off for this user".into()));
    }
    let keep = (target == admin.id).then_some(admin.session_id);
    st.store.revoke_other_sessions(target, keep).await?;
    st.store.audit(Some(admin.id), "admin", "user.totp_reset", json!({ "user": id }), None).await?;
    st.store.audit(Some(target), "user", "totp.reset_by_admin", json!({ "admin": admin.id }), None).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct ChangePassword {
    current_password: String,
    new_password: String,
    /// Required when two-factor login is on.
    #[serde(default)]
    code: String,
}

/// Change your own password. Needs the current one (and a second-factor
/// code when two-factor login is on); signs out every other session and
/// disconnects AI assistants.
pub async fn change_password(
    State(st): State<AppState>,
    user: AuthUser,
    Json(req): Json<ChangePassword>,
) -> ApiResult<Json<serde_json::Value>> {
    let u = st.store.user_by_id(user.id).await?;
    reauth_full(&st, &u, &req.current_password, &req.code).await?;
    if req.new_password == req.current_password {
        return Err(ApiError::BadRequest("new password must differ from the current one".into()));
    }
    set_password(&st, user.id, &req.new_password).await?;
    let revoked = st.store.revoke_other_sessions(user.id, Some(user.session_id)).await?;
    st.mcp_auth.forget(user.id);
    let agents = st.store.remove_agents(user.id).await?;
    st.store.audit(Some(user.id), "user", "password.changed", json!({ "sessions_revoked": revoked, "agents_removed": agents }), None).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct AdminSetPassword {
    new_password: String,
}

/// Admin: set a temporary password for a user who forgot theirs (there is no
/// e-mail reset). Signs the user out everywhere; two-factor login, if on,
/// still applies.
pub async fn admin_set_password(
    State(st): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<AdminSetPassword>,
) -> ApiResult<Json<serde_json::Value>> {
    let target = UserId(id);
    st.store.user_by_id(target).await?;
    set_password(&st, target, &req.new_password).await?;
    let keep = (target == admin.id).then_some(admin.session_id);
    st.store.revoke_other_sessions(target, keep).await?;
    st.mcp_auth.forget(target);
    st.store.remove_agents(target).await?;
    st.store.audit(Some(admin.id), "admin", "user.password_set", json!({ "user": id }), None).await?;
    st.store.audit(Some(target), "user", "password.set_by_admin", json!({ "admin": admin.id }), None).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct AdminDeleteUser {
    /// The admin's own.
    password: String,
}

/// Admin: remove a user for good. They are locked out at once; deleting a
/// large mailbox can outlast the request and goes on without it.
pub async fn admin_delete_user(
    State(st): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<AdminDeleteUser>,
) -> ApiResult<Json<serde_json::Value>> {
    let target = UserId(id);
    if target == admin.id {
        return Err(ApiError::Conflict("own_user".into()));
    }
    let me = st.store.user_by_id(admin.id).await?;
    reauth(&st, &me, &req.password).await?;
    let user = st.store.user_by_id(target).await?;
    st.store.set_user_disabled(target, true).await?;
    st.store.revoke_other_sessions(target, None).await?;
    st.mcp_auth.forget(target);
    st.store.remove_agents(target).await?;
    let mut tx = st.store.user_tx(target).await?;
    for a in accounts::list_accounts(&mut tx).await? {
        st.sync.stop(a.id);
    }
    tx.commit().await?;
    st.store.audit(Some(admin.id), "admin", "user.deleted", json!({ "user": id, "email": user.email }), None).await?;
    let work = tokio::spawn(async move {
        let gone = async {
            st.store.delete_user(target).await?;
            st.blobs.delete_user(target).await
        };
        if let Err(e) = gone.await {
            tracing::error!(user = %id, "deleting a user failed, remove them again: {e}");
            return Err(e);
        }
        Ok(())
    });
    match tokio::time::timeout(std::time::Duration::from_secs(20), work).await {
        Ok(done) => done.map_err(anyhow::Error::from)??,
        Err(_) => return Ok(Json(json!({ "ok": true, "done": false }))),
    }
    Ok(Json(json!({ "ok": true, "done": true })))
}

async fn set_password(st: &AppState, id: UserId, password: &str) -> ApiResult<()> {
    check_password_policy(password)?;
    let pw = password.to_string();
    let hash = tokio::task::spawn_blocking(move || hash_password(&pw)).await.map_err(anyhow::Error::from)?.map_err(anyhow::Error::from)?;
    st.store.set_password_hash(id, &hash).await?;
    Ok(())
}

/// Re-check the account password for a sensitive change. Wrong passwords
/// return 400 `wrong_password` (not 401, which clients take as "session
/// ended") and count against the login rate limit.
async fn reauth(st: &AppState, user: &User, password: &str) -> ApiResult<()> {
    let key = format!("user:{}", user.email);
    if !st.login_limiter.check(&key) {
        return Err(ApiError::TooManyRequests);
    }
    let Some(phc) = user.password_hash.clone() else {
        return Err(ApiError::BadRequest("wrong_password".into()));
    };
    let pw = password.to_string();
    let ok = tokio::task::spawn_blocking(move || verify_password(&pw, &phc).unwrap_or(false))
        .await
        .map_err(anyhow::Error::from)?;
    if !ok {
        st.store.audit(Some(user.id), "user", "reauth.failed", json!({}), None).await?;
        return Err(ApiError::BadRequest("wrong_password".into()));
    }
    Ok(())
}

/// [`reauth`], plus a second-factor code when two-factor login is on.
pub(crate) async fn reauth_full(st: &AppState, user: &User, password: &str, code: &str) -> ApiResult<()> {
    reauth(st, user, password).await?;
    if user.totp_secret_enc.is_some() {
        let code = code.trim();
        if code.is_empty() {
            return Err(ApiError::BadRequest("totp_required".into()));
        }
        check_second_factor(st, user, code).await?.ok_or_else(|| ApiError::BadRequest("wrong_code".into()))?;
    }
    Ok(())
}

enum Factor {
    Totp,
    Recovery,
}

/// Check a second-factor code: six digits are an authenticator code (each
/// step usable once), anything else is tried as a recovery code (each code
/// usable once). `None` means wrong, replayed or used up.
async fn check_second_factor(st: &AppState, user: &User, code: &str) -> ApiResult<Option<Factor>> {
    let Some(enc) = &user.totp_secret_enc else { return Ok(None) };
    if code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) {
        let dek = st.keys.dek(&st.store, user.id).await?;
        let secret = TotpSecret::from_bytes(&dek.decrypt(enc, &totp_aad(user.id)).map_err(anyhow::Error::from)?)
            .map_err(anyhow::Error::from)?;
        let Some(step) = secret.verify_now(code) else { return Ok(None) };
        return Ok(st.store.claim_totp_step(user.id, step as i64).await?.then_some(Factor::Totp));
    }
    let Some(norm) = normalize_recovery(code) else { return Ok(None) };
    if st.store.consume_recovery_code(user.id, &recovery_hash(user.id, &norm)).await? {
        st.store.audit(Some(user.id), "user", "totp.recovery_code_used", json!({}), None).await?;
        return Ok(Some(Factor::Recovery));
    }
    Ok(None)
}

const RECOVERY_CODE_COUNT: usize = 10;
/// No 0/o, 1/l/i: codes get copied from paper. 31 symbols, 10 per code ≈ 49 bits.
const RECOVERY_ALPHABET: &[u8] = b"23456789abcdefghjkmnpqrstuvwxyz";

fn new_recovery_codes() -> Vec<String> {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    (0..RECOVERY_CODE_COUNT)
        .map(|_| {
            let c: String = (0..10).map(|_| RECOVERY_ALPHABET[rng.gen_range(0..RECOVERY_ALPHABET.len())] as char).collect();
            format!("{}-{}", &c[..5], &c[5..])
        })
        .collect()
}

/// Lower-case, drop dashes and spaces; `None` unless 10 symbols of the alphabet.
fn normalize_recovery(code: &str) -> Option<String> {
    let n: String = code.chars().filter(|c| !matches!(c, '-' | ' ')).flat_map(char::to_lowercase).collect();
    (n.len() == 10 && n.bytes().all(|b| RECOVERY_ALPHABET.contains(&b))).then_some(n)
}

/// Codes have ~49 bits of entropy and use is rate limited, so a keyed fast
/// hash is enough; the user id stops one table of hashes covering everyone.
fn recovery_hash(user: UserId, normalized: &str) -> Vec<u8> {
    let mut h = Sha256::new();
    h.update(b"mailmux:recovery:");
    h.update(user.0.as_bytes());
    h.update(b":");
    h.update(normalized.as_bytes());
    h.finalize().to_vec()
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
    Ok(Json(me_of(&st, &u)))
}

pub async fn admin_list_users(State(st): State<AppState>, _a: AdminUser) -> ApiResult<Json<Vec<MeResponse>>> {
    Ok(Json(st.store.list_users().await?.iter().map(|u| me_of(&st, u)).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_codes_are_unique_and_normalise() {
        let codes = new_recovery_codes();
        assert_eq!(codes.len(), RECOVERY_CODE_COUNT);
        let set: std::collections::HashSet<_> = codes.iter().collect();
        assert_eq!(set.len(), codes.len());
        for c in &codes {
            assert_eq!(c.len(), 11);
            let n = normalize_recovery(c).unwrap();
            assert_eq!(normalize_recovery(&c.to_uppercase().replace('-', " ")).as_deref(), Some(n.as_str()));
        }
        assert!(normalize_recovery("123456").is_none());
        assert!(normalize_recovery("abcde-fghi0").is_none()); // 0 not in alphabet
        let u = UserId::new();
        assert_ne!(recovery_hash(u, "abcdefghjk"), recovery_hash(UserId::new(), "abcdefghjk"));
    }

    #[test]
    fn the_client_is_whoever_called_the_outermost_trusted_proxy() {
        let nets = |l: &[&str]| l.iter().map(|n| n.parse().unwrap()).collect::<Vec<ipnet::IpNet>>();
        let ip = |t: &[&str], peer: &str, fwd: Option<&str>| behind_proxies(&nets(t), peer.parse().unwrap(), fwd).to_string();
        // Nobody is trusted, or a stranger calls: the header is made up.
        assert_eq!(ip(&[], "172.18.0.1", Some("1.2.3.4")), "172.18.0.1");
        assert_eq!(ip(&["10.0.0.0/8"], "203.0.113.9", Some("1.2.3.4")), "203.0.113.9");
        // What stands left of the first stranger is their own claim.
        assert_eq!(ip(&["10.0.0.0/8"], "10.0.0.2", Some("1.2.3.4, 203.0.113.9")), "203.0.113.9");
        assert_eq!(ip(&["10.0.0.0/8"], "::ffff:10.0.0.2", Some("203.0.113.9:4711, 10.0.0.3")), "203.0.113.9");
        // Someone at home, and a header that is no address.
        assert_eq!(ip(&["10.0.0.0/8"], "10.0.0.2", Some("10.0.0.77")), "10.0.0.77");
        assert_eq!(ip(&["10.0.0.0/8"], "10.0.0.2", Some("unknown")), "10.0.0.2");
        assert_eq!(ip(&["10.0.0.0/8"], "10.0.0.2", None), "10.0.0.2");
    }

    #[test]
    fn dummy_hash_parses() {
        // verify_password must return Ok(false), not an error, so timing stays equal.
        assert_eq!(mailmux_crypto::verify_password("x", &super::DUMMY_HASH).ok(), Some(false));
    }
}
