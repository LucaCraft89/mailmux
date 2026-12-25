//! OAuth sign-in for Gmail (Google) and Outlook (Microsoft Graph). The admin
//! registers their own OAuth client for each in the web UI; users then connect
//! accounts through the authorisation-code flow with PKCE. Both share one set
//! of routes, `/oauth/{google|microsoft}/...`.

use axum::extract::{Path, Query, State};
use axum::response::Html;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::auth::{AdminUser, AuthUser};
use crate::error::{ApiError, ApiResult};
use crate::keys::{account_aad, setting_aad};
use crate::state::AppState;
use mailmux_core::{ProviderKind, UserId};
use mailmux_store::accounts::{self, AccountStatus};
use mailmux_store::settings::OAuthState;

/// An OAuth identity provider Mailmux can connect mailboxes through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Idp {
    Google,
    Microsoft,
}

impl Idp {
    fn parse(s: &str) -> ApiResult<Self> {
        match s {
            "google" => Ok(Idp::Google),
            "microsoft" => Ok(Idp::Microsoft),
            _ => Err(ApiError::NotFound),
        }
    }
    fn slug(self) -> &'static str {
        match self {
            Idp::Google => "google",
            Idp::Microsoft => "microsoft",
        }
    }
    fn setting_key(self) -> &'static str {
        match self {
            Idp::Google => "oauth.google",
            Idp::Microsoft => "oauth.microsoft",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Idp::Google => "Google",
            Idp::Microsoft => "Microsoft",
        }
    }
    fn account_kind(self) -> ProviderKind {
        match self {
            Idp::Google => ProviderKind::Gmail,
            Idp::Microsoft => ProviderKind::Graph,
        }
    }
    /// Value stored in `oauth_states.provider`.
    fn state_tag(self) -> &'static str {
        match self {
            Idp::Google => "gmail",
            Idp::Microsoft => "graph",
        }
    }
}

/// Whose calendars a consent is for, in `oauth_states.provider`.
fn calendar_tag(idp: Idp) -> &'static str {
    match idp {
        Idp::Google => "gcal",
        Idp::Microsoft => "mscal",
    }
}

pub(super) const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

/// The admin-registered OAuth client of an identity provider.
pub(crate) struct OAuthClient {
    pub client_id: String,
    pub client_secret: String,
    /// Entra ID tenant (Microsoft only): `common`, `organizations`, `consumers` or a tenant id.
    pub tenant: Option<String>,
}

pub(crate) async fn oauth_client(st: &AppState, idp: Idp) -> ApiResult<Option<OAuthClient>> {
    let key = idp.setting_key();
    let Some(s) = st.store.get_setting(key).await? else { return Ok(None) };
    let (Some(client_id), Some(enc)) = (s.value.get("client_id").and_then(|v| v.as_str()), s.secret_enc) else {
        return Ok(None);
    };
    let dek = st.keys.system_dek(&st.store).await?;
    let secret = dek.decrypt(&enc, &setting_aad(key)).map_err(anyhow::Error::from)?;
    Ok(Some(OAuthClient {
        client_id: client_id.to_string(),
        client_secret: String::from_utf8(secret).map_err(anyhow::Error::from)?,
        tenant: s.value.get("tenant").and_then(|v| v.as_str()).map(str::to_string),
    }))
}

pub(crate) async fn google_client(st: &AppState) -> ApiResult<Option<OAuthClient>> {
    oauth_client(st, Idp::Google).await
}

pub(super) async fn microsoft_client(st: &AppState) -> ApiResult<Option<OAuthClient>> {
    oauth_client(st, Idp::Microsoft).await
}

pub(crate) fn redirect_uri(st: &AppState, idp: Idp) -> Option<String> {
    st.config
        .public_url
        .as_ref()
        .map(|u| format!("{}/api/v1/oauth/{}/callback", u.trim_end_matches('/'), idp.slug()))
}

pub async fn status(State(st): State<AppState>, _user: AuthUser, Path(idp): Path<String>) -> ApiResult<Json<serde_json::Value>> {
    let idp = Idp::parse(&idp)?;
    let configured = oauth_client(&st, idp).await?.is_some() && redirect_uri(&st, idp).is_some();
    Ok(Json(json!({ "configured": configured })))
}

