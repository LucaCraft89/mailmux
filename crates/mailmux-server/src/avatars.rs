//! Sender pictures: a brand logo published through BIMI, the person's
//! Gravatar, or the domain's site icon, in that order. Fetched by the server
//! (clients never contact these hosts), turned into a small PNG and cached
//! for everyone. Free-mail domains get no logo or site icon: every Gmail user
//! would otherwise show the Gmail logo.
//!
//! The hosts contacted are chosen by whoever sends the mail, so fetches only
//! go to public addresses over HTTPS (see [`HttpUpstream`]).

use std::io::Cursor;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use mailmux_store::Store;
use sha2::{Digest, Sha256};

/// Edge of the square PNG served, in pixels.
pub const SIZE: u32 = 96;
/// Largest file fetched.
const MAX_FETCH: usize = 512 * 1024;
const HIT_TTL: chrono::Duration = chrono::Duration::days(7);
const MISS_TTL: chrono::Duration = chrono::Duration::days(1);
/// Site icons smaller than this look worse than the letter circle.
const MIN_ICON: u32 = 32;

/// Domains shared by unrelated people: no brand logo or site icon.
const FREE_MAIL: &[&str] = &[
    "gmail.com", "googlemail.com", "outlook.com", "hotmail.com", "hotmail.it", "hotmail.co.uk", "live.com", "live.it",
    "msn.com", "yahoo.com", "yahoo.it", "yahoo.co.uk", "ymail.com", "icloud.com", "me.com", "mac.com", "aol.com",
    "proton.me", "protonmail.com", "pm.me", "gmx.com", "gmx.de", "gmx.net", "web.de", "mail.com", "yandex.com",
    "yandex.ru", "zoho.com", "tutanota.com", "tuta.io", "fastmail.com", "libero.it", "virgilio.it", "tiscali.it",
    "alice.it", "tim.it", "email.it", "inwind.it", "outlook.it", "laposte.net", "orange.fr", "free.fr", "t-online.de",
    "qq.com", "163.com", "naver.com", "mail.ru", "hey.com", "duck.com",
];

/// Where pictures come from. [`HttpUpstream`] in production; tests and the
/// development server use fakes.
#[async_trait::async_trait]
pub trait Upstream: Send + Sync {
    /// The `l=` logo URL of the BIMI record at `default._bimi.{domain}`.
    async fn bimi_location(&self, domain: &str) -> Option<String>;
    /// The body of a successful GET, at most [`MAX_FETCH`] bytes.
    async fn fetch(&self, url: &str) -> Option<Bytes>;
}

pub struct Avatars {
    up: Arc<dyn Upstream>,
    /// One lookup per key at a time; keys are spread over the shards.
    locks: Vec<tokio::sync::Mutex<()>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Bimi,
    Gravatar,
    Icon,
}

impl Source {
    fn name(self) -> &'static str {
        match self {
            Source::Bimi => "bimi",
            Source::Gravatar => "gravatar",
            Source::Icon => "icon",
        }
    }
}

impl Avatars {
    pub fn new(up: Arc<dyn Upstream>) -> Self {
        Self { up, locks: (0..64).map(|_| tokio::sync::Mutex::new(())).collect() }
    }

    /// The picture for `email`, if any source has one. Brand pictures (BIMI
    /// logo, site icon) only when `verified`: the message passed DMARC, so a
    /// forged sender can't borrow a brand's look.
    pub async fn lookup(&self, store: &Store, email: &str, verified: bool) -> anyhow::Result<Option<Vec<u8>>> {
        let Some((email, domain)) = normalize(email) else { return Ok(None) };
        let org = psl::domain_str(&domain).unwrap_or(&domain).to_string();
        let brand = verified && !FREE_MAIL.contains(&org.as_str());
        if brand {
            if let Some(p) = self.cached(store, &format!("bimi:{domain}"), Source::Bimi, || self.bimi(&domain, &org)).await? {
                return Ok(Some(p));
            }
        }
        let hash = hex::encode(Sha256::digest(email.as_bytes()));
        if let Some(p) = self.cached(store, &format!("gravatar:{hash}"), Source::Gravatar, || self.gravatar(&hash)).await? {
            return Ok(Some(p));
        }
        if brand {
            return self.cached(store, &format!("icon:{org}"), Source::Icon, || self.icon(&org)).await;
        }
        Ok(None)
    }

