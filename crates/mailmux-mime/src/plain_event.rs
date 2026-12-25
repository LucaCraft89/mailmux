//! Events of a calendar file in plain terms, for calendars that do not take
//! such files (Microsoft Graph).

use std::collections::BTreeSet;
use std::str::FromStr;

use calcard::common::timezone::Tz;
use calcard::common::PartialDateTime;
use calcard::icalendar::{
    ICalendar, ICalendarClassification, ICalendarComponent, ICalendarComponentType, ICalendarDay, ICalendarEntry, ICalendarFrequency,
    ICalendarParameterName, ICalendarParticipationStatus, ICalendarParameterValue, ICalendarProperty as P, ICalendarRecurrenceRule, ICalendarStatus,
    ICalendarTransparency, ICalendarValue, ICalendarWeekday as W,
};
use calcard::{Entry, Parser};
use chrono::{Datelike, Days, NaiveDate, NaiveDateTime, Offset, TimeDelta, TimeZone, Weekday};

/// Most changed or called off dates of a series.
const MAX_EXCEPTIONS: usize = 50;
const MAX_TEXT: usize = 30_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Moment {
    Day(NaiveDate),
    Utc(NaiveDateTime),
    /// As the clocks of a time zone in [`ZONES`] show it.
    Zoned(NaiveDateTime, &'static str),
    /// As the user's own clocks show it: the event names no known zone.
    Floating(NaiveDateTime),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlainEvent {
    pub title: String,
    pub location: Option<String>,
    pub description: Option<String>,
    pub start: Moment,
    /// For days, the one after the last.
    pub end: Moment,
    /// Takes no time (`TRANSP:TRANSPARENT`).
    pub free: bool,
    pub private: bool,
    pub tentative: bool,
    pub repeat: Option<Repeat>,
    /// Dates of the series that are called off, as days or in UTC.
    pub skipped: Vec<Moment>,
    /// Dates of the series that differ, by when they would have been.
    pub changed: Vec<(Moment, PlainEvent)>,
}

/// A repetition in Microsoft's terms (`recurrencePattern`,
/// `recurrenceRange`); the names are theirs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Repeat {
    pub kind: &'static str,
    pub interval: u16,
    pub days: Vec<&'static str>,
    pub week_start: Option<&'static str>,
    pub index: Option<&'static str>,
    pub day_of_month: Option<u32>,
    pub month: Option<u32>,
    pub count: Option<u32>,
    /// The last day.
    pub until: Option<NaiveDate>,
}

/// The events with this `uid` in a calendar file: one, or some dates of a
/// series the user was invited to alone. Called off ones are left out. None
/// when something in them cannot be said this way, so that nothing wrong
/// ends up in a calendar. `me` is the user's address.
pub fn plain_events(ics: &str, uid: &str, me: Option<&str>) -> Option<Vec<PlainEvent>> {
    std::panic::catch_unwind(|| read(ics, uid, me)).ok().flatten()
}

fn read(ics: &str, uid: &str, me: Option<&str>) -> Option<Vec<PlainEvent>> {
    let Entry::ICalendar(cal) = Parser::new(ics).entry() else { return None };
    let all = || cal.components.iter().filter(|c| c.component_type == ICalendarComponentType::VEvent && c.uid() == Some(uid));
    let off = |c: &ICalendarComponent| c.status() == Some(&ICalendarStatus::Cancelled);
    let Some(main) = all().find(|c| !c.is_recurrence_override()) else {
        return all().filter(|c| !off(c)).map(|c| one(&cal, c, me)).collect();
    };
    if off(main) {
        return Some(Vec::new());
    }
    if main.property(&P::Rdate).is_some() || main.properties(&P::Rrule).count() > 1 {
        return None;
    }
    let mut ev = one(&cal, main, me)?;
    let Some(rule) = main.property(&P::Rrule) else { return Some(vec![ev]) };
    let Some(ICalendarValue::RecurrenceRule(rule)) = rule.values.first() else { return None };
    let zone = main.property(&P::Dtstart).and_then(|e| zone_of(&cal, e));
    ev.start = series(ev.start, zone)?;
    ev.end = series(ev.end, zone)?;
    ev.repeat = Some(repeat(rule, &ev.start, zone)?);
    for e in main.properties(&P::Exdate) {
        for v in e.values.iter().filter_map(|v| v.as_partial_date_time()) {
            ev.skipped.push(moment(&cal, e, v)?);
        }
    }
    for c in all().filter(|c| c.is_recurrence_override()) {
        let id = c.property(&P::RecurrenceId)?;
        if id.parameter(&ICalendarParameterName::Range).is_some() {
            return None;
        }
        let was = moment(&cal, id, id.values.first()?.as_partial_date_time()?)?;
        match off(c) {
            true => ev.skipped.push(was),
            false => ev.changed.push((was, one(&cal, c, me)?)),
        }
    }
    // Which dates of a floating series these are depends on the calendar.
    let known = |m: &Moment| !matches!(m, Moment::Floating(_));
    let fine = ev.skipped.iter().chain(ev.changed.iter().map(|c| &c.0)).all(known) && ev.skipped.len() + ev.changed.len() <= MAX_EXCEPTIONS;
    fine.then(|| vec![ev])
}

fn one(cal: &ICalendar, c: &ICalendarComponent, me: Option<&str>) -> Option<PlainEvent> {
    let time = |p: &P| c.property(p).and_then(|e| moment(cal, e, e.values.first()?.as_partial_date_time()?));
    let start = time(&P::Dtstart)?;
    let length = c.property(&P::Duration).and_then(|e| match e.values.first()? {
        ICalendarValue::Duration(d) => d.to_time_delta(),
        _ => None,
    });
    let end = match (&start, time(&P::Dtend), length) {
        (Moment::Day(a), Some(Moment::Day(b)), _) if b > *a => Moment::Day(b),
        (Moment::Day(a), _, l) => Moment::Day(a.checked_add_days(Days::new(l.map_or(1, |l| l.num_days().max(1)) as u64))?),
        (Moment::Utc(a), Some(Moment::Utc(b)), _) if b >= *a => Moment::Utc(b),
        (Moment::Floating(a), Some(Moment::Floating(b)), _) if b >= *a => Moment::Floating(b),
        (Moment::Utc(a), _, l) => Moment::Utc(a.checked_add_signed(l.unwrap_or_default().max(TimeDelta::zero()))?),
        (Moment::Floating(a), _, l) => Moment::Floating(a.checked_add_signed(l.unwrap_or_default().max(TimeDelta::zero()))?),
        (Moment::Zoned(..), ..) => return None,
    };
    let text = |p: &P| {
        let t: String = c.property(p)?.values.iter().find_map(|v| v.as_text())?.trim().chars().take(MAX_TEXT).collect();
        (!t.is_empty()).then_some(t)
    };
    let has = |p: &P, f: fn(&ICalendarValue) -> bool| c.property(p).is_some_and(|e| e.values.first().is_some_and(f));
    let maybe = me.is_some_and(|me| {
        c.properties(&P::Attendee).filter(|a| a.calendar_address().is_some_and(|a| a.trim().eq_ignore_ascii_case(me))).any(|a| {
            matches!(
                a.parameter(&ICalendarParameterName::Partstat),
                Some(ICalendarParameterValue::Partstat(ICalendarParticipationStatus::Tentative))
            )
        })
    });
    Some(PlainEvent {
        title: text(&P::Summary).unwrap_or_default().chars().take(250).collect(),
        location: text(&P::Location).map(|l| l.chars().take(250).collect()),
        description: text(&P::Description),
        start,
        end,
        free: has(&P::Transp, |v| matches!(v, ICalendarValue::Transparency(ICalendarTransparency::Transparent))),
        private: has(&P::Class, |v| {
            matches!(v, ICalendarValue::Classification(ICalendarClassification::Private | ICalendarClassification::Confidential))
        }),
        tentative: maybe || c.status() == Some(&ICalendarStatus::Tentative),
        repeat: None,
        skipped: Vec::new(),
        changed: Vec::new(),
    })
}

fn zone_of(cal: &ICalendar, e: &ICalendarEntry) -> Option<Tz> {
    let v = e.values.iter().find_map(|v| v.as_partial_date_time())?;
    v.to_date_time().and_then(|d| d.tz()).or_else(|| cal.build_tz_resolver().resolve(e.tz_id()?)).filter(|t| !t.is_floating())
}

/// A day, a time in UTC, or a floating one.
fn moment(cal: &ICalendar, e: &ICalendarEntry, v: &PartialDateTime) -> Option<Moment> {
    let day = NaiveDate::from_ymd_opt(v.year?.into(), v.month?.into(), v.day?.into())?;
    let Some(hour) = v.hour else { return Some(Moment::Day(day)) };
    let local = day.and_hms_opt(hour.into(), v.minute.unwrap_or(0).into(), v.second.unwrap_or(0).min(59).into())?;
    let zone = v.to_date_time().and_then(|d| d.tz()).or_else(|| cal.build_tz_resolver().resolve(e.tz_id()?)).filter(|t| !t.is_floating());
    let Some(zone) = zone else { return Some(Moment::Floating(local)) };
    // A time the clocks skip counts from before the change.
    let at = zone.from_local_datetime(&local).earliest().map(|t| t.naive_utc()).or_else(|| {
        let before = zone.from_local_datetime(&(local - TimeDelta::hours(3))).earliest()?;
        Some(before.naive_utc() + TimeDelta::hours(3))
    })?;
    Some(Moment::Utc(at))
}

/// A series keeps to the clocks of its zone, not to UTC.
fn series(m: Moment, zone: Option<Tz>) -> Option<Moment> {
    match (m, zone) {
        (Moment::Utc(t), Some(z)) if !z.is_utc() => Some(Moment::Zoned(z.from_utc_datetime(&t).naive_local(), listed(z, t)?)),
        (m, _) => Some(m),
    }
}

/// The zones Microsoft documents next to its own, one of which stands for
/// every other with the same clocks.
/// <https://learn.microsoft.com/graph/api/resources/datetimetimezone>
pub const ZONES: &[&str] = &[
    "Etc/GMT+12", "Etc/GMT+11", "Pacific/Honolulu", "America/Anchorage", "America/Los_Angeles", "America/Phoenix",
    "America/Chihuahua", "America/Denver", "America/Guatemala", "America/Chicago", "America/Mexico_City", "America/Regina",
    "America/Bogota", "America/New_York", "America/Indiana/Indianapolis", "America/Caracas", "America/Asuncion", "America/Halifax",
    "America/Cuiaba", "America/La_Paz", "America/Santiago", "America/St_Johns", "America/Sao_Paulo", "America/Argentina/Buenos_Aires",
    "America/Cayenne", "America/Godthab", "America/Montevideo", "America/Bahia", "Etc/GMT+2", "Atlantic/Azores", "Atlantic/Cape_Verde",
    "Africa/Casablanca", "Etc/GMT", "Europe/London", "Atlantic/Reykjavik", "Europe/Berlin", "Europe/Budapest", "Europe/Paris",
    "Europe/Warsaw", "Africa/Lagos", "Africa/Windhoek", "Europe/Bucharest", "Asia/Beirut", "Africa/Cairo", "Asia/Damascus",
    "Africa/Johannesburg", "Europe/Istanbul", "Asia/Jerusalem", "Asia/Amman", "Asia/Baghdad", "Europe/Kaliningrad", "Asia/Riyadh",
    "Africa/Nairobi", "Asia/Tehran", "Asia/Dubai", "Asia/Baku", "Europe/Moscow", "Indian/Mauritius", "Asia/Tbilisi", "Asia/Yerevan",
    "Asia/Kabul", "Asia/Karachi", "Asia/Kolkata", "Asia/Colombo", "Asia/Kathmandu", "Asia/Dhaka", "Asia/Yekaterinburg", "Asia/Bangkok",
    "Asia/Novosibirsk", "Asia/Shanghai", "Asia/Krasnoyarsk", "Asia/Singapore", "Australia/Perth", "Asia/Taipei", "Asia/Ulaanbaatar",
    "Asia/Irkutsk", "Asia/Tokyo", "Asia/Seoul", "Australia/Adelaide", "Australia/Darwin", "Australia/Brisbane", "Australia/Sydney",
    "Pacific/Port_Moresby", "Australia/Hobart", "Asia/Yakutsk", "Pacific/Guadalcanal", "Asia/Vladivostok", "Pacific/Auckland",
    "Etc/GMT-12", "Pacific/Fiji", "Asia/Magadan", "Pacific/Tongatapu", "Pacific/Apia", "Pacific/Kiritimati",
];

fn listed(zone: Tz, from: NaiveDateTime) -> Option<&'static str> {
    if let Some(z) = zone.name().and_then(|n| ZONES.iter().find(|z| **z == n)) {
        return Some(z);
    }
    let offset = |z: &Tz, week: i64| z.offset_from_utc_datetime(&(from + TimeDelta::weeks(week))).fix();
    let like = |z: &&&str| Tz::from_str(z).is_ok_and(|z| (0..156).all(|w| offset(&z, w) == offset(&zone, w)));
    ZONES.iter().find(like).copied()
}

