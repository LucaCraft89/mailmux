//! Plans written by hand in a message ("see you at Marco's on Friday at 8",
//! "ci vediamo da Marco venerdì alle 20"), in English and Italian. They are
//! only ever suggested: what the text does not say, or says in a way that can
//! be read twice, stays empty for the user to fill in.

use chrono::{Datelike, Days, NaiveDate, NaiveTime, Weekday};
use serde::Serialize;

use crate::{Category, ParsedMessage};

const MAX_TEXT: usize = 20_000;
const MAX_PLANS: usize = 3;
/// Longer than this is not a casual line.
const MAX_SENTENCE: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Plan {
    /// Where it says so.
    pub text: String,
    /// What for ("Dinner", "Riunione").
    pub title: Option<String>,
    pub date: Option<NaiveDate>,
    /// As the clocks show it, `18:30:00`.
    pub time: Option<NaiveTime>,
    pub end: Option<NaiveTime>,
    pub place: Option<String>,
}

/// The plans in a message from a person. Never panics.
pub fn plans(p: &ParsedMessage) -> Vec<Plan> {
    let bulk = p.list_id.is_some() || p.list_unsubscribe.is_some() || p.auto_submitted.is_some() || p.precedence.is_some();
    if bulk || crate::classify(p) != Category::Primary {
        return Vec::new();
    }
    let Some(sent) = p.sent_day else { return Vec::new() };
    std::panic::catch_unwind(|| find(&p.text_body, sent)).unwrap_or_default()
}

fn find(text: &str, sent: NaiveDate) -> Vec<Plan> {
    let sentences = sentences(own_words(text));
    let mut out: Vec<Plan> = Vec::new();
    let mut i = 0;
    while i < sentences.len() && out.len() < MAX_PLANS {
        let mut s = read(&sentences[i], sent);
        i += 1;
        if !s.meets || s.off {
            continue;
        }
        // "Dinner on Friday? At 8 at Marco's."
        if let Some(next) = sentences.get(i).filter(|_| s.plan.date.is_none() || s.plan.time.is_none()) {
            let n = read(next, sent);
            let fits = !n.off && !n.meets && !(s.said_day && n.said_day) && !(s.plan.time.is_some() && n.plan.time.is_some());
            if fits && (n.said_day || n.plan.time.is_some()) {
                s = read(&format!("{} {next}", s.plan.text), sent);
                i += 1;
            }
        }
        let p = s.plan;
        let again = out.iter().any(|o| o.date == p.date && o.time == p.time);
        // A day by itself says too little.
        let enough = p.time.is_some() || (s.said_day && (p.place.is_some() || p.title.is_some()));
        if enough && !again {
            out.push(p);
        }
    }
    out
}

/// The text above what it answers and above the signature.
fn own_words(text: &str) -> &str {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let l = line.trim();
        let low = l.to_lowercase();
        let quoted = l.starts_with('>')
            || l == "--"
            || l.starts_with("-----")
            || l.starts_with("_____")
            || (low.starts_with("on ") && low.ends_with("wrote:"))
            || (low.starts_with("il ") && low.ends_with("ha scritto:"))
            || ((low.starts_with("from:") || low.starts_with("da:")) && l.contains('@'));
        if quoted || at + line.len() > MAX_TEXT {
            break;
        }
        at += line.len();
    }
    &text[..at]
}

fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut now = String::new();
    let mut end = |s: &mut String| {
        let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
        s.clear();
        if !t.is_empty() && t.chars().count() <= MAX_SENTENCE {
            out.push(t);
        }
    };
    for line in text.lines() {
        for word in line.split_whitespace() {
            now.push_str(word);
            now.push(' ');
            let w = word.trim_end_matches([')', '"', '”', '»']);
            let short = w.ends_with('.') && w.chars().filter(|c| c.is_alphabetic()).count() <= 2 && w.len() <= 4 && !w.starts_with(|c: char| c.is_ascii_digit());
            if w.ends_with(['.', '!', '?', ';']) && !short && !["p.m.", "a.m.", "sig.", "dott.", "prof."].contains(&w.to_lowercase().as_str()) {
                end(&mut now);
            }
        }
        // Mail programs fold long lines; a short one ended on purpose.
        if line.trim().chars().count() < 60 {
            end(&mut now);
        }
    }
    end(&mut now);
    out
}

