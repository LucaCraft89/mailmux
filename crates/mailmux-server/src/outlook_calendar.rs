//! Puts events from mail into an Outlook calendar, which takes no calendar
//! files: each event is written out in Microsoft's terms and keeps the file
//! it came from, to compare the next message with.
//!
//! Guests are never written: Microsoft would send them invitations.

use std::collections::HashMap;

use chrono::{NaiveDate, NaiveDateTime, TimeDelta};
use mailmux_core::ProviderError;
use mailmux_graph::CalendarClient;
use mailmux_mime::{plain_events, CalendarChange as Change, Moment, PlainEvent, Repeat};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::caldav::Outcome;

/// Largest file kept with an event.
const MAX_FILE: usize = 30_000;

type Result<T> = std::result::Result<T, ProviderError>;

/// Brings the calendar in line with the event in a calendar file, as
/// [`crate::caldav::apply`] does.
pub async fn apply(c: &CalendarClient, calendar: &str, ics: &str, me: Option<(&str, &str)>, only_from: Option<&str>) -> Result<Outcome> {
    let Some(uid) = mailmux_mime::invite_uid(ics) else { return Ok(Outcome::Nothing) };
    let key = hex::encode(&Sha256::digest(uid.as_bytes())[..16]);
    let (held, file) = c.find(calendar, &key).await?;
    if held.is_empty() {
        // Invitations to an Outlook address are in its calendar already.
        if !uid.ends_with(".mailmux") && c.has_uid(&uid).await? {
            return Ok(Outcome::Managed);
        }
    } else if only_from.is_some_and(|from| file.as_deref().and_then(|f| mailmux_mime::organizer(f, &uid)).as_deref() != Some(&from.to_lowercase())) {
        return Ok(Outcome::Nothing);
    }
    let ics = match mailmux_mime::calendar_change(ics, file.as_deref(), me) {
        None => return Ok(Outcome::Nothing),
        Some(Change::Outdated) => return Ok(Outcome::Outdated),
        Some(Change::Remove) => return remove(c, &held).await,
        Some(Change::Save(ics)) => ics,
    };
    let Some(events) = plain_events(&ics, &uid, me.map(|m| m.0)) else { return Ok(Outcome::Unsupported) };
    if events.is_empty() {
        return remove(c, &held).await;
    }
    let zone = if events.iter().any(floating) { c.time_zone().await? } else { "UTC".into() };
    let lean = |ics: String| match ics.len() > MAX_FILE {
        true => mailmux_mime::without_details(&ics).filter(|f| f.len() <= MAX_FILE).unwrap_or_default(),
        false => ics,
    };
    let single = file.is_some_and(|f| !mailmux_mime::repeats(&f, &uid)) && events[0].repeat.is_none();
    let ics = lean(ics);
    if let ([one], [id], true) = (&events[..], &held[..], single) {
        // What the user set on it stays, such as a reminder. A series is
        // written anew, or its changed dates would not follow.
        c.update(id, fields(one, &zone), &key, &ics).await?;
        return Ok(Outcome::Updated);
    }
    create(c, calendar, &events, &zone, &key, &ics).await?;
    for id in &held {
        c.delete(id).await?;
    }
    Ok(if held.is_empty() { Outcome::Added } else { Outcome::Updated })
}

fn floating(e: &PlainEvent) -> bool {
    matches!(e.start, Moment::Floating(_)) || e.changed.iter().any(|(_, e)| floating(e))
}

async fn create(c: &CalendarClient, calendar: &str, events: &[PlainEvent], zone: &str, key: &str, file: &str) -> Result<()> {
    let mut made = Vec::new();
    for e in events {
        let done = async {
            let id = c.create(calendar, fields(e, zone), key, file).await?;
            made.push(id);
            exceptions(c, &made[made.len() - 1], e, zone).await
        };
        let done: Result<()> = done.await;
        if let Err(e) = done {
            // What was there before stays, and nothing half done does.
            for id in &made {
                if let Err(e) = c.delete(id).await {
                    tracing::warn!(error = %e, "an unfinished event is left in an Outlook calendar");
                }
            }
            return Err(e);
        }
    }
    Ok(())
}

