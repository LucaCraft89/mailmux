//! HTML mail sanitising. Scripts, handlers, forms and iframes go; remote
//! images are stripped (blocked by default, loaded later through the image
//! proxy on request). Clients still render the result in a sandbox under a
//! strict CSP: this is one layer, not the only one.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Returns the sanitised HTML and whether any remote content was removed.
pub fn sanitize_html(html: &str) -> (String, bool) {
    let blocked = Arc::new(AtomicBool::new(false));
    let b2 = blocked.clone();
    let clean = ammonia::Builder::default()
        .add_tags(["center", "font", "style"].iter().copied())
        .rm_clean_content_tags(["style"].iter().copied())
        .add_generic_attributes(["style", "align", "bgcolor", "width", "height", "valign", "class", "dir", "background"].iter().copied())
        .add_tag_attributes("font", ["color", "face", "size"].iter().copied())
        .add_tag_attributes("table", ["border", "cellpadding", "cellspacing"].iter().copied())
        .url_schemes(HashSet::from(["http", "https", "mailto", "cid", "data"]))
        .link_rel(Some("noopener noreferrer nofollow"))
        .attribute_filter(move |element, attribute, value| {
            let is_resource = matches!((element, attribute), ("img", "src") | ("img", "srcset") | (_, "background"));
            if is_resource {
                let v = value.trim_start().to_ascii_lowercase();
                if v.starts_with("cid:") || v.starts_with("data:image/") {
                    return Some(value.into());
                }
                b2.store(true, Ordering::Relaxed);
                return None;
            }
            if attribute == "style" && value.to_ascii_lowercase().contains("url(") {
                b2.store(true, Ordering::Relaxed);
                return None;
            }
            Some(value.into())
        })
        .clean(html)
        .to_string();
    (clean, blocked.load(Ordering::Relaxed))
}

/// Replace `cid:` references in sanitised HTML (in `src="..."` and
/// `background="..."`, as ammonia writes them) with whatever `resolve`
/// returns for the Content-ID, normally a `data:` URI. References it cannot
/// resolve are left as they are (they simply do not load).
pub fn inline_cid(html: &str, mut resolve: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = find_cid_attr(rest) {
        let (before, tail) = rest.split_at(i);
        out.push_str(before);
        // tail starts at `cid:`; the value ends at the closing quote.
        let end = tail.find('"').unwrap_or(tail.len());
        let value = &tail[..end];
        let id = percent_decode(&unescape_amp(&value[4..]));
        match resolve(&id) {
            Some(uri) => out.push_str(&uri),
            None => out.push_str(value),
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// Byte offset of the next `cid:` that is the start of a `src`/`background` value.
fn find_cid_attr(s: &str) -> Option<usize> {
    let lower = s.to_ascii_lowercase();
    let mut from = 0;
    while let Some(off) = lower[from..].find("\"cid:") {
        let q = from + off;
        let head = lower[..q].trim_end_matches('=');
        if head.len() < lower[..q].len() && (head.ends_with("src") || head.ends_with("background")) {
            return Some(q + 1);
        }
        from = q + 1;
    }
    None
}

fn unescape_amp(s: &str) -> String {
    s.replace("&amp;", "&")
}

fn percent_decode(s: &str) -> String {
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_scripts_and_remote_images() {
        let (out, blocked) = sanitize_html(
            r#"<p onclick="x()">Hi</p><script>alert(1)</script><img src="https://t.example/pixel.gif"><img src="cid:logo"><a href="javascript:alert(1)">x</a><iframe src="https://e"></iframe>"#,
        );
        assert!(blocked);
        assert!(!out.contains("script"));
        assert!(!out.contains("onclick"));
        assert!(!out.contains("pixel.gif"));
        assert!(out.contains("cid:logo"));
        assert!(!out.contains("javascript"));
        assert!(!out.contains("iframe"));
    }

    #[test]
    fn inlines_cid_references() {
        let (clean, _) = sanitize_html(r#"<img src="cid:logo@x"><img src="CID:a%40b"><table><tr><td background="cid:bg">x</td></tr></table><img src="cid:missing"><p>cid:text</p>"#);
        let out = inline_cid(&clean, |id| match id {
            "logo@x" => Some("data:image/png;base64,AAA".into()),
            "a@b" => Some("data:image/gif;base64,BBB".into()),
            "bg" => Some("data:image/jpeg;base64,CCC".into()),
            _ => None,
        });
        assert!(out.contains(r#"src="data:image/png;base64,AAA""#), "{out}");
        assert!(out.contains("data:image/gif;base64,BBB"), "{out}");
        assert!(out.contains(r#"background="data:image/jpeg;base64,CCC""#), "{out}");
        assert!(out.contains(r#"src="cid:missing""#), "{out}");
        assert!(out.contains("<p>cid:text</p>"), "{out}");
    }

    #[test]
    fn blocks_remote_background_attribute() {
        let (out, blocked) = sanitize_html(r#"<table><tr><td background="https://t.example/bg.png">a</td></tr></table>"#);
        assert!(blocked);
        assert!(!out.contains("t.example"), "{out}");
    }

    #[test]
    fn keeps_layout_and_blocks_css_urls() {
        let (out, blocked) = sanitize_html(r#"<table border="0"><tr><td style="background:url(https://x/y.png)">a</td><td align="center">b</td></tr></table>"#);
        assert!(blocked);
        assert!(out.contains(r#"align="center""#));
        assert!(!out.contains("url("));
    }
}
