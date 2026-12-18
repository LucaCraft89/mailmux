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
