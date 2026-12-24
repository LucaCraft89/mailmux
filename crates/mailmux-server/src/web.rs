//! Requests to addresses found in mail: remote images and one-click
//! unsubscribe; also the documents AI assistants publish about themselves.
//! Made by the server, so senders learn nothing about the
//! reader's device or network, and only ever to public addresses.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use futures::StreamExt;
use reqwest::{StatusCode, Url};

use crate::avatars::PublicOnly;

const MAX_IMAGES: usize = 100;
const MAX_IMAGE: usize = 5 << 20;
const MAX_TOTAL: usize = 20 << 20;
const PARALLEL: usize = 8;
const MAX_JSON: usize = 64 << 10;
const MAX_KEY: usize = 1 << 20;
/// For all of a message's images; those still missing are left out.
const IMAGES_LIMIT: Duration = Duration::from_secs(15);

/// Web addresses with a host name (an address literal would skip the
/// resolver's check) on the usual ports.
fn allowed(u: &Url) -> bool {
    matches!(u.scheme(), "http" | "https")
        && matches!(u.host(), Some(url::Host::Domain(_)))
        && u.port().is_none()
        && u.username().is_empty()
        && u.password().is_none()
}

pub struct Web {
    images: reqwest::Client,
    post: reqwest::Client,
    allowed: fn(&Url) -> bool,
}

impl Web {
    pub fn new() -> anyhow::Result<Self> {
        let base = || {
            reqwest::Client::builder()
                .user_agent("Mozilla/5.0 (compatible; Mailmux)")
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(12))
                .dns_resolver(Arc::new(PublicOnly))
        };
        let images = base()
            .redirect(reqwest::redirect::Policy::custom(|a| {
                if a.previous().len() >= 5 || !allowed(a.url()) {
                    a.stop()
                } else {
                    a.follow()
                }
            }))
            .build()?;
        // RFC 8058: the sender must answer the POST itself.
        let post = base().redirect(reqwest::redirect::Policy::none()).build()?;
        Ok(Self { images, post, allowed })
    }

    /// Fetches the images at `urls` as `data:` URIs, by position in the
    /// list. Ones that fail, are too large or are not raster images are
    /// left out.
    pub async fn images(&self, urls: &[String]) -> HashMap<usize, String> {
        let mut jobs = futures::stream::iter(urls.iter().take(MAX_IMAGES).cloned().enumerate())
            .map(|(i, u): (usize, String)| async move { (i, self.image(&u).await) })
            .buffer_unordered(PARALLEL);
        let mut out = HashMap::new();
        let mut total = 0;
        let end = tokio::time::Instant::now() + IMAGES_LIMIT;
        while let Ok(Some((i, got))) = tokio::time::timeout_at(end, jobs.next()).await {
            let Some((mime, bytes)) = got else { continue };
            total += bytes.len();
            if total > MAX_TOTAL {
                break;
            }
            out.insert(i, format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)));
        }
        out
    }

    async fn image(&self, url: &str) -> Option<(&'static str, Vec<u8>)> {
        let u = Url::parse(url).ok().filter(self.allowed)?;
        let mut res = self.images.get(u).send().await.ok()?;
        if res.status() != StatusCode::OK || res.content_length().is_some_and(|n| n as usize > MAX_IMAGE) {
            return None;
        }
        let mut body = Vec::new();
        while let Some(chunk) = res.chunk().await.ok()? {
            if body.len() + chunk.len() > MAX_IMAGE {
                return None;
            }
            body.extend_from_slice(&chunk);
        }
        // By content, whatever the server claims: never SVG or HTML.
        let mime = match image::guess_format(&body).ok()? {
            image::ImageFormat::Png => "image/png",
            image::ImageFormat::Jpeg => "image/jpeg",
            image::ImageFormat::Gif => "image/gif",
            image::ImageFormat::WebP => "image/webp",
            image::ImageFormat::Bmp => "image/bmp",
            image::ImageFormat::Avif => "image/avif",
            _ => return None,
        };
        Some((mime, body))
    }

    /// The JSON document at exactly this address: no redirects.
    pub async fn json(&self, url: Url) -> Option<serde_json::Value> {
        let body = self.file(url, "application/json", MAX_JSON).await?;
        serde_json::from_slice(&body).ok()
    }

    /// The OpenPGP key file at exactly this https address: no redirects.
    pub async fn key(&self, url: Url) -> Option<Vec<u8>> {
        let url = Some(url).filter(|u| u.scheme() == "https" || cfg!(test))?;
        self.file(url, "application/octet-stream, application/pgp-keys;q=0.9, */*;q=0.1", MAX_KEY).await
    }

    async fn file(&self, url: Url, accept: &str, max: usize) -> Option<Vec<u8>> {
        let u = Some(url).filter(self.allowed)?;
        let mut res = self.post.get(u).header("Accept", accept).send().await.ok()?;
        if res.status() != StatusCode::OK {
            return None;
        }
        let mut body = Vec::new();
        while let Some(chunk) = res.chunk().await.ok()? {
            if body.len() + chunk.len() > max {
                return None;
            }
            body.extend_from_slice(&chunk);
        }
        Some(body)
    }

    /// One-click unsubscribe (RFC 8058). True when the sender accepted it.
    pub async fn unsubscribe(&self, url: &str) -> bool {
        let Some(u) = Url::parse(url).ok().filter(|u| one_click_url(u) || cfg!(test)).filter(self.allowed) else {
            return false;
        };
        let sent = self
            .post
            .post(u)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body("List-Unsubscribe=One-Click")
            .send()
            .await;
        match sent {
            Ok(r) => r.status().is_success(),
            Err(e) => {
                tracing::debug!(error = %e.without_url(), "one-click unsubscribe failed");
                false
            }
        }
    }
}