    async fn cached<F, Fut>(&self, store: &Store, key: &str, source: Source, fetch: F) -> anyhow::Result<Option<Vec<u8>>>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Option<Vec<u8>>>,
    {
        let fresh = |c: &mailmux_store::avatars::CachedAvatar| {
            let ttl = if c.png.is_some() { HIT_TTL } else { MISS_TTL };
            chrono::Utc::now() - c.fetched_at < ttl
        };
        if let Some(c) = store.avatar_cached(key).await? {
            if fresh(&c) {
                return Ok(c.png);
            }
        }
        let shard = usize::from(Sha256::digest(key.as_bytes())[0]) % self.locks.len();
        let _g = self.locks[shard].lock().await;
        // Someone else may have fetched it while this one waited.
        if let Some(c) = store.avatar_cached(key).await? {
            if fresh(&c) {
                return Ok(c.png);
            }
        }
        let png = fetch().await;
        store.put_avatar(key, png.as_deref(), png.as_ref().map(|_| source.name())).await?;
        Ok(png)
    }

    async fn bimi(&self, domain: &str, org: &str) -> Option<Vec<u8>> {
        let mut tried = Vec::new();
        for d in [domain, org] {
            if tried.contains(&d) {
                continue;
            }
            tried.push(d);
            if let Some(loc) = self.up.bimi_location(d).await {
                if !loc.starts_with("https://") {
                    return None;
                }
                let svg = self.up.fetch(&loc).await?;
                return svg_to_png(&svg);
            }
        }
        None
    }

    async fn gravatar(&self, hash: &str) -> Option<Vec<u8>> {
        let body = self.up.fetch(&format!("https://gravatar.com/avatar/{hash}?s={SIZE}&d=404")).await?;
        raster_to_png(&body, 1)
    }

    async fn icon(&self, org: &str) -> Option<Vec<u8>> {
        for url in [
            format!("https://{org}/apple-touch-icon.png"),
            format!("https://www.{org}/apple-touch-icon.png"),
            format!("https://{org}/favicon.ico"),
            format!("https://www.{org}/favicon.ico"),
        ] {
            if let Some(png) = self.up.fetch(&url).await.and_then(|b| raster_to_png(&b, MIN_ICON)) {
                return Some(png);
            }
        }
        None
    }
}

/// Lower-cased address and its domain, if it looks like one.
fn normalize(email: &str) -> Option<(String, String)> {
    let email = email.trim().to_ascii_lowercase();
    let (local, domain) = email.rsplit_once('@')?;
    let ok = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '.';
    if local.is_empty() || email.len() > 254 || !domain.contains('.') || !domain.chars().all(ok) || domain.starts_with('.') {
        return None;
    }
    let domain = domain.trim_end_matches('.').to_string();
    Some((email, domain))
}

/// The `l=` tag of a BIMI TXT record.
pub fn parse_bimi(txt: &str) -> Option<String> {
    let mut tags = txt.split(';').map(str::trim);
    if !tags.next()?.eq_ignore_ascii_case("v=BIMI1") {
        return None;
    }
    tags.find_map(|t| t.strip_prefix("l=").map(str::trim)).filter(|l| !l.is_empty()).map(String::from)
}

fn encode_png(img: &image::DynamicImage) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
    Some(out)
}

