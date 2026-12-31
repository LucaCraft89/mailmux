//! The calendars that events from mail are added to: on a CalDAV server,
//! which Google has too (signed in to with OAuth), or in Outlook.

use std::future::Future;
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::Json;
use mailmux_core::{MessageId, ProviderError, UserId};
use mailmux_graph::CalendarClient;
use mailmux_store::calendar::{self as store, Target};
use mailmux_store::groups::{address_of, own_addresses, GroupAddress};
use reqwest::Url;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::api::oauth::{self, Idp, OAuthClient};
use crate::caldav::{self, Outcome};
use crate::carddav::{parse_url, Client, DavError};
use crate::error::{ApiError, ApiResult};
use crate::keys::caldav_aad;
use crate::state::AppState;

const WAIT: Duration = Duration::from_secs(20);
/// A series with changed dates takes many requests.
const OUTLOOK_WAIT: Duration = Duration::from_secs(50);

/// A calendar signed in to.
pub(crate) enum Session {
    Dav(Client),
    Outlook(Box<CalendarClient>),
}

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

fn bad_outlook(e: ProviderError) -> ApiError {
    tracing::info!(error = %e, "Outlook calendar failed");
    match e {
        ProviderError::Auth(_) => ApiError::BadRequest("outlook_calendar_auth".into()),
        ProviderError::RateLimited { .. } | ProviderError::Transient(_) => bad(DavError::Unreachable),
        _ => bad(DavError::Server),
    }
}

async fn within<T>(work: impl Future<Output = Result<T, DavError>>) -> Result<T, DavError> {
    tokio::time::timeout(WAIT, work).await.unwrap_or(Err(DavError::Unreachable))
}

pub async fn get(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Option<Target>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let t = store::list(&mut tx, user.id).await?;
    tx.commit().await?;
    Ok(Json(t.into_iter().next()))
}

/// All of them, the main one first.
pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<Target>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let t = store::list(&mut tx, user.id).await?;
    tx.commit().await?;
    Ok(Json(t))
}

/// Saves a sign-in. One that is there already keeps its settings, and the
/// calendar chosen before when that still exists.
async fn save(
    st: &AppState,
    user: UserId,
    (kind, url, username): (&str, String, &str),
    password_enc: Vec<u8>,
    calendars: Vec<store::Calendar>,
    first: String,
) -> anyhow::Result<Target> {
    let mut tx = st.store.user_tx(user).await?;
    let same = |t: &Target| t.kind == kind && t.url == url && t.username == username;
    let t = match store::list(&mut tx, user).await?.into_iter().find(same) {
        Some(old) => {
            let calendar = if calendars.iter().any(|c| c.url == old.calendar) { old.calendar } else { first };
            Target { password_enc, calendars, calendar, error: None, ..old }
        }
        None => Target {
            id: Uuid::new_v4(),
            kind: kind.into(),
            url,
            username: username.into(),
            password_enc,
            calendars,
            calendar: first,
            accounts: Vec::new(),
            addresses: vec![],
            auto: false,
            error: None,
        },
    };
    store::put(&mut tx, user, &t).await?;
    tx.commit().await?;
    Ok(t)
}

#[derive(Deserialize)]
pub struct Connect {
    url: String,
    username: String,
    password: String,
}

/// Signs in, finds the calendars and keeps the account.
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
    let first = calendars.first().map(|c| c.url.clone()).ok_or_else(|| bad(DavError::NotFound))?;
    Ok(Json(save(&st, user.id, ("caldav", url.into(), username), password_enc, calendars, first).await?))
}

#[derive(Deserialize)]
pub struct Start {
    #[serde(default)]
    login_hint: Option<String>,
}

/// Google's consent page for the calendar. It comes back to the callback
/// Gmail uses, which calls [`google_connected`].
pub async fn google_start(
    State(st): State<AppState>,
    user: AuthUser,
    Json(req): Json<Start>,
) -> ApiResult<Json<serde_json::Value>> {
    let url = oauth::begin(&st, user.id, Idp::Google, true, None, req.login_hint.as_deref()).await?;
    Ok(Json(json!({ "auth_url": url })))
}

/// The same for Outlook; its callback calls [`microsoft_connected`].
pub async fn microsoft_start(State(st): State<AppState>, user: AuthUser, Json(req): Json<Start>) -> ApiResult<Json<serde_json::Value>> {
    let url = oauth::begin(&st, user.id, Idp::Microsoft, true, None, req.login_hint.as_deref()).await?;
    Ok(Json(json!({ "auth_url": url })))
}

fn outlook(app: &OAuthClient, email: &str, refresh: &str) -> Result<CalendarClient, ProviderError> {
    let cfg = mailmux_graph::GraphConfig::new(email, &app.client_id, &app.client_secret, refresh);
    CalendarClient::new(cfg.with_tenant(app.tenant.as_deref().unwrap_or("common")))
}

