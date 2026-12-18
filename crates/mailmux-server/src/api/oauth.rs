//! Google OAuth: the admin registers their own Google Cloud OAuth client in the
//! web UI; users then connect Gmail accounts through the authorisation-code flow with PKCE.

use axum::extract::{Query, State};
use axum::response::Html;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::auth::{AdminUser, AuthUser};
use crate::error::{ApiError, ApiResult};
use crate::keys::{account_aad, setting_aad};
use mailmux_core::ProviderKind;
use mailmux_store::accounts::{self, AccountStatus};
use mailmux_store::settings::OAuthState;
use crate::state::AppState;

const GOOGLE_KEY: &str = "oauth.google";

pub(crate) struct GoogleClient {
    pub client_id: String,
    pub client_secret: String,
}

pub(crate) async fn google_client(st: &AppState) -> ApiResult<Option<GoogleClient>> {
    let Some(s) = st.store.get_setting(GOOGLE_KEY).await? else { return Ok(None) };
    let (Some(client_id), Some(enc)) = (s.value.get("client_id").and_then(|v| v.as_str()), s.secret_enc) else {
        return Ok(None);
    };
    let dek = st.keys.system_dek(&st.store).await?;
    let secret = dek.decrypt(&enc, &setting_aad(GOOGLE_KEY)).map_err(anyhow::Error::from)?;
    Ok(Some(GoogleClient {
        client_id: client_id.to_string(),
        client_secret: String::from_utf8(secret).map_err(anyhow::Error::from)?,
    }))
}

pub(crate) fn google_redirect_uri(st: &AppState) -> Option<String> {
    st.config
        .public_url
        .as_ref()
        .map(|u| format!("{}/api/v1/oauth/google/callback", u.trim_end_matches('/')))
}

pub async fn google_status(State(st): State<AppState>, _user: AuthUser) -> ApiResult<Json<serde_json::Value>> {
    let configured = google_client(&st).await?.is_some() && google_redirect_uri(&st).is_some();
    Ok(Json(json!({ "configured": configured })))
}

#[derive(Serialize)]
pub struct GoogleAdminView {
    client_id: Option<String>,
    configured: bool,
    /// Paste this into Google Cloud Console → Credentials → Authorised redirect URIs.
    redirect_uri: Option<String>,
}

pub async fn admin_get_google(State(st): State<AppState>, _a: AdminUser) -> ApiResult<Json<GoogleAdminView>> {
    let c = google_client(&st).await?;
    Ok(Json(GoogleAdminView {
        configured: c.is_some(),
        client_id: c.map(|c| c.client_id),
        redirect_uri: google_redirect_uri(&st),
    }))
}

#[derive(Deserialize)]
pub struct GoogleAdminPut {
    client_id: String,
    client_secret: String,
}