struct Word {
    raw: String,
    /// Lowercase, without accents.
    low: String,
    /// Punctuation after it.
    stop: bool,
}

fn words(s: &str) -> Vec<Word> {
    let mut out = Vec::new();
    for w in s.replace('’', "'").split_whitespace() {
        // "all'una", "l'appuntamento"; not "Marco's".
        let (a, b) = match w.split_once('\'') {
            Some((a, b)) if b.chars().filter(|c| c.is_alphanumeric()).count() > 1 => (Some(a), b),
            _ => (None, w),
        };
        for (part, last) in a.map(|a| (a, false)).into_iter().chain([(b, true)]) {
            let raw = part.trim_matches(|c: char| !c.is_alphanumeric() && c != '@');
            if raw.is_empty() {
                continue;
            }
            let low = raw.to_lowercase().chars().map(plain).collect();
            let stop = last && part.ends_with([',', '.', ';', ':', '!', '?', ')']);
            out.push(Word { raw: raw.into(), low, stop });
        }
    }
    out
}

fn plain(c: char) -> char {
    match c {
        'à' | 'á' => 'a',
        'è' | 'é' => 'e',
        'ì' | 'í' => 'i',
        'ò' | 'ó' => 'o',
        'ù' | 'ú' => 'u',
        c => c,
    }
}

/// What people meet for, and whether that is a name for the event.
const MEET: &[(&str, bool)] = &[
    ("dinner", true), ("lunch", true), ("breakfast", true), ("brunch", true), ("coffee", true), ("drinks", true), ("party", true),
    ("meeting", true), ("appointment", true), ("call", true), ("interview", true), ("rehearsal", true), ("meet", false), ("see", false),
    ("cena", true), ("pranzo", true), ("colazione", true), ("aperitivo", true), ("festa", true), ("riunione", true), ("incontro", true),
    ("appuntamento", true), ("colloquio", true), ("chiamata", true), ("videochiamata", true), ("visita", true), ("caffe", true),
    ("vediamo", false), ("vederci", false), ("vedersi", false), ("incontriamo", false), ("incontrarci", false), ("troviamo", false),
    ("trovarci", false), ("aspetto", false), ("ceniamo", false), ("pranziamo", false),
];
/// Words that say it was, or will not be.
const OFF: &[&str] = &[
    "yesterday", "ieri", "ago", "fa", "scorso", "scorsa", "cancelled", "canceled", "annullato", "annullata", "annullare", "cancel",
    "can't", "cannot", "won't", "wasn't", "didn't", "was", "were", "era", "stato", "stata",
];
const EVENING: &[&str] = &["dinner", "cena", "tonight", "stasera", "evening", "sera", "aperitivo", "drinks", "party", "festa", "ceniamo", "night"];
const MONTHS: &[(&str, &str)] = &[
    ("january", "gennaio"), ("february", "febbraio"), ("march", "marzo"), ("april", "aprile"), ("may", "maggio"), ("june", "giugno"),
    ("july", "luglio"), ("august", "agosto"), ("september", "settembre"), ("october", "ottobre"), ("november", "novembre"), ("december", "dicembre"),
];
const DAYS: &[(&str, &str, Weekday)] = &[
    ("monday", "lunedi", Weekday::Mon), ("tuesday", "martedi", Weekday::Tue), ("wednesday", "mercoledi", Weekday::Wed),
    ("thursday", "giovedi", Weekday::Thu), ("friday", "venerdi", Weekday::Fri), ("saturday", "sabato", Weekday::Sat),
    ("sunday", "domenica", Weekday::Sun),
];

fn month(w: &str) -> Option<u32> {
    let short = |m: &str| w.len() == 3 && m.starts_with(w);
    let i = MONTHS.iter().position(|(en, it)| w == *en || w == *it || short(en) || short(it))?;
    Some(i as u32 + 1)
}

fn weekday(w: &str) -> Option<Weekday> {
    DAYS.iter().find(|(en, it, _)| w == *en || w == *it).map(|d| d.2)
}

