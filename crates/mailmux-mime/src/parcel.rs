//! Parcels a message tells about: tracking numbers in its text, and links to
//! a carrier. Numbers count only when their check digit is right, and the
//! link always leads to the carrier's own site, whatever the sender wrote:
//! made-up delivery notices are among the most common scams.

use serde::Serialize;

use crate::trust::{links, unwrap_redirect, url_host};
use crate::ParsedMessage;

const MAX_TEXT: usize = 100_000;
const MAX_PARCELS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Parcel {
    pub carrier: &'static str,
    pub number: String,
    /// Where the carrier shows it.
    pub url: String,
}

/// Carriers and their sites. A link there is taken as it is.
const SITES: &[(&str, &[&str])] = &[
    ("UPS", &["ups.com"]),
    ("FedEx", &["fedex.com"]),
    ("TNT", &["tnt.com", "tnt.it"]),
    ("DHL", &["dhl.com", "dhl.de", "dhl.it", "dhlparcel.nl", "dhl.es", "dhl.fr"]),
    ("BRT", &["brt.it", "bartolini.it"]),
    ("GLS", &["gls-italy.com", "gls-group.com", "gls-group.eu", "gls-pakete.de"]),
    ("SDA", &["sda.it"]),
    ("Poste Italiane", &["poste.it"]),
    ("InPost", &["inpost.it", "inpost.pl", "inpost.co.uk"]),
    ("DPD", &["dpd.com", "dpd.de", "dpd.co.uk", "dpd.fr"]),
    ("Hermes", &["myhermes.de", "evri.com"]),
    ("Royal Mail", &["royalmail.com"]),
    ("USPS", &["usps.com"]),
    ("La Poste", &["laposte.fr", "colissimo.fr", "chronopost.fr"]),
    ("PostNL", &["postnl.nl", "postnl.post"]),
];

/// One of these stands in every message about a parcel.
const ABOUT: &[&str] = &[
    "track", "spedizion", "spedit", "lettera di vettura", "ldv", "pacco", "tracciament", "corriere", "parcel", "shipment", "shipped",
    "package", "waybill", "colis", "sendung", "paket", "envío", "envio",
];

/// One of these stands in a carrier's link that shows a parcel. Poste is
/// also a bank, and carriers send newsletters.
const SHOWS: &[&str] = &["track", "trk", "sped", "parcel", "piececode", "sendung", "pacch", "colis", "suivi", "suivre", "shipment"];

/// The parcels in a message: from its links, then its text. Never panics.
pub fn parcels(p: &ParsedMessage) -> Vec<Parcel> {
    std::panic::catch_unwind(|| find(&p.text_body, p.html_body.as_deref().unwrap_or_default())).unwrap_or_default()
}

fn find(text: &str, html: &str) -> Vec<Parcel> {
    let mut out: Vec<Parcel> = Vec::new();
    let mut add = |p: Parcel| {
        if out.len() < MAX_PARCELS && !out.iter().any(|o| o.number == p.number) {
            out.push(p);
        }
    };
    if html.len() <= 4 << 20 {
        for (href, _) in links(html) {
            if let Some(p) = linked(&unwrap_redirect(&href)) {
                add(p);
            }
        }
    }
    let mut end = text.len().min(MAX_TEXT);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let text = &text[..end];
    let low = text.to_lowercase();
    if ABOUT.iter().any(|w| low.contains(w)) {
        numbers(text, &low).into_iter().for_each(add);
    }
    out
}

/// A link to a carrier with a tracking number in it.
fn linked(url: &str) -> Option<Parcel> {
    let host = url_host(url)?;
    let of = |site: &str| host == site || host.strip_suffix(site).is_some_and(|h| h.ends_with('.'));
    let (carrier, _) = SITES.iter().find(|(_, sites)| sites.iter().any(|s| of(s)))?;
    let rest = url.get(..8).filter(|s| s.eq_ignore_ascii_case("https://")).map(|_| &url[8..])?;
    // Some sites send on to an address in the link.
    let low = rest.to_lowercase();
    if url.len() > 1000 || rest.split(['/', '?', '#']).next()?.contains(['@', '\\']) || low.contains("//") || low.contains("%2f%2f") {
        return None;
    }
    let at = rest.find(['/', '?', '#'])?;
    if !SHOWS.iter().any(|w| low.get(at..).is_some_and(|l| l.contains(w))) {
        return None;
    }
    let after = &rest[at..];
    let number = after
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| (9..=35).contains(&w.len()) && w.bytes().filter(u8::is_ascii_digit).count() * 2 > w.len())
        .max_by_key(|w| w.len())?;
    Some(Parcel { carrier, number: number.to_uppercase(), url: url.to_string() })
}

