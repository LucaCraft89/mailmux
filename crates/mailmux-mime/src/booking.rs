//! Tickets and reservations that senders describe in the HTML of a message
//! with schema.org markup, as JSON-LD or microdata.

use calcard::common::PartialDateTime;
use calcard::icalendar::{
    ICalendar, ICalendarComponent, ICalendarComponentType, ICalendarParameter, ICalendarProperty as P, ICalendarStatus, ICalendarValue,
    ICalendarValueType,
};
use chrono::{DateTime, Datelike, Days, FixedOffset, NaiveDate, NaiveDateTime, SecondsFormat, Timelike, Utc};
use scraper::{ElementRef, Html, Selector};
use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// Largest HTML looked at.
const MAX_HTML: usize = 4 << 20;
const MAX_BOOKINGS: usize = 20;
/// Deepest nesting followed, in the markup and in the HTML.
const MAX_DEPTH: usize = 12;
const MAX_HTML_DEPTH: usize = 400;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Booking {
    /// `flight`, `train`, `bus`, `lodging`, `restaurant`, `car` or `event`.
    pub kind: &'static str,
    pub title: String,
    /// A date when `all_day`, else a time: with an offset, or without one
    /// when the sender gave none.
    pub start: String,
    /// Like `start`; the last day, included, when `all_day`.
    pub end: Option<String>,
    pub all_day: bool,
    pub location: Option<String>,
    /// The confirmation number.
    pub reference: Option<String>,
    pub cancelled: bool,
    #[serde(skip)]
    when: (When, Option<When>),
}

/// The bookings in a message's HTML, in its order. Never panics.
pub fn bookings(html: &str) -> Vec<Booking> {
    if html.len() > MAX_HTML || !html.contains("schema.org") || crate::html_depth(html) > crate::MAX_HTML_NESTING {
        return Vec::new();
    }
    std::panic::catch_unwind(|| {
        let doc = Html::parse_document(html);
        let mut out = Vec::new();
        let json = Selector::parse(r#"script[type="application/ld+json" i]"#).expect("a valid selector");
        for s in doc.select(&json) {
            if let Ok(v) = serde_json::from_str(s.text().collect::<String>().trim()) {
                collect(&v, 0, &mut out);
            }
        }
        let items = Selector::parse("[itemscope][itemtype]:not([itemprop])").expect("a valid selector");
        for e in doc.select(&items).take(100) {
            collect(&item(e, 0), 0, &mut out);
        }
        out
    })
    .unwrap_or_default()
}

/// A microdata item as the JSON-LD it stands for.
fn item(e: ElementRef, depth: usize) -> Value {
    let mut m = Map::new();
    m.insert("@type".into(), e.attr("itemtype").unwrap_or_default().into());
    if depth < MAX_DEPTH {
        properties(e, depth, 0, &mut m);
    }
    Value::Object(m)
}

fn properties(e: ElementRef, depth: usize, down: usize, m: &mut Map<String, Value>) {
    if down > MAX_HTML_DEPTH {
        return;
    }
    for c in e.children().filter_map(ElementRef::wrap) {
        let scope = c.attr("itemscope").is_some();
        if let Some(names) = c.attr("itemprop") {
            let v = if scope { item(c, depth + 1) } else { plain(c) };
            // Copies for further names could add up without end.
            let n = names.split_whitespace().next().unwrap_or_default();
            match m.get_mut(n) {
                Some(Value::Array(a)) => a.push(v),
                Some(one) => *one = Value::Array(vec![one.take(), v]),
                None => {
                    m.insert(n.into(), v);
                }
            }
        }
        if !scope {
            properties(c, depth, down + 1, m);
        }
    }
}

fn plain(e: ElementRef) -> Value {
    let attr = match e.value().name() {
        "a" | "link" => e.attr("href"),
        "time" => e.attr("datetime"),
        _ => None,
    };
    match e.attr("content").or(attr) {
        Some(v) => v.into(),
        None => e.descendants().take(500).filter_map(|n| n.value().as_text().map(|t| &**t)).collect::<String>().into(),
    }
}

fn collect(v: &Value, depth: usize, out: &mut Vec<Booking>) {
    if depth > MAX_DEPTH || out.len() >= MAX_BOOKINGS {
        return;
    }
    match v {
        Value::Array(a) => a.iter().for_each(|v| collect(v, depth + 1, out)),
        Value::Object(m) => {
            // One ticket each for several people is one event.
            if let Some(b) = booking(v).filter(|b| !out.iter().any(|o| o.uid() == b.uid())) {
                out.push(b);
            }
            for k in ["@graph", "subReservation"] {
                if let Some(v) = m.get(k) {
                    collect(v, depth + 1, out);
                }
            }
        }
        _ => {}
    }
}

/// The first value of a property: any may be a list.
fn get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v.get(key)? {
        Value::Array(a) => a.first(),
        v => Some(v),
    }
}