/// Decodes a PNG/JPEG/GIF/WebP/ICO (no larger than 4096 px a side) and
/// crops it to a [`SIZE`] square. None if it is smaller than `min`.
pub fn raster_to_png(bytes: &[u8], min: u32) -> Option<Vec<u8>> {
    let mut r = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 << 20);
    r.limits(limits);
    let img = r.decode().ok()?;
    if img.width() < min || img.height() < min {
        return None;
    }
    encode_png(&img.resize_to_fill(SIZE, SIZE, image::imageops::FilterType::Lanczos3))
}

/// Renders an SVG logo centred on a transparent [`SIZE`] square. External
/// files and fonts are never loaded.
pub fn svg_to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).ok()?;
    let size = tree.size();
    let scale = SIZE as f32 / size.width().max(size.height());
    let (dx, dy) = ((SIZE as f32 - size.width() * scale) / 2.0, (SIZE as f32 - size.height() * scale) / 2.0);
    let mut pixmap = tiny_skia::Pixmap::new(SIZE, SIZE)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale).post_translate(dx, dy), &mut pixmap.as_mut());
    pixmap.encode_png().ok()
}

// ---- Fetching from the internet ----

/// Whether `ip` is a public internet address (not loopback, private,
/// link-local, shared, documentation, multicast or reserved).
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_v4(v4);
            }
            let s = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // unique local
                || (s[0] & 0xffc0) == 0xfe80 // link local
                || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
                || (s[0] == 0x64 && s[1] == 0xff9b) // NAT64
                || s[0] == 0x2002) // 6to4
        }
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // shared 100.64/10
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 198 && (o[1] & 0xfe) == 18) // benchmarking
        || o[0] >= 240)
}

/// Resolves names for the avatar client, keeping only public addresses.
pub(crate) struct PublicOnly;

impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let addrs: Vec<SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.filter(|a| is_public(a.ip())).collect();
            if addrs.is_empty() {
                return Err("no public address".into());
            }
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Only `https://` URLs with a host name (an address literal would skip the
/// resolver's check).
fn allowed_url(u: &url::Url) -> bool {
    u.scheme() == "https" && matches!(u.host(), Some(url::Host::Domain(_)))
}

/// The real thing: DNS for BIMI records, HTTPS to public addresses only.
pub struct HttpUpstream {
    http: reqwest::Client,
    dns: hickory_resolver::TokioResolver,
}

impl HttpUpstream {
    pub fn new() -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .user_agent("Mailmux avatar fetcher")
            .https_only(true)
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(6))
            .dns_resolver(Arc::new(PublicOnly))
            .redirect(reqwest::redirect::Policy::custom(|a| {
                if a.previous().len() >= 3 || !allowed_url(a.url()) {
                    a.stop()
                } else {
                    a.follow()
                }
            }))
            .build()?;
        // The system's resolvers, else Google's (as before 0.26).
        let dns = match hickory_resolver::TokioResolver::builder_tokio().and_then(|b| b.build()) {
            Ok(r) => r,
            Err(_) => hickory_resolver::Resolver::builder_with_config(
                hickory_resolver::config::ResolverConfig::udp_and_tcp(&hickory_resolver::config::GOOGLE),
                hickory_resolver::net::runtime::TokioRuntimeProvider::default(),
            )
            .build()?,
        };
        Ok(Self { http, dns })
    }
}

#[async_trait::async_trait]
impl Upstream for HttpUpstream {
    async fn bimi_location(&self, domain: &str) -> Option<String> {
        let txt = self.dns.txt_lookup(format!("default._bimi.{domain}.")).await.ok()?;
        txt.answers().iter().find_map(|r| match &r.data {
            hickory_resolver::proto::rr::RData::TXT(t) => {
                let s: String = t.txt_data.iter().map(|d| String::from_utf8_lossy(d)).collect();
                parse_bimi(&s)
            }
            _ => None,
        })
    }

