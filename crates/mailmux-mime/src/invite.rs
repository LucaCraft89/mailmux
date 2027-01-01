//! Calendar invitations (iTIP, RFC 5546) carried by a message.

use calcard::common::timezone::Tz;
use calcard::common::PartialDateTime;
use calcard::icalendar::{
    ICalendar, ICalendarComponent, ICalendarComponentType, ICalendarEntry, ICalendarFrequency, ICalendarMethod,
    ICalendarParameter, ICalendarParameterName, ICalendarParameterValue, ICalendarParticipationStatus, ICalendarProperty as P, ICalendarScheduleAgentValue,
    ICalendarStatus, ICalendarValue,
};
use calcard::{Entry, Parser};
use chrono::{DateTime, Days, FixedOffset, NaiveDate, NaiveDateTime, SecondsFormat, TimeDelta, TimeZone, Utc};
use mail_parser::{MessageParser, PartType};
use serde::Serialize;

/// Largest calendar part read.
const MAX_ICS: usize = 2 << 20;
/// Most attendees listed.
const MAX_ATTENDEES: usize = 200;

/// The event a message invites to, changes or cancels.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Invite {
    /// `request`, `cancel`, `reply`, `counter` or `publish` (also for plain
    /// calendar files).
    pub method: &'static str,
    pub title: Option<String>,
    pub location: Option<String>,
    /// The video call, at a service known for them.
    pub join: Option<String>,
    /// A date (`2026-12-24`) when `all_day`. Otherwise RFC 3339 with an
    /// offset, or without one when the event names no time zone or one
    /// nobody knows (then in `time_zone`).
    pub start: Option<String>,
    /// Like `start`; the last day, included, when `all_day`.
    pub end: Option<String>,
    pub all_day: bool,
    /// The event's own name for a time zone that could not be resolved.
    pub time_zone: Option<String>,
    /// `daily`, `weekly`, `monthly`, `yearly` or `other`.
    pub repeats: Option<&'static str>,
    pub organizer: Option<Attendee>,
    pub attendees: Vec<Attendee>,
    /// Further events in the same file.
    pub more: usize,
    /// It is about one date of a series, and the others stay as they are.
    pub occurrence: bool,
}

/// Which state of which event a message brings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventVersion {
    pub uid: String,
    /// The date of a series it is about; empty for all of it.
    pub occurrence: String,
    pub sequence: i64,
    pub stamp: Option<DateTime<Utc>>,
    pub cancels: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Attendee {
    pub name: Option<String>,
    pub address: String,
    /// `accepted`, `declined`, `tentative` or `none`.
    pub status: &'static str,
}

/// The first invitation in a raw message. Never panics.
pub fn invite(raw: &[u8]) -> Option<Invite> {
    in_calendar(raw, read)
}

/// The state of the event that the invitation or cancellation in a raw
/// message brings.
pub fn event_version(raw: &[u8]) -> Option<EventVersion> {
    in_calendar(raw, |ics| {
        let cancels = match read(ics)?.method {
            "cancel" => true,
            "request" => false,
            _ => return None,
        };
        let Entry::ICalendar(cal) = Parser::new(ics).entry() else { return None };
        let ev = main_event(&cal)?;
        let when = |p: &P| ev.property(p).and_then(|e| When::of(&cal, e));
        Some(EventVersion {
            uid: ev.uid()?.to_string(),
            occurrence: match when(&P::RecurrenceId) {
                Some(When::At(t)) => t.to_utc().to_rfc3339_opts(SecondsFormat::Secs, true),
                other => other.map(|w| w.to_string()).unwrap_or_default(),
            },
            sequence: match ev.property(&P::Sequence).and_then(|s| s.values.first()) {
                Some(ICalendarValue::Integer(n)) => *n,
                _ => 0,
            },
            stamp: match when(&P::Dtstamp) {
                Some(When::At(t)) => Some(t.to_utc()),
                _ => None,
            },
            cancels,
        })
    })
}

/// The iTIP reply (an iCalendar file) that answers the invitation in a raw
/// message as `me`. `answer` is `accepted`, `tentative` or `declined`.
pub fn invite_reply(raw: &[u8], me: &str, answer: &str, now: DateTime<Utc>) -> Option<String> {
    let status = match answer {
        "accepted" => ICalendarParticipationStatus::Accepted,
        "tentative" => ICalendarParticipationStatus::Tentative,
        "declined" => ICalendarParticipationStatus::Declined,
        _ => return None,
    };
    in_calendar(raw, |ics| reply(ics, me, status.clone(), now))
}

/// What a message does to the event as a calendar holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalendarChange {
    /// Save this file.
    Save(String),
    /// The event is called off.
    Remove,
    /// The calendar has a later version than this message.
    Outdated,
}

/// The calendar file in a raw message that [`invite`] shows.
pub fn calendar_file(raw: &[u8]) -> Option<String> {
    in_calendar(raw, |ics| read(ics).map(|_| ics.to_string()))
}

/// The identifier of the event in a calendar file.
pub fn invite_uid(ics: &str) -> Option<String> {
    let uid = || {
        let Entry::ICalendar(cal) = Parser::new(ics).entry() else { return None };
        Some(main_event(&cal)?.uid()?.to_string())
    };
    std::panic::catch_unwind(uid).ok().flatten()
}

