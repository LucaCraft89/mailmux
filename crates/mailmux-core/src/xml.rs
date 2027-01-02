//! XML from servers that are careless with it.

use std::borrow::Cow;

/// May the character stand in XML 1.0?
fn allowed(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{FFFD}' | '\u{10000}'..)
}

/// `xml` without the characters that XML forbids, written out or as `&#x0B;`.
/// One in a contact's notes or a folder's name would make the whole answer
/// unreadable.
pub fn readable_xml(xml: &str) -> Cow<'_, str> {
    // What a reference at the start of `s` stands for, if it is a bad one: its length.
    let bad_ref = |s: &str| {
        let end = s.bytes().take(12).position(|b| b == b';')?;
        let n = s[..end].strip_prefix("&#")?;
        let n = match n.strip_prefix(['x', 'X']) {
            Some(h) => u32::from_str_radix(h, 16),
            None => n.parse(),
        }
        .ok()?;
        (!char::from_u32(n).is_some_and(allowed)).then_some(end + 1)
    };
    let mut out = String::new();
    let mut from = 0;
    let mut at = 0;
    while let Some(i) = xml[at..].find(|c| c == '&' || !allowed(c)).map(|i| i + at) {
        let c = xml[i..].chars().next().expect("found");
        let skip = if c == '&' { bad_ref(&xml[i..]) } else { Some(c.len_utf8()) };
        if let Some(n) = skip {
            out.push_str(&xml[from..i]);
            from = i + n;
        }
        at = i + skip.unwrap_or(1);
    }
    if from == 0 {
        return Cow::Borrowed(xml);
    }
    out.push_str(&xml[from..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forbidden_characters_go() {
        let fine = "<a>x &amp; y &#10; &#x1F600; é 😀\t\n</a>";
        assert!(matches!(readable_xml(fine), Cow::Borrowed(s) if s == fine));
        assert_eq!(readable_xml("<a>\u{1}b\u{B}c&#x0B;&#0;d&#xFFFF;&#xD800;e&amp;</a>"), "<a>bcde&amp;</a>");
        // Not references, and not ours to judge.
        for odd in ["&", "&;", "&#;", "&#x;", "&#xé;", "a & b &#99999999999;"] {
            assert_eq!(readable_xml(odd), odd);
        }
    }
}