struct Read {
    plan: Plan,
    meets: bool,
    off: bool,
    /// A day is named, even when which one is not clear.
    said_day: bool,
}

fn read(s: &str, sent: NaiveDate) -> Read {
    let w = words(s);
    let has = |list: &[&str]| w.iter().any(|x| list.contains(&x.low.as_str()));
    let title = w.iter().find(|x| MEET.iter().any(|(m, name)| *name && x.low == *m)).map(|x| {
        let mut c = x.raw.chars();
        c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
    });
    let meets = title.is_some() || w.iter().any(|x| MEET.iter().any(|(m, _)| x.low == *m));
    let (time, end) = times(&w, has(EVENING));
    let day = day(&w, sent);
    let not = w.windows(2).any(|p| p[0].low == "non" && ["ci", "posso", "possiamo", "riesco"].contains(&p[1].low.as_str()));
    Read {
        plan: Plan { text: s.to_string(), title, date: day.flatten().filter(|d| *d >= sent), time, end, place: place(&w) },
        meets,
        off: not || has(OFF) || day.flatten().is_some_and(|d| d < sent),
        said_day: day.is_some(),
    }
}

/// The day; `Some(None)` when one is named but could be more than one.
fn day(w: &[Word], sent: NaiveDate) -> Option<Option<NaiveDate>> {
    let after = |n| sent.checked_add_days(Days::new(n));
    // Without a year, the next one there is.
    let next = |m: u32, d: u32| {
        let year = |y| NaiveDate::from_ymd_opt(y, m, d);
        year(sent.year()).filter(|x| *x >= sent).or_else(|| year(sent.year() + 1))
    };
    let year = |x: Option<&Word>| x.and_then(|x| x.low.parse::<i32>().ok()).filter(|y| (2000..2100).contains(y));
    let number = |x: &Word| {
        let digits = x.low.trim_end_matches(['s', 't', 'n', 'd', 'r', 'h', '°', 'º']);
        digits.parse::<u32>().ok().filter(|d| (1..=31).contains(d) && digits.len() <= 2)
    };
    for (i, x) in w.iter().enumerate() {
        if let Some(d) = date(&x.low) {
            return Some(match d {
                (Some(y), m, d) => NaiveDate::from_ymd_opt(y, m, d),
                (None, m, d) => next(m, d),
            });
        }
        // "24 December 2026", "December 24th, 2026", "1° gennaio".
        if let Some(m) = month(&x.low) {
            let before = i.checked_sub(1).and_then(|j| number(&w[j])).map(|d| (d, year(w.get(i + 1))));
            let of = i.checked_sub(2).filter(|j| w[j + 1].low == "of").and_then(|j| number(&w[j])).map(|d| (d, year(w.get(i + 1))));
            let behind = || w.get(i + 1).and_then(number).map(|d| (d, year(w.get(i + 2))));
            if let Some((d, y)) = before.or(of).or_else(behind) {
                return Some(match y {
                    Some(y) => NaiveDate::from_ymd_opt(y, m, d),
                    None => next(m, d),
                });
            }
        }
    }
    for (i, x) in w.iter().enumerate() {
        let near = |j: Option<usize>, list: &[&str]| j.and_then(|j| w.get(j)).is_some_and(|n| list.contains(&n.low.as_str()));
        match x.low.as_str() {
            "today" | "tonight" | "oggi" | "stasera" | "stamattina" | "stamani" => return Some(Some(sent)),
            "tomorrow" | "domani" | "domattina" => {
                let later = x.low == "tomorrow" && near(i.checked_sub(1), &["after"]);
                return Some(after(if later { 2 } else { 1 }));
            }
            "dopodomani" => return Some(after(2)),
            _ => {}
        }
        let Some(d) = weekday(&x.low) else { continue };
        let ahead = (d.num_days_from_monday() + 7 - sent.weekday().num_days_from_monday()) % 7;
        // "Friday the 25th" pins it down.
        let dated = w.get(i + 1).filter(|n| n.low != "the").or_else(|| w.get(i + 2)).filter(|_| !x.stop).and_then(number);
        let clock = w.get(i + 1).is_some_and(|n| n.low.ends_with("pm") || n.low.ends_with("am"));
        if let Some(n) = dated.filter(|_| !clock) {
            let hit = (0..=60).filter_map(after).find(|x| x.day() == n && x.weekday() == d);
            return Some(hit);
        }
        // Today is that day, or people disagree on which "next" is.
        let unclear = ahead == 0 || near(i.checked_sub(1), &["next"]) || (0..w.len()).any(|j| w[j].low == "week" || w[j].low == "settimana");
        return Some(if unclear { None } else { after(ahead.into()) });
    }
    None
}