/// Whether an iCalendar file holds the event `uid`.
pub fn has_event(ics: &str, uid: &str) -> bool {
    let has = || matches!(Parser::new(ics).entry(), Entry::ICalendar(c) if !events_of(&c, uid).is_empty());
    std::panic::catch_unwind(has).unwrap_or(false)
}

/// The address (lowercase) of who organizes the event `uid` in an
/// iCalendar file; empty when it has an organizer without one.
pub fn organizer(ics: &str, uid: &str) -> Option<String> {
    let find = || {
        let Entry::ICalendar(c) = Parser::new(ics).entry() else { return None };
        let events = events_of(&c, uid);
        let organizer = events.iter().find_map(|e| e.0.property(&P::Organizer))?;
        Some(organizer.calendar_address().unwrap_or_default().trim().to_lowercase())
    };
    std::panic::catch_unwind(find).ok().flatten()
}

/// An invitation as if it had been called off: what one the user declined
/// means to their calendar.
pub fn as_cancelled(ics: &str) -> Option<String> {
    let cancel = || {
        let Entry::ICalendar(mut cal) = Parser::new(ics).entry() else { return None };
        for c in &mut cal.components {
            if c.component_type == ICalendarComponentType::VCalendar {
                c.entries.retain(|e| e.name != P::Method);
                c.add_property(P::Method, ICalendarValue::Method(ICalendarMethod::Cancel));
            }
        }
        Some(cal.to_string())
    };
    std::panic::catch_unwind(cancel).ok().flatten()
}

/// Whether the event `uid` in a calendar file is a series.
pub fn repeats(ics: &str, uid: &str) -> bool {
    let has = || matches!(Parser::new(ics).entry(), Entry::ICalendar(c) if events_of(&c, uid).iter().any(|e| e.0.property(&P::Rrule).is_some()));
    std::panic::catch_unwind(has).unwrap_or(false)
}

/// The calendar file without its organizers and guests.
pub fn without_people(ics: &str) -> Option<String> {
    without(ics, &[P::Organizer, P::Attendee])
}

/// The calendar file without its guests and texts, which can be long.
pub fn without_details(ics: &str) -> Option<String> {
    without(ics, &[P::Attendee, P::Description, P::Comment, P::Attach, P::StyledDescription])
}

fn without(ics: &str, names: &[P]) -> Option<String> {
    let strip = || {
        let Entry::ICalendar(mut cal) = Parser::new(ics).entry() else { return None };
        for c in &mut cal.components {
            c.entries.retain(|e| !names.contains(&e.name));
        }
        Some(cal.to_string())
    };
    std::panic::catch_unwind(strip).ok().flatten()
}

/// What the event in a received calendar file changes in a calendar that
/// holds `existing` for it (a file too). `me` is the user's address and
/// what they answered.
pub fn calendar_change(ics: &str, existing: Option<&str>, me: Option<(&str, &str)>) -> Option<CalendarChange> {
    std::panic::catch_unwind(|| change(ics, existing, me)).ok().flatten()
}

/// An event and its alarms.
type Event = (ICalendarComponent, Vec<ICalendarComponent>);

fn events_of(cal: &ICalendar, uid: &str) -> Vec<Event> {
    let part = |id: &u32| cal.components.get(*id as usize);
    cal.components
        .iter()
        .filter(|c| c.component_type == ICalendarComponentType::VEvent && c.uid() == Some(uid))
        .map(|c| {
            let alarms = c.component_ids.iter().filter_map(part).filter(|a| a.component_type == ICalendarComponentType::VAlarm);
            let bare = |c: &ICalendarComponent| ICalendarComponent { component_ids: Vec::new(), ..c.clone() };
            (bare(c), alarms.map(bare).collect())
        })
        .collect()
}