/// The dates of a new series that are called off or differ.
async fn exceptions(c: &CalendarClient, id: &str, e: &PlainEvent, zone: &str) -> Result<()> {
    let when = |m: &Moment| match m {
        Moment::Day(d) => Some(d.and_time(Default::default())),
        Moment::Utc(t) => Some(*t),
        _ => None,
    };
    let skipped = e.skipped.iter().map(|m| (when(m), None));
    let wanted: Vec<_> = skipped.chain(e.changed.iter().map(|(m, e)| (when(m), Some(e)))).filter_map(|(m, e)| Some((m?, e))).collect();
    let (Some(first), Some(last)) = (wanted.iter().map(|w| w.0).min(), wanted.iter().map(|w| w.0).max()) else { return Ok(()) };
    let utc = |t: NaiveDateTime| format!("{}Z", stamp(t));
    let found = c.occurrences(id, &utc(first - TimeDelta::days(1)), &utc(last + TimeDelta::days(1))).await?;
    let ids: HashMap<&str, &str> = found.iter().map(|o| (o.start.split('.').next().unwrap_or_default(), o.id.as_str())).collect();
    let mut work = Vec::new();
    for (at, e) in wanted {
        // Else the rule never came to this date.
        if let Some(id) = ids.get(stamp(at).as_str()) {
            work.push(exception(c, id, e.map(|e| fields(e, zone))));
        }
    }
    // The client keeps to a few requests at a time.
    futures::future::try_join_all(work).await?;
    Ok(())
}

async fn exception(c: &CalendarClient, id: &str, now: Option<Value>) -> Result<()> {
    match now {
        Some(e) => c.change(id, e).await,
        None => c.delete(id).await,
    }
}

async fn remove(c: &CalendarClient, held: &[String]) -> Result<Outcome> {
    for id in held {
        c.delete(id).await?;
    }
    Ok(if held.is_empty() { Outcome::Absent } else { Outcome::Removed })
}

