//! Puts events from mail into a calendar on a CalDAV server (Nextcloud,
//! iCloud, Fastmail, Radicale...). Sign-in and discovery are shared with
//! `carddav.rs`.

use mailmux_store::calendar::Calendar;
use reqwest::{Method, StatusCode, Url};
use sha2::{Digest, Sha256};

use crate::carddav::{escape, Client, DavError};

/// The event as the calendar holds it.
struct Held {
    url: Url,
    etag: Option<String>,
    ics: String,
}

/// What became of the event in the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Added,
    Updated,
    Removed,
    /// Called off, and not in the calendar.
    Absent,
    /// The calendar has a later version.
    Outdated,
    /// The mail has nothing for a calendar.
    Nothing,
}

/// The calendars the user can add events to.
pub async fn calendars(c: &Client) -> Result<Vec<Calendar>, DavError> {
    let found = c.collections("/.well-known/caldav", |r| r.calendar && r.takes_events && r.writable, |r| r.calendar_home.clone()).await?;
    Ok(found
        .into_iter()
        .map(|(url, r)| {
            let last = url.path_segments().and_then(|s| s.rev().find(|p| !p.is_empty()).map(str::to_string));
            let name = r.name.or(last).unwrap_or_default();
            Calendar { name: name.chars().filter(|c| !c.is_control()).take(200).collect(), url: url.into() }
        })
        .collect())
}

async fn find(c: &Client, calendar: &Url, uid: &str) -> Result<Option<Held>, DavError> {
    let body = format!(
        r#"<c:calendar-query xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:prop><d:getetag/><c:calendar-data/></d:prop><c:filter><c:comp-filter name="VCALENDAR"><c:comp-filter name="VEVENT"><c:prop-filter name="UID"><c:text-match collation="i;octet">{}</c:text-match></c:prop-filter></c:comp-filter></c:comp-filter></c:filter></c:calendar-query>"#,
        escape(uid)
    );
    let (at, list) = c.ask("REPORT", calendar, "1", &body).await?.ok_or(DavError::NotFound)?;
    for r in list {
        let Some(ics) = r.events else { continue };
        // The server matches parts of an identifier too.
        if mailmux_mime::has_event(&ics, uid) {
            return Ok(Some(Held { url: c.link(&at, &r.href)?, etag: r.etag, ics }));
        }
    }
    Ok(None)
}