/// Numbers in the text, also printed in groups ("1Z 999 AA1 01 2345 6784").
fn numbers(text: &str, low: &str) -> Vec<Parcel> {
    let mut words: Vec<(usize, &str)> = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match (c.is_alphanumeric(), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                words.push((s, &text[s..i]));
                start = None;
            }
            _ => {}
        }
    }
    let (dhl, fedex) = (low.contains("dhl"), low.contains("fedex"));
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let mut joined = String::new();
        let mut took = 1;
        for n in 0..7 {
            let Some((at, w)) = words.get(i + n) else { break };
            // Only what single blanks keep together.
            if n > 0 && &text[words[i + n - 1].0 + words[i + n - 1].1.len()..*at] != " " {
                break;
            }
            if !w.is_ascii() || joined.len() + w.len() > 35 {
                break;
            }
            joined.push_str(&w.to_ascii_uppercase());
            let hit = known(&joined).or_else(|| {
                // These look like any other number: a word must say so.
                (n == 0 && said(text, *at)).then(|| bare(&joined, dhl, fedex)).flatten()
            });
            if let Some((carrier, url)) = hit {
                out.push(Parcel { carrier, number: joined, url });
                took = n + 1;
                break;
            }
        }
        i += took;
    }
    out
}

/// Whether the words just before `at` announce a tracking number.
fn said(text: &str, at: usize) -> bool {
    let mut from = at.saturating_sub(48);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let before = text[from..at].to_lowercase();
    ["track", "spedizion", "vettura", "ldv", "tracciament", "waybill", "awb", "shipment", "sendung"].iter().any(|w| before.contains(w))
}

/// Numbers that tell their carrier.
fn known(n: &str) -> Option<(&'static str, String)> {
    let b = n.as_bytes();
    if b.len() == 18 && n.starts_with("1Z") && ups(&b[2..]) {
        return Some(("UPS", format!("https://www.ups.com/track?tracknum={n}")));
    }
    if b.len() == 13 && b[..2].iter().chain(&b[11..]).all(u8::is_ascii_uppercase) && post(&b[2..11]) {
        return match &n[11..] {
            "IT" => Some(("Poste Italiane", format!("https://www.poste.it/cerca/index.html#/risultati-spedizioni/{n}"))),
            "DE" => Some(("DHL", format!("https://www.dhl.de/de/privatkunden/pakete-empfangen/verfolgen.html?piececode={n}"))),
            "GB" => Some(("Royal Mail", format!("https://www.royalmail.com/track-your-item#/tracking-results/{n}"))),
            "FR" => Some(("La Poste", format!("https://www.laposte.fr/outils/suivre-vos-envois?code={n}"))),
            "US" => Some(("USPS", format!("https://tools.usps.com/go/TrackConfirmAction?tLabels={n}"))),
            _ => None,
        };
    }
    if b.len() == 22 && matches!(&b[..2], b"92" | b"93" | b"94" | b"95") {
        let d = digits(b)?;
        let sum: u32 = d[..21].iter().rev().enumerate().map(|(i, d)| if i % 2 == 0 { d * 3 } else { *d }).sum();
        if (10 - sum % 10) % 10 == d[21] {
            return Some(("USPS", format!("https://tools.usps.com/go/TrackConfirmAction?tLabels={n}")));
        }
    }
    None
}

/// Plain numbers of a carrier the message names.
fn bare(n: &str, dhl: bool, fedex: bool) -> Option<(&'static str, String)> {
    let d = digits(n.as_bytes())?;
    if dhl && d.len() == 10 && d[..9].iter().fold(0, |r, d| (r * 10 + d) % 7) == d[9] {
        return Some(("DHL", format!("https://www.dhl.com/global-en/home/tracking.html?tracking-id={n}")));
    }
    if fedex && d.len() == 12 {
        let sum: u32 = d[..11].iter().rev().zip([1, 3, 7].iter().cycle()).map(|(d, w)| d * w).sum();
        if sum % 11 % 10 == d[11] {
            return Some(("FedEx", format!("https://www.fedex.com/fedextrack/?trknbr={n}")));
        }
    }
    None
}