/// `24/12`, `24/12/2026`, `24.12.2026`, `2026-12-24`: day first, unless that
/// cannot be.
fn date(w: &str) -> Option<(Option<i32>, u32, u32)> {
    let sep = w.chars().find(|c| ['/', '-', '.'].contains(c))?;
    let n: Vec<u32> = w.split(sep).map(|p| p.parse().ok().filter(|_| p.len() <= 4)).collect::<Option<_>>()?;
    let (y, a, b) = match n[..] {
        [y, m, d] if y >= 2000 => return Some((Some(y as i32), m, d)),
        [a, b, y] => (Some(if y < 100 { y + 2000 } else { y } as i32), a, b),
        // "20.30" is a time and "3-4" a range.
        [a, b] if sep == '/' => (None, a, b),
        _ => return None,
    };
    let (d, m) = if b > 12 { (b, a) } else { (a, b) };
    ((1..=31).contains(&d) && (1..=12).contains(&m)).then_some((y, m, d))
}

/// Start and end.
fn times(w: &[Word], evening: bool) -> (Option<NaiveTime>, Option<NaiveTime>) {
    let mut start: Option<(NaiveTime, bool)> = None;
    for (i, x) in w.iter().enumerate() {
        let before = i.checked_sub(1).map(|j| w[j].low.as_str()).unwrap_or_default();
        let cue = ["at", "alle", "all", "ore", "h", "from", "dalle", "dall", "verso", "around", "until", "to", "till"].contains(&before);
        // "15-17", "18:00–19:30".
        if let Some((a, b)) = x.low.split_once(['-', '–']) {
            let (a, b) = (clock(a, None, cue, evening), clock(b, w.get(i + 1), cue, evening));
            if let (Some((a, _)), Some((b, _))) = (a, b) {
                if a < b {
                    return (Some(a), Some(b));
                }
            }
            continue;
        }
        let Some((t, sure)) = clock(&x.low, w.get(i + 1), cue, evening) else { continue };
        match start {
            None => start = Some((t, sure)),
            Some((s, said)) => {
                let range = ["to", "until", "till", "alle", "all", "and", "e"].contains(&before);
                if !range {
                    continue;
                }
                // "from 3 to 5pm": the second says which half of the day.
                let s2 = s + chrono::TimeDelta::hours(12);
                let s = if !said && sure && s < t && s2 < t && s2 > s { s2 } else { s };
                return (Some(s), (t > s).then_some(t));
            }
        }
    }
    (start.map(|s| s.0), None)
}

