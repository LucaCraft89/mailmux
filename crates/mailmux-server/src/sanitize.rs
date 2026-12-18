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
        .add_generic_attributes(["style", "align", "bgcolor", "width", "height", "valign", "class", "dir"].iter().copied())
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
    fn keeps_layout_and_blocks_css_urls() {
        let (out, blocked) = sanitize_html(r#"<table border="0"><tr><td style="background:url(https://x/y.png)">a</td><td align="center">b</td></tr></table>"#);
        assert!(blocked);
        assert!(out.contains(r#"align="center""#));
        assert!(!out.contains("url("));
    }
}