fn clean(s: &str) -> Option<String> {
    let words: Vec<&str> = s.split_whitespace().collect();
    let s: String = words.join(" ").chars().filter(|c| !c.is_control()).take(300).collect();
    (!s.is_empty()).then_some(s)
}

fn text(v: &Value, key: &str) -> Option<String> {
    match get(v, key)? {
        Value::String(s) => clean(s),
        Value::Number(n) => Some(n.to_string()),
        v @ Value::Object(_) => clean(get(v, "@value").or_else(|| get(v, "name"))?.as_str()?),
        _ => None,
    }
}

/// The last part of the type's address.
fn kind(v: &Value) -> &str {
    let t = get(v, "@type").and_then(Value::as_str).unwrap_or_default().trim();
    t.rsplit(['/', '#', ':']).next().unwrap_or_default()
}

/// "Name, street, town", without repeats.
fn place(v: Option<&Value>) -> Option<String> {
    let v = v?;
    if let Value::String(s) = v {
        return clean(s);
    }
    let mut parts: Vec<String> = text(v, "name").into_iter().collect();
    match get(v, "address") {
        Some(Value::String(s)) => parts.extend(clean(s)),
        Some(a) => {
            for k in ["streetAddress", "postalCode", "addressLocality", "addressRegion", "addressCountry"] {
                parts.extend(text(a, k));
            }
        }
        None => {}
    }
    parts.dedup();
    clean(&parts.join(", "))
}