/// The user agreed: finds the calendars and keeps the consent.
pub(super) async fn microsoft_connected(st: &AppState, app: &OAuthClient, user: UserId, email: &str, refresh: &str) -> anyhow::Result<()> {
    let client = outlook(app, email, refresh)?;
    let newer = client.sign_in().await?;
    let found = client.calendars().await.map_err(|e| match e {
        ProviderError::Auth(_) => anyhow::anyhow!(
            "Microsoft did not show your calendars. Allow access to them on its page (see docs/accounts/outlook.md)."
        ),
        e => {
            tracing::warn!(error = %e, "cannot list Outlook calendars");
            anyhow::anyhow!("Outlook could not be reached. Try again later.")
        }
    })?;
    let calendars: Vec<_> = found.into_iter().map(|c| store::Calendar { url: c.id, name: c.name.chars().take(200).collect() }).collect();
    let dek = st.keys.dek(&st.store, user).await?;
    let password_enc = dek.encrypt(newer.as_deref().unwrap_or(refresh).as_bytes(), &caldav_aad(user))?;
    let first = calendars
        .first()
        .map(|c| c.url.clone())
        .ok_or_else(|| anyhow::anyhow!("This Outlook account has no calendar you can add events to."))?;
    let url = "https://outlook.live.com/calendar/".into();
    save(st, user, ("microsoft", url, email), password_enc, calendars, first).await?;
    Ok(())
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
    let first = caldav::google_primary(&calendars, email).unwrap_or_else(|| calendars[0].url.clone());
    save(st, user, ("google", base.into(), email), password_enc, calendars, first).await?;
    Ok(())
}

/// Signs in to the calendar's server.
pub(crate) async fn sign_in(st: &AppState, user: UserId, t: &Target) -> ApiResult<Session> {
    let dek = st.keys.dek(&st.store, user).await?;
    let secret = dek.decrypt(&t.password_enc, &caldav_aad(user)).map_err(anyhow::Error::from)?;
    let secret = String::from_utf8(secret).map_err(anyhow::Error::from)?;
    if t.kind == "microsoft" {
        let app = oauth::microsoft_client(st).await?.ok_or_else(|| ApiError::BadRequest("outlook_calendar_auth".into()))?;
        let client = outlook(&app, &t.username, &secret).map_err(bad_outlook)?;
        if let Some(newer) = client.sign_in().await.map_err(bad_outlook)? {
            let enc = dek.encrypt(newer.as_bytes(), &caldav_aad(user)).map_err(anyhow::Error::from)?;
            let mut tx = st.store.user_tx(user).await?;
            store::set_secret(&mut tx, t.id, &enc).await?;
            tx.commit().await?;
        }
        return Ok(Session::Outlook(Box::new(client)));
    }
    let url = parse_url(&t.url).map_err(bad)?;
    if t.kind != "google" {
        return Client::new(url, &t.username, &secret).map(Session::Dav).map_err(bad);
    }
    let app = oauth::google_client(st).await?.ok_or_else(|| bad_google(DavError::Auth))?;
    let token = mailmux_gmail::oauth::refresh_access_token(&app.client_id, &app.client_secret, &secret, oauth::GOOGLE_TOKEN_URL)
        .await
        .map_err(|e| {
            tracing::info!(error = %e, "Google Calendar sign-in failed");
            bad_google(if matches!(e, ProviderError::Auth(_)) { DavError::Auth } else { DavError::Unreachable })
        })?;
    Client::with_token(url, token).map(Session::Dav).map_err(bad)
}

#[derive(Deserialize)]
pub struct Choose {
    /// Which account; the main one without.
    id: Option<Uuid>,
    calendar: Option<String>,
    /// Add events from new mail without being asked.
    auto: Option<bool>,
    /// Mail accounts whose events go here.
    accounts: Option<Vec<Uuid>>,
    /// Single addresses whose events go here.
    addresses: Option<Vec<GroupAddress>>,
    /// Make it the main one.
    #[serde(default)]
    main: bool,
}

/// The account `id`, or the main one.
fn which(targets: Vec<Target>, id: Option<Uuid>) -> ApiResult<Target> {
    targets.into_iter().find(|t| id.is_none_or(|id| t.id == id)).ok_or(ApiError::NotFound)
}