async fn write(c: &Client, method: Method, url: Url, condition: (&'static str, &str), ics: Option<String>) -> Result<(), DavError> {
    let mut req = c.request(method, url).header(condition.0, condition.1);
    if let Some(ics) = ics {
        req = req.header("Content-Type", "text/calendar; charset=utf-8").body(ics);
    }
    let res = req.send().await.map_err(|_| DavError::Unreachable)?;
    match res.status() {
        s if s.is_success() => Ok(()),
        StatusCode::UNAUTHORIZED => Err(DavError::Auth),
        s => {
            tracing::info!(status = s.as_u16(), "calendar refused an event");
            Err(if s == StatusCode::FORBIDDEN { DavError::Refused } else { DavError::Server })
        }
    }
}

/// Brings the calendar in line with the event in a raw message.
pub async fn apply(c: &Client, calendar: &Url, raw: &[u8], me: Option<(&str, &str)>) -> Result<Outcome, DavError> {
    use mailmux_mime::CalendarChange as Change;
    let Some(uid) = mailmux_mime::invite_uid(raw) else { return Ok(Outcome::Nothing) };
    let held = find(c, calendar, &uid).await?;
    let change = mailmux_mime::calendar_change(raw, held.as_ref().map(|h| h.ics.as_str()), me);
    // Nothing that changed since it was read is overwritten. A weak tag
    // cannot be compared.
    let tag = held.as_ref().and_then(|h| h.etag.clone()).filter(|t| !t.starts_with("W/")).unwrap_or_else(|| "*".into());
    match (change, held) {
        (None, _) => Ok(Outcome::Nothing),
        (Some(Change::Outdated), _) => Ok(Outcome::Outdated),
        (Some(Change::Remove), None) => Ok(Outcome::Absent),
        (Some(Change::Remove), Some(h)) => {
            write(c, Method::DELETE, h.url, ("If-Match", &tag), None).await?;
            Ok(Outcome::Removed)
        }
        (Some(Change::Save(ics)), Some(h)) => {
            write(c, Method::PUT, h.url, ("If-Match", &tag), Some(ics)).await?;
            Ok(Outcome::Updated)
        }
        (Some(Change::Save(ics)), None) => {
            let mut url = calendar.clone();
            let name = format!("{}.ics", hex::encode(&Sha256::digest(uid.as_bytes())[..16]));
            url.path_segments_mut().map_err(|_| DavError::Url)?.pop_if_empty().push(&name);
            write(c, Method::PUT, url, ("If-None-Match", "*"), Some(ics)).await?;
            Ok(Outcome::Added)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::extract::State;
    use axum::http::Request;
    use axum::response::{IntoResponse, Response};
    use std::sync::{Arc, Mutex};

    type Disk = Arc<Mutex<Option<(String, String)>>>;

    /// A calendar server that holds one event.
    async fn serve(State(disk): State<Disk>, req: Request<Body>) -> Response {
        let (head, body) = req.into_parts();
        let body = String::from_utf8(axum::body::to_bytes(body, 1 << 20).await.unwrap().to_vec()).unwrap();
        let multi = |inner: String| {
            (StatusCode::MULTI_STATUS, format!(r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">{inner}</d:multistatus>"#)).into_response()
        };
        let found = |href: &str, props: &str| format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop>{props}</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>");
        let calendar = |href: &str, name: &str, kind: &str, right: &str| {
            found(href, &format!(r#"<d:resourcetype><d:collection/><c:calendar/></d:resourcetype><d:displayname>{name}</d:displayname><c:supported-calendar-component-set><c:comp name="{kind}"/></c:supported-calendar-component-set><d:current-user-privilege-set><d:privilege><d:{right}/></d:privilege></d:current-user-privilege-set>"#))
        };
        let mut held = disk.lock().unwrap();
        let path = head.uri.path().to_string();
        match (head.method.as_str(), path.as_str()) {
            ("PROPFIND", "/") => multi(found("/", "<d:current-user-principal><d:href>/me/</d:href></d:current-user-principal>")),
            ("PROPFIND", "/me/") => multi(found("/me/", "<c:calendar-home-set><d:href>/cal/</d:href></c:calendar-home-set>")),
            ("PROPFIND", "/cal/") => multi([
                found("/cal/", "<d:resourcetype><d:collection/></d:resourcetype>"),
                calendar("/cal/work/", "Work &amp; co", "VEVENT", "write"),
                calendar("/cal/tasks/", "Tasks", "VTODO", "write"),
                calendar("/cal/shared/", "Shared", "VEVENT", "read"),
            ].concat()),
            ("REPORT", "/cal/work/") => multi(match held.as_ref().filter(|_| body.contains(">u-1<")) {
                Some((p, ics)) => found(p, &format!("<d:getetag>\"1\"</d:getetag><c:calendar-data>{}</c:calendar-data>", escape(ics))),
                None => String::new(),
            }),
            ("PUT", p) if p.starts_with("/cal/work/") => {
                let tag = if held.is_some() { ("if-match", "\"1\"") } else { ("if-none-match", "*") };
                assert_eq!(head.headers[tag.0], tag.1);
                *held = Some((path, body));
                StatusCode::NO_CONTENT.into_response()
            }
            ("DELETE", p) if held.as_ref().is_some_and(|(at, _)| at == p) => {
                *held = None;
                StatusCode::NO_CONTENT.into_response()
            }
            ("PUT", _) => StatusCode::FORBIDDEN.into_response(),
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    #[tokio::test]
    async fn finds_calendars_and_keeps_an_event_up_to_date() {
        let disk = Disk::default();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = Url::parse(&format!("http://{}/", l.local_addr().unwrap())).unwrap();
        let app = axum::Router::new().fallback(serve).with_state(disk.clone());
        tokio::spawn(async move { axum::serve(l, app).await });
        let c = Client::new(base.clone(), "u", "p").unwrap();
        let work = base.join("/cal/work/").unwrap();
        assert_eq!(calendars(&c).await.unwrap(), [Calendar { url: work.to_string(), name: "Work & co".into() }]);

        let mail = |method: &str, seq: u32| {
            format!("Content-Type: text/calendar\r\n\r\nBEGIN:VCALENDAR\r\nMETHOD:{method}\r\nBEGIN:VEVENT\r\nUID:u-1\r\nSEQUENCE:{seq}\r\nDTSTART:20260701T090000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n")
        };
        let go = async |cal: &Url, m: String| apply(&c, cal, m.as_bytes(), None).await;
        assert_eq!(go(&work, mail("CANCEL", 1)).await, Ok(Outcome::Absent));
        assert_eq!(go(&work, mail("REQUEST", 1)).await, Ok(Outcome::Added));
        assert_eq!(go(&work, mail("REQUEST", 2)).await, Ok(Outcome::Updated));
        assert!(disk.lock().unwrap().as_ref().unwrap().1.contains("SEQUENCE:2"));
        assert_eq!(go(&work, mail("REQUEST", 1)).await, Ok(Outcome::Outdated));
        assert_eq!(go(&work, mail("CANCEL", 3)).await, Ok(Outcome::Removed));
        assert!(disk.lock().unwrap().is_none());
        assert_eq!(go(&work, mail("REPLY", 1)).await, Ok(Outcome::Nothing));
        assert_eq!(go(&base.join("/gone/").unwrap(), mail("REQUEST", 1)).await, Err(DavError::NotFound));
    }
}