fn booking(v: &Value) -> Option<Booking> {
    let of = get(v, "reservationFor").unwrap_or(&Value::Null);
    let time = |v: &Value, keys: &[&str]| keys.iter().find_map(|k| When::parse(&text(v, k)?));
    // "Rome → Milan", with what each place is called for short.
    let route = |from: &[&str], to: &[&str]| {
        let name = |keys: &[&str]| {
            let p = keys.iter().find_map(|k| get(of, k))?;
            text(p, "iataCode").or_else(|| text(p, "name")).or_else(|| clean(p.as_str()?))
        };
        match (name(from), name(to)) {
            (Some(a), Some(b)) => Some(format!("{a} → {b}")),
            (a, b) => a.or(b),
        }
    };
    let join = |a: Option<String>, b: Option<String>| clean(&[a, b].into_iter().flatten().collect::<Vec<_>>().join(" "));
    let travel = (time(of, &["departureTime"]), time(of, &["arrivalTime"]));
    let (kind, title, (start, end), location) = match kind(v) {
        "FlightReservation" => {
            let airline = get(of, "airline").or_else(|| get(of, "provider")).and_then(|a| text(a, "iataCode"));
            let number = text(of, "flightNumber");
            let code = match (airline, number) {
                (Some(a), Some(n)) if !n.starts_with(&a) => Some(format!("{a} {n}")),
                (_, n) => n,
            };
            ("flight", join(code, route(&["departureAirport"], &["arrivalAirport"])), travel, place(get(of, "departureAirport")))
        }
        "TrainReservation" => {
            let number = text(of, "trainNumber").or_else(|| text(of, "trainName"));
            ("train", join(number, route(&["departureStation"], &["arrivalStation"])), travel, place(get(of, "departureStation")))
        }
        "BusReservation" => {
            let (from, to) = (["departureBusStop", "departureStation"], ["arrivalBusStop", "arrivalStation"]);
            let number = text(of, "busNumber").or_else(|| text(of, "busName"));
            ("bus", join(number, route(&from, &to)), travel, place(from.iter().find_map(|k| get(of, k))))
        }
        "LodgingReservation" => {
            let day = |keys: &[&str]| time(v, keys).map(|w| When::Day(w.day()));
            let times = (day(&["checkinTime", "checkinDate"]), day(&["checkoutTime", "checkoutDate"]));
            ("lodging", text(of, "name"), times, place(Some(of)))
        }
        "FoodEstablishmentReservation" => {
            ("restaurant", text(of, "name"), (time(v, &["startTime"]), time(v, &["endTime"])), place(Some(of)))
        }
        "RentalCarReservation" => {
            let company = get(v, "provider").or_else(|| get(of, "rentalCompany")).and_then(|p| text(p, "name"));
            let times = (time(v, &["pickupTime"]), time(v, &["dropoffTime"]));
            ("car", join(company, text(of, "name")), times, place(get(v, "pickupLocation")))
        }
        "EventReservation" => {
            ("event", text(of, "name"), (time(of, &["startDate"]), time(of, &["endDate"])), place(get(of, "location")))
        }
        k if k.ends_with("Event") && k != "PublicationEvent" => {
            ("event", text(v, "name"), (time(v, &["startDate"]), time(v, &["endDate"])), place(get(v, "location")))
        }
        _ => return None,
    };
    let start = start?;
    // Only an end of the same sort, and after the start, makes sense.
    let end = end.filter(|e| start.before(e));
    let status = text(v, "reservationStatus").or_else(|| text(v, "eventStatus")).unwrap_or_default();
    Some(Booking {
        kind,
        title: title?,
        start: start.to_string(),
        end: end.as_ref().map(When::to_string),
        all_day: matches!(start, When::Day(_)),
        location,
        reference: text(v, "reservationNumber").or_else(|| text(v, "reservationId")),
        cancelled: status.ends_with("Cancelled"),
        when: (start, end),
    })
}

/// An event the user filled in, as a calendar file. `start` and `end` are
/// both dates (the last day included) or both RFC 3339 times; None when
/// they are not, or are the wrong way round. Of two files with the same
/// `uid` the one with the later `now` wins.
pub fn event_file(uid: &str, title: &str, start: &str, end: Option<&str>, location: Option<&str>, now: DateTime<Utc>) -> Option<String> {
    let time = |s| match When::parse(s)? {
        When::At(t) => Some(When::At(t.with_timezone(&Utc).fixed_offset())),
        w @ When::Day(_) => Some(w),
        When::Local(_) => None,
    };
    let start = time(start)?;
    let end = match end {
        Some(e) => Some(time(e).filter(|e| start.before(e) || (*e == start && matches!(e, When::Day(_))))?),
        None => None,
    };
    let b = Booking {
        kind: "event",
        title: clean(title)?,
        start: start.to_string(),
        end: end.as_ref().map(When::to_string),
        all_day: matches!(start, When::Day(_)),
        location: location.and_then(clean),
        reference: None,
        cancelled: false,
        when: (start, end),
    };
    Some(b.file(uid, now))
}

impl Booking {
    /// Stays the same when the sender writes again about the same thing,
    /// unless its day changes.
    fn uid(&self) -> String {
        let day = match (&self.reference, self.kind) {
            (Some(_), "lodging") => String::new(),
            _ => self.when.0.day().to_string(),
        };
        let key = [self.kind, self.reference.as_deref().unwrap_or_default(), &self.title, &day].join("\n");
        let hash: String = Sha256::digest(key.as_bytes())[..16].iter().map(|b| format!("{b:02x}")).collect();
        format!("{hash}@booking.mailmux")
    }