fn change(ics: &str, existing: Option<&str>, me: Option<(&str, &str)>) -> Option<CalendarChange> {
    let Entry::ICalendar(cal) = Parser::new(ics).entry() else { return None };
    let uid = main_event(&cal)?.uid()?.to_string();
    let cancel = match read(ics)?.method {
        "cancel" => true,
        "request" | "publish" => false,
        _ => return None,
    };
    let old_cal = existing.and_then(|e| match Parser::new(e).entry() {
        Entry::ICalendar(c) => Some(c),
        _ => None,
    });
    let old = old_cal.as_ref().map(|c| events_of(c, &uid)).unwrap_or_default();
    let mut new = events_of(&cal, &uid);
    let occurrence = |e: &Event| e.0.property(&P::RecurrenceId).map(|r| r.values.clone());
    let sequence = |e: &Event| match e.0.property(&P::Sequence).and_then(|s| s.values.first()) {
        Some(ICalendarValue::Integer(n)) => *n,
        _ => 0,
    };
    let same = |a: &Event| old.iter().find(|b| occurrence(a) == occurrence(b));
    if new.iter().any(|n| same(n).is_some_and(|o| sequence(o) > sequence(n))) {
        return Some(CalendarChange::Outdated);
    }
    let whole = new.iter().any(|e| !e.0.is_recurrence_override());
    if cancel && whole {
        return Some(CalendarChange::Remove);
    }
    for e in &mut new {
        // Alarms are the user's own: theirs stay, the sender's never come in.
        e.1 = same(e).map(|o| o.1.clone()).unwrap_or_default();
        let ev = &mut e.0;
        if cancel {
            ev.entries.retain(|x| x.name != P::Status);
            ev.add_property(P::Status, ICalendarValue::Status(ICalendarStatus::Cancelled));
        }
        if ev.property(&P::Dtstart).is_none() {
            let mut start = ev.property(&P::RecurrenceId)?.clone();
            start.name = P::Dtstart;
            ev.entries.push(start);
        }
        for x in &mut ev.entries {
            match x.name {
                // The calendar server must not write to the organizer: the
                // user answers from here.
                P::Organizer => {
                    x.params.retain(|p| p.name != ICalendarParameterName::ScheduleAgent);
                    x.params.push(ICalendarParameter::schedule_agent(ICalendarScheduleAgentValue::Client));
                }
                P::Attendee => {
                    let Some((address, answer)) = me else { continue };
                    let status = match answer {
                        "accepted" => ICalendarParticipationStatus::Accepted,
                        "tentative" => ICalendarParticipationStatus::Tentative,
                        "declined" => ICalendarParticipationStatus::Declined,
                        _ => continue,
                    };
                    if x.calendar_address().is_some_and(|a| a.trim().eq_ignore_ascii_case(address)) {
                        x.params.retain(|p| p.name != ICalendarParameterName::Partstat);
                        x.params.push(ICalendarParameter::partstat(status));
                    }
                }
                _ => {}
            }
        }
    }
    // One changed occurrence leaves the rest of the series as it is.
    let mut events = new;
    if !whole {
        let kept: Vec<Event> = old.iter().filter(|o| !events.iter().any(|n| occurrence(n) == occurrence(o))).cloned().collect();
        events.splice(0..0, kept);
    }

    let mut root = ICalendarComponent::new(ICalendarComponentType::VCalendar);
    root.add_property(P::Version, ICalendarValue::Text("2.0".into()));
    root.add_property(P::Prodid, ICalendarValue::Text("-//Mailmux//EN".into()));
    let mut out = ICalendar { components: vec![root] };
    for (mut ev, alarms) in events {
        let at = out.components.len() as u32;
        out.components[0].component_ids.push(at);
        ev.component_ids = (1..=alarms.len() as u32).map(|i| at + i).collect();
        out.components.push(ev);
        out.components.extend(alarms);
    }
    out.copy_timezones(&cal);
    if let Some(mut rest) = old_cal.filter(|_| !whole) {
        let zone = |c: &ICalendarComponent| c.property(&P::Tzid).map(|t| t.values.clone());
        let have: Vec<_> =
            out.components.iter().filter(|c| c.component_type == ICalendarComponentType::VTimezone).map(zone).collect();
        for c in &mut rest.components {
            if c.component_type == ICalendarComponentType::VTimezone && have.contains(&zone(c)) {
                c.component_type = ICalendarComponentType::VTodo; // not copied
            }
        }
        out.copy_timezones(&rest);
    }
    Some(CalendarChange::Save(out.to_string()))
}

/// Runs `f` on the message's calendar parts until one gives something.
fn in_calendar<T>(raw: &[u8], f: impl Fn(&str) -> Option<T>) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let raw = crate::protected::opened(raw);
        let msg = MessageParser::default().parse(&raw[..])?;
        msg.parts.iter().filter(|p| super::is_calendar(p)).find_map(|p| {
            let ics = match &p.body {
                PartType::Text(t) | PartType::Html(t) => crate::charset::part_text(&msg, p, t, false),
                PartType::Binary(b) | PartType::InlineBinary(b) => crate::decode_text(b),
                _ => return None,
            };
            (ics.len() <= MAX_ICS).then(|| f(&ics)).flatten()
        })
    }))
    .ok()
    .flatten()
}

fn reply(ics: &str, me: &str, status: ICalendarParticipationStatus, now: DateTime<Utc>) -> Option<String> {
    let Entry::ICalendar(cal) = Parser::new(ics).entry() else { return None };
    let ev = main_event(&cal)?;
    ev.uid()?;
    let mut root = ICalendarComponent::new(ICalendarComponentType::VCalendar);
    root.add_property(P::Version, ICalendarValue::Text("2.0".into()));
    root.add_property(P::Prodid, ICalendarValue::Text("-//Mailmux//EN".into()));
    root.add_property(P::Method, ICalendarValue::Method(ICalendarMethod::Reply));
    root.component_ids.push(1);
    let mut out = ICalendarComponent::new(ICalendarComponentType::VEvent);
    out.add_dtstamp(PartialDateTime::from_utc_timestamp(now.timestamp()));
    // What identifies the event, and enough of it for people to read.
    const KEEP: [P; 9] =
        [P::Uid, P::Sequence, P::RecurrenceId, P::Dtstart, P::Dtend, P::Duration, P::Summary, P::Location, P::Organizer];
    out.entries.extend(ev.entries.iter().filter(|e| KEEP.contains(&e.name)).cloned());
    let name = ev
        .properties(&P::Attendee)
        .find(|e| e.calendar_address().is_some_and(|a| a.trim().eq_ignore_ascii_case(me)))
        .and_then(|e| e.parameter(&ICalendarParameterName::Cn))
        .and_then(|v| v.as_text())
        .map(|n| ICalendarParameter::cn(n.to_string()));
    out.add_property_with_params(
        P::Attendee,
        name.into_iter().chain([ICalendarParameter::partstat(status)]),
        ICalendarValue::Text(format!("mailto:{me}")),
    );
    let mut answer = ICalendar { components: vec![root, out] };
    answer.copy_timezones(&cal);
    Some(answer.to_string())
}