fn digits(b: &[u8]) -> Option<Vec<u32>> {
    b.iter().map(|c| c.is_ascii_digit().then(|| u32::from(c - b'0'))).collect()
}

fn ups(b: &[u8]) -> bool {
    let v: Option<Vec<u32>> = b
        .iter()
        .map(|c| match c {
            b'0'..=b'9' => Some(u32::from(c - b'0')),
            b'A'..=b'Z' => Some(u32::from(c - 63) % 10),
            _ => None,
        })
        .collect();
    v.is_some_and(|v| {
        let sum: u32 = v[..15].iter().enumerate().map(|(i, d)| if i % 2 == 1 { d * 2 } else { *d }).sum();
        b[15].is_ascii_digit() && (10 - sum % 10) % 10 == v[15]
    })
}

/// The digits of a postal number (UPU S10).
fn post(b: &[u8]) -> bool {
    digits(b).is_some_and(|d| {
        let sum: u32 = d[..8].iter().zip([8, 6, 4, 2, 3, 5, 9, 7]).map(|(d, w)| d * w).sum();
        d[8] == match 11 - sum % 11 {
            10 => 0,
            11 => 5,
            n => n,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn got(text: &str, html: &str) -> Vec<String> {
        find(text, html).into_iter().map(|p| format!("{} {}", p.carrier, p.number)).collect()
    }

    #[test]
    fn numbers_with_a_right_check_digit() {
        assert_eq!(got("Your parcel: 1Z999AA10123456784.", ""), ["UPS 1Z999AA10123456784"]);
        assert_eq!(got("Tracking 1Z 999 AA1 01 2345 6784 today", ""), ["UPS 1Z999AA10123456784"]);
        assert_eq!(got("Codice di spedizione: rr123456785it", ""), ["Poste Italiane RR123456785IT"]);
        assert_eq!(got("Tracking number\n9400 1000 0000 0000 0000 06", ""), ["USPS 9400100000000000000006"]);
        assert_eq!(got("Tracking: 1Z999AA10123456785, spedizione RR123456784IT, RR123456785CN", ""), [""; 0]);
        // Not about a parcel.
        assert_eq!(got("Ref. RR123456785IT", ""), [""; 0]);
        // Twice is once.
        assert_eq!(got("package 1Z999AA10123456784 1Z999AA10123456784", "").len(), 1);
    }

    #[test]
    fn plain_numbers_need_the_carrier_and_a_word() {
        // 123456789 % 7 = 1
        assert_eq!(got("Il tuo pacco DHL. Numero di spedizione: 1234567891", ""), ["DHL 1234567891"]);
        assert_eq!(got("Numero di spedizione: 1234567891", ""), [""; 0]);
        assert_eq!(got("DHL ti consegna il pacco. Chiama il 1234567891", ""), [""; 0]);
        assert_eq!(got("FedEx tracking 123456789012", ""), ["FedEx 123456789012"]);
        assert_eq!(got("FedEx tracking 123456789013", ""), [""; 0]);
    }

    #[test]
    fn links_only_to_the_carrier_itself() {
        let a = |u: &str| got("", &format!("<a href=\"{u}\">Segui</a>"));
        assert_eq!(a("https://vas.brt.it/vas/sped.hsm?id=123456789012&amp;l=it"), ["BRT 123456789012"]);
        assert_eq!(a("https://www.gls-italy.com/it/track/M1234567890"), ["GLS M1234567890"]);
        for bad in [
            "https://brt.it.pacchi.example/?id=123456789012",
            "https://notbrt.it/?id=123456789012",
            "https://www.brt.it@evil.example/?id=123456789012",
            "https://evil.example\\@www.brt.it/?id=123456789012",
            "http://www.brt.it/?id=123456789012",
            "https://www.brt.it/go?to=https%3A%2F%2Fevil.example&id=123456789012",
            "https://www.brt.it/",
            "https://www.poste.it/conto?id=20261224001",
            "https://www.brt.it/news/2026",
        ] {
            assert_eq!(a(bad), [""; 0], "{bad}");
        }
    }

    #[test]
    fn odd_text_does_no_harm() {
        for t in ["track é", "", "tracking 🎁🎁 1Z", "pacco 1Z999AA1012345678é"] {
            assert!(got(t, t).is_empty());
        }
        let long = "tracking é1 ".repeat(20_000);
        assert!(got(&long, "").is_empty());
    }
}