    /// The booking as a calendar file. `sent`, the time of the message,
    /// decides which of two messages about it is the later one.
    pub fn ics(&self, sent: DateTime<Utc>) -> String {
        self.file(&self.uid(), sent)
    }

    fn file(&self, uid: &str, sent: DateTime<Utc>) -> String {
        let mut root = ICalendarComponent::new(ICalendarComponentType::VCalendar);
        root.add_property(P::Version, ICalendarValue::Text("2.0".into()));
        root.add_property(P::Prodid, ICalendarValue::Text("-//Mailmux//EN".into()));
        root.component_ids.push(1);
        let mut ev = ICalendarComponent::new(ICalendarComponentType::VEvent);
        ev.add_uid(uid);
        ev.add_dtstamp(PartialDateTime::from_utc_timestamp(sent.timestamp()));
        ev.add_sequence((sent.timestamp() / 60).clamp(0, i32::MAX.into()));
        ev.add_property(P::Summary, ICalendarValue::Text(self.title.clone()));
        let mut time = |p: P, w: PartialDateTime| {
            let date = w.hour.is_none().then(|| ICalendarParameter::value(ICalendarValueType::Date));
            ev.add_property_with_params(p, date, ICalendarValue::PartialDateTime(Box::new(w)));
        };
        time(P::Dtstart, self.when.0.partial());
        match (&self.when.1, &self.when.0) {
            // Whole days end on the day after the last.
            (Some(When::Day(d)), _) | (None, When::Day(d)) => {
                time(P::Dtend, When::Day(d.checked_add_days(Days::new(1)).unwrap_or(*d)).partial());
            }
            (Some(end), _) => time(P::Dtend, end.partial()),
            (None, _) => {}
        }
        if let Some(l) = &self.location {
            ev.add_property(P::Location, ICalendarValue::Text(l.clone()));
        }
        if let Some(r) = &self.reference {
            ev.add_property(P::Description, ICalendarValue::Text(r.clone()));
        }
        if self.cancelled {
            ev.add_property(P::Status, ICalendarValue::Status(ICalendarStatus::Cancelled));
        }
        ICalendar { components: vec![root, ev] }.to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum When {
    Day(NaiveDate),
    /// As the clocks show it there; the sender gave no offset.
    Local(NaiveDateTime),
    At(DateTime<FixedOffset>),
}

impl When {
    fn parse(s: &str) -> Option<When> {
        let s = s.trim();
        let at = |f| DateTime::parse_from_str(s, f).ok();
        let local = |f| NaiveDateTime::parse_from_str(s, f).ok();
        let w = DateTime::parse_from_rfc3339(s)
            .ok()
            .or_else(|| ["%Y-%m-%dT%H:%M:%S%.f%#z", "%Y-%m-%dT%H:%M%#z", "%Y-%m-%d %H:%M:%S%#z"].into_iter().find_map(at))
            .map(When::At)
            .or_else(|| ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"].into_iter().find_map(local).map(When::Local))
            .or_else(|| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().map(When::Day))?;
        (1970..=9000).contains(&w.day().year()).then_some(w)
    }

    fn day(&self) -> NaiveDate {
        match self {
            When::Day(d) => *d,
            When::Local(t) => t.date(),
            When::At(t) => t.date_naive(),
        }
    }

    fn before(&self, other: &When) -> bool {
        match (self, other) {
            (When::Day(a), When::Day(b)) => a < b,
            (When::Local(a), When::Local(b)) => a < b,
            (When::At(a), When::At(b)) => a < b,
            _ => false,
        }
    }

    fn partial(&self) -> PartialDateTime {
        let t = match self {
            When::At(t) => return PartialDateTime::from_utc_timestamp(t.timestamp()),
            When::Day(_) => None,
            When::Local(t) => Some(t.time()),
        };
        let d = self.day();
        PartialDateTime {
            year: Some(d.year() as u16),
            month: Some(d.month() as u8),
            day: Some(d.day() as u8),
            hour: t.map(|t| t.hour() as u8),
            minute: t.map(|t| t.minute() as u8),
            second: t.map(|t| t.second() as u8),
            ..Default::default()
        }
    }
}

impl std::fmt::Display for When {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            When::Day(d) => write!(f, "{}", d.format("%Y-%m-%d")),
            When::Local(t) => write!(f, "{}", t.format("%Y-%m-%dT%H:%M:%S")),
            When::At(t) => f.write_str(&t.to_rfc3339_opts(SecondsFormat::Secs, true)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(j: &str) -> Vec<Booking> {
        bookings(&format!(r#"<p>Hi</p><script type="application/ld+json">{j}</script>"#))
    }

    const FLIGHT: &str = r#"{"@context":"http://schema.org","@type":"FlightReservation","reservationNumber":"RXJ34P","reservationStatus":"http://schema.org/ReservationConfirmed","reservationFor":{"@type":"Flight","flightNumber":"110","airline":{"@type":"Airline","name":"United","iataCode":"UA"},"departureAirport":{"@type":"Airport","name":"San Francisco Airport","iataCode":"SFO"},"departureTime":"2027-03-04T20:15:00-08:00","arrivalAirport":{"name":"JFK","iataCode":"JFK"},"arrivalTime":"2027-03-05T06:30:00-05:00"}}"#;

    #[test]
    fn a_flight() {
        // Two passengers, one flight.
        let b = json(&format!("[{FLIGHT},{}]", FLIGHT.replace("\"@type\":\"Flight\"", "\"@type\":\"Flight\",\"x\":1")));
        assert_eq!(b.len(), 1);
        let b = &b[0];
        assert_eq!((b.kind, b.title.as_str(), b.reference.as_deref()), ("flight", "UA 110 SFO → JFK", Some("RXJ34P")));
        assert_eq!((b.start.as_str(), b.end.as_deref()), ("2027-03-04T20:15:00-08:00", Some("2027-03-05T06:30:00-05:00")));
        assert_eq!((b.location.as_deref(), b.all_day, b.cancelled), (Some("San Francisco Airport"), false, false));
        let ics = b.ics(DateTime::from_timestamp(1_800_000_000, 0).unwrap());
        for l in ["DTSTART:20270305T041500Z", "DTEND:20270305T113000Z", "SEQUENCE:30000000", "SUMMARY:UA 110 SFO → JFK"] {
            assert!(ics.lines().any(|x| x == l), "{l}\n{ics}");
        }
        // Moved by an hour, or called off: the same event.
        let later = json(&FLIGHT.replace("T20:15", "T21:15").replace("ReservationConfirmed", "ReservationCancelled"));
        assert!(later[0].cancelled && later[0].uid() == b.uid());
        assert!(later[0].ics(Utc::now()).contains("STATUS:CANCELLED"));
    }

    #[test]
    fn other_kinds() {
        let b = json(
            r#"{"@context":"https://schema.org","@graph":[
            {"@type":"LodgingReservation","reservationNumber":"H1","checkinTime":"2027-04-11T16:00:00-08:00","checkoutTime":"2027-04-13T11:00:00-08:00","reservationFor":{"@type":"LodgingBusiness","name":"Hotel Roma","address":{"streetAddress":"Via Roma 1","addressLocality":"Roma"}}},
            {"@type":["TrainReservation"],"reservationFor":[{"trainNumber":"FR 9620","departureStation":{"name":"Roma Termini"},"arrivalStation":{"name":"Milano Centrale"},"departureTime":"2027-04-13T12:00","arrivalTime":"2027-04-13T15:10"}]},
            {"@type":"FoodEstablishmentReservation","startTime":"2027-04-12T19:30:00Z","reservationFor":{"name":"Da Marco","address":"Via Po 3"}},
            {"@type":"MusicEvent","name":"Concert","startDate":"2027-05-01","location":{"name":"Arena"}},
            {"@type":"EventReservation","reservationFor":{"name":"No date"}},
            {"@type":"Order","orderNumber":"1"}]}"#,
        );
        let got: Vec<_> = b.iter().map(|b| (b.kind, b.title.as_str(), b.start.as_str(), b.end.as_deref(), b.location.as_deref())).collect();
        assert_eq!(
            got,
            [
                ("lodging", "Hotel Roma", "2027-04-11", Some("2027-04-13"), Some("Hotel Roma, Via Roma 1, Roma")),
                ("train", "FR 9620 Roma Termini → Milano Centrale", "2027-04-13T12:00:00", Some("2027-04-13T15:10:00"), Some("Roma Termini")),
                ("restaurant", "Da Marco", "2027-04-12T19:30:00Z", None, Some("Da Marco, Via Po 3")),
                ("event", "Concert", "2027-05-01", None, Some("Arena")),
            ]
        );
        let ics = |i: usize| b[i].ics(Utc::now());
        assert!(ics(0).contains("DTSTART;VALUE=DATE:20270411") && ics(0).contains("DTEND;VALUE=DATE:20270414"), "{}", ics(0));
        assert!(ics(1).contains("DTSTART:20270413T120000\r\n"), "{}", ics(1));
        assert!(ics(3).contains("DTEND;VALUE=DATE:20270502"));
    }

    #[test]
    fn microdata() {
        let b = bookings(
            r#"<div itemscope itemtype="http://schema.org/EventReservation"><meta itemprop="reservationNumber" content="E9"/>
            <p><div itemprop="reservationFor" itemscope itemtype="http://schema.org/Event"><b itemprop="name">Foo
              Fighters</b><time itemprop="startDate" datetime="2027-03-06T19:30:00+01:00">6 March</time>
            <div itemprop="location" itemscope itemtype="http://schema.org/Place"><span itemprop="name">AT&amp;T Park</span></div></div></p></div>"#,
        );
        assert_eq!(b.len(), 1);
        assert_eq!((b[0].title.as_str(), b[0].start.as_str()), ("Foo Fighters", "2027-03-06T19:30:00+01:00"));
        assert_eq!((b[0].location.as_deref(), b[0].reference.as_deref()), (Some("AT&T Park"), Some("E9")));
    }

    #[test]
    fn rubbish() {
        assert!(json("{not json").is_empty());
        assert!(json(&"[".repeat(5000)).is_empty());
        assert!(json(&FLIGHT.replace("2027-03-04T20:15:00-08:00", "soon")).is_empty());
        let deep = format!("schema.org{}", r#"<div itemscope itemtype="x" itemprop="a">"#.repeat(20_000));
        assert!(bookings(&deep).is_empty());
        // Nothing gets out of its line in the calendar file.
        let evil = json(&FLIGHT.replace("RXJ34P", "A\\r\\nATTENDEE:mailto:x@evil.example"));
        assert!(!evil[0].ics(Utc::now()).lines().any(|l| l.starts_with("ATTENDEE")));
    }

    #[test]
    fn writes_what_the_user_filled_in() {
        let file = |s: &str, e: Option<&str>| event_file("u-1", " Dinner ", s, e, Some("Marco's"), DateTime::UNIX_EPOCH);
        let f = file("2026-12-25T20:00:00+01:00", Some("2026-12-25T21:00:00+01:00")).unwrap();
        assert!(f.contains("UID:u-1") && f.contains("SUMMARY:Dinner") && f.contains("DTSTART:20261225T190000Z") && f.contains("DTEND:20261225T200000Z"), "{f}");
        let f = file("2026-12-25", Some("2026-12-25")).unwrap();
        assert!(f.contains("DTSTART;VALUE=DATE:20261225") && f.contains("DTEND;VALUE=DATE:20261226"), "{f}");
        for (s, e) in [("2026-12-25T20:00:00Z", Some("2026-12-25T19:00:00Z")), ("2026-12-25", Some("2026-12-25T19:00:00Z")), ("2026-12-25T20:00:00", None), ("", None)] {
            assert!(file(s, e).is_none(), "{s} {e:?}");
        }
        assert!(event_file("u", " ", "2026-12-25", None, None, Utc::now()).is_none());
    }
}