fn one_click_url(u: &Url) -> bool {
    u.scheme() == "https"
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::response::{IntoResponse, Redirect};
    use axum::routing::{get, post};

    #[test]
    fn only_plain_public_looking_addresses() {
        let ok = |s: &str| allowed(&Url::parse(s).unwrap());
        assert!(ok("https://img.example/a.png?x=1") && ok("http://img.example/a.png"));
        for bad in ["https://127.0.0.1/a", "http://[::1]/", "https://a.example:8443/", "ftp://a.example/", "https://u:p@a.example/"] {
            assert!(!ok(bad), "{bad}");
        }
    }

    #[tokio::test]
    async fn images_by_content_and_one_click_without_redirects() {
        const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";
        let app = axum::Router::new()
            .route("/a.gif", get(|| async { GIF }))
            .route("/moved", get(|| async { Redirect::temporary("/a.gif") }))
            .route("/x.svg", get(|| async { ([("content-type", "image/png")], "<svg xmlns='http://www.w3.org/2000/svg'/>") }))
            .route("/big", get(|| async { [GIF, &vec![0u8; MAX_IMAGE]].concat() }))
            .route("/doc", get(|| async { "{\"a\":1}" }))
            .route("/doc-moved", get(|| async { Redirect::temporary("/doc") }))
            .route("/doc-big", get(|| async { format!("\"{}\"", "x".repeat(MAX_JSON)) }))
            .route("/unsub", post(|b: String| async move { if b == "List-Unsubscribe=One-Click" { StatusCode::OK } else { StatusCode::BAD_REQUEST } }))
            .route("/unsub-moved", post(|| async { Redirect::to("/a.gif").into_response() }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await });

        let http = reqwest::Client::new();
        let post = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
        let web = Web { images: http, post, allowed: |_| true };
        let urls: Vec<String> = ["/a.gif", "/x.svg", "/moved", "/big", "/gone"].iter().map(|p| format!("{base}{p}")).collect();
        let got = web.images(&urls).await;
        let mut keys: Vec<_> = got.keys().copied().collect();
        keys.sort();
        assert_eq!(keys, [0, 2]);
        assert!(got[&0].starts_with("data:image/gif;base64,R0lGODlh"));
        assert!(web.unsubscribe(&format!("{base}/unsub")).await);
        assert!(!web.unsubscribe(&format!("{base}/unsub-moved")).await);

        let doc = |p: &str| Url::parse(&format!("{base}{p}")).unwrap();
        assert_eq!(web.json(doc("/doc")).await.unwrap()["a"], 1);
        for bad in ["/doc-moved", "/doc-big", "/a.gif", "/gone"] {
            assert!(web.json(doc(bad)).await.is_none(), "{bad}");
        }
        assert!(Web::new().unwrap().json(doc("/doc")).await.is_none());

        // The real client goes nowhere near this machine.
        assert!(Web::new().unwrap().images(&urls).await.is_empty());
    }
}
