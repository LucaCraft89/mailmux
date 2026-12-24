//! Single sign-on through one OpenID Connect provider the admin sets up
//! (Authentik, Keycloak, Authelia, Google...).
//!
//! A user links their account there while signed in, with their password.
//! Accounts are never matched by e-mail address nor created: at many
//! providers people can change their address to someone else's.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use base64::prelude::{Engine, BASE64_URL_SAFE_NO_PAD};
use mailmux_core::UserId;
use mailmux_gmail::oauth::{random_state, Pkce};
use mailmux_store::sso::SsoLink;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use super::auth::{client_ip, open_session, reauth_full, AdminUser, AuthUser, LoginResponse};
use crate::carddav::secure;
use crate::error::{ApiError, ApiResult};
use crate::keys::setting_aad;
use crate::state::AppState;

const KEY: &str = "sso";
/// How long a user may take at the provider.
const LIFETIME: Duration = Duration::from_secs(15 * 60);
const MAX_PENDING: usize = 10_000;
const MAX_BODY: usize = 1024 * 1024;

fn failed() -> ApiError {
    ApiError::BadRequest("sso_failed".into())
}

/// A sign-in under way, by its `state`.
struct Pending {
    at: Instant,
    /// Known only to the browser that started: a sign-in finished in
    /// another one (someone sent the link on) is worth nothing.
    key: String,
    nonce: String,
    pkce: String,
    /// The user linking their account; None for a login.
    link: Option<UserId>,
}

#[derive(Default)]
pub struct Sso {
    pending: Mutex<HashMap<String, Pending>>,
}

impl Sso {
    fn put(&self, state: String, p: Pending) -> ApiResult<()> {
        let mut map = self.pending.lock().unwrap();
        if map.len() >= MAX_PENDING {
            map.retain(|_, p| p.at.elapsed() < LIFETIME);
            if map.len() >= MAX_PENDING {
                return Err(ApiError::TooManyRequests);
            }
        }
        map.insert(state, p);
        Ok(())
    }

    /// Takes a sign-in out: each is good for one answer.
    fn take(&self, state: &str, key: &str, link: Option<UserId>) -> Option<Pending> {
        let p = self.pending.lock().unwrap().remove(state)?;
        (p.at.elapsed() < LIFETIME && p.key == key && p.link == link).then_some(p)
    }
}

/// The provider as the admin set it up.
struct Provider {
    /// What the button says.
    name: String,
    issuer: String,
    client_id: String,
    secret: String,
}

async fn provider(st: &AppState) -> ApiResult<Option<Provider>> {
    let Some(s) = st.store.get_setting(KEY).await? else { return Ok(None) };
    let text = |k: &str| s.value.get(k).and_then(Value::as_str).map(str::to_string);
    let (Some(name), Some(issuer), Some(client_id), Some(enc)) = (text("name"), text("issuer"), text("client_id"), &s.secret_enc)
    else {
        return Ok(None);
    };
    let dek = st.keys.system_dek(&st.store).await?;
    let secret = String::from_utf8(dek.decrypt(enc, &setting_aad(KEY)).map_err(anyhow::Error::from)?).map_err(anyhow::Error::from)?;
    Ok(Some(Provider { name, issuer, client_id, secret }))
}

/// The provider's name when users can sign in with it.
pub(super) async fn name(st: &AppState) -> ApiResult<Option<String>> {
    if st.config.public_url.is_none() {
        return Ok(None);
    }
    let s = st.store.get_setting(KEY).await?;
    Ok(s.filter(|s| s.secret_enc.is_some()).and_then(|s| s.value["name"].as_str().map(str::to_string)))
}

fn base(st: &AppState) -> ApiResult<&str> {
    let u = st.config.public_url.as_deref().ok_or_else(|| ApiError::BadRequest("single sign-on needs public_url".into()))?;
    Ok(u.trim_end_matches('/'))
}

fn redirect_uri(st: &AppState) -> ApiResult<String> {
    Ok(format!("{}/api/v1/auth/sso/callback", base(st)?))
}

/// What the provider publishes about itself.
#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: Url,
    token_endpoint: Url,
    #[serde(default)]
    token_endpoint_auth_methods_supported: Vec<String>,
}

fn client() -> ApiResult<reqwest::Client> {
    // The secret and the code must not follow a redirect.
    let c = reqwest::Client::builder().timeout(Duration::from_secs(15)).redirect(reqwest::redirect::Policy::none()).build();
    Ok(c.map_err(anyhow::Error::from)?)
}

