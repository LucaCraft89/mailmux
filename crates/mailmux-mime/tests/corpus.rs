use chrono::{TimeZone, Utc};
use mailmux_mime::{extract_part, normalize_subject, parse, ParsedMessage};
use rand::{Rng, SeedableRng};
use std::path::PathBuf;

fn data(name: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn load(name: &str) -> ParsedMessage {
    parse(&data(name))
}

#[test]
fn multipart_alternative() {
    let m = load("multipart_alternative.eml");
    assert_eq!(m.message_id.as_deref(), Some("alt-1@example.com"));
    assert_eq!(m.in_reply_to, vec!["root-1@example.org"]);
    assert_eq!(m.references, vec!["root-0@example.org", "root-1@example.org"]);
    assert_eq!(m.subject.as_deref(), Some("Re: Project kickoff"));
    assert_eq!(m.normalized_subject, "Project kickoff");
    let from = m.from.as_ref().unwrap();
    assert_eq!(from.name.as_deref(), Some("Alice Example"));
    assert_eq!(from.address, "alice@example.com");
    assert_eq!(m.to.len(), 2);
    assert_eq!(m.to[1].address, "carol@example.net");
    assert_eq!(m.cc[0].name.as_deref(), Some("Dave"));
    assert_eq!(m.date, Some(Utc.with_ymd_and_hms(2026, 12, 15, 9, 30, 0).unwrap()));
    assert!(m.text_body.starts_with("Hi Bob,"));
    assert!(m.html_body.as_deref().unwrap().contains("<b>Thursday</b>"));
    assert!(m.snippet.starts_with("Hi Bob, Sounds good, see you Thursday."));
    assert!(m.attachments.is_empty());
    assert_eq!(m.authentication_results.len(), 1);
    assert!(m.authentication_results[0].contains("dkim=pass"));
    assert!(m.authentication_results[0].contains("spf=pass"));
    assert!(!m.has_calendar);
    assert!(m.list_unsubscribe.is_none());
    let p = m.participants();
    assert!(p.contains("alice@example.com") && p.contains("bob@example.org"));
    assert_eq!(m.size, data("multipart_alternative.eml").len());
}

#[test]
fn nested_mixed_with_attachments() {
    let raw = data("nested_mixed_attachment.eml");
    let m = parse(&raw);
    assert_eq!(m.text_body, "Please find the report attached.");
    assert!(m.html_body.is_some());
    assert_eq!(m.sender.as_ref().unwrap().address, "bounce@mailer.example.com");
    assert_eq!(m.reply_to[0].address, "support@example.com");
    assert_eq!(m.date, Some(Utc.with_ymd_and_hms(2026, 12, 16, 13, 0, 0).unwrap()));

    let pdf = m.attachments.iter().find(|a| a.content_type == "application/pdf").unwrap();
    assert_eq!(pdf.filename.as_deref(), Some("report-q4.pdf"));
    assert!(!pdf.is_inline);
    let bytes = extract_part(&raw, pdf.part_index).unwrap();
    assert!(bytes.starts_with(b"%PDF-1.4"));
    assert_eq!(bytes.len(), pdf.size);

    let logo = m.attachments.iter().find(|a| a.content_type == "image/png").unwrap();
    assert!(logo.is_inline);
    assert_eq!(logo.content_id.as_deref(), Some("logo123@example.com"));
    assert_eq!(logo.filename.as_deref(), Some("logo.png"));
    assert!(extract_part(&raw, logo.part_index).unwrap().starts_with(b"\x89PNG"));
    assert_eq!(extract_part(&raw, 9999), None);
}

#[test]
fn italian_latin1_and_encoded_words() {
    let m = load("italian_latin1.eml");
    assert_eq!(m.subject.as_deref(), Some("R: I: Perché la fattura è in ritardo?"));
    assert_eq!(m.normalized_subject, "Perché la fattura è in ritardo?");
    assert_eq!(m.from.as_ref().unwrap().name.as_deref(), Some("Nicolò Rossi"));
    assert_eq!(m.to[0].name.as_deref(), Some("Giulia Bianchi"));
    assert!(m.text_body.contains("la fattura è già stata inviata"));
    assert!(m.text_body.contains("Nicolò"));
}

#[test]
fn german_forward() {
    let m = load("german_forward.eml");
    assert_eq!(m.normalized_subject, "Rechnung für Dezember");
    assert_eq!(m.from.as_ref().unwrap().name.as_deref(), Some("Jürgen Müller"));
    assert_eq!(m.text_body, "Grüße");
    assert_eq!(m.in_reply_to, vec!["de-0@beispiel.de"]);
}

#[test]
fn broken_headers_best_effort() {
    let m = load("broken_headers.eml");
    // Must not panic and must still recover something useful.
    assert!(m.message_id.as_deref().is_some_and(|id| id.starts_with("broken-1@example.com")));
    assert!(m.references.iter().any(|r| r == "a@x"));
    assert_eq!(m.date, None);
    assert!(m.to.iter().any(|a| a.address == "bob@example.org"));
    assert!(m.size > 0);
}

#[test]
fn missing_message_id() {
    let m = load("missing_message_id.eml");
    assert_eq!(m.message_id, None);
    assert!(m.in_reply_to.is_empty() && m.references.is_empty());
    assert_eq!(m.text_body, "Plain body without a Message-ID.");
    assert!(m.html_body.is_none());
}

#[test]
fn html_only_newsletter() {
    let m = load("html_only.eml");
    assert!(m.html_body.as_deref().unwrap().contains("<h1>Top stories</h1>"));
    assert!(m.text_body.contains("Top stories"));
    assert!(m.text_body.contains("Rust"));
    assert!(m.text_body.contains("& more news"));
    assert!(!m.text_body.contains('<'));
    assert!(!m.text_body.contains("color: red"));
    assert!(!m.text_body.contains("alert(1)"));
    assert_eq!(m.normalized_subject, "Your digest");
    assert_eq!(m.list_id.as_deref(), Some("weekly.news.example.com"));
    assert_eq!(m.precedence.as_deref(), Some("bulk"));
    let lu = m.list_unsubscribe.unwrap();
    assert_eq!(
        lu.uris,
        vec![
            "mailto:unsub@news.example.com?subject=unsubscribe".to_string(),
            "https://news.example.com/unsub?u=123".to_string()
        ]
    );
    assert!(lu.one_click);
}

#[test]
fn an_invitation_is_no_file_unless_sent_as_one() {
    let mail = |head: &str, text: &str| {
        let raw = format!(
            "From: a@x.example\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\n\r\nhi\r\n--b\r\nContent-Type: text/calendar{head}\r\n\r\n{text}\r\n--b--\r\n"
        );
        let a = mailmux_mime::parse(raw.as_bytes()).attachments.remove(0);
        (a.is_inline, a.filename)
    };
    let event = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nEND:VEVENT\r\nEND:VCALENDAR";
    assert_eq!(mail("; method=REQUEST", event), (true, None));
    assert_eq!(mail("; name=plan.ics", event), (false, Some("plan.ics".into())));
    assert_eq!(mail("\r\nContent-Disposition: attachment", event), (false, Some("invite.ics".into())));
    assert_eq!(mail("", "something else"), (false, Some("invite.ics".into())));
}

#[test]
fn calendar_invite() {
    let m = load("calendar_invite.eml");
    assert!(m.has_calendar);
    assert_eq!(m.text_body.lines().next(), Some("You have been invited to Planning."));
    assert!(m.attachments.iter().any(|a| a.filename.as_deref() == Some("invite.ics")));
}

#[test]
fn serde_roundtrip() {
    let m = load("nested_mixed_attachment.eml");
    let json = serde_json::to_string(&m).unwrap();
    let back: ParsedMessage = serde_json::from_str(&json).unwrap();
    assert_eq!(m, back);
}

#[test]
fn degenerate_inputs() {
    for raw in [&b""[..], b"\0\0\0", b"\r\n\r\n", b"no headers at all", b"Subject:", &[0xff; 64]] {
        let m = parse(raw);
        assert_eq!(m.size, raw.len());
    }
    assert_eq!(normalize_subject("Re: Re: "), "");
}

/// Fuzz-ish: random bytes, truncations and byte flips of every corpus file
/// must never panic.
#[test]
fn random_and_truncated_input_never_panics() {
    let mut rng = rand::rngs::StdRng::seed_from_u64(0x6d61_696c);
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let corpus: Vec<Vec<u8>> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| std::fs::read(e.unwrap().path()).unwrap())
        .collect();

    for sample in &corpus {
        for cut in (0..sample.len()).step_by(7) {
            let _ = parse(&sample[..cut]);
        }
        for _ in 0..200 {
            let mut m = sample.clone();
            for _ in 0..rng.gen_range(1..16) {
                let i = rng.gen_range(0..m.len());
                m[i] = match rng.gen_range(0..4) {
                    0 => rng.gen(),
                    1 => b'\n',
                    2 => b'=',
                    _ => b'-',
                };
            }
            let _ = parse(&m);
        }
    }
    for _ in 0..500 {
        let len = rng.gen_range(0..2048);
        let bytes: Vec<u8> = (0..len).map(|_| rng.gen()).collect();
        let _ = parse(&bytes);
    }
    // Pathological nesting.
    let mut deep = String::from("Content-Type: multipart/mixed; boundary=b0\n\n");
    for i in 1..500 {
        deep.push_str(&format!("--b{}\nContent-Type: multipart/mixed; boundary=b{}\n\n", i - 1, i));
    }
    let _ = parse(deep.as_bytes());
    let many_headers = "X-A: b\n".repeat(50_000) + "\nbody";
    let _ = parse(many_headers.as_bytes());
}

