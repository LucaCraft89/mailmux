//! Calendar invitations (iTIP, RFC 5546) carried by a message.

use calcard::common::PartialDateTime;
use calcard::icalendar::{
    ICalendar, ICalendarComponent, ICalendarComponentType, ICalendarEntry, ICalendarFrequency, ICalendarMethod,
    ICalendarParameterName, ICalendarParameterValue, ICalendarParticipationStatus, ICalendarProperty as P, ICalendarStatus,
    ICalendarValue,
};
use calcard::{Entry, Parser};
use chrono::{Days, NaiveDate, NaiveDateTime, SecondsFormat, TimeDelta, TimeZone};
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
    std::panic::catch_unwind(|| {
        let msg = MessageParser::default().parse(raw)?;
        msg.parts.iter().filter(|p| super::is_calendar(p)).find_map(|p| {
            let ics = match &p.body {
                PartType::Text(t) | PartType::Html(t) => t.to_string(),
                PartType::Binary(b) | PartType::InlineBinary(b) => String::from_utf8_lossy(b).into_owned(),
                _ => return None,
            };
            (ics.len() <= MAX_ICS).then(|| read(&ics)).flatten()
        })
    })
    .ok()
    .flatten()
}

fn read(ics: &str) -> Option<Invite> {
    let Entry::ICalendar(cal) = Parser::new(ics).entry() else { return None };
    let events: Vec<&ICalendarComponent> =
        cal.components.iter().filter(|c| c.component_type == ICalendarComponentType::VEvent).collect();
    // The event itself rather than a changed occurrence, when both are there.
    let ev = events.iter().find(|e| !e.is_recurrence_override()).or(events.first())?;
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

    let start = ev.property(&P::Dtstart).and_then(|e| When::of(&cal, e));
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
    })
}

fn text(ev: &ICalendarComponent, p: &P) -> Option<String> {
    let t: String = ev.property(p)?.values.iter().find_map(|v| v.as_text())?.trim().chars().take(1000).collect();
    (!t.is_empty()).then_some(t)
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
            None => name.and_then(|n| cal.build_tz_resolver().resolve(n)),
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
        // One day, and three.
        let i = at("DTSTART;VALUE=DATE:20261224\nDTEND;VALUE=DATE:20261225");
        assert_eq!((span(&i), i.all_day), ((Some("2026-12-24"), None), true));
        assert_eq!(span(&at("DTSTART;VALUE=DATE:20261224\nDTEND;VALUE=DATE:20261227")), (Some("2026-12-24"), Some("2026-12-26")));
        assert_eq!(at("SUMMARY:x\nDTSTART:20261399T990000").start, None);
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