async fn read_json<T: serde::de::DeserializeOwned>(req: reqwest::RequestBuilder) -> anyhow::Result<T> {
    let mut r = req.header(header::ACCEPT, "application/json").send().await?;
    let status = r.status();
    let mut body = Vec::new();
    while let Some(c) = r.chunk().await? {
        body.extend_from_slice(&c);
        anyhow::ensure!(body.len() <= MAX_BODY, "answer too large");
    }
    if !status.is_success() {
        // RFC 6749 error codes help the admin; nothing else is shown.
        let v: Value = serde_json::from_slice(&body).unwrap_or_default();
        anyhow::bail!("{status} {}", v["error"].as_str().unwrap_or_default());
    }
    Ok(serde_json::from_slice(&body)?)
}

async fn discover(issuer: &str) -> anyhow::Result<Discovery> {
    let url = Url::parse(&format!("{}/.well-known/openid-configuration", issuer.trim_end_matches('/')))?;
    anyhow::ensure!(secure(&url), "the address must be https");
    let d: Discovery = read_json(client()?.get(url)).await?;
    anyhow::ensure!(
        d.issuer.trim_end_matches('/') == issuer.trim_end_matches('/'),
        "the provider calls itself {}, not {issuer}",
        d.issuer
    );
    anyhow::ensure!(secure(&d.authorization_endpoint) && secure(&d.token_endpoint), "the provider's addresses must be https");
    Ok(d)
}

#[derive(Serialize)]
pub struct AdminView {
    configured: bool,
    name: Option<String>,
    issuer: Option<String>,
    client_id: Option<String>,
    redirect_uri: Option<String>,
}

pub async fn admin_get(State(st): State<AppState>, _a: AdminUser) -> ApiResult<Json<AdminView>> {
    let p = provider(&st).await?;
    let redirect_uri = redirect_uri(&st).ok();
    Ok(Json(match p {
        Some(p) => {
            AdminView { configured: true, name: Some(p.name), issuer: Some(p.issuer), client_id: Some(p.client_id), redirect_uri }
        }
        None => AdminView { configured: false, name: None, issuer: None, client_id: None, redirect_uri },
    }))
}

#[derive(Deserialize)]
pub struct AdminPut {
    name: String,
    issuer: String,
    client_id: String,
    /// Empty keeps the stored one, for the same client.
    #[serde(default)]
    client_secret: String,
}

pub async fn admin_put(
    State(st): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<AdminPut>,
) -> ApiResult<Json<Value>> {
    let name: String = req.name.trim().chars().filter(|c| !c.is_control()).take(60).collect();
    let client_id = req.client_id.trim();
    if name.is_empty() || client_id.is_empty() {
        return Err(ApiError::BadRequest("name and client_id are required".into()));
    }
    // People paste the address of the discovery document too.
    let issuer = req.issuer.trim().trim_end_matches("/.well-known/openid-configuration");
    let d = discover(issuer).await.map_err(|e| {
        tracing::info!(error = %e, "single sign-on provider not reached");
        ApiError::BadRequest(format!("sso_provider: {e}"))
    })?;
    let secret = match req.client_secret.trim() {
        "" => provider(&st)
            .await?
            .filter(|p| p.issuer == d.issuer && p.client_id == client_id)
            .map(|p| p.secret)
            .ok_or_else(|| ApiError::BadRequest("client_secret is required".into()))?,
        s => s.to_string(),
    };
    let dek = st.keys.system_dek(&st.store).await?;
    let enc = dek.encrypt(secret.as_bytes(), &setting_aad(KEY)).map_err(anyhow::Error::from)?;
    let value = json!({ "name": name, "issuer": d.issuer, "client_id": client_id });
    st.store.put_setting(KEY, &value, Some(&enc)).await?;
    st.store.audit(Some(admin.id), "admin", "sso.configured", value, None).await?;
    Ok(Json(json!({ "ok": true })))
}

/// Turns it off. Links stay, for when the same provider comes back.
pub async fn admin_delete(State(st): State<AppState>, AdminUser(admin): AdminUser) -> ApiResult<Json<Value>> {
    st.store.put_setting(KEY, &json!({}), None).await?;
    st.store.audit(Some(admin.id), "admin", "sso.removed", json!({}), None).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Serialize)]
pub struct Status {
    /// The provider; null when there is none.
    name: Option<String>,
    link: Option<SsoLink>,
}

