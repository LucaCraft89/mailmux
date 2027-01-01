//! Whether sent mail was opened: a picture in it that the recipient's mail
//! program loads from here. Programs that load every picture on their own are
//! told apart as far as they can be; no address is kept.

use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, Method};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{TimeDelta, Utc};
use mailmux_core::MessageId;
use mailmux_store::{messages, tracking};
use uuid::Uuid;

use super::auth::AuthUser;
use crate::config::Config;
use crate::error::ApiResult;
use crate::state::{AppState, Event};

/// A transparent 1x1 GIF.
const PICTURE: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x01D\x00;";

/// Nobody has received and opened a mail sooner than this; filters that load
/// its pictures have.
const TOO_SOON: TimeDelta = TimeDelta::seconds(10);

/// Where the pictures are, when others can reach this server.
fn base(cfg: &Config) -> Option<String> {
    let base = cfg.public_url.as_deref()?.trim().trim_end_matches('/');
    let url = url::Url::parse(base).ok().filter(|u| u.scheme() == "https")?;
    let outside = match url.host()? {
        url::Host::Domain(d) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            d.contains('.') && ![".local", ".localhost", ".lan", ".internal", ".home.arpa", ".test"].iter().any(|s| d.ends_with(s))
        }
        url::Host::Ipv4(a) => !(a.is_private() || a.is_loopback() || a.is_link_local()),
        url::Host::Ipv6(a) => !(a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local()),
    };
    outside.then(|| base.to_string())
}

pub fn available(cfg: &Config) -> bool {
    base(cfg).is_some()
}

/// A picture for one message, if they can be used at all.
pub struct Picture {
    pub token: String,
    url: String,
}

impl Picture {
    pub fn new(cfg: &Config) -> Option<Self> {
        let token = Uuid::new_v4().simple().to_string();
        Some(Self { url: format!("{}/api/v1/pictures/{token}.gif", base(cfg)?), token })
    }