/// The event itself rather than a changed occurrence, when both are there.
fn main_event(cal: &ICalendar) -> Option<&ICalendarComponent> {
    let mut events = cal.components.iter().filter(|c| c.component_type == ICalendarComponentType::VEvent);
    let first = events.clone().next();
    events.find(|e| !e.is_recurrence_override()).or(first)
}

fn read(ics: &str) -> Option<Invite> {
    let Entry::ICalendar(cal) = Parser::new(ics).entry() else { return None };
    let ev = main_event(&cal)?;
    let events: Vec<&ICalendarComponent> =
        cal.components.iter().filter(|c| c.component_type == ICalendarComponentType::VEvent).collect();
    let method = cal
        .components
        .iter()
        .filter(|c| c.component_type == ICalendarComponentType::VCalendar)
        .find_map(|c| match c.property(&P::Method)?.values.first()? {
            ICalendarValue::Method(m) => Some(m),
            _ => None,
        });
    let method = match method {
        _ if ev.status() == Some(&ICalendarStatus::Cancelled) => "cancel",
        Some(ICalendarMethod::Request | ICalendarMethod::Add) => "request",
        Some(ICalendarMethod::Cancel) => "cancel",
        Some(ICalendarMethod::Reply) => "reply",
        Some(ICalendarMethod::Counter) => "counter",
        _ => "publish",
    };

    // A cancelled date of a series may come without any other time.
    let start = ev.property(&P::Dtstart).or_else(|| ev.property(&P::RecurrenceId)).and_then(|e| When::of(&cal, e));
    let end = ev.property(&P::Dtend).and_then(|e| When::of(&cal, e)).or_else(|| {
        let length = ev.property(&P::Duration)?.values.iter().find_map(|v| match v {
            ICalendarValue::Duration(d) => d.to_time_delta(),
            _ => None,
        })?;
        start.clone()?.later(length)
    });
    let all_day = matches!(start, Some(When::Day(_)));
    let end = match (&start, end) {
        // The file has the day after; people mean the last day.
        (Some(When::Day(first)), Some(When::Day(after))) => {
            after.checked_sub_days(Days::new(1)).filter(|d| d > first).map(When::Day)
        }
        (Some(When::Day(_)), _) => None,
        (_, Some(When::Day(_))) => None,
        (_, e) => e,
    };
    Some(Invite {
        method,
        title: text(ev, &P::Summary),
        location: text(ev, &P::Location),
        join: join(ev),
        all_day,
        time_zone: match &start {
            Some(When::Local(_, zone)) => zone.clone(),
            _ => None,
        },
        start: start.map(|w| w.to_string()),
        end: end.map(|w| w.to_string()),
        repeats: ev.property(&P::Rrule).map(|e| match e.values.first() {
            Some(ICalendarValue::RecurrenceRule(r)) if r.interval.unwrap_or(1) <= 1 => match r.freq {
                ICalendarFrequency::Daily => "daily",
                ICalendarFrequency::Weekly => "weekly",
                ICalendarFrequency::Monthly => "monthly",
                ICalendarFrequency::Yearly => "yearly",
                _ => "other",
            },
            _ => "other",
        }),
        organizer: ev.property(&P::Organizer).and_then(person),
        attendees: ev.properties(&P::Attendee).filter_map(person).take(MAX_ATTENDEES).collect(),
        more: events.iter().filter(|e| !e.is_recurrence_override()).count().saturating_sub(1),
        occurrence: ev.is_recurrence_override(),
    })
}

fn text(ev: &ICalendarComponent, p: &P) -> Option<String> {
    let t: String = ev.property(p)?.values.iter().find_map(|v| v.as_text())?.trim().chars().take(1000).collect();
    (!t.is_empty()).then_some(t)
}

/// The link to the event's video call: the field for it, else the first in
/// its place or its text. Only at known services: the text is the sender's.
fn join(ev: &ICalendarComponent) -> Option<String> {
    let rank = |p: &P| match p {
        P::Conference => Some(0),
        P::Other(n) if ["X-GOOGLE-CONFERENCE", "X-MICROSOFT-SKYPETEAMSMEETINGURL", "X-MICROSOFT-ONLINEMEETINGCONFLINK"].iter().any(|x| n.eq_ignore_ascii_case(x)) => Some(0),
        P::Location => Some(1),
        P::Url => Some(2),
        P::Description => Some(3),
        _ => None,
    };
    let mut fields: Vec<_> = ev.entries.iter().filter_map(|e| Some((rank(&e.name)?, e))).collect();
    fields.sort_by_key(|f| f.0);
    fields.iter().flat_map(|(_, e)| &e.values).find_map(|v| match v {
        ICalendarValue::Uri(calcard::icalendar::Uri::Location(u)) => call_link(u),
        v => call_link(v.as_text()?),
    })
}