/// Whatever a mail holds, reading it must not panic: that once stopped the
/// sync of a whole account.
#[test]
fn odd_characters_anywhere_do_not_panic() {
    use mailmux_mime::*;
    const ODD: [&str; 14] =
        ["€", "&€", "&amp", "İ", "ẞ", "\u{a0}", "😀", "<a href=\"&#x20ac;€", "</a", "&#", "\"", "[", "\u{301}", "=E2=82"];
    let page = "From: Shop <a@shop.example>\r\nTo: b@x.example\r\nSubject: Re[2]: [list] Il tuo codice: 123456, ordine 12\r\n\
        MIME-Version: 1.0\r\nContent-Type: text/html; charset=utf-8\r\n\r\n\
        <p>Tracking: 1Z999AA10123456784, DHL spedizione 1234567891. Domani alle 15:30, dal 3 al 5 marzo 2027.</p>\
        <a href=\"https://x.example/?a=1&amp;b=2&c=3\" title='x'>https://bank.example/&nbsp;50&#8364;</a>\
        <script type=\"application/ld+json\">{\"@type\":\"FlightReservation\",\"reservationNumber\":\"A1\"}</script>\r\n";
    let mut mails: Vec<Vec<u8>> = ["html_only", "calendar_invite", "german_forward", "italian_latin1", "nested_mixed_attachment", "broken_headers"]
        .iter()
        .map(|n| data(&format!("{n}.eml")))
        .collect();
    mails.extend([page.into(), page.into(), page.into()]);
    let mut rng = rand::rngs::StdRng::seed_from_u64(7);
    for n in 0..6000 {
        let mut raw = mails[n % mails.len()].clone();
        for _ in 0..rng.gen_range(1..12) {
            let at = rng.gen_range(0..=raw.len());
            let odd = ODD[rng.gen_range(0..ODD.len())];
            raw.splice(at..at, odd.bytes());
            let at = rng.gen_range(0..raw.len());
            raw[at] = rng.gen();
        }
        let read = std::panic::catch_unwind(|| {
            let p = parse(&raw);
            p.attachments.iter().for_each(|a| drop(extract_part(&raw, a.part_index)));
            assess_trust(&p, &TrustContext::default());
            let _ = (classify(&p), login_code(&p), parcels(&p), plans(&p), delivery(&p, &raw), read_receipt(&raw), receipt_to(&p, &raw));
            let _ = (may_auto_reply(&p, &raw), invite(&raw), protected(&raw), single_from(&raw));
            bookings(p.html_body.as_deref().unwrap_or_default());
            if let Some(ics) = calendar_file(&raw) {
                let _ = (invite_uid(&ics), without_people(&ics), without_details(&ics), as_cancelled(&ics));
                plain_events(&ics, &invite_uid(&ics).unwrap_or_default(), None);
            }
        });
        assert!(read.is_ok(), "{}", String::from_utf8_lossy(&raw));
    }
}