    async fn fetch(&self, url: &str) -> Option<Bytes> {
        let u = url::Url::parse(url).ok()?;
        if !allowed_url(&u) {
            return None;
        }
        let mut res = self.http.get(u).send().await.ok()?;
        if res.status() != reqwest::StatusCode::OK || res.content_length().is_some_and(|n| n as usize > MAX_FETCH) {
            return None;
        }
        let mut body = Vec::new();
        while let Some(chunk) = res.chunk().await.ok()? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_FETCH {
                return None;
            }
        }
        Some(body.into())
    }
}

/// Development only (`MAILMUX_DEV_AVATAR_DIR`): serves `{dir}/{host}/{path}`
/// for any URL, and a BIMI record for domains with `{dir}/{domain}/bimi.svg`.
#[cfg(debug_assertions)]
pub struct DirUpstream(pub std::path::PathBuf);

#[cfg(debug_assertions)]
#[async_trait::async_trait]
impl Upstream for DirUpstream {
    async fn bimi_location(&self, domain: &str) -> Option<String> {
        self.0.join(domain).join("bimi.svg").exists().then(|| format!("https://{domain}/bimi.svg"))
    }

    async fn fetch(&self, url: &str) -> Option<Bytes> {
        let u = url::Url::parse(url).ok()?;
        let path = u.path().trim_start_matches('/');
        if path.split('/').any(|p| p == ".." || p.is_empty()) {
            return None;
        }
        tokio::fs::read(self.0.join(u.host_str()?).join(path)).await.ok().map(Bytes::from)
    }
}