#[derive(Serialize)]
pub struct AdminView {
    client_id: Option<String>,
    configured: bool,
    /// Register this as the redirect URI in Google Cloud Console or the Entra admin center.
    redirect_uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tenant: Option<String>,
}

pub async fn admin_get(State(st): State<AppState>, _a: AdminUser, Path(idp): Path<String>) -> ApiResult<Json<AdminView>> {
    let idp = Idp::parse(&idp)?;
    let c = oauth_client(&st, idp).await?;
    Ok(Json(AdminView {
        configured: c.is_some(),
        tenant: match idp {
            Idp::Microsoft => Some(c.as_ref().and_then(|c| c.tenant.clone()).unwrap_or_else(|| "common".into())),
            Idp::Google => None,
        },
        client_id: c.map(|c| c.client_id),
        redirect_uri: redirect_uri(&st, idp),
    }))
}

#[derive(Deserialize)]
pub struct AdminPut {
    client_id: String,
    client_secret: String,
    /// Microsoft only; defaults to `common` (work, school and personal accounts).
    tenant: Option<String>,
}

fn is_guid(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12]) && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Tenant names Entra ID accepts in its endpoint paths.
fn valid_tenant(t: &str) -> bool {
    matches!(t, "common" | "organizations" | "consumers")
        || is_guid(t)
        || (t.contains('.') && t.len() <= 253 && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.'))
}

pub async fn admin_put(
    State(st): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(idp): Path<String>,
    Json(req): Json<AdminPut>,
) -> ApiResult<Json<serde_json::Value>> {
    let idp = Idp::parse(&idp)?;
    let client_id = req.client_id.trim();
    let mut value = json!({ "client_id": client_id });
    match idp {
        Idp::Google if !client_id.ends_with(".apps.googleusercontent.com") => {
            return Err(ApiError::BadRequest("client_id should end with .apps.googleusercontent.com".into()));
        }
        Idp::Google => {}
        Idp::Microsoft => {
            if !is_guid(client_id) {
                return Err(ApiError::BadRequest("client_id should be the application (client) ID, a GUID".into()));
            }
            let tenant = req.tenant.as_deref().map(str::trim).filter(|t| !t.is_empty()).unwrap_or("common");
            if !valid_tenant(tenant) {
                return Err(ApiError::BadRequest(
                    "tenant should be common, organizations, consumers, a tenant id or a domain".into(),
                ));
            }
            value["tenant"] = tenant.into();
        }
    }
    if req.client_secret.trim().is_empty() {
        return Err(ApiError::BadRequest("client_secret is required".into()));
    }
    let key = idp.setting_key();
    let dek = st.keys.system_dek(&st.store).await?;
    let enc = dek.encrypt(req.client_secret.trim().as_bytes(), &setting_aad(key)).map_err(anyhow::Error::from)?;
    st.store.put_setting(key, &value, Some(&enc)).await?;
    st.store
        .audit(Some(admin.id), "admin", &format!("{key}.configured"), json!({ "client_id": client_id }), None)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct StartRequest {
    redirect_after: Option<String>,
    /// Reconnecting: the account's address, so the provider preselects it.
    #[serde(default)]
    login_hint: Option<String>,
}

/// Begin connecting an account: returns the provider's consent URL.
pub async fn start(
    State(st): State<AppState>,
    user: AuthUser,
    Path(idp): Path<String>,
    Json(req): Json<StartRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let url = begin(&st, user.id, Idp::parse(&idp)?, false, req.redirect_after, req.login_hint.as_deref()).await?;
    Ok(Json(json!({ "auth_url": url })))
}

/// The consent URL, for a mailbox or (`calendar`) the
/// user's calendars there.
pub(super) async fn begin(
    st: &AppState,
    user: UserId,
    idp: Idp,
    calendar: bool,
    redirect_after: Option<String>,
    login_hint: Option<&str>,
) -> ApiResult<String> {
    let client = oauth_client(st, idp)
        .await?
        .ok_or_else(|| ApiError::BadRequest(format!("{} sign-in is not configured by the admin", idp.label())))?;
    let redirect_uri = redirect_uri(st, idp)
        .ok_or_else(|| ApiError::BadRequest(format!("MAILMUX_PUBLIC_URL must be set for {} sign-in", idp.label())))?;
    // Both crates implement the same RFC 7636 PKCE and random state.
    let pkce = mailmux_gmail::oauth::Pkce::generate();
    let state = mailmux_gmail::oauth::random_state();
    // Only same-site relative paths, to avoid an open redirect.
    let redirect_after = redirect_after.filter(|r| r.starts_with('/') && !r.starts_with("//"));
    st.store
        .create_oauth_state(
            &state,
            &OAuthState { user_id: user, provider: if calendar { calendar_tag(idp) } else { idp.state_tag() }.into(), pkce_verifier: pkce.verifier.clone(), redirect_after },
        )
        .await?;
    let scopes = match (idp, calendar) {
        (Idp::Google, false) => mailmux_gmail::oauth::SCOPES,
        (Idp::Google, true) => mailmux_gmail::oauth::CALENDAR_SCOPES,
        (Idp::Microsoft, false) => mailmux_graph::oauth::SCOPES,
        (Idp::Microsoft, true) => mailmux_graph::oauth::CALENDAR_SCOPES,
    };
    let url = match idp {
        Idp::Google => mailmux_gmail::oauth::authorization_url(scopes, &client.client_id, &redirect_uri, &state, &pkce.challenge),
        Idp::Microsoft => mailmux_graph::oauth::authorization_url(
            scopes,
            &client.client_id,
            client.tenant.as_deref().unwrap_or("common"),
            &redirect_uri,
            &state,
            &pkce.challenge,
        ),
    };
    Ok(with_login_hint(&url, login_hint))
}

/// Adds `login_hint` (understood by Google and Microsoft) when it looks like
/// an address.
fn with_login_hint(url: &str, hint: Option<&str>) -> String {
    let Some(hint) = hint.map(str::trim).filter(|h| h.contains('@') && h.len() <= 320) else {
        return url.to_string();
    };
    match reqwest::Url::parse(url) {
        Ok(mut u) => {
            u.query_pairs_mut().append_pair("login_hint", hint);
            u.to_string()
        }
        Err(_) => url.to_string(),
    }
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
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

/// The provider redirects the browser here after consent.
pub async fn callback(State(st): State<AppState>, Path(idp): Path<String>, Query(q): Query<CallbackQuery>) -> Html<String> {
    let Ok(idp) = Idp::parse(&idp) else { return page("Not found", "Unknown sign-in provider.", Some("/")) };
    let what = match idp {
        Idp::Google => "Gmail account connected",
        Idp::Microsoft => "Outlook account connected",
    };
    match finish(&st, idp, q).await {
        Ok(Done::Mailbox(email, back)) => page(what, &format!("{email} is syncing now. You can close this window."), Some(&back)),
        Ok(Done::Calendar(email)) => {
            page(&format!("{} connected", if idp == Idp::Google { "Google Calendar" } else { "Outlook calendar" }), &format!("Events can be added to the calendars of {email}. You can close this window."), Some("/"))
        }
        Err(e) => {
            tracing::warn!(error = %e, provider = idp.slug(), "oauth callback failed");
            page("Could not connect", &e.to_string(), Some("/"))
        }
    }
}

enum Done {
    /// The address, and where to go back to.
    Mailbox(String, String),
    Calendar(String),
}

async fn finish(st: &AppState, idp: Idp, q: CallbackQuery) -> anyhow::Result<Done> {
    if let Some(err) = q.error {
        // Entra ID puts the useful part (AADSTS code and text) in error_description.
        let detail = q.error_description.as_deref().and_then(|d| d.lines().next()).unwrap_or("");
        anyhow::bail!("{} refused the request: {err} {detail}", idp.label());
    }
    let (Some(code), Some(state)) = (q.code, q.state) else { anyhow::bail!("missing code or state") };
    let pending = st.store.take_oauth_state(&state).await?.ok_or_else(|| anyhow::anyhow!("this sign-in link expired; start again"))?;
    let calendar = pending.provider == calendar_tag(idp);
    if !calendar && pending.provider != idp.state_tag() {
        anyhow::bail!("this sign-in link belongs to another provider; start again");
    }
    let client = oauth_client(st, idp)
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .ok_or_else(|| anyhow::anyhow!("{} sign-in is not configured", idp.label()))?;
    let redirect_uri = redirect_uri(st, idp).ok_or_else(|| anyhow::anyhow!("public URL not set"))?;
    let (email, refresh_token) = match idp {
        Idp::Google => {
            let t = mailmux_gmail::oauth::exchange_code(
                &client.client_id,
                &client.client_secret,
                &redirect_uri,
                &code,
                &pending.pkce_verifier,
                GOOGLE_TOKEN_URL,
            )
            .await?;
            if calendar {
                super::calendar::google_connected(st, pending.user_id, &t.email, t.access_token, &t.refresh_token).await?;
                return Ok(Done::Calendar(t.email));
            }
            (t.email, t.refresh_token)
        }
        Idp::Microsoft => {
            let tenant = client.tenant.as_deref().unwrap_or("common");
            let t = mailmux_graph::oauth::exchange_code(
                if calendar { mailmux_graph::oauth::CALENDAR_SCOPES } else { mailmux_graph::oauth::SCOPES },
                &client.client_id,
                &client.client_secret,
                &redirect_uri,
                &code,
                &pending.pkce_verifier,
                &mailmux_graph::token_url_for_tenant(tenant),
            )
            .await?;
            if calendar {
                super::calendar::microsoft_connected(st, &client, pending.user_id, &t.email, &t.refresh_token).await?;
                return Ok(Done::Calendar(t.email));
            }
            (t.email, t.refresh_token)
        }
    };
    let user = pending.user_id;
    let kind = idp.account_kind();
    let config = json!({ "email": email, "refresh_token": refresh_token });
    let dek = st.keys.dek(&st.store, user).await?;
    let enc = dek.encrypt(&serde_json::to_vec(&config)?, &account_aad(user))?;

    let mut tx = st.store.user_tx(user).await?;
    let existing = accounts::list_accounts(&mut tx)
        .await?
        .into_iter()
        .find(|a| a.provider == kind && a.email.eq_ignore_ascii_case(&email));
    let id = match existing {
        // Re-authentication of an account we already have.
        Some(a) => {
            accounts::update_account_config(&mut tx, a.id, &enc).await?;
            accounts::set_status(&mut tx, a.id, AccountStatus::Active, None).await?;
            st.sync.stop(a.id);
            a.id
        }
        None => accounts::create_account(&mut tx, user, kind, &email, "", &enc).await?.id,
    };
    tx.commit().await?;
    st.store
        .audit(Some(user), "user", "account.oauth_connected", json!({ "account": id, "provider": idp.state_tag() }), None)
        .await?;
    st.sync.reload();
    Ok(Done::Mailbox(email, pending.redirect_after.unwrap_or_else(|| "/".into())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_hint_is_appended_only_for_addresses() {
        let base = "https://accounts.example.com/auth?client_id=x";
        assert_eq!(with_login_hint(base, None), base);
        assert_eq!(with_login_hint(base, Some("nope")), base);
        assert_eq!(with_login_hint(base, Some(" me+a@x.org ")), format!("{base}&login_hint=me%2Ba%40x.org"));
    }

    #[test]
    fn tenants_and_ids() {
        assert!(is_guid("6731de76-14a6-49ae-97bc-6eba6914391e"));
        assert!(!is_guid("6731de76-14a6-49ae-97bc-6eba6914391"));
        assert!(!is_guid("xyz"));
        for t in ["common", "organizations", "consumers", "contoso.onmicrosoft.com", "6731de76-14a6-49ae-97bc-6eba6914391e"] {
            assert!(valid_tenant(t), "{t}");
        }
        for t in ["", "../x", "a/b", "contoso", "c?x=1.com"] {
            assert!(!valid_tenant(t), "{t}");
        }
    }
}
