//! Subject normalisation for threading and display.

/// Reply/forward prefixes (English, Italian, German, plus a few common
/// others), compared case-insensitively.
const PREFIXES: &[&str] = &[
    "re", "r", "rif", "fwd", "fw", "i", "aw", "wg", "sv", "vs", "tr", "antw",
];

/// Remove leading reply/forward prefixes (`Re:`, `Fwd:`, `R:`, `I:`, `AW:`,
/// `WG:`, `Rif:`, `Re[2]:`, `RE :` ...) and `[list]` tags, repeatedly, and
/// collapse whitespace. Case is preserved; compare case-insensitively.
pub fn normalize_subject(subject: &str) -> String {
    let mut s = subject.split_whitespace().collect::<Vec<_>>().join(" ");
    loop {
        let before = s.len();
        s = s.trim_start().to_string();
        // [list-tag]
        if s.starts_with('[') {
            if let Some(end) = s.find(']') {
                s = s[end + 1..].to_string();
                continue;
            }
        }
        if let Some(rest) = strip_prefix(&s) {
            s = rest.to_string();
        }
        if s.len() == before {
            break;
        }
    }
    s.trim().to_string()
}

fn strip_prefix(s: &str) -> Option<&str> {
    // Prefix word: ASCII letters only.
    let word_len = s.bytes().take_while(u8::is_ascii_alphabetic).count();
    if word_len == 0 {
        return None;
    }
    let word = &s[..word_len];
    if !PREFIXES.iter().any(|p| p.eq_ignore_ascii_case(word)) {
        return None;
    }
    let mut rest = &s[word_len..];
    // Optional counter: Re[2]: / Re(2): / Re^2:
    for (open, close) in [('[', ']'), ('(', ')')] {
        if let Some(r) = rest.strip_prefix(open) {
            let digits = r.bytes().take_while(u8::is_ascii_digit).count();
            if digits > 0 {
                if let Some(r2) = r[digits..].strip_prefix(close) {
                    rest = r2;
                }
            }
        }
    }
    if let Some(r) = rest.strip_prefix('^') {
        let digits = r.bytes().take_while(u8::is_ascii_digit).count();
        rest = &r[digits..];
    }
    // Allow a single space before the colon ("RE : foo", French style).
    let rest = rest.strip_prefix(' ').filter(|r| r.starts_with(':')).unwrap_or(rest);
    rest.strip_prefix(':').or_else(|| rest.strip_prefix('：'))
}

#[cfg(test)]
mod tests {
    use super::normalize_subject as n;

    #[test]
    fn strips_prefixes() {
        assert_eq!(n("Re: Hello"), "Hello");
        assert_eq!(n("RE: Fwd: re: Hello"), "Hello");
        assert_eq!(n("R: I: Preventivo"), "Preventivo");
        assert_eq!(n("Rif: R: Fattura"), "Fattura");
        assert_eq!(n("AW: WG: Rechnung"), "Rechnung");
        assert_eq!(n("Fw: FW: x"), "x");
        assert_eq!(n("Re[2]: x"), "x");
        assert_eq!(n("Re(3): x"), "x");
        assert_eq!(n("RE : x"), "x");
        assert_eq!(n("[dev-list] Re: [ANN] Release"), "Release");
        assert_eq!(n("Re:   spaced    out  "), "spaced out");
    }

    #[test]
    fn keeps_non_prefixes() {
        assert_eq!(n("Information"), "Information");
        assert_eq!(n("Rent due"), "Rent due");
        assert_eq!(n("Ire: anger"), "Ire: anger");
        assert_eq!(n("Re"), "Re");
        assert_eq!(n(""), "");
        assert_eq!(n("[unclosed tag"), "[unclosed tag");
        assert_eq!(n("Meeting re: budget"), "Meeting re: budget");
    }
}