pub async fn choose(State(st): State<AppState>, user: AuthUser, Json(req): Json<Choose>) -> ApiResult<Json<Target>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let mut t = which(store::list(&mut tx, user.id).await?, req.id)?;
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
    if let Some(accounts) = req.accounts {
        let own = mailmux_store::accounts::list_accounts(&mut tx).await?;
        t.accounts = own.iter().map(|a| a.id.0).filter(|a| accounts.contains(a)).collect();
    }
    if let Some(addresses) = req.addresses {
        // One of an account that is here as a whole may come from elsewhere.
        t.addresses = own_addresses(&mut tx, &[], &addresses).await?;
    }
    if req.main {
        store::set_main(&mut tx, user.id, t.id).await?;
    }
    store::put(&mut tx, user.id, &t).await?;
    t.addresses.retain(|a| !t.accounts.contains(&a.account_id));
    tx.commit().await?;
    Ok(Json(t))
}

#[derive(Deserialize)]
pub struct Which {
    id: Option<Uuid>,
}

pub async fn disconnect(State(st): State<AppState>, user: AuthUser, Query(q): Query<Which>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    if let Ok(t) = which(store::list(&mut tx, user.id).await?, q.id) {
        store::delete(&mut tx, user.id, t.id).await?;
    }
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

/// Where the user wants an event; without, it goes where [`pick`] says.
#[derive(Deserialize)]
pub struct Choice {
    target: Option<Uuid>,
    calendar: Option<String>,
}

/// Adds, updates or removes the message's event in the calendar.
pub async fn add_invite(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Query(to): Query<Choice>,
) -> ApiResult<Json<serde_json::Value>> {
    let (_, ics, me) = super::mail::invite_for_calendar(&st, &user, MessageId(id)).await?;
    to_calendar(&st, &user, MessageId(id), ics, me, to).await
}

/// The same for the message's nth booking.
pub async fn add_booking(
    State(st): State<AppState>,
    user: AuthUser,
    Path((id, n)): Path<(Uuid, usize)>,
    Query(to): Query<Choice>,
) -> ApiResult<Json<serde_json::Value>> {
    let (_, ics) = super::mail::booking_for_calendar(&st, &user, MessageId(id), n).await?;
    to_calendar(&st, &user, MessageId(id), Some(ics), None, to).await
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
    Query(to): Query<Choice>,
    Json(req): Json<PlanEvent>,
) -> ApiResult<Json<serde_json::Value>> {
    let uid = format!("{id}-{n}@plan.mailmux");
    let ics = mailmux_mime::event_file(&uid, &req.title, &req.start, req.end.as_deref(), req.location.as_deref(), chrono::Utc::now())
        .ok_or_else(|| ApiError::BadRequest("a title, and start and end as two dates or two times with an offset, are needed".into()))?;
    to_calendar(&st, &user, MessageId(id), Some(ics), None, to).await
}

/// Where an event from mail to `own` goes: where it is already, else to that
/// address's calendar, else to its account's, else to the main one.
pub(crate) fn pick(targets: &[Target], own: &GroupAddress, place: Option<(Uuid, String)>) -> Option<Target> {
    let at = |(id, calendar): (Uuid, String)| {
        let t = targets.iter().find(|t| t.id == id)?;
        t.calendars.iter().any(|c| c.url == calendar).then(|| Target { calendar, ..t.clone() })
    };
    let its = || {
        let address = targets.iter().find(|t| t.addresses.contains(own));
        address.or_else(|| targets.iter().find(|t| t.accounts.contains(&own.account_id))).or(targets.first()).cloned()
    };
    place.and_then(at).or_else(its)
}

/// Remembers where the event `uid` is after `outcome`.
pub(crate) async fn keep_place(st: &AppState, user: UserId, uid: &str, t: &Target, outcome: Outcome) -> ApiResult<()> {
    let at = match outcome {
        Outcome::Added | Outcome::Updated | Outcome::Outdated | Outcome::Managed => Some(t),
        Outcome::Removed | Outcome::Absent => None,
        Outcome::Unsupported | Outcome::Nothing => return Ok(()),
    };
    let mut tx = st.store.user_tx(user).await?;
    store::set_place(&mut tx, user, uid, at).await?;
    tx.commit().await?;
    Ok(())
}

async fn to_calendar(
    st: &AppState,
    user: &AuthUser,
    id: MessageId,
    ics: Option<String>,
    me: Option<(String, String)>,
    to: Choice,
) -> ApiResult<Json<serde_json::Value>> {
    let nothing = || ApiError::BadRequest("this message has no event for a calendar".into());
    let ics = ics.ok_or_else(nothing)?;
    let uid = mailmux_mime::invite_uid(&ics).ok_or_else(nothing)?;
    let mut tx = st.store.user_tx(user.id).await?;
    let targets = store::list(&mut tx, user.id).await?;
    let place = store::place(&mut tx, user.id, &uid).await?;
    let own = address_of(&mut tx, id).await?;
    tx.commit().await?;
    let before = place.clone().and_then(|p| pick(&targets, &own, Some(p)));
    let t = match to.target {
        None => pick(&targets, &own, place).ok_or_else(|| ApiError::BadRequest("no_calendar".into()))?,
        Some(id) => {
            let t = which(targets, Some(id))?;
            let calendar = to.calendar.unwrap_or_else(|| t.calendar.clone());
            if !t.calendars.iter().any(|c| c.url == calendar) {
                return Err(ApiError::BadRequest("no such calendar".into()));
            }
            Target { calendar, ..t }
        }
    };
    let client = sign_in(st, user.id, &t).await?;
    let me = me.as_ref().map(|(a, b)| (a.as_str(), b.as_str()));
    let outcome = apply(&client, &t, &ics, me, None).await?;
    keep_place(st, user.id, &uid, &t, outcome).await?;
    // Chosen while it was in another calendar: it moves.
    let elsewhere = before.filter(|b| to.target.is_some() && (b.id, &b.calendar) != (t.id, &t.calendar));
    let moved = match elsewhere.filter(|_| matches!(outcome, Outcome::Added | Outcome::Updated)) {
        Some(old) => take_out(st, user.id, &old, &ics).await.then(|| name(&old).map(str::to_owned)).flatten(),
        None => None,
    };
    let result = match outcome {
        Outcome::Added => "added",
        Outcome::Updated => "updated",
        Outcome::Removed => "removed",
        Outcome::Absent => "absent",
        Outcome::Outdated => "outdated",
        Outcome::Managed => "managed",
        Outcome::Unsupported => "unsupported",
        Outcome::Nothing => return Err(nothing()),
    };
    Ok(Json(json!({ "result": result, "calendar": name(&t), "moved_from": moved })))
}

/// Takes an event out of the calendar it was moved away from. False if
/// that did not work: then it is in both.
async fn take_out(st: &AppState, user: UserId, t: &Target, ics: &str) -> bool {
    let Some(gone) = mailmux_mime::as_cancelled(ics) else { return false };
    let done = async { apply(&sign_in(st, user, t).await?, t, &gone, None, None).await };
    match done.await {
        Ok(Outcome::Removed) => true,
        Ok(_) => false,
        Err(e) => {
            tracing::info!(error = ?e, "an event stays in its former calendar as well");
            false
        }
    }
}

/// The chosen calendar's.
pub(crate) fn name(t: &Target) -> Option<&str> {
    t.calendars.iter().find(|c| c.url == t.calendar).map(|c| c.name.as_str())
}

/// [`caldav::apply`] on the chosen calendar, or its like for Outlook.
pub(crate) async fn apply(client: &Session, t: &Target, ics: &str, me: Option<(&str, &str)>, only_from: Option<&str>) -> ApiResult<Outcome> {
    let client = match client {
        Session::Dav(c) => c,
        Session::Outlook(c) => {
            let work = crate::outlook_calendar::apply(c, &t.calendar, ics, me, only_from);
            let slow = || Err(ProviderError::Transient("timed out".into()));
            return tokio::time::timeout(OUTLOOK_WAIT, work).await.unwrap_or_else(|_| slow()).map_err(bad_outlook);
        }
    };
    let google = t.kind == "google";
    let calendar = Url::parse(&t.calendar).map_err(anyhow::Error::from)?;
    within(caldav::apply(client, &calendar, ics, me, google, only_from)).await.map_err(if google { bad_google } else { bad })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_goes_where_it_belongs() {
        let mail = |account_id, a: &str| GroupAddress { account_id, address: a.into() };
        let work = mail(Uuid::new_v4(), "me@x.example");
        let target = |accounts: Vec<Uuid>, urls: &[&str]| Target {
            id: Uuid::new_v4(),
            kind: "caldav".into(),
            url: "https://x.example/".into(),
            username: "u".into(),
            password_enc: vec![],
            calendars: urls.iter().map(|u| store::Calendar { url: u.to_string(), name: u.to_string() }).collect(),
            calendar: urls[0].into(),
            accounts,
            addresses: vec![],
            auto: false,
            error: None,
        };
        let mut all = vec![target(vec![], &["home", "family"]), target(vec![work.account_id], &["work"])];
        let shop = mail(work.account_id, "shop@x.example");
        all.push(Target { addresses: vec![shop.clone()], ..target(vec![], &["shop"]) });
        let at = |own: &GroupAddress, place| pick(&all, own, place).map(|t| t.calendar).unwrap();
        assert_eq!(at(&mail(Uuid::new_v4(), "shop@x.example"), None), "home");
        assert_eq!(at(&shop, None), "shop");
        assert_eq!(at(&work, None), "work");
        assert_eq!(at(&work, Some((all[0].id, "family".into()))), "family", "where it is");
        assert_eq!(at(&work, Some((all[0].id, "deleted".into()))), "work");
        assert_eq!(at(&work, Some((Uuid::new_v4(), "home".into()))), "work");
        assert!(pick(&[], &work, None).is_none());
    }
}
