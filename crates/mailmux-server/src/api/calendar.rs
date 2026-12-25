//! The calendar that events from mail are added to: on a CalDAV server,
//! which Google has too (signed in to with OAuth).

use std::future::Future;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::Json;
use mailmux_core::{MessageId, ProviderError, UserId};
use mailmux_store::calendar::{self as store, Target};
use reqwest::Url;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::api::oauth::{self, Idp};
use crate::caldav::{self, Outcome};
use crate::carddav::{parse_url, Client, DavError};
use crate::error::{ApiError, ApiResult};
use crate::keys::caldav_aad;
use crate::state::AppState;

/// Value in `oauth_states.provider` for a calendar's consent.
pub(super) const GOOGLE_TAG: &str = "gcal";
const WAIT: Duration = Duration::from_secs(20);

fn bad(e: DavError) -> ApiError {
    ApiError::BadRequest(e.to_string().replacen("carddav", "caldav", 1))
}

/// Google's errors have other remedies.
fn bad_google(e: DavError) -> ApiError {
    match e {
        DavError::Auth => ApiError::BadRequest("google_calendar_auth".into()),
        e => bad(e),
    }
}

async fn within<T>(work: impl Future<Output = Result<T, DavError>>) -> Result<T, DavError> {
    tokio::time::timeout(WAIT, work).await.unwrap_or(Err(DavError::Unreachable))
}

pub async fn get(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Option<Target>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let t = store::get(&mut tx, user.id).await?;
    tx.commit().await?;
    Ok(Json(t))
}

#[derive(Deserialize)]
pub struct Connect {
    url: String,
    username: String,
    password: String,
}

/// Signs in, finds the calendars and keeps the account. The calendar
/// chosen before stays chosen when it is still there.
pub async fn connect(State(st): State<AppState>, user: AuthUser, Json(req): Json<Connect>) -> ApiResult<Json<Target>> {
    let username = req.username.trim();
    if username.is_empty() || req.password.is_empty() || username.len() > 500 || req.password.len() > 1000 || req.url.len() > 2000 {
        return Err(ApiError::BadRequest("url, username and password are needed".into()));
    }
    let url = parse_url(&req.url).map_err(bad)?;
    let client = Client::new(url.clone(), username, &req.password).map_err(bad)?;
    let calendars = within(caldav::calendars(&client)).await.map_err(bad)?;
    let dek = st.keys.dek(&st.store, user.id).await?;
    let password_enc = dek.encrypt(req.password.as_bytes(), &caldav_aad(user.id)).map_err(anyhow::Error::from)?;
    let mut tx = st.store.user_tx(user.id).await?;
    let before = store::get(&mut tx, user.id).await?;
    let auto = before.as_ref().is_some_and(|t| t.auto);
    let calendar = before.map(|t| t.calendar).filter(|b| calendars.iter().any(|c| c.url == *b)).or_else(|| calendars.first().map(|c| c.url.clone()));
    let calendar = calendar.ok_or_else(|| bad(DavError::NotFound))?;
    let t = Target { kind: "caldav".into(), url: url.into(), username: username.into(), password_enc, calendars, calendar, auto, error: None };
    store::put(&mut tx, user.id, &t).await?;
    tx.commit().await?;
    Ok(Json(t))
}

#[derive(Deserialize)]
pub struct GoogleStart {
    #[serde(default)]
    login_hint: Option<String>,
}

/// Google's consent page for the calendar. It comes back to the callback
/// Gmail uses, which calls [`google_connected`].
pub async fn google_start(
    State(st): State<AppState>,
    user: AuthUser,
    Json(req): Json<GoogleStart>,
) -> ApiResult<Json<serde_json::Value>> {
    let url = oauth::begin(&st, user.id, Idp::Google, Some(GOOGLE_TAG), None, req.login_hint.as_deref()).await?;
    Ok(Json(json!({ "auth_url": url })))
}

/// The user agreed: finds the calendars and keeps the consent.
pub(super) async fn google_connected(st: &AppState, user: UserId, email: &str, access: String, refresh: &str) -> anyhow::Result<()> {
    let root = Url::parse(caldav::GOOGLE)?;
    let base = caldav::google_base(&root, email)?;
    let client = Client::with_token(base.clone(), access)?;
    let calendars = within(caldav::calendars(&client)).await.map_err(|e| match e {
        DavError::NotFound | DavError::Auth => anyhow::anyhow!(
            "Google did not show your calendars. Allow access to Google Calendar on its page, and make sure that the CalDAV API is enabled in the Google Cloud project (see docs/accounts/gmail.md)."
        ),
        _ => anyhow::anyhow!("Google Calendar could not be reached. Try again later."),
    })?;
    let dek = st.keys.dek(&st.store, user).await?;
    let password_enc = dek.encrypt(refresh.as_bytes(), &caldav_aad(user))?;
    let mut tx = st.store.user_tx(user).await?;
    let before = store::get(&mut tx, user).await?;
    let auto = before.as_ref().is_some_and(|t| t.auto);
    let calendar = before
        .map(|t| t.calendar)
        .filter(|b| calendars.iter().any(|c| c.url == *b))
        .or_else(|| caldav::google_primary(&calendars, email))
        .unwrap_or_else(|| calendars[0].url.clone());
    let t = Target { kind: "google".into(), url: base.into(), username: email.into(), password_enc, calendars, calendar, auto, error: None };
    store::put(&mut tx, user, &t).await?;
    tx.commit().await?;
    Ok(())
}

