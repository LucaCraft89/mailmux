//! Parts of words that the text search of Postgres keeps whole, so that
//! "report" finds `report_final_v2.pdf` and "example" finds
//! `www.example.org/page`. Scripts without spaces are cut into characters
//! and pairs of them.

use std::collections::HashSet;

/// Longer ones are codes in links.
const MAX_PART: usize = 24;
const MAX_PARTS: usize = 20_000;

/// Thai, Lao, Burmese, Khmer, Chinese and Japanese put no spaces between words.
/// Korean does, but endings are attached.
fn unspaced(c: char) -> bool {
    matches!(c, '\u{0e00}'..='\u{0eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}' | '\u{3040}'..='\u{30ff}'
        | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}')
}

/// What to index beside the words of `text`, separated by spaces.
pub fn parts(text: &str) -> String {
    of(text, true)
}

/// What a typed `word` may be looked for by instead, all of it; empty if
/// it has no parts.
pub fn query_parts(word: &str) -> String {
    of(word, false)
}

fn of(text: &str, index: bool) -> String {
    let mut out = Out { seen: HashSet::new(), text: String::new() };
    for token in text.split(|c: char| c.is_whitespace() || c == '\0') {
        if out.seen.len() >= MAX_PARTS {
            break;
        }
        if token.is_ascii() && token.bytes().all(|b| b.is_ascii_alphanumeric()) {
            continue;
        }
        // As the index has the end of AB-77/2026.
        let cut = token.starts_with(['-', '/', '+']);
        let token = token.trim_matches(|c: char| !c.is_alphanumeric());
        if index && cut && !joined(token) && (2..=MAX_PART).contains(&token.chars().count()) {
            out.add(token);
        }
        if joined(token) {
            split(token).filter(|p| *p != token).for_each(|p| out.add(p));
        }
        if token.chars().any(unspaced) {
            pairs(token, index, &mut out);
        }
    }
    out.text
}

struct Out<'a> {
    seen: HashSet<&'a str>,
    text: String,
}

impl<'a> Out<'a> {
    fn add(&mut self, part: &'a str) {
        if self.seen.insert(part) {
            if !self.text.is_empty() {
                self.text.push(' ');
            }
            self.text.push_str(part);
        }
    }
}

/// Whether anything joins words in `token` that Postgres does not split at:
/// it does at hyphens and apostrophes, but takes `-12` for a number.
fn joined(token: &str) -> bool {
    let digits = token.contains(|c: char| c.is_ascii_digit());
    token.chars().any(|c| !c.is_alphanumeric() && !matches!(c, '\'' | '’') && (c != '-' || digits))
}

fn split(token: &str) -> impl Iterator<Item = &str> {
    // 1.234,56 and 10:30 stay whole: 234 is not in them.
    let whole = |at: usize| {
        let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
        digit(token[..at].chars().next_back()) && digit(token[at..].chars().nth(1))
    };
    let mut rest = 0;
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    for (at, c) in token.char_indices() {
        if c.is_alphanumeric() || matches!(c, '.' | ',' | ':') && whole(at) {
            continue;
        }
        cuts.push((rest, at));
        rest = at + c.len_utf8();
    }
    cuts.push((rest, token.len()));
    cuts.into_iter().map(|(a, b)| &token[a..b]).filter(|p| (2..=MAX_PART).contains(&p.chars().count()))
}

fn pairs<'a>(token: &'a str, index: bool, out: &mut Out<'a>) {
    let chars: Vec<(usize, char)> = token.char_indices().collect();
    for (i, &(at, c)) in chars.iter().enumerate() {
        if !unspaced(c) {
            continue;
        }
        let end = at + c.len_utf8();
        let next = chars.get(i + 1).filter(|n| unspaced(n.1));
        let alone = next.is_none() && (i == 0 || !unspaced(chars[i - 1].1));
        if index || alone {
            out.add(&token[at..end]);
        }
        if let Some(n) = next {
            out.add(&token[at..n.0 + n.1.len_utf8()]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joined_words_have_parts() {
        for (word, want) in [
            ("report_final_v2.pdf", "report final v2 pdf"),
            ("www.trenitalia.example/biglietti?id=99", "www trenitalia example biglietti id 99"),
            ("(zoe.dangelo+news@sub.mail.example),", "zoe dangelo news sub mail example"),
            ("AB-1234/2026", "AB 1234 2026"),
            ("1234/2026", "1234 2026"),
            ("plain", ""),
            ("università,", ""),
            ("e-mail", ""),
            ("dell'aereo", ""),
            ("dell’aereo", ""),
            ("1.234,56", ""),
            ("10:30", ""),
            ("/?&", ""),
            ("-77 /2026", "77 2026"),
        ] {
            assert_eq!(parts(word), want, "{word}");
        }
        assert_eq!(parts("a/b aa/bb aa.cc"), "aa bb cc", "each once");
        assert_eq!(parts("https://x.example/0123456789abcdef0123456789abcdef"), "https example");
    }

    #[test]
    fn scripts_without_spaces_are_cut_in_pairs() {
        assert_eq!(parts("会议记录。"), "会 会议 议 议记 记 记录 录");
        assert_eq!(query_parts("会议记录"), "会议 议记 记录");
        assert_eq!(query_parts("会"), "会");
        assert_eq!(query_parts("会议"), "会议");
        assert_eq!(parts("2026年"), "年");
    }

    #[test]
    fn much_text_takes_no_time() {
        let t = std::time::Instant::now();
        for text in ["_".repeat(1_000_000), "a_".repeat(500_000), "1.".repeat(500_000), "会".repeat(300_000), "ab/cd ".repeat(200_000)] {
            assert!(parts(&text).len() < 2_000_000);
        }
        assert!(t.elapsed().as_secs() < 5);
    }
}