pub async fn status(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Status>> {
    // A link to an earlier provider is of no use.
    let issuer = st.store.get_setting(KEY).await?.and_then(|s| s.value["issuer"].as_str().map(str::to_string));
    let link = st.store.sso_link(user.id).await?.filter(|l| Some(&l.issuer) == issuer.as_ref());
    Ok(Json(Status { name: name(&st).await?, link }))
}

#[derive(Serialize)]
pub struct Started {
    /// Where to send the browser.
    url: Url,
    /// To keep in this browser, for finishing.
    key: String,
}

async fn start(st: &AppState, link: Option<UserId>) -> ApiResult<Json<Started>> {
    let p = provider(st).await?.ok_or(ApiError::NotFound)?;
    let redirect = redirect_uri(st)?;
    let d = discover(&p.issuer).await.map_err(|e| {
        tracing::warn!(error = %e, "single sign-on provider not reached");
        ApiError::BadRequest("sso_unreachable".into())
    })?;
    let (state, key, nonce, pkce) = (random_state(), random_state(), random_state(), Pkce::generate());
    let mut url = d.authorization_endpoint;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &p.client_id)
        .append_pair("redirect_uri", &redirect)
        .append_pair("scope", "openid email profile")
        .append_pair("state", &state)
        .append_pair("nonce", &nonce)
        .append_pair("code_challenge", &pkce.challenge)
        .append_pair("code_challenge_method", "S256");
    st.sso.put(state, Pending { at: Instant::now(), key: key.clone(), nonce, pkce: pkce.verifier, link })?;
    Ok(Json(Started { url, key }))
}

pub async fn login_start(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> ApiResult<Json<Started>> {
    if !st.login_limiter.check(&format!("sso:{}", client_ip(&st, peer, &headers))) {
        return Err(ApiError::TooManyRequests);
    }
    start(&st, None).await
}

#[derive(Deserialize)]
pub struct LinkRequest {
    password: String,
    /// Required when two-factor login is on.
    #[serde(default)]
    code: String,
}

/// Starts linking. Asks for the password again, as for a passkey: it is a
/// way in.
pub async fn link_start(State(st): State<AppState>, user: AuthUser, Json(req): Json<LinkRequest>) -> ApiResult<Json<Started>> {
    let u = st.store.user_by_id(user.id).await?;
    reauth_full(&st, &u, &req.password, &req.code).await?;
    start(&st, Some(user.id)).await
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    #[serde(default)]
    code: String,
    #[serde(default)]
    state: String,
}

/// The provider sends the browser here; the app, which has the key, takes
/// over. In the fragment, which goes into no log and no `Referer`.
pub async fn callback(State(st): State<AppState>, Query(q): Query<CallbackQuery>) -> ApiResult<impl IntoResponse> {
    let q = url::form_urlencoded::Serializer::new(String::new()).append_pair("state", &q.state).append_pair("code", &q.code).finish();
    let to = format!("{}/#sso?{q}", base(&st)?);
    Ok((StatusCode::SEE_OTHER, [(header::LOCATION, to), (header::CACHE_CONTROL, "no-store".into())]))
}

#[derive(Deserialize)]
pub struct Finish {
    state: String,
    code: String,
    key: String,
    #[serde(default)]
    device_name: String,
}

pub async fn login_finish(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<Finish>,
) -> ApiResult<Json<LoginResponse>> {
    let ip = client_ip(&st, peer, &headers);
    let (issuer, who) = identify(&st, &req, None).await?;
    let Some(user) = st.store.sso_login(&issuer, &who.subject).await? else {
        st.store.audit(None, "user", "login.sso_unlinked", json!({ "name": who.name }), Some(&ip)).await?;
        return Err(ApiError::BadRequest("sso_unlinked".into()));
    };
    st.login_limiter.reset(&format!("sso:{ip}"));
    open_session(&st, user, &req.device_name, json!({ "sso": who.name }), &ip).await.map(Json)
}

pub async fn link_finish(State(st): State<AppState>, user: AuthUser, Json(req): Json<Finish>) -> ApiResult<Json<Value>> {
    let (issuer, who) = identify(&st, &req, Some(user.id)).await?;
    st.store.set_sso_link(user.id, &issuer, &who.subject, &who.name).await?;
    st.store.audit(Some(user.id), "user", "sso.linked", json!({ "issuer": issuer, "name": who.name }), None).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn unlink(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    if !st.store.delete_sso_link(user.id).await? {
        return Err(ApiError::NotFound);
    }
    st.store.audit(Some(user.id), "user", "sso.unlinked", json!({}), None).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Debug, PartialEq)]
struct Identity {
    subject: String,
    name: String,
}

/// Who signed in at the provider, and at which.
async fn identify(st: &AppState, req: &Finish, link: Option<UserId>) -> ApiResult<(String, Identity)> {
    let pending = st.sso.take(&req.state, &req.key, link).ok_or_else(failed)?;
    if req.code.is_empty() {
        return Err(failed());
    }
    let p = provider(st).await?.ok_or_else(failed)?;
    let redirect = redirect_uri(st)?;
    let who = async {
        let d = discover(&p.issuer).await?;
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", &req.code),
            ("redirect_uri", &redirect),
            ("code_verifier", &pending.pkce),
        ];
        let mut r = client().map_err(|e| anyhow::anyhow!("{e}"))?.post(d.token_endpoint);
        let methods = &d.token_endpoint_auth_methods_supported;
        if methods.is_empty() || methods.iter().any(|m| m == "client_secret_basic") {
            // RFC 6749 §2.3.1: both parts are form-encoded first.
            let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
            r = r.basic_auth(enc(&p.client_id), Some(enc(&p.secret)));
        } else {
            form.extend([("client_id", p.client_id.as_str()), ("client_secret", &p.secret)]);
        }
        #[derive(Deserialize)]
        struct Tokens {
            id_token: String,
        }
        let t: Tokens = read_json(r.form(&form)).await?;
        check_id_token(&t.id_token, &p.issuer, &p.client_id, &pending.nonce, chrono::Utc::now().timestamp())
    };
    let who = who.await.map_err(|e: anyhow::Error| {
        tracing::warn!(error = %e, "single sign-on failed");
        failed()
    })?;
    Ok((p.issuer, who))
}