/// Picks the upstream for this server.
pub fn upstream() -> anyhow::Result<Arc<dyn Upstream>> {
    #[cfg(debug_assertions)]
    if let Ok(dir) = std::env::var("MAILMUX_DEV_AVATAR_DIR") {
        tracing::warn!(%dir, "avatars come from a local directory (development)");
        return Ok(Arc::new(DirUpstream(dir.into())));
    }
    Ok(Arc::new(HttpUpstream::new()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake {
        bimi: HashMap<String, String>,
        files: HashMap<String, Vec<u8>>,
        fetched: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait::async_trait]
    impl Upstream for Fake {
        async fn bimi_location(&self, domain: &str) -> Option<String> {
            self.bimi.get(domain).cloned()
        }
        async fn fetch(&self, url: &str) -> Option<Bytes> {
            self.fetched.lock().unwrap().push(url.to_string());
            self.files.get(url).map(|b| Bytes::from(b.clone()))
        }
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        encode_png(&image::DynamicImage::new_rgb8(w, h)).unwrap()
    }

    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 5"><rect width="10" height="5" fill="#e53935"/></svg>"##;

    fn size_of(p: &[u8]) -> (u32, u32) {
        let i = image::load_from_memory(p).unwrap();
        (i.width(), i.height())
    }

    #[test]
    fn public_addresses_only() {
        for ip in ["127.0.0.1", "10.1.2.3", "192.168.1.1", "172.16.0.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "::1", "fd00::1", "fe80::1", "::ffff:10.0.0.1", "255.255.255.255"] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "140.82.112.3", "2606:4700::1111"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        let ok = |s: &str| allowed_url(&url::Url::parse(s).unwrap());
        assert!(ok("https://example.com/a.svg"));
        assert!(!ok("http://example.com/a.svg"));
        assert!(!ok("https://10.0.0.1/a.svg"));
        assert!(!ok("https://[::1]/a.svg"));
    }

    #[test]
    fn bimi_records_and_addresses_parse() {
        assert_eq!(parse_bimi("v=BIMI1; l=https://x.com/l.svg; a=;").as_deref(), Some("https://x.com/l.svg"));
        assert_eq!(parse_bimi("v=BIMI1; l=;"), None);
        assert_eq!(parse_bimi("v=spf1 -all"), None);
        assert_eq!(normalize(" Bob@Mail.Example.COM ").unwrap(), ("bob@mail.example.com".into(), "mail.example.com".into()));
        assert!(normalize("nobody").is_none());
        assert!(normalize("a@b/../c.com").is_none());
    }

    #[test]
    fn images_become_small_squares() {
        assert_eq!(size_of(&svg_to_png(SVG.as_bytes()).unwrap()), (SIZE, SIZE));
        assert_eq!(size_of(&raster_to_png(&png(180, 120), MIN_ICON).unwrap()), (SIZE, SIZE));
        assert!(raster_to_png(&png(16, 16), MIN_ICON).is_none());
        assert!(raster_to_png(b"not an image", 1).is_none());
        assert!(svg_to_png(b"<svg").is_none());
    }

    async fn avatars(f: Fake) -> (Avatars, Store) {
        let url = std::env::var("MAILMUX_TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://mailmux:mailmux@localhost/mailmux".into());
        let store = Store::connect(&url, 5).await.unwrap();
        store.migrate().await.unwrap();
        (Avatars::new(Arc::new(f)), store)
    }

    #[tokio::test]
    #[ignore = "needs Postgres"]
    async fn sources_in_order_and_cached() {
        let d = uuid::Uuid::new_v4().simple().to_string();
        let brand = format!("{d}.com");
        let mut f = Fake::default();
        f.bimi.insert(brand.clone(), format!("https://{brand}/logo.svg"));
        f.files.insert(format!("https://{brand}/logo.svg"), SVG.into());
        let icon_only = format!("{d}-shop.it");
        f.files.insert(format!("https://www.{icon_only}/apple-touch-icon.png"), png(180, 180));
        let person = format!("ann@{d}-free.org");
        let hash = hex::encode(Sha256::digest(person.as_bytes()));
        f.files.insert(format!("https://gravatar.com/avatar/{hash}?s=96&d=404"), png(96, 96));
        let fetched = f.fetched.clone();
        let (a, store) = avatars(f).await;

        // BIMI wins (a subdomain sender finds the organisation's record).
        assert!(a.lookup(&store, &format!("news@mail.{brand}"), true).await.unwrap().is_some());
        // Gravatar for the person; site icon for the shop.
        assert!(a.lookup(&store, &person, true).await.unwrap().is_some());
        assert!(a.lookup(&store, &format!("orders@{icon_only}"), true).await.unwrap().is_some());
        // An unverified sender gets no brand picture, only the person's own.
        assert!(a.lookup(&store, &format!("news@mail.{brand}"), false).await.unwrap().is_none());
        assert!(a.lookup(&store, &format!("orders@{icon_only}"), false).await.unwrap().is_none());
        assert!(a.lookup(&store, &person, false).await.unwrap().is_some());
        // Nothing anywhere: the letter circle, and the miss is remembered.
        let nobody = format!("x@{d}-none.net");
        assert!(a.lookup(&store, &nobody, true).await.unwrap().is_none());
        let before = fetched.lock().unwrap().len();
        assert!(a.lookup(&store, &nobody, true).await.unwrap().is_none());
        assert!(a.lookup(&store, &format!("news@mail.{brand}"), true).await.unwrap().is_some());
        assert_eq!(fetched.lock().unwrap().len(), before, "cached lookups fetch nothing");
    }

    #[tokio::test]
    #[ignore = "needs Postgres"]
    async fn free_mail_gets_no_logo_or_icon() {
        let mut f = Fake::default();
        f.bimi.insert("gmail.com".into(), "https://gmail.com/logo.svg".into());
        f.files.insert("https://gmail.com/logo.svg".into(), SVG.into());
        f.files.insert("https://gmail.com/apple-touch-icon.png".into(), png(180, 180));
        let (a, store) = avatars(f).await;
        let who = format!("{}@gmail.com", uuid::Uuid::new_v4().simple());
        assert!(a.lookup(&store, &who, true).await.unwrap().is_none());
    }
}
