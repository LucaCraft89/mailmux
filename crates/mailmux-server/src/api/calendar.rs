//! The calendar on a CalDAV server that events from mail are added to.

use std::future::Future;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::Json;
use mailmux_core::MessageId;
use mailmux_store::calendar::{self as store, Target};
use reqwest::Url;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::caldav::{self, Outcome};
use crate::carddav::{parse_url, Client, DavError};
use crate::error::{ApiError, ApiResult};
use crate::keys::caldav_aad;
use crate::state::AppState;

const WAIT: Duration = Duration::from_secs(20);

fn bad(e: DavError) -> ApiError {
    ApiError::BadRequest(e.to_string().replacen("carddav", "caldav", 1))
}

async fn within<T>(work: impl Future<Output = Result<T, DavError>>) -> ApiResult<T> {
    tokio::time::timeout(WAIT, work).await.unwrap_or(Err(DavError::Unreachable)).map_err(bad)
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
    let calendars = within(caldav::calendars(&client)).await?;
    let dek = st.keys.dek(&st.store, user.id).await?;
    let password_enc = dek.encrypt(req.password.as_bytes(), &caldav_aad(user.id)).map_err(anyhow::Error::from)?;
    let mut tx = st.store.user_tx(user.id).await?;
    let before = store::get(&mut tx, user.id).await?.map(|t| t.calendar);
    let calendar = before.filter(|b| calendars.iter().any(|c| c.url == *b)).or_else(|| calendars.first().map(|c| c.url.clone()));
    let calendar = calendar.ok_or_else(|| bad(DavError::NotFound))?;
    let t = Target { url: url.into(), username: username.into(), password_enc, calendars, calendar };
    store::put(&mut tx, user.id, &t).await?;
    tx.commit().await?;
    Ok(Json(t))
}

#[derive(Deserialize)]
pub struct Choose {
    calendar: String,
}

pub async fn choose(State(st): State<AppState>, user: AuthUser, Json(req): Json<Choose>) -> ApiResult<Json<Target>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let mut t = store::get(&mut tx, user.id).await?.ok_or(ApiError::NotFound)?;
    if !t.calendars.iter().any(|c| c.url == req.calendar) {
        return Err(ApiError::BadRequest("no such calendar".into()));
    }
    t.calendar = req.calendar;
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
    let dek = st.keys.dek(&st.store, user.id).await?;
    let password = dek.decrypt(&t.password_enc, &caldav_aad(user.id)).map_err(anyhow::Error::from)?;
    let password = String::from_utf8(password).map_err(anyhow::Error::from)?;
    let client = Client::new(parse_url(&t.url).map_err(bad)?, &t.username, &password).map_err(bad)?;
    let calendar = Url::parse(&t.calendar).map_err(anyhow::Error::from)?;
    let me = me.as_ref().map(|(a, b)| (a.as_str(), b.as_str()));
    let result = match within(caldav::apply(&client, &calendar, &ics, me)).await? {
        Outcome::Added => "added",
        Outcome::Updated => "updated",
        Outcome::Removed => "removed",
        Outcome::Absent => "absent",
        Outcome::Outdated => "outdated",
        Outcome::Nothing => return Err(nothing()),
    };
    let name = t.calendars.iter().find(|c| c.url == t.calendar).map(|c| c.name.as_str());
    Ok(Json(json!({ "result": result, "calendar": name })))
}