const WEEK: [Weekday; 7] = [Weekday::Sun, Weekday::Mon, Weekday::Tue, Weekday::Wed, Weekday::Thu, Weekday::Fri, Weekday::Sat];
const NAMES: [&str; 7] = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];

fn nr(w: &W) -> usize {
    match w {
        W::Sunday => 0,
        W::Monday => 1,
        W::Tuesday => 2,
        W::Wednesday => 3,
        W::Thursday => 4,
        W::Friday => 5,
        W::Saturday => 6,
    }
}

/// Whether `day` is the nth of its month (from the end when negative) that
/// falls on one of `days`.
fn is_nth(day: NaiveDate, days: &BTreeSet<usize>, n: i32) -> bool {
    let first = day.with_day(1).expect("every month has one");
    let mut hits: Vec<_> = first.iter_days().take_while(|d| d.month() == day.month()).filter(|d| days.contains(&weekday(*d))).collect();
    if n < 0 {
        hits.reverse();
    }
    hits.get(n.unsigned_abs() as usize - 1) == Some(&day)
}

fn weekday(d: NaiveDate) -> usize {
    WEEK.iter().position(|w| *w == d.weekday()).expect("one of seven")
}

fn repeat(r: &ICalendarRecurrenceRule, start: &Moment, zone: Option<Tz>) -> Option<Repeat> {
    let odd = !r.bysecond.is_empty() || !r.byminute.is_empty() || !r.byhour.is_empty() || !r.byyearday.is_empty() || !r.byweekno.is_empty();
    if odd || r.rscale.is_some() || r.skip.is_some() || r.bymonth.iter().any(|m| m.is_leap()) {
        return None;
    }
    let (day, time) = match start {
        Moment::Day(d) => (*d, None),
        Moment::Utc(t) | Moment::Zoned(t, _) | Moment::Floating(t) => (t.date(), Some(t.time())),
    };
    let until = match &r.until {
        None => None,
        Some(u) => {
            let last = NaiveDate::from_ymd_opt(u.year?.into(), u.month?.into(), u.day?.into())?;
            match (u.hour, time) {
                (Some(h), Some(time)) => {
                    let u_utc = u.to_date_time().is_some_and(|d| d.offset.is_some());
                    let t = last.and_hms_opt(h.into(), u.minute.unwrap_or(0).into(), u.second.unwrap_or(0).min(59).into())?;
                    let t = match zone {
                        Some(z) if u_utc => z.from_utc_datetime(&t).naive_local(),
                        _ => t,
                    };
                    // Ends before that day's event.
                    Some(if t.time() < time { t.date().pred_opt()? } else { t.date() })
                }
                _ => Some(last),
            }
        }
    };
    if until.is_some_and(|u| u < day) {
        return None;
    }
    let interval = r.interval.unwrap_or(1).max(1);
    let mut out = Repeat { interval, count: r.count.filter(|_| until.is_none()), until, ..Default::default() };
    let plain = r.byday.iter().all(|d: &ICalendarDay| d.ordwk.is_none());
    let days: BTreeSet<usize> = r.byday.iter().map(|d| nr(&d.weekday)).collect();
    let names = |d: &BTreeSet<usize>| d.iter().map(|d| NAMES[*d]).collect::<Vec<_>>();
    let weekly = |mut out: Repeat, days: BTreeSet<usize>| {
        // Microsoft would begin on another day than the event does.
        days.contains(&weekday(day)).then(|| {
            out.kind = "weekly";
            out.days = names(&days);
            out.week_start = Some(NAMES[r.wkst.as_ref().map_or(1, nr)]);
            out
        })
    };
    let bare = r.bymonthday.is_empty() && r.bysetpos.is_empty();
    match r.freq {
        ICalendarFrequency::Daily if bare && r.bymonth.is_empty() => match days.is_empty() {
            true => {
                out.kind = "daily";
                Some(out)
            }
            false if plain && interval == 1 => weekly(out, days),
            false => None,
        },
        ICalendarFrequency::Weekly if bare && r.bymonth.is_empty() && plain => {
            weekly(out, if days.is_empty() { BTreeSet::from([weekday(day)]) } else { days })
        }
        ICalendarFrequency::Monthly | ICalendarFrequency::Yearly => {
            let yearly = r.freq == ICalendarFrequency::Yearly;
            match (yearly, &r.bymonth[..]) {
                (false, []) => {}
                (true, [m]) if u32::from(m.month()) == day.month() => out.month = Some(day.month()),
                // "The first Monday" is the year's then.
                (true, []) if r.byday.is_empty() && r.bymonthday.is_empty() => out.month = Some(day.month()),
                _ => return None,
            }
            let on: Option<i32> = match (&r.byday[..], &r.bymonthday[..], &r.bysetpos[..]) {
                ([], [], []) => None,
                ([], [d], []) if *d > 0 && *d as u32 == day.day() => None,
                ([], [-1], []) => Some(-1),
                ([one], [], []) if one.ordwk.is_some() => one.ordwk.map(i32::from),
                (_, [], []) if plain && !yearly && interval == 1 => return weekly(out, days),
                (_, [], [n]) if plain && !days.is_empty() => Some(*n),
                _ => return None,
            };
            let Some(n) = on else {
                // Where a month is too short, Microsoft takes its last day
                // and calendar files mean none.
                let safe = day.day() <= 28 || (yearly && (day.month(), day.day()) != (2, 29));
                out.kind = if yearly { "absoluteYearly" } else { "absoluteMonthly" };
                out.day_of_month = Some(day.day());
                return safe.then_some(out);
            };
            let days = if days.is_empty() { (0..7).collect() } else { days };
            out.index = Some(match n {
                1 => "first",
                2 => "second",
                3 => "third",
                4 => "fourth",
                -1 => "last",
                _ => return None,
            });
            out.kind = if yearly { "relativeYearly" } else { "relativeMonthly" };
            out.days = names(&days);
            is_nth(day, &days, n).then_some(out)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(lines: &str) -> String {
        let events: String = lines.split("---\n").map(|e| format!("BEGIN:VEVENT\nUID:u\nSUMMARY:Choir\n{e}END:VEVENT\n")).collect();
        format!("BEGIN:VCALENDAR\nVERSION:2.0\n{events}END:VCALENDAR\n").replace('\n', "\r\n")
    }

    fn events(lines: &str) -> Option<Vec<PlainEvent>> {
        plain_events(&file(lines), "u", Some("me@x.example"))
    }

    fn at(s: &str) -> NaiveDateTime {
        s.parse().unwrap()
    }

    fn day(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    #[test]
    fn single_events() {
        let e = &events("DTSTART;TZID=Europe/Rome:20260701T090000\nDTEND;TZID=Europe/Rome:20260701T100000\nLOCATION:Hall\nDESCRIPTION:a\\nb\nTRANSP:TRANSPARENT\nCLASS:PRIVATE\n").unwrap()[0];
        assert_eq!((&e.start, &e.end), (&Moment::Utc(at("2026-07-01T07:00:00")), &Moment::Utc(at("2026-07-01T08:00:00"))));
        assert_eq!((e.title.as_str(), e.location.as_deref(), e.description.as_deref()), ("Choir", Some("Hall"), Some("a\nb")));
        assert!(e.free && e.private && !e.tentative);
        let e = &events("DTSTART;VALUE=DATE:20260701\nATTENDEE;PARTSTAT=TENTATIVE:mailto:Me@x.example\n").unwrap()[0];
        assert_eq!((&e.start, &e.end, e.tentative), (&Moment::Day(day("2026-07-01")), &Moment::Day(day("2026-07-02")), true));
        let e = &events("DTSTART:20260701T090000\nDURATION:PT90M\n").unwrap()[0];
        assert_eq!(e.end, Moment::Floating(at("2026-07-01T10:30:00")));
        assert_eq!(events("DTSTART:20260701T090000Z\nSTATUS:CANCELLED\n"), Some(vec![]));
        // Two dates of a series the user is not part of.
        assert_eq!(events("RECURRENCE-ID:20260701T090000Z\nDTSTART:20260701T090000Z\n---\nRECURRENCE-ID:20260702T090000Z\nDTSTART:20260702T100000Z\n").unwrap().len(), 2);
    }

    #[test]
    fn series_keep_their_clocks() {
        let e = &events("DTSTART;TZID=Europe/Rome:20260701T090000\nDTEND;TZID=Europe/Rome:20260701T100000\nRRULE:FREQ=WEEKLY;BYDAY=WE,FR;UNTIL=20261230T075959Z\nEXDATE;TZID=Europe/Rome:20261028T090000\n---\nRECURRENCE-ID;TZID=Europe/Rome:20260703T090000\nDTSTART;TZID=Europe/Rome:20260703T110000\n").unwrap()[0];
        assert_eq!(e.start, Moment::Zoned(at("2026-07-01T09:00:00"), "Europe/Berlin"));
        let r = e.repeat.as_ref().unwrap();
        assert_eq!((r.kind, &r.days[..], r.week_start, r.count), ("weekly", &["wednesday", "friday"][..], Some("monday"), None));
        assert_eq!(r.until, Some(day("2026-12-29")), "a second before that day's");
        assert_eq!(e.skipped, [Moment::Utc(at("2026-10-28T08:00:00"))]);
        assert_eq!(e.changed[0].0, Moment::Utc(at("2026-07-03T07:00:00")));
        assert_eq!(e.changed[0].1.start, Moment::Utc(at("2026-07-03T09:00:00")));
        let z = |tz: &str| events(&format!("DTSTART;TZID={tz}:20260701T090000\nRRULE:FREQ=DAILY\n")).map(|e| e[0].start.clone());
        assert_eq!(z("America/New_York"), Some(Moment::Zoned(at("2026-07-01T09:00:00"), "America/New_York")));
        assert_eq!(z("W. Europe Standard Time"), Some(Moment::Zoned(at("2026-07-01T09:00:00"), "Europe/Berlin")));
        assert_eq!(z("Australia/Lord_Howe"), None, "no zone has these clocks");
    }

    #[test]
    fn rules() {
        let rule = |start: &str, r: &str| {
            let e = events(&format!("DTSTART;VALUE=DATE:{start}\nRRULE:{r}\n"))?.remove(0).repeat?;
            let on = e.day_of_month.map(|d| d.to_string()).or(e.index.map(Into::into)).unwrap_or_default();
            Some(format!("{} {} {} {} {}", e.kind, e.interval, on, e.month.unwrap_or(0), e.days.len()))
        };
        for (start, r, want) in [
            ("20260701", "FREQ=DAILY;INTERVAL=3", "daily 3  0 0"),
            ("20260701", "FREQ=DAILY;BYDAY=MO,TU,WE,TH,FR", "weekly 1  0 5"),
            ("20260701", "FREQ=WEEKLY;INTERVAL=2", "weekly 2  0 1"),
            ("20260701", "FREQ=MONTHLY", "absoluteMonthly 1 1 0 0"),
            ("20260701", "FREQ=MONTHLY;BYMONTHDAY=1", "absoluteMonthly 1 1 0 0"),
            ("20260731", "FREQ=MONTHLY;BYMONTHDAY=-1", "relativeMonthly 1 last 0 7"),
            ("20260708", "FREQ=MONTHLY;BYDAY=2WE", "relativeMonthly 1 second 0 1"),
            ("20260731", "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1", "relativeMonthly 1 last 0 5"),
            ("20260701", "FREQ=YEARLY", "absoluteYearly 1 1 7 0"),
            ("20261126", "FREQ=YEARLY;BYMONTH=11;BYDAY=4TH", "relativeYearly 1 fourth 11 1"),
        ] {
            assert_eq!(rule(start, r).as_deref(), Some(want), "{r}");
        }
        for (start, r) in [
            ("20260731", "FREQ=MONTHLY"),
            ("20280229", "FREQ=YEARLY"),
            ("20260701", "FREQ=MONTHLY;BYDAY=5WE"),
            ("20260701", "FREQ=MONTHLY;BYMONTHDAY=1,15"),
            ("20260702", "FREQ=WEEKLY;BYDAY=WE"),
            ("20260702", "FREQ=MONTHLY;BYDAY=1WE"),
            ("20260701", "FREQ=YEARLY;BYDAY=1WE"),
            ("20260701", "FREQ=WEEKLY;BYMONTH=7"),
            ("20260701", "FREQ=HOURLY"),
        ] {
            assert_eq!(rule(start, r), None, "{r}");
        }
        let e = events("DTSTART;VALUE=DATE:20260701\nRRULE:FREQ=DAILY;COUNT=5\n").unwrap();
        assert_eq!(e[0].repeat.as_ref().unwrap().count, Some(5));
        assert_eq!(events("DTSTART:20260701T090000Z\nRDATE:20260705T090000Z\n"), None);
    }
}