fn call_link(text: &str) -> Option<String> {
    text.match_indices("https://").take(200).find_map(|(at, _)| {
        let url = &text[at..];
        let end = url.find(|c: char| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"' | '\'' | '\\' | ')' | ']' | '|'));
        let url = url[..end.unwrap_or(url.len())].trim_end_matches(['.', ',', ';']);
        let (host, path) = url["https://".len()..].split_once('/')?;
        let host = host.to_ascii_lowercase();
        // A name or port in front of or behind the host hides where it goes.
        if url.len() > 2000 || path.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') {
            return None;
        }
        let begins = |all: &[&str]| all.iter().any(|p| path.starts_with(p));
        let call = match host.as_str() {
            "meet.google.com" | "meet.jit.si" | "whereby.com" | "meet.proton.me" => true,
            "teams.microsoft.com" | "teams.live.com" | "teams.cloud.microsoft" => begins(&["l/meetup-join/", "meet/"]),
            "facetime.apple.com" => begins(&["join"]),
            "app.goto.com" | "meet.goto.com" | "global.gotomeeting.com" => true,
            h if h == "zoom.us" || h.ends_with(".zoom.us") => begins(&["j/", "my/", "w/", "s/"]),
            h if h.ends_with(".webex.com") => begins(&["meet/", "join/", "wbxmjs/joinservice/"]) || path.contains("j.php"),
            h => h.ends_with(".whereby.com"),
        };
        call.then(|| url.to_string())
    })
}

fn person(e: &ICalendarEntry) -> Option<Attendee> {
    let address = e.calendar_address()?.trim().to_string();
    let name = e.parameter(&ICalendarParameterName::Cn).and_then(|v| v.as_text()).map(|n| n.trim().to_string());
    Some(Attendee {
        name: name.filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case(&address)),
        address,
        status: match e.parameter(&ICalendarParameterName::Partstat) {
            Some(ICalendarParameterValue::Partstat(s)) => match s {
                ICalendarParticipationStatus::Accepted => "accepted",
                ICalendarParticipationStatus::Declined => "declined",
                ICalendarParticipationStatus::Tentative => "tentative",
                _ => "none",
            },
            _ => "none",
        },
    })
}

/// A time zone by the name an event gives it.
fn zone(cal: &ICalendar, name: &str) -> Option<Tz> {
    let zones = cal.build_tz_resolver();
    if let Some(tz) = zones.resolve(name) {
        return Some(tz);
    }
    // "/some.program/Europe/Rome"
    if name.starts_with('/') {
        let parts: Vec<&str> = name.split('/').collect();
        if let Some(tz) = [3, 2].iter().filter_map(|n| parts.len().checked_sub(*n)).find_map(|i| zones.resolve(&parts[i..].join("/"))) {
            return Some(tz);
        }
    }
    // "GMT+0200"
    let offset = name.strip_prefix("GMT").or_else(|| name.strip_prefix("UTC"))?;
    let east = match offset.chars().next()? {
        '+' => 1,
        '-' => -1,
        _ => return None,
    };
    let digits = offset[1..].replace(':', "");
    if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (hours, minutes): (i32, i32) = (digits[..2].parse().ok()?, digits[2..].parse().ok()?);
    FixedOffset::east_opt(east * (hours * 60 + minutes) * 60).map(Tz::Fixed)
}

#[derive(Debug, Clone)]
enum When {
    Day(NaiveDate),
    /// A known moment, in the event's own offset.
    At(chrono::DateTime<chrono::FixedOffset>),
    /// Wall-clock time, with the zone's name if it has one we do not know.
    Local(NaiveDateTime, Option<String>),
}

impl When {
    fn of(cal: &ICalendar, e: &ICalendarEntry) -> Option<When> {
        let v = e.values.iter().find_map(|v| v.as_partial_date_time())?;
        let PartialDateTime { year: Some(y), month: Some(m), day: Some(d), .. } = *v else { return None };
        let day = NaiveDate::from_ymd_opt(y.into(), m.into(), d.into())?;
        let Some(hour) = v.hour else { return Some(When::Day(day)) };
        // A leap second counts as the one before it.
        let local = day.and_hms_opt(hour.into(), v.minute.unwrap_or(0).into(), v.second.unwrap_or(0).min(59).into())?;
        let name = e.tz_id();
        let tz = match v.to_date_time()?.tz() {
            Some(fixed) => Some(fixed),
            None => name.and_then(|n| zone(cal, n)),
        };
        // The earlier of the two when clocks go back; none when they skip it.
        match tz.filter(|t| !t.is_floating()).and_then(|t| t.from_local_datetime(&local).earliest()) {
            Some(t) => Some(When::At(t.fixed_offset())),
            None => Some(When::Local(local, name.map(str::to_string))),
        }
    }