pub async fn admin_put_google(
    State(st): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<GoogleAdminPut>,
) -> ApiResult<Json<serde_json::Value>> {
    let client_id = req.client_id.trim();
    if !client_id.ends_with(".apps.googleusercontent.com") {
        return Err(ApiError::BadRequest("client_id should end with .apps.googleusercontent.com".into()));
    }
    if req.client_secret.trim().is_empty() {
        return Err(ApiError::BadRequest("client_secret is required".into()));
    }
    let dek = st.keys.system_dek(&st.store).await?;
    let enc = dek.encrypt(req.client_secret.trim().as_bytes(), &setting_aad(GOOGLE_KEY)).map_err(anyhow::Error::from)?;
    st.store.put_setting(GOOGLE_KEY, &json!({ "client_id": client_id }), Some(&enc)).await?;
    st.store.audit(Some(admin.id), "admin", "oauth.google.configured", json!({ "client_id": client_id }), None).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct StartRequest {
    redirect_after: Option<String>,
}

/// Begin connecting a Gmail account: returns Google's consent URL.
pub async fn google_start(
    State(st): State<AppState>,
    user: AuthUser,
    Json(req): Json<StartRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let client = google_client(&st).await?.ok_or_else(|| ApiError::BadRequest("Google OAuth is not configured by the admin".into()))?;
    let redirect_uri = google_redirect_uri(&st)
        .ok_or_else(|| ApiError::BadRequest("MAILMUX_PUBLIC_URL must be set for Google sign-in".into()))?;
    let pkce = mailmux_gmail::oauth::Pkce::generate();
    let state = mailmux_gmail::oauth::random_state();
    // Only same-site relative paths, to avoid an open redirect.
    let redirect_after = req.redirect_after.filter(|r| r.starts_with('/') && !r.starts_with("//"));
    st.store
        .create_oauth_state(
            &state,
            &OAuthState { user_id: user.id, provider: "gmail".into(), pkce_verifier: pkce.verifier.clone(), redirect_after },
        )
        .await?;
    let url = mailmux_gmail::oauth::authorization_url(&client.client_id, &redirect_uri, &state, &pkce.challenge);
    Ok(Json(json!({ "auth_url": url })))
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

fn page(title: &str, body: &str, back: Option<&str>) -> Html<String> {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let link = back.map(|b| format!(r#"<p><a href="{}">Back to Mailmux</a></p>"#, esc(b))).unwrap_or_default();
    Html(format!(
        r#"<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>{t}</title>
<body style="font-family:system-ui;max-width:32rem;margin:4rem auto;padding:0 1rem"><h1>{t}</h1><p>{b}</p>{link}</body>"#,
        t = esc(title),
        b = esc(body)
    ))
}

/// Google redirects the browser here after consent.
pub async fn google_callback(State(st): State<AppState>, Query(q): Query<CallbackQuery>) -> Html<String> {
    match finish_google(&st, q).await {
        Ok((email, back)) => page("Gmail account connected", &format!("{email} is syncing now. You can close this window."), Some(&back)),
        Err(e) => {
            tracing::warn!(error = %e, "google oauth callback failed");
            page("Could not connect the account", &e.to_string(), Some("/"))
        }
    }
}

async fn finish_google(st: &AppState, q: CallbackQuery) -> anyhow::Result<(String, String)> {
    if let Some(err) = q.error {
        anyhow::bail!("Google refused the request: {err}");
    }
    let (Some(code), Some(state)) = (q.code, q.state) else { anyhow::bail!("missing code or state") };
    let pending = st.store.take_oauth_state(&state).await?.ok_or_else(|| anyhow::anyhow!("this sign-in link expired; start again"))?;
    let client = google_client(st).await.map_err(|e| anyhow::anyhow!("{e}"))?.ok_or_else(|| anyhow::anyhow!("Google OAuth is not configured"))?;
    let redirect_uri = google_redirect_uri(st).ok_or_else(|| anyhow::anyhow!("public URL not set"))?;
    let tokens = mailmux_gmail::oauth::exchange_code(
        &client.client_id,
        &client.client_secret,
        &redirect_uri,
        &code,
        &pending.pkce_verifier,
        "https://oauth2.googleapis.com/token",
    )
    .await?;
    let user = pending.user_id;
    let config = json!({ "email": tokens.email, "refresh_token": tokens.refresh_token });
    let dek = st.keys.dek(&st.store, user).await?;
    let enc = dek.encrypt(&serde_json::to_vec(&config)?, &account_aad(user))?;

    let mut tx = st.store.user_tx(user).await?;
    let existing = accounts::list_accounts(&mut tx)
        .await?
        .into_iter()
        .find(|a| a.provider == ProviderKind::Gmail && a.email.eq_ignore_ascii_case(&tokens.email));
    let id = match existing {
        // Re-authentication of an account we already have.
        Some(a) => {
            accounts::update_account_config(&mut tx, a.id, &enc).await?;
            accounts::set_status(&mut tx, a.id, AccountStatus::Active, None).await?;
            st.sync.stop(a.id);
            a.id
        }
        None => accounts::create_account(&mut tx, user, ProviderKind::Gmail, &tokens.email, "", &enc).await?.id,
    };
    tx.commit().await?;
    st.store.audit(Some(user), "user", "account.oauth_connected", json!({ "account": id, "provider": "gmail" }), None).await?;
    st.sync.reload();
    Ok((tokens.email, pending.redirect_after.unwrap_or_else(|| "/".into())))
}