fn stamp(t: NaiveDateTime) -> String {
    t.format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// `zone`: the mailbox's, for times without one.
fn fields(e: &PlainEvent, zone: &str) -> Value {
    let time = |m: &Moment| match m {
        Moment::Day(d) => json!({ "dateTime": stamp(d.and_time(Default::default())), "timeZone": "UTC" }),
        Moment::Utc(t) => json!({ "dateTime": stamp(*t), "timeZone": "UTC" }),
        Moment::Zoned(t, z) => json!({ "dateTime": stamp(*t), "timeZone": z }),
        Moment::Floating(t) => json!({ "dateTime": stamp(*t), "timeZone": zone }),
    };
    let mut v = json!({
        "subject": e.title,
        "body": { "contentType": "text", "content": e.description.as_deref().unwrap_or_default() },
        "location": { "displayName": e.location.as_deref().unwrap_or_default() },
        "start": time(&e.start),
        "end": time(&e.end),
        "isAllDay": matches!(e.start, Moment::Day(_)),
        "showAs": if e.free { "free" } else if e.tentative { "tentative" } else { "busy" },
        "sensitivity": if e.private { "private" } else { "normal" },
    });
    if let Some(r) = &e.repeat {
        let first = match &e.start {
            Moment::Day(d) => *d,
            Moment::Utc(t) | Moment::Zoned(t, _) | Moment::Floating(t) => t.date(),
        };
        v["recurrence"] = recurrence(r, first);
    }
    v
}

/// Only what the kind of repetition needs: Microsoft refuses the rest.
fn recurrence(r: &Repeat, first: NaiveDate) -> Value {
    let mut pattern = json!({ "type": r.kind, "interval": r.interval });
    if !r.days.is_empty() {
        pattern["daysOfWeek"] = json!(r.days);
    }
    if let Some(d) = r.week_start {
        pattern["firstDayOfWeek"] = json!(d);
    }
    if let Some(i) = r.index {
        pattern["index"] = json!(i);
    }
    if let Some(d) = r.day_of_month {
        pattern["dayOfMonth"] = json!(d);
    }
    if let Some(m) = r.month {
        pattern["month"] = json!(m);
    }
    let mut range = json!({ "type": "noEnd", "startDate": first });
    if let Some(u) = r.until {
        range["type"] = json!("endDate");
        range["endDate"] = json!(u);
    } else if let Some(n) = r.count {
        range["type"] = json!("numbered");
        range["numberOfOccurrences"] = json!(n);
    }
    json!({ "pattern": pattern, "range": range })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::extract::State;
    use axum::http::{Request, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::Json;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Outlook {
        events: Vec<(String, Value)>,
        made: usize,
        log: Vec<String>,
        /// Refuses changes to one date.
        broken: bool,
        /// Exchange's own.
        invited: Option<String>,
    }

    type Shared = Arc<Mutex<Outlook>>;

    async fn serve(State(st): State<Shared>, req: Request<Body>) -> Response {
        let (head, body) = req.into_parts();
        let body: Value = serde_json::from_slice(&axum::body::to_bytes(body, 1 << 20).await.unwrap()).unwrap_or_default();
        let query: HashMap<String, String> =
            reqwest::Url::parse(&format!("http://x{}", head.uri)).unwrap().query_pairs().into_owned().collect();
        let ask = |k: &str| query.get(k).cloned().unwrap_or_default();
        let list = |v: Vec<Value>| Json(json!({ "value": v })).into_response();
        let mut o = st.lock().unwrap();
        let path = head.uri.path().to_string();
        if path != "/token" {
            o.log.push(format!("{} {path}", head.method));
        }
        match (head.method.as_str(), path.strip_prefix("/me/").unwrap_or_default()) {
            ("POST", "") => Json(json!({ "access_token": "a", "refresh_token": "r2", "expires_in": 3600 })).into_response(),
            ("GET", "calendars") => list(vec![
                json!({ "id": "B", "name": "Holidays", "canEdit": false }),
                json!({ "id": "W", "name": "Work", "canEdit": true }),
                json!({ "id": "C", "name": "Calendar", "canEdit": true, "isDefaultCalendar": true }),
            ]),
            ("GET", "mailboxSettings") => Json(json!({ "timeZone": "W. Europe Standard Time" })).into_response(),
            ("GET", "events") => {
                let hit = o.invited.as_ref().is_some_and(|u| ask("$filter").contains(&format!("'{u}'")));
                list(if hit { vec![json!({ "id": "X" })] } else { vec![] })
            }
            ("GET", "calendars/C/events") => {
                let key = |e: &Value| ask("$filter").ends_with(&format!("eq '{}')", e["singleValueExtendedProperties"][0]["value"].as_str().unwrap()));
                list(o.events.iter().filter(|(_, e)| key(e)).map(|(id, _)| json!({ "id": id })).collect())
            }
            ("POST", "calendars/C/events") => {
                assert!(body.get("attendees").is_none());
                o.made += 1;
                let id = format!("E{}", o.made);
                o.events.push((id.clone(), body));
                (StatusCode::CREATED, Json(json!({ "id": id }))).into_response()
            }
            ("GET", p) if p.ends_with("/instances") => {
                assert_eq!((ask("startDateTime").as_str(), ask("endDateTime").as_str()), ("2026-07-07T07:00:00Z", "2026-07-16T07:00:00Z"));
                let day = |d: &str| json!({ "id": format!("D{d}"), "start": { "dateTime": format!("2026-07-{d}T07:00:00.0000000") } });
                list(vec![day("08"), day("15")])
            }
            ("GET", p) => {
                let id = p.strip_prefix("events/").unwrap();
                let e = &o.events.iter().find(|e| e.0 == id).unwrap().1;
                Json(json!({ "id": id, "singleValueExtendedProperties": [e["singleValueExtendedProperties"][1]] })).into_response()
            }
            ("PATCH", p) if p.starts_with("events/D") => {
                assert_eq!((p, body["start"]["dateTime"].as_str()), ("events/D15", Some("2026-07-15T09:00:00")));
                if o.broken { StatusCode::BAD_REQUEST.into_response() } else { Json(json!({})).into_response() }
            }
            ("PATCH", p) => {
                let id = p.strip_prefix("events/").unwrap();
                o.events.iter_mut().find(|e| e.0 == id).unwrap().1 = body;
                Json(json!({})).into_response()
            }
            ("DELETE", p) => {
                o.events.retain(|e| p != format!("events/{}", e.0));
                StatusCode::NO_CONTENT.into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    async fn outlook() -> (Shared, CalendarClient) {
        let st = Shared::default();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let app = axum::Router::new().fallback(serve).with_state(st.clone());
        tokio::spawn(async move { axum::serve(l, app).await });
        let mut cfg = mailmux_graph::GraphConfig::new("me@x.example", "id", "secret", "r1");
        cfg.token_url = format!("{base}/token");
        cfg.api_base = base;
        cfg.requests_per_sec = 0;
        (st, CalendarClient::new(cfg).unwrap())
    }

    fn mail(method: &str, seq: u32, lines: &str) -> String {
        let events: String = lines
            .split("---\n")
            .map(|e| format!("BEGIN:VEVENT\nUID:u-1\nORGANIZER:mailto:Anna@x.example\nATTENDEE:mailto:me@x.example\nSUMMARY:Choir\nSEQUENCE:{seq}\n{e}END:VEVENT\n"))
            .collect();
        format!("BEGIN:VCALENDAR\nMETHOD:{method}\n{events}END:VCALENDAR\n").replace('\n', "\r\n")
    }

    #[tokio::test]
    async fn keeps_an_event_up_to_date() {
        let (st, c) = outlook().await;
        assert_eq!(c.sign_in().await.unwrap().as_deref(), Some("r2"));
        let names: Vec<_> = c.calendars().await.unwrap().into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["Calendar", "Work"]);
        let go = async |m: String, from: Option<&str>| apply(&c, "C", &m, None, from).await.unwrap();
        let on = "DTSTART:20260701T090000Z\nDTEND:20260701T100000Z\n";
        assert_eq!(go(mail("CANCEL", 1, on), None).await, Outcome::Absent);
        assert_eq!(go(mail("REQUEST", 1, on), None).await, Outcome::Added);
        let e = st.lock().unwrap().events[0].clone();
        assert_eq!((e.1["subject"].as_str(), e.1["start"].clone()), (Some("Choir"), json!({ "dateTime": "2026-07-01T09:00:00", "timeZone": "UTC" })));
        // Without a zone, the mailbox's; the event itself stays.
        assert_eq!(go(mail("REQUEST", 2, "DTSTART:20260701T110000\n"), Some("anna@x.example")).await, Outcome::Updated);
        let e = st.lock().unwrap().events[0].clone();
        assert_eq!((e.0.as_str(), e.1["start"].clone()), ("E1", json!({ "dateTime": "2026-07-01T11:00:00", "timeZone": "W. Europe Standard Time" })));
        assert_eq!(go(mail("REQUEST", 1, on), None).await, Outcome::Outdated);
        assert_eq!(go(mail("CANCEL", 3, on), Some("eve@x.example")).await, Outcome::Nothing);
        assert_eq!(go(mail("REQUEST", 3, "DTSTART:20260701T090000Z\nRRULE:FREQ=HOURLY\n"), None).await, Outcome::Unsupported);
        assert_eq!(go(mail("CANCEL", 3, on), None).await, Outcome::Removed);
        assert!(st.lock().unwrap().events.is_empty());
        st.lock().unwrap().invited = Some("u-1".into());
        assert_eq!(go(mail("REQUEST", 4, on), None).await, Outcome::Managed);
    }

    #[tokio::test]
    async fn series_with_exceptions() {
        let (st, c) = outlook().await;
        let on = "DTSTART;TZID=Europe/Rome:20260701T090000\nDTEND;TZID=Europe/Rome:20260701T100000\nRRULE:FREQ=WEEKLY;COUNT=5\nEXDATE;TZID=Europe/Rome:20260708T090000\n---\nRECURRENCE-ID;TZID=Europe/Rome:20260715T090000\nDTSTART;TZID=Europe/Rome:20260715T110000\n";
        assert_eq!(apply(&c, "C", &mail("REQUEST", 1, on), None, None).await.unwrap(), Outcome::Added);
        {
            let mut o = st.lock().unwrap();
            assert_eq!(
                o.events[0].1["recurrence"],
                json!({
                    "pattern": { "type": "weekly", "interval": 1, "daysOfWeek": ["wednesday"], "firstDayOfWeek": "monday" },
                    "range": { "type": "numbered", "startDate": "2026-07-01", "numberOfOccurrences": 5 },
                })
            );
            assert_eq!(o.events[0].1["start"]["timeZone"], "Europe/Berlin");
            assert!(o.log.contains(&"DELETE /me/events/D08".to_string()) && o.log.contains(&"PATCH /me/events/D15".to_string()));
            o.broken = true;
        }
        // A change that fails half way leaves the series as it was.
        assert!(apply(&c, "C", &mail("REQUEST", 2, on), None, None).await.is_err());
        assert_eq!(st.lock().unwrap().events[0].0, "E1");
        st.lock().unwrap().broken = false;
        assert_eq!(apply(&c, "C", &mail("REQUEST", 2, on), None, None).await.unwrap(), Outcome::Updated);
        let o = st.lock().unwrap();
        assert_eq!((o.events.len(), o.events[0].0.as_str()), (1, "E3"));
    }
}