/// The same few sentences in every charset that mail uses, declared rightly,
/// wrongly or not at all: subject, sender, text and file names.
#[test]
fn text_reads_right_in_every_charset() {
    use base64::Engine;
    let all: Vec<std::collections::BTreeMap<String, String>> = serde_json::from_slice(include_bytes!("charsets.json")).unwrap();
    let mut wrong = Vec::new();
    for m in &all {
        let (name, text) = (&m["name"], &m["text"]);
        let p = parse(&base64::engine::general_purpose::STANDARD.decode(&m["mail"]).unwrap());
        let mut is = |what: &str, got: Option<&str>, want: &str| {
            if got != Some(want) {
                wrong.push(format!("{name}: {what} {got:?}, not {want:?}"));
            }
        };
        is("subject", p.subject.as_deref(), text);
        is("text", Some(p.text_body.trim()), text);
        if let Some(n) = p.from.as_ref().and_then(|f| f.name.as_deref()) {
            is("sender", Some(n), text);
        }
        if name.starts_with("file") {
            is("file name", p.attachments.first().and_then(|a| a.filename.as_deref()), &format!("{text}.pdf"));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// A file arrives as it was sent, and is as long as it says.
#[test]
fn a_text_file_keeps_its_bytes() {
    let file = b"nome;citt\xe0\r\nPerch\xe9;50 \x80\r\n";
    let mail = |head: &str, body: &[u8]| {
        let start = format!("Subject: x\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n--b\r\nContent-Type: text/csv{head}\r\nContent-Disposition: attachment; filename=a.csv\r\n");
        [start.as_bytes(), body, b"\r\n--b--\r\n"].concat()
    };
    let coded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, file);
    for raw in [
        mail("", &[b"\r\n", &file[..]].concat()),
        mail("; charset=iso-8859-1", &[b"\r\n", &file[..]].concat()),
        mail("", format!("Content-Transfer-Encoding: base64\r\n\r\n{coded}").as_bytes()),
    ] {
        let p = parse(&raw);
        let got = extract_part(&raw, p.attachments[0].part_index).unwrap();
        assert_eq!(got, file);
        assert_eq!(p.attachments[0].size, file.len());
        assert_eq!(mailmux_mime::decode_text(&got), "nome;città\r\nPerché;50 €\r\n");
    }
}