    fn later(self, by: TimeDelta) -> Option<When> {
        Some(match self {
            When::Day(d) => When::Day(d.checked_add_signed(by)?),
            When::At(t) => When::At(t.checked_add_signed(by)?),
            When::Local(t, z) => When::Local(t.checked_add_signed(by)?, z),
        })
    }
}

impl std::fmt::Display for When {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            When::Day(d) => write!(f, "{}", d.format("%Y-%m-%d")),
            When::At(t) => f.write_str(&t.to_rfc3339_opts(SecondsFormat::Secs, true)),
            When::Local(t, _) => write!(f, "{}", t.format("%Y-%m-%dT%H:%M:%S")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(method: &str, body: &str) -> Invite {
        let ics = format!("BEGIN:VCALENDAR\nVERSION:2.0\nMETHOD:{method}\nBEGIN:VEVENT\nUID:1\n{body}\nEND:VEVENT\nEND:VCALENDAR\n");
        let mail = format!(
            "From: a@x.example\r\nContent-Type: multipart/alternative; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n--b\r\nContent-Type: text/calendar; charset=utf-8; method={method}\r\n\r\n{}--b--\r\n",
            ics.replace('\n', "\r\n")
        );
        invite(mail.as_bytes()).unwrap()
    }

    fn span(i: &Invite) -> (Option<&str>, Option<&str>) {
        (i.start.as_deref(), i.end.as_deref())
    }

    #[test]
    fn a_request() {
        let i = event(
            "REQUEST",
            "SUMMARY:Riunione\\, budget\nLOCATION:Sala 2\nDTSTART;TZID=Europe/Rome:20261224T180000\nDTEND;TZID=Europe/Rome:20261224T193000\nRRULE:FREQ=WEEKLY;COUNT=4\nORGANIZER;CN=Anna:mailto:anna@x.example\nATTENDEE;CN=Bo;PARTSTAT=ACCEPTED:mailto:bo@x.example\nATTENDEE:mailto:cy@x.example",
        );
        assert_eq!((i.method, i.title.as_deref(), i.location.as_deref()), ("request", Some("Riunione, budget"), Some("Sala 2")));
        assert_eq!(span(&i), (Some("2026-12-24T18:00:00+01:00"), Some("2026-12-24T19:30:00+01:00")));
        assert_eq!((i.all_day, i.repeats, i.more), (false, Some("weekly"), 0));
        assert_eq!(i.organizer.unwrap().name.as_deref(), Some("Anna"));
        assert_eq!(i.attendees.iter().map(|a| (a.address.as_str(), a.status)).collect::<Vec<_>>(), [("bo@x.example", "accepted"), ("cy@x.example", "none")]);
    }

    #[test]
    fn times() {
        let at = |b: &str| event("REQUEST", b);
        // Outlook names zones its own way; summer time counts.
        let i = at("DTSTART;TZID=W. Europe Standard Time:20260701T090000\nDURATION:PT45M");
        assert_eq!(span(&i), (Some("2026-07-01T09:00:00+02:00"), Some("2026-07-01T09:45:00+02:00")));
        assert_eq!(span(&at("DTSTART:20260701T090000Z")), (Some("2026-07-01T09:00:00Z"), None));
        // No zone, and one nobody knows: never guessed.
        let i = at("DTSTART:20260701T090000");
        assert_eq!((i.start.as_deref(), i.time_zone.as_deref()), (Some("2026-07-01T09:00:00"), None));
        let i = at("DTSTART;TZID=Customized Zone:20260701T090000");
        assert_eq!((i.start.as_deref(), i.time_zone.as_deref()), (Some("2026-07-01T09:00:00"), Some("Customized Zone")));
        for zone in ["/freeassociation.sourceforge.net/Europe/Rome", "/x.example/2026/Europe/Rome", "GMT+0200", "UTC+02:00"] {
            assert_eq!(at(&format!("DTSTART;TZID=\"{zone}\":20260701T090000")).start.as_deref(), Some("2026-07-01T09:00:00+02:00"), "{zone}");
        }
        assert_eq!(at("DTSTART;TZID=\"GMT+99999\":20260701T090000").start.as_deref(), Some("2026-07-01T09:00:00"));
        // One day, and three.
        let i = at("DTSTART;VALUE=DATE:20261224\nDTEND;VALUE=DATE:20261225");
        assert_eq!((span(&i), i.all_day), ((Some("2026-12-24"), None), true));
        assert_eq!(span(&at("DTSTART;VALUE=DATE:20261224\nDTEND;VALUE=DATE:20261227")), (Some("2026-12-24"), Some("2026-12-26")));
        assert_eq!(at("SUMMARY:x\nDTSTART:20261399T990000").start, None);
    }

    #[test]
    fn one_date_of_a_series() {
        let i = event("CANCEL", "RECURRENCE-ID;TZID=Europe/Rome:20260708T090000\nSUMMARY:x");
        assert_eq!((i.method, i.occurrence, span(&i).0), ("cancel", true, Some("2026-07-08T09:00:00+02:00")));
        let i = event("REQUEST", "RECURRENCE-ID;TZID=Europe/Rome:20260708T090000\nDTSTART;TZID=Europe/Rome:20260708T110000");
        assert_eq!((i.occurrence, span(&i).0), (true, Some("2026-07-08T11:00:00+02:00")));
        assert!(!event("CANCEL", "SUMMARY:x").occurrence);
    }

    #[test]
    fn versions() {
        let version = |m: &str, b: &str| {
            event_version(format!("Content-Type: text/calendar\r\n\r\nBEGIN:VCALENDAR\r\nMETHOD:{m}\r\nBEGIN:VEVENT\r\nUID:u\r\n{b}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n").as_bytes())
        };
        let v = version("REQUEST", "SEQUENCE:2\r\nDTSTAMP:20260701T080000Z\r\nDTSTART:20260708T090000Z").unwrap();
        assert_eq!((v.uid.as_str(), v.occurrence.as_str(), v.sequence, v.cancels), ("u", "", 2, false));
        assert_eq!(v.stamp.unwrap().to_rfc3339(), "2026-07-01T08:00:00+00:00");
        // However the date is written.
        let a = version("CANCEL", "RECURRENCE-ID;TZID=Europe/Rome:20260708T090000").unwrap();
        let b = version("CANCEL", "RECURRENCE-ID:20260708T070000Z").unwrap();
        assert!(a == b && a.cancels && !a.occurrence.is_empty());
        assert_eq!(version("REPLY", "SUMMARY:x"), None);
    }

    #[test]
    fn the_video_call() {
        let join = |b: &str| event("REQUEST", b).join;
        let meet = Some("https://meet.google.com/abc-defg-hij".to_string());
        assert_eq!(join("DESCRIPTION:Join: https://meet.google.com/abc-defg-hij\\nOr phone https://tel.meet/x"), meet);
        assert_eq!(join("LOCATION:Room 2\nDESCRIPTION:https://x.zoom.us/u/help <a href=\"https://x.zoom.us/j/123?pwd=a.1\">"), Some("https://x.zoom.us/j/123?pwd=a.1".into()));
        assert_eq!(join("LOCATION:https://x.zoom.us/j/1\nX-GOOGLE-CONFERENCE:https://meet.google.com/abc-defg-hij"), meet);
        assert_eq!(join("X-MICROSOFT-SKYPETEAMSMEETINGURL:https://teams.microsoft.com/l/meetup-join/19%3ameeting/0?context=x"), Some("https://teams.microsoft.com/l/meetup-join/19%3ameeting/0?context=x".into()));
        assert_eq!(join("CONFERENCE;VALUE=URI;FEATURE=VIDEO:https://meet.jit.si/Room"), Some("https://meet.jit.si/Room".into()));
        for no in ["https://meet.google.com@evil.example/a", "https://evil.example/meet.google.com/a", "https://zoom.us.evil.example/j/1", "https://notzoom.us/j/1", "http://zoom.us/j/1", "https://meet.google.com:81/a", "https://meet.google.com/", "https://support.zoom.us/hc"] {
            assert_eq!(join(&format!("LOCATION:{no}\nURL:{no}\nDESCRIPTION:{no}")), None, "{no}");
        }
    }

    #[test]
    fn answers() {
        let mail = |body: &str| {
            format!("Content-Type: text/calendar\r\n\r\nBEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VTIMEZONE\r\nTZID:Customized Zone\r\nBEGIN:STANDARD\r\nDTSTART:16010101T000000\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0100\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\n{body}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n")
        };
        let now = DateTime::from_timestamp(1_798_000_000, 0).unwrap();
        let ask = mail("UID:u-1\r\nSEQUENCE:3\r\nSUMMARY:Pranzo\\, poi\\nX-EVIL:1\r\nDTSTART;TZID=Customized Zone:20260701T090000\r\nDESCRIPTION:secret\r\nORGANIZER:mailto:anna@x.example\r\nATTENDEE;CN=Bo:mailto:BO@x.example\r\nATTENDEE;CN=Cy:mailto:cy@x.example");
        let ics = invite_reply(ask.as_bytes(), "bo@x.example", "accepted", now).unwrap();
        for line in ["METHOD:REPLY", "UID:u-1", "SEQUENCE:3", "DTSTAMP:20261223T042640Z", "TZOFFSETTO:+0100", "ORGANIZER:mailto:anna@x.example"] {
            assert!(ics.lines().any(|l| l == line), "{line}\n{ics}");
        }
        assert!(!ics.contains("cy@") && !ics.contains("secret") && !ics.lines().any(|l| l.starts_with("X-EVIL")), "{ics}");
        let back = read(&ics).unwrap();
        assert_eq!((back.method, back.time_zone.as_deref()), ("reply", Some("Customized Zone")));
        assert_eq!(back.attendees, [Attendee { name: Some("Bo".into()), address: "bo@x.example".into(), status: "accepted" }]);
        assert_eq!(invite_reply(ask.as_bytes(), "bo@x.example", "perhaps", now), None);
        assert_eq!(invite_reply(mail("SUMMARY:no uid").as_bytes(), "bo@x.example", "accepted", now), None);
    }

    #[test]
    fn calendar_changes() {
        fn calendar_change(raw: &[u8], old: Option<&str>, me: Option<(&str, &str)>) -> Option<CalendarChange> {
            super::calendar_change(&calendar_file(raw)?, old, me)
        }
        let mail = |method: &str, events: &[&str]| {
            let events: String = events.iter().map(|e| format!("BEGIN:VEVENT\r\nUID:u-1\r\n{e}\r\nEND:VEVENT\r\n")).collect();
            format!("Content-Type: text/calendar\r\n\r\nBEGIN:VCALENDAR\r\nMETHOD:{method}\r\nBEGIN:VTIMEZONE\r\nTZID:Zone\r\nBEGIN:STANDARD\r\nDTSTART:16010101T000000\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0100\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n{events}END:VCALENDAR\r\n")
        };
        let save = |m: &str, old: Option<&str>, me| match calendar_change(m.as_bytes(), old, me) {
            Some(CalendarChange::Save(s)) => s,
            other => panic!("{other:?}"),
        };
        let count = |s: &str, l: &str| s.lines().filter(|x| *x == l).count();
        let series = mail("REQUEST", &["SEQUENCE:1\r\nSUMMARY:Weekly\r\nDTSTART;TZID=Zone:20260701T090000\r\nRRULE:FREQ=WEEKLY\r\nORGANIZER:mailto:anna@x.example\r\nATTENDEE:mailto:bo@x.example\r\nBEGIN:VALARM\r\nACTION:EMAIL\r\nEND:VALARM"]);
        assert_eq!(invite_uid(&calendar_file(series.as_bytes()).unwrap()).as_deref(), Some("u-1"));
        let first = save(&series, None, Some(("BO@x.example", "accepted")));
        assert!(!first.contains("METHOD") && !first.contains("VALARM") && first.contains("PARTSTAT=ACCEPTED"), "{first}");
        assert!(first.contains("SCHEDULE-AGENT=CLIENT") && count(&first, "BEGIN:VTIMEZONE") == 1, "{first}");

        let declined = as_cancelled(&calendar_file(series.as_bytes()).unwrap()).unwrap();
        assert_eq!(super::calendar_change(&declined, Some(&first), None), Some(CalendarChange::Remove));
        let alone = without_people(&first).unwrap();
        assert!(organizer(&first, "u-1").as_deref() == Some("anna@x.example") && organizer(&alone, "u-1").is_none());
        assert!(!alone.contains("ATTENDEE") && alone.contains("RRULE:FREQ=WEEKLY") && alone.contains("DTSTART;TZID=Zone"), "{alone}");

        // The user's alarm outlives an update, and one moved occurrence
        // leaves the series alone.
        let mine = first.replace("END:VEVENT", "BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\nEND:VEVENT");
        let updated = save(&series.replace("SUMMARY:Weekly", "SUMMARY:Moved"), Some(&mine), None);
        assert!(updated.contains("SUMMARY:Moved") && updated.contains("ACTION:DISPLAY") && !updated.contains("ACTION:EMAIL"), "{updated}");
        let one = "SEQUENCE:2\r\nRECURRENCE-ID;TZID=Zone:20260708T090000\r\nSUMMARY:Later";
        let moved = save(&mail("REQUEST", &[&format!("{one}\r\nDTSTART;TZID=Zone:20260708T110000")]), Some(&mine), None);
        assert_eq!(["BEGIN:VEVENT", "BEGIN:VTIMEZONE", "BEGIN:VALARM", "SUMMARY:Weekly", "SUMMARY:Later"].map(|l| count(&moved, l)), [2, 1, 1, 1, 1], "{moved}");
        let off = save(&mail("CANCEL", &[one]), Some(&moved), None);
        assert_eq!(["BEGIN:VEVENT", "STATUS:CANCELLED", "SUMMARY:Weekly"].map(|l| count(&off, l)), [2, 1, 1], "{off}");
        assert!(off.contains("DTSTART;TZID=Zone:20260708T090000"), "{off}");

        let cancel = mail("CANCEL", &["SEQUENCE:1"]);
        assert_eq!(calendar_change(cancel.as_bytes(), Some(&mine), None), Some(CalendarChange::Remove));
        let newer = mine.replace("SEQUENCE:1", "SEQUENCE:5");
        for m in [&series, &cancel] {
            assert_eq!(calendar_change(m.as_bytes(), Some(&newer), None), Some(CalendarChange::Outdated));
        }
        assert_eq!(calendar_change(mail("REPLY", &["SUMMARY:x"]).as_bytes(), None, None), None);
        assert_eq!(calendar_change(mail("REQUEST", &["SUMMARY:no start"]).as_bytes(), None, None), None);
    }

    #[test]
    fn other_methods_and_rubbish() {
        assert_eq!(event("CANCEL", "SUMMARY:x").method, "cancel");
        assert_eq!(event("REQUEST", "STATUS:CANCELLED").method, "cancel");
        let r = event("REPLY", "ATTENDEE;PARTSTAT=DECLINED:mailto:bo@x.example");
        assert_eq!((r.method, r.attendees[0].status), ("reply", "declined"));
        assert_eq!(invite(b"Content-Type: text/calendar\r\n\r\nBEGIN:VCALENDAR\r\nBEGIN"), None);
        assert_eq!(invite(b"Subject: hi\r\n\r\nno calendar"), None);
    }
}