    /// The HTML of a message with the picture at its end.
    pub fn put_in(&self, html: Option<&str>, text: &str) -> String {
        let img = format!(r#"<img src="{}" width="1" height="1" alt="">"#, self.url);
        match html {
            Some(h) => {
                let end = h.to_ascii_lowercase().rfind("</body").unwrap_or(h.len());
                format!("{}{img}{}", &h[..end], &h[end..])
            }
            None => {
                let text = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                format!(r#"<div style="white-space:pre-wrap">{text}</div>{img}"#)
            }
        }
    }
}

/// Did a program load the picture on its own, and which kind was it?
fn loader(agent: &str, referer: &str, after: TimeDelta) -> (bool, &'static str) {
    let a = agent.trim().to_ascii_lowercase();
    // These two fetch a picture when the mail is shown.
    if a.contains("googleimageproxy") {
        return (false, "gmail");
    }
    if a.contains("yahoomailproxy") {
        return (false, "yahoo");
    }
    // Gmail looks at some mail beforehand, dressed up as an old browser.
    if a.contains("edge/12.246") || referer.to_ascii_lowercase().contains("://mail.google.com") {
        return (true, "gmail");
    }
    // Apple Mail's privacy protection loads all pictures, opened or not.
    if a == "mozilla/5.0" {
        return (true, "apple");
    }
    const PROGRAMS: [&str; 17] = [
        "bot", "crawl", "spider", "scan", "curl", "wget", "python", "java/", "go-http-client", "okhttp", "libwww", "headless", "preview",
        "barracuda", "proofpoint", "mimecast", "symantec",
    ];
    if !a.contains("mozilla/") && !a.contains("outlook") && !a.contains("thunderbird") || PROGRAMS.iter().any(|p| a.contains(p)) || after < TOO_SOON {
        return (true, "scanner");
    }
    (false, "other")
}

/// The picture, for whoever asks. It looks the same whatever the name.
pub async fn picture(State(st): State<AppState>, method: Method, headers: HeaderMap, Path(name): Path<String>) -> Response {
    let token = name.strip_suffix(".gif").unwrap_or(&name);
    if method == Method::GET && token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        let text = |h| headers.get(h).and_then(|v| v.to_str().ok()).unwrap_or_default();
        if let Err(e) = note(&st, token, text(header::USER_AGENT), text(header::REFERER)).await {
            tracing::warn!(error = ?e, "an opened message was not noted");
        }
    }
    ([(header::CONTENT_TYPE, "image/gif"), (header::CACHE_CONTROL, "no-store, private")], PICTURE).into_response()
}

async fn note(st: &AppState, token: &str, agent: &str, referer: &str) -> ApiResult<()> {
    let mut tx = st.store.system_tx().await?;
    let Some((user, sent_at)) = tracking::find(&mut tx, token).await? else { return Ok(()) };
    let (auto, by) = loader(agent, referer, Utc::now() - sent_at);
    let news = tracking::loaded(&mut tx, user, token, auto, by).await?;
    tx.commit().await?;
    if news {
        st.notify(user, Event::Changed { seq_hint: None });
    }
    Ok(())
}

/// What is known about a message the user sent; `null` without a picture.
pub async fn opens(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Option<tracking::Opens>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let m = messages::get_message(&mut tx, MessageId(id)).await?;
    Ok(Json(match &m.message_id_hdr {
        Some(h) => tracking::of(&mut tx, h).await?,
        None => None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(url: &str) -> bool {
        available(&Config { public_url: Some(url.into()), ..Config::default() })
    }

    #[test]
    fn only_where_others_can_reach_it() {
        assert!(!available(&Config::default()));
        for no in ["http://mail.example.com", "https://localhost:8080", "https://nas", "https://nas.local", "https://192.168.1.5", "https://[::1]", "x"] {
            assert!(!at(no), "{no}");
        }
        for yes in ["https://mail.example.com", "https://mail.example.com/mailmux/", "https://9.9.9.9"] {
            assert!(at(yes), "{yes}");
        }
    }

    #[test]
    fn goes_at_the_end_of_the_message() {
        let p = Picture { token: "t".into(), url: "https://x.example/p.gif".into() };
        assert_eq!(p.put_in(Some("<body><p>Hi</p></BODY></html>"), ""), r#"<body><p>Hi</p><img src="https://x.example/p.gif" width="1" height="1" alt=""></BODY></html>"#);
        assert!(p.put_in(Some("<p>Hi</p>"), "").starts_with("<p>Hi</p><img"));
        assert!(p.put_in(None, "a <b> & c\nd").starts_with("<div style=\"white-space:pre-wrap\">a &lt;b&gt; &amp; c\nd</div><img"));
    }

    #[test]
    fn programs_are_told_from_readers() {
        let (now, later) = (TimeDelta::seconds(3), TimeDelta::minutes(5));
        let gmail = "Mozilla/5.0 (Windows NT 5.1; rv:11.0) Gecko Firefox/11.0 (via ggpht.com GoogleImageProxy)";
        let early = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/42.0.2311.135 Safari/537.36 Edge/12.246 Mozilla/5.0";
        let firefox = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Thunderbird/140.0";
        assert_eq!(loader(gmail, "", now), (false, "gmail"));
        assert_eq!(loader("YahooMailProxy; https://help.yahoo.com/kb/yahoo-mail-proxy-SLN28749.html", "", later), (false, "yahoo"));
        assert_eq!(loader(early, "", later), (true, "gmail"));
        assert_eq!(loader(firefox, "http://mail.google.com/", later), (true, "gmail"));
        assert_eq!(loader("Mozilla/5.0", "", later), (true, "apple"));
        assert_eq!(loader(firefox, "", later), (false, "other"));
        assert_eq!(loader(firefox, "", now), (true, "scanner"));
        assert_eq!(loader("Microsoft Office/16.0 (Windows NT 10.0; Microsoft Outlook 16.0; Pro)", "", later), (false, "other"));
        for program in ["", "curl/8.5", "Mozilla/5.0 (compatible; SomeBot/2.1)", "Mozilla/5.0 (X11) HeadlessChrome/140.0", "Python-urllib/3.13"] {
            assert_eq!(loader(program, "", later), (true, "scanner"), "{program}");
        }
    }
}