/// Signs in to the calendar's server.
pub(crate) async fn sign_in(st: &AppState, user: UserId, t: &Target) -> ApiResult<Client> {
    let dek = st.keys.dek(&st.store, user).await?;
    let secret = dek.decrypt(&t.password_enc, &caldav_aad(user)).map_err(anyhow::Error::from)?;
    let secret = String::from_utf8(secret).map_err(anyhow::Error::from)?;
    let url = parse_url(&t.url).map_err(bad)?;
    if t.kind != "google" {
        return Client::new(url, &t.username, &secret).map_err(bad);
    }
    let app = oauth::google_client(st).await?.ok_or_else(|| bad_google(DavError::Auth))?;
    let token = mailmux_gmail::oauth::refresh_access_token(&app.client_id, &app.client_secret, &secret, oauth::GOOGLE_TOKEN_URL)
        .await
        .map_err(|e| {
            tracing::info!(error = %e, "Google Calendar sign-in failed");
            bad_google(if matches!(e, ProviderError::Auth(_)) { DavError::Auth } else { DavError::Unreachable })
        })?;
    Client::with_token(url, token).map_err(bad)
}

#[derive(Deserialize)]
pub struct Choose {
    calendar: Option<String>,
    /// Add events from new mail without being asked.
    auto: Option<bool>,
}

pub async fn choose(State(st): State<AppState>, user: AuthUser, Json(req): Json<Choose>) -> ApiResult<Json<Target>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let mut t = store::get(&mut tx, user.id).await?.ok_or(ApiError::NotFound)?;
    if let Some(calendar) = req.calendar {
        if !t.calendars.iter().any(|c| c.url == calendar) {
            return Err(ApiError::BadRequest("no such calendar".into()));
        }
        t.calendar = calendar;
    }
    if let Some(auto) = req.auto {
        t.auto = auto;
        t.error = t.error.filter(|_| auto);
    }
    store::put(&mut tx, user.id, &t).await?;
    tx.commit().await?;
    Ok(Json(t))
}

pub async fn disconnect(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    store::delete(&mut tx, user.id).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

/// Adds, updates or removes the message's event in the calendar.
pub async fn add_invite(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let (ics, me) = super::mail::invite_for_calendar(&st, &user, MessageId(id)).await?;
    to_calendar(&st, &user, ics, me).await
}

/// The same for the message's nth booking.
pub async fn add_booking(
    State(st): State<AppState>,
    user: AuthUser,
    Path((id, n)): Path<(Uuid, usize)>,
) -> ApiResult<Json<serde_json::Value>> {
    let ics = super::mail::booking_for_calendar(&st, &user, MessageId(id), n).await?;
    to_calendar(&st, &user, Some(ics), None).await
}

#[derive(Deserialize)]
pub struct PlanEvent {
    title: String,
    start: String,
    end: Option<String>,
    location: Option<String>,
}

/// An event from the message's nth plan, as the user completed it. Adding
/// it again changes the first one.
pub async fn add_plan(
    State(st): State<AppState>,
    user: AuthUser,
    Path((id, n)): Path<(Uuid, usize)>,
    Json(req): Json<PlanEvent>,
) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    mailmux_store::messages::get_message(&mut tx, MessageId(id)).await?;
    tx.commit().await?;
    let uid = format!("{id}-{n}@plan.mailmux");
    let ics = mailmux_mime::event_file(&uid, &req.title, &req.start, req.end.as_deref(), req.location.as_deref(), chrono::Utc::now())
        .ok_or_else(|| ApiError::BadRequest("a title, and start and end as two dates or two times with an offset, are needed".into()))?;
    to_calendar(&st, &user, Some(ics), None).await
}

async fn to_calendar(
    st: &AppState,
    user: &AuthUser,
    ics: Option<String>,
    me: Option<(String, String)>,
) -> ApiResult<Json<serde_json::Value>> {
    let nothing = || ApiError::BadRequest("this message has no event for a calendar".into());
    let ics = ics.ok_or_else(nothing)?;
    let mut tx = st.store.user_tx(user.id).await?;
    let t = store::get(&mut tx, user.id).await?.ok_or_else(|| ApiError::BadRequest("no_calendar".into()))?;
    tx.commit().await?;
    let client = sign_in(st, user.id, &t).await?;
    let me = me.as_ref().map(|(a, b)| (a.as_str(), b.as_str()));
    let result = match apply(&client, &t, &ics, me, None).await? {
        Outcome::Added => "added",
        Outcome::Updated => "updated",
        Outcome::Removed => "removed",
        Outcome::Absent => "absent",
        Outcome::Outdated => "outdated",
        Outcome::Managed => "managed",
        Outcome::Nothing => return Err(nothing()),
    };
    Ok(Json(json!({ "result": result, "calendar": name(&t) })))
}

/// The chosen calendar's.
pub(crate) fn name(t: &Target) -> Option<&str> {
    t.calendars.iter().find(|c| c.url == t.calendar).map(|c| c.name.as_str())
}

/// [`caldav::apply`] on the chosen calendar.
pub(crate) async fn apply(client: &Client, t: &Target, ics: &str, me: Option<(&str, &str)>, only_from: Option<&str>) -> ApiResult<Outcome> {
    let google = t.kind == "google";
    let calendar = Url::parse(&t.calendar).map_err(anyhow::Error::from)?;
    within(caldav::apply(client, &calendar, ics, me, google, only_from)).await.map_err(if google { bad_google } else { bad })
}