/// A time of day, and whether its half of the day was written.
fn clock(w: &str, next: Option<&Word>, cue: bool, evening: bool) -> Option<(NaiveTime, bool)> {
    match w {
        "noon" | "mezzogiorno" => return NaiveTime::from_hms_opt(12, 0, 0).map(|t| (t, true)),
        "una" if cue => return NaiveTime::from_hms_opt(13, 0, 0).map(|t| (t, false)),
        _ => {}
    }
    let (digits, mut half) = match w.strip_suffix("pm").or(w.strip_suffix("p.m")) {
        Some(d) => (d, Some(true)),
        None => match w.strip_suffix("am").or(w.strip_suffix("a.m")) {
            Some(d) => (d, Some(false)),
            None => (w, None),
        },
    };
    let after = next.map(|n| n.low.as_str()).unwrap_or_default();
    if half.is_none() {
        half = match after {
            "pm" | "p.m" => Some(true),
            "am" | "a.m" => Some(false),
            _ => None,
        };
    }
    let (h, m) = match digits.split_once([':', '.', 'h']) {
        Some((h, m)) if m.len() == 2 => (h, m.parse::<u32>().ok()?),
        Some(_) => return None,
        None => (digits, 0),
    };
    if h.is_empty() || h.len() > 2 || !h.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut hour: u32 = h.parse().ok()?;
    let bare = digits.len() == h.len();
    // "at 5 Main Street", "alle 3 persone": a number is a time only with
    // nothing it could count.
    let counts = next.is_some_and(|n| month(&n.low).is_some() || n.raw.starts_with(char::is_uppercase) && weekday(&n.low).is_none());
    if half.is_none() && bare && (!cue || (counts && after.len() > 2) || ["people", "persone", "euro", "giorni", "days", "anni"].contains(&after)) {
        return None;
    }
    // "20.30" could be a price or a version.
    if half.is_none() && digits.contains('.') && !cue {
        return None;
    }
    let sure = half.is_some() || hour > 12;
    match half {
        Some(pm) if (1..=12).contains(&hour) => hour = hour % 12 + if pm { 12 } else { 0 },
        Some(_) => return None,
        None if after == "di" || (1..12).contains(&hour) && evening && hour >= 5 => {
            if evening && hour < 12 {
                hour += 12;
            }
        }
        // Nobody meets at three in the morning.
        None if (1..=6).contains(&hour) && !h.starts_with('0') => hour += 12,
        None => {}
    }
    NaiveTime::from_hms_opt(hour, m, 0).map(|t| (t, sure))
}