/// Checks an ID token that came straight from the provider over TLS, which
/// makes checking its signature unnecessary (OpenID Connect Core 3.1.3.7).
fn check_id_token(token: &str, issuer: &str, client_id: &str, nonce: &str, now: i64) -> anyhow::Result<Identity> {
    let part = token.split('.').nth(1).ok_or_else(|| anyhow::anyhow!("not an ID token"))?;
    let c: Value = serde_json::from_slice(&BASE64_URL_SAFE_NO_PAD.decode(part.trim_end_matches('='))?)?;
    let text = |k: &str| c[k].as_str().unwrap_or_default();
    anyhow::ensure!(text("iss") == issuer, "ID token from another issuer");
    let for_us = match &c["aud"] {
        Value::String(a) => a == client_id,
        Value::Array(a) => a.iter().any(|a| a == client_id) && (a.len() == 1 || text("azp") == client_id),
        _ => false,
    };
    anyhow::ensure!(for_us, "ID token for another client");
    anyhow::ensure!(c["exp"].as_f64().is_some_and(|e| e as i64 > now - 60), "ID token expired");
    anyhow::ensure!(text("nonce") == nonce, "ID token for another sign-in");
    let subject = text("sub").to_string();
    anyhow::ensure!(!subject.is_empty() && subject.len() <= 255, "ID token without a subject");
    let name = ["email", "preferred_username", "name"].into_iter().map(text).find(|n| !n.trim().is_empty()).unwrap_or(&subject);
    let name = name.chars().filter(|c| !c.is_control()).take(200).collect();
    Ok(Identity { subject, name })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_is_good_once_and_only_where_it_started() {
        let s = Sso::default();
        let user = UserId::new();
        let put = |link| {
            let state = random_state();
            let p = Pending { at: Instant::now(), key: "k".into(), nonce: "n".into(), pkce: "p".into(), link };
            s.put(state.clone(), p).ok().unwrap();
            state
        };
        let a = put(None);
        assert!(s.take(&a, "k", None).is_some());
        assert!(s.take(&a, "k", None).is_none());
        assert!(s.take(&put(None), "other", None).is_none());
        // A login does not link, nor the other way round.
        assert!(s.take(&put(None), "k", Some(user)).is_none());
        assert!(s.take(&put(Some(user)), "k", None).is_none());
        assert!(s.take(&put(Some(user)), "k", Some(UserId::new())).is_none());
        assert!(s.take(&put(Some(user)), "k", Some(user)).is_some());
    }

    #[test]
    fn id_tokens() {
        let good = json!({"iss": "https://id.example", "aud": "mm", "exp": 1000, "nonce": "n", "sub": "u1", "email": "a@b.example"});
        let check = |change: Value| {
            let mut c = good.clone();
            c.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
            let t = format!("e30.{}.sig", BASE64_URL_SAFE_NO_PAD.encode(c.to_string()));
            check_id_token(&t, "https://id.example", "mm", "n", 990)
        };
        assert_eq!(check(json!({})).unwrap(), Identity { subject: "u1".into(), name: "a@b.example".into() });
        assert_eq!(check(json!({"email": null, "preferred_username": "ann"})).unwrap().name, "ann");
        assert!(check(json!({"aud": ["mm"]})).is_ok());
        assert!(check(json!({"aud": ["mm", "x"], "azp": "mm"})).is_ok());
        for bad in [
            json!({"iss": "https://id.example.evil"}),
            json!({"aud": "x"}),
            json!({"aud": ["mm", "x"], "azp": "x"}),
            json!({"aud": null}),
            json!({"exp": 900}),
            json!({"exp": null}),
            json!({"nonce": "m"}),
            json!({"nonce": null}),
            json!({"sub": ""}),
            json!({"sub": 7}),
        ] {
            assert!(check(bad.clone()).is_err(), "{bad}");
        }
        assert!(check_id_token("x", "i", "c", "n", 0).is_err());
    }
}