/// "at Marco's", "al Bar Sport", "in via Roma 10": what follows must be a
/// name.
fn place(w: &[Word]) -> Option<String> {
    const BEFORE: &[&str] = &["at", "in", "da", "dal", "dalla", "al", "alla", "allo", "ai", "presso", "nel", "nella", "@"];
    const STREET: &[&str] = &["via", "viale", "piazza", "piazzale", "corso", "largo", "vicolo"];
    const GENERIC: &[&str] = &["bar", "ristorante", "pizzeria", "trattoria", "hotel", "cinema", "teatro", "aula", "sala", "room", "caffe"];
    const LINK: &[&str] = &["di", "del", "della", "dei", "degli", "delle", "da", "of", "the", "and", "e"];
    let name = |x: &Word| x.raw.starts_with(|c: char| c.is_uppercase()) && weekday(&x.low).is_none() && month(&x.low).is_none();
    for (i, x) in w.iter().enumerate() {
        let after_event = x.low == "a" && i > 0 && MEET.iter().any(|(m, _)| w[i - 1].low == *m);
        if x.stop || !(BEFORE.contains(&x.low.as_str()) || after_event) {
            continue;
        }
        let mut from = i + 1;
        if w.get(from).is_some_and(|n| n.low == "the") {
            from += 1;
        }
        let Some(first) = w.get(from) else { continue };
        let known = STREET.contains(&first.low.as_str()) || GENERIC.contains(&first.low.as_str());
        if !name(first) && !known {
            continue;
        }
        // A bare "sala" or "bar" is no place to find.
        let mut to = from;
        let mut good = if name(first) || (known && w.get(from + 1).is_some_and(|n| name(n) || n.low.parse::<u32>().is_ok())) { from + 1 } else { from };
        while to < w.len() && to < from + 8 {
            let n = &w[to];
            let number = to > from && n.low.parse::<u32>().is_ok();
            if name(n) || number || (to == from && known) {
                good = good.max(if to == from && known && !name(n) { good } else { to + 1 });
            } else if !LINK.contains(&n.low.as_str()) {
                break;
            }
            to += 1;
            if n.stop {
                break;
            }
        }
        if good > from {
            let s = w[from..good].iter().map(|x| x.raw.as_str()).collect::<Vec<_>>().join(" ");
            return Some(s);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sent on Tuesday 22 December 2026.
    fn one(s: &str) -> String {
        let l = find(s, NaiveDate::from_ymd_opt(2026, 12, 22).unwrap());
        l.iter()
            .map(|p| {
                let t = |t: Option<NaiveTime>| t.map(|t| t.format("%H:%M").to_string()).unwrap_or("-".into());
                let d = p.date.map(|d| d.format("%m-%d").to_string()).unwrap_or("-".into());
                format!("{d} {} {} {} {}", t(p.time), t(p.end), p.title.as_deref().unwrap_or("-"), p.place.as_deref().unwrap_or("-"))
            })
            .collect::<Vec<_>>()
            .join(" | ")
    }

    #[test]
    fn reads_casual_plans() {
        for (text, want) in [
            ("See you at Marco’s on Friday at 8", "12-25 08:00 - - Marco's"),
            ("Dinner at Marco’s on Friday at 8?", "12-25 20:00 - Dinner Marco's"),
            ("Ciao! Ci vediamo da Marco venerdì alle 20. A presto", "12-25 20:00 - - Marco"),
            ("Ti va una cena domani alle 8 di sera?", "12-23 20:00 - Cena -"),
            ("Riunione il 14 gennaio dalle 15 alle 16:30 in Aula 3", "01-14 15:00 16:30 Riunione Aula 3"),
            ("Pranzo a Torino sabato all'una?", "12-26 13:00 - Pranzo Torino"),
            ("Can we meet tomorrow from 3 to 5pm?", "12-23 15:00 17:00 - -"),
            ("The meeting is on January 7th, 2027 at 10:30 am in Room 4.", "01-07 10:30 - Meeting Room 4"),
            ("Aperitivo stasera alle 7 al Bar Sport, porta Anna", "12-22 19:00 - Aperitivo Bar Sport"),
            ("Appuntamento il 03/04 alle ore 9.30 in via Roma 10", "04-03 09:30 - Appuntamento via Roma 10"),
            ("Let's have lunch the day after tomorrow at noon", "12-24 12:00 - Lunch -"),
            ("Call on Friday the 8th of January, 15:00-15:30", "01-08 15:00 15:30 Call -"),
            ("Ci vediamo giovedì 14 alle 18", "01-14 18:00 - - -"),
            // The day and the hour in two sentences.
            ("Dinner on Friday? At 8 at Marco's.", "12-25 20:00 - Dinner Marco's"),
        ] {
            assert_eq!(one(text), want, "{text}");
        }
    }

    #[test]
    fn leaves_open_what_is_not_said() {
        for (text, want) in [
            ("Ci vediamo alle 20 da Marco", "- 20:00 - - Marco"),
            ("Let's meet next Friday at 10", "- 10:00 - - -"),
            ("Cena martedì alle 20", "- 20:00 - Cena -"),
            ("Pranzo giovedì?", "12-24 - - Pranzo -"),
        ] {
            assert_eq!(one(text), want, "{text}");
        }
    }

    #[test]
    fn stays_quiet_otherwise() {
        for text in [
            "Thanks for the meeting yesterday at 10",
            "Non ci vediamo venerdì alle 20",
            "The report is due on Friday at 8",
            "We were at dinner on Monday at 8",
            "See the attached file",
            "Call me when you can",
            "I see 3 errors in version 20.30",
            "La cena costa 20.30 euro",
            "ok\n\nIl giorno 21 dic 2026 Anna ha scritto:\n> Cena venerdì alle 20?",
            "> Dinner on Friday at 8?",
            "",
        ] {
            assert_eq!(one(text), "", "{text}");
        }
    }

    #[test]
    fn only_from_people() {
        let mail = |extra: &str| {
            let raw = format!("From: anna@x.example\r\nDate: Tue, 22 Dec 2026 23:30:00 -0500\r\n{extra}\r\nDinner tomorrow at 8pm?\r\n");
            plans(&crate::parse(raw.as_bytes()))
        };
        // Tomorrow is the sender's.
        assert_eq!(mail("")[0].date, NaiveDate::from_ymd_opt(2026, 12, 23));
        assert!(mail("List-Unsubscribe: <https://x.example/u>\r\n").is_empty());
    }

    #[test]
    fn survives_anything() {
        let sent = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        for s in ["cena alle", "meet at 99:99 31/02", "see 0/0/0 at -", "cena 32/13 all' ''", "dinner è’ @ 24:00", "meet 9999999999-1 at 12pm am", "lunch Friday 31"] {
            find(s, sent);
        }
        find(&"cena venerdì alle 20 da Marco. ".repeat(5000), sent);
        find(&"è".repeat(100_000), sent);
    }
}
