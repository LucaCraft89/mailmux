//! Reads address books from CardDAV servers (Nextcloud, Radicale, Baikal,
//! iCloud, Fastmail...) into the contacts. One way: nothing is ever written
//! to the server. `caldav.rs` shares the client.

use std::collections::BTreeMap;
use std::time::Duration;

use mailmux_core::UserId;
use mailmux_store::carddav::{self as store, Source};
use mailmux_store::StoreError;
use reqwest::{Method, StatusCode, Url};
use tokio::sync::watch;

use crate::keys::carddav_aad;
use crate::state::AppState;

const TICK: Duration = Duration::from_secs(5 * 60);
/// A whole sync, every request included.
const SYNC_LIMIT: Duration = Duration::from_secs(10 * 60);
/// Cards asked for in one request.
const BATCH: usize = 50;
/// Largest answer read (cards carry photos).
const MAX_BODY: usize = 64 * 1024 * 1024;
const MAX_CARDS: usize = 20_000;
const MAX_NAME: usize = 200;

const DAV: &str = "DAV:";
const CARD: &str = "urn:ietf:params:xml:ns:carddav";
const CAL: &str = "urn:ietf:params:xml:ns:caldav";
const CS: &str = "http://calendarserver.org/ns/";

/// What went wrong, as the code the app shows a message for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DavError {
    #[error("carddav_url")]
    Url,
    #[error("carddav_auth")]
    Auth,
    #[error("carddav_unreachable")]
    Unreachable,
    #[error("carddav_not_found")]
    NotFound,
    #[error("carddav_too_large")]
    TooLarge,
    #[error("carddav_server")]
    Server,
    /// The user may not write there.
    #[error("carddav_refused")]
    Refused,
}

/// The address the user typed, tidied: https unless it says otherwise, no
/// credentials, query or fragment. Plain http only to this machine.
pub fn parse_url(typed: &str) -> Result<Url, DavError> {
    let t = typed.trim();
    let full = if t.contains("://") { t.to_string() } else { format!("https://{t}") };
    let mut u = Url::parse(&full).map_err(|_| DavError::Url)?;
    if !u.username().is_empty() || u.password().is_some() || !secure(&u) {
        return Err(DavError::Url);
    }
    u.set_query(None);
    u.set_fragment(None);
    Ok(u)
}

/// https, or plain http to this machine.
pub(crate) fn secure(u: &Url) -> bool {
    match u.scheme() {
        "https" => u.has_host(),
        "http" => match u.host() {
            Some(url::Host::Domain(d)) => d == "localhost",
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        },
        _ => false,
    }
}

/// May the password go to `to`, reached from `from` by a redirect or a
/// link? Only on the same host or within the same organisation (iCloud
/// hands out pNN-contacts.icloud.com), never without encryption.
fn may_follow(from: &Url, to: &Url) -> bool {
    if !secure(to) {
        return false;
    }
    match (from.host(), to.host()) {
        (Some(a), Some(b)) if a == b => true,
        (Some(url::Host::Domain(a)), Some(url::Host::Domain(b))) => {
            // Names without a public suffix (nas.lan) must match in full.
            psl::domain(a.as_bytes()).is_some_and(|d| d.suffix().is_known())
                && psl::domain_str(a) == psl::domain_str(b)
        }
        _ => false,
    }
}

pub(crate) struct Client {
    http: reqwest::Client,
    login: Login,
    base: Url,
}

enum Login {
    Password(String, String),
    /// An OAuth access token (Google).
    Token(String),
}

#[derive(Debug, Default)]
pub(crate) struct Response {
    pub(crate) href: String,
    status: Option<u16>,
    collection: bool,
    addressbook: bool,
    principal: Option<String>,
    home: Option<String>,
    ctag: Option<String>,
    card: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) etag: Option<String>,
    pub(crate) calendar: bool,
    pub(crate) calendar_home: Option<String>,
    /// False when a calendar says it is for other things (tasks).
    pub(crate) takes_events: bool,
    /// False when the server says the user may not add to it.
    pub(crate) writable: bool,
    /// Calendar data.
    pub(crate) events: Option<String>,
}

struct Book {
    url: Url,
    ctag: Option<String>,
}

impl Client {
    pub(crate) fn new(base: Url, username: &str, password: &str) -> Result<Self, DavError> {
        Self::with(base, Login::Password(username.into(), password.into()))
    }

    pub(crate) fn with_token(base: Url, token: String) -> Result<Self, DavError> {
        Self::with(base, Login::Token(token))
    }

    fn with(base: Url, login: Login) -> Result<Self, DavError> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("mailmux/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            // Followed by hand: only where the password may go.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| DavError::Server)?;
        Ok(Self { http, login, base })
    }

    /// The link `href` found at `at`, if the password may go there.
    pub(crate) fn link(&self, at: &Url, href: &str) -> Result<Url, DavError> {
        let u = at.join(href.trim()).map_err(|_| DavError::Server)?;
        if may_follow(&self.base, &u) { Ok(u) } else { Err(DavError::Server) }
    }

    /// `Ok(None)`: the server has nothing of the kind there.
    pub(crate) async fn ask(&self, method: &str, url: &Url, depth: &str, body: &str) -> Result<Option<(Url, Vec<Response>)>, DavError> {
        let mut url = url.clone();
        for _ in 0..6 {
            let mut res = self
                .request(Method::from_bytes(method.as_bytes()).expect("a valid method"), url.clone())
                .header("Depth", depth)
                .header("Content-Type", "application/xml; charset=utf-8")
                .body(format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n{body}"))
                .send()
                .await
                .map_err(|e| {
                    tracing::debug!(error = %e.without_url(), "DAV request failed");
                    DavError::Unreachable
                })?;
            let status = res.status();
            if matches!(status.as_u16(), 301 | 302 | 307 | 308) {
                let to = res.headers().get("location").and_then(|v| v.to_str().ok()).ok_or(DavError::Server)?;
                url = self.link(&url, to)?;
                continue;
            }
            match status {
                StatusCode::MULTI_STATUS => {}
                StatusCode::UNAUTHORIZED => return Err(DavError::Auth),
                s if s.is_server_error() || s == StatusCode::TOO_MANY_REQUESTS => return Err(DavError::Server),
                _ => return Ok(None),
            }
            let mut raw = Vec::new();
            while let Some(chunk) = res.chunk().await.map_err(|_| DavError::Unreachable)? {
                if raw.len() + chunk.len() > MAX_BODY {
                    return Err(DavError::TooLarge);
                }
                raw.extend_from_slice(&chunk);
            }
            let list = tokio::task::spawn_blocking(move || multistatus(&String::from_utf8_lossy(&raw)))
                .await
                .map_err(|_| DavError::Server)??;
            return Ok(Some((url, list)));
        }
        Err(DavError::Server)
    }

    async fn look(&self, url: &Url, depth: &str) -> Result<Option<(Url, Vec<Response>)>, DavError> {
        const PROPS: &str = r#"<d:propfind xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:carddav" xmlns:k="urn:ietf:params:xml:ns:caldav" xmlns:s="http://calendarserver.org/ns/"><d:prop><d:resourcetype/><d:displayname/><d:current-user-principal/><d:current-user-privilege-set/><c:addressbook-home-set/><k:calendar-home-set/><k:supported-calendar-component-set/><s:getctag/></d:prop></d:propfind>"#;
        self.ask("PROPFIND", url, depth, PROPS).await
    }

    pub(crate) fn request(&self, method: Method, url: Url) -> reqwest::RequestBuilder {
        let req = self.http.request(method, url);
        match &self.login {
            Login::Password(user, password) => req.basic_auth(user, Some(password)),
            Login::Token(t) => req.bearer_auth(t),
        }
    }

    async fn books(&self) -> Result<Vec<Book>, DavError> {
        let found = self.collections("/.well-known/carddav", |r| r.addressbook, |r| r.home.clone()).await?;
        // Nextcloud's "Recently contacted" is picked up from mail, as
        // Mailmux does itself.
        let books = found.into_iter().filter(|(url, _)| !url.path().contains("z-app-generated"));
        let books: Vec<Book> = books.map(|(url, r)| Book { url, ctag: r.ctag }).collect();
        if books.is_empty() { Err(DavError::NotFound) } else { Ok(books) }
    }

    /// The user's collections of a kind (RFC 6764): the address itself when
    /// it is one, else through the principal and its `home`.
    pub(crate) async fn collections(
        &self,
        well_known: &str,
        wanted: fn(&Response) -> bool,
        home: fn(&Response) -> Option<String>,
    ) -> Result<Vec<(Url, Response)>, DavError> {
        let mut tries = vec![self.base.clone()];
        for p in [well_known, "/"] {
            let u = self.base.join(p).map_err(|_| DavError::Url)?;
            if !tries.contains(&u) {
                tries.push(u);
            }
        }
        for t in tries {
            let Some((at, list)) = self.look(&t, "0").await? else { continue };
            let Some(first) = list.into_iter().next() else { continue };
            if wanted(&first) {
                return Ok(vec![(at, first)]);
            }
            let mut place = home(&first).map(|h| self.link(&at, &h)).transpose()?;
            if place.is_none() {
                if let Some(p) = &first.principal {
                    if let Some((at, list)) = self.look(&self.link(&at, p)?, "0").await? {
                        place = list.iter().find_map(home).map(|h| self.link(&at, &h)).transpose()?;
                    }
                }
            }
            let Some(place) = place else { continue };
            let Some((at, list)) = self.look(&place, "1").await? else { continue };
            let mut found = Vec::new();
            for r in list.into_iter().filter(wanted) {
                found.push((self.link(&at, &r.href)?, r));
            }
            if !found.is_empty() {
                found.sort_by(|a, b| a.0.cmp(&b.0));
                return Ok(found);
            }
        }
        Err(DavError::NotFound)
    }

    /// Every address in a book. Anything short of the whole book is an
    /// error: a card left out would read as deleted.
    async fn read(&self, book: &Book, out: &mut BTreeMap<String, String>) -> Result<(), DavError> {
        const MEMBERS: &str = r#"<d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getetag/></d:prop></d:propfind>"#;
        let (at, list) = self.ask("PROPFIND", &book.url, "1", MEMBERS).await?.ok_or(DavError::Server)?;
        let mut hrefs = Vec::new();
        for r in list {
            let itself = at.join(&r.href).is_ok_and(|u| u.path().trim_end_matches('/') == at.path().trim_end_matches('/'));
            // A 507 entry says that the server cut the list short.
            if r.status.is_some_and(|s| s >= 400) {
                return Err(DavError::Server);
            }
            if !r.collection && !itself {
                hrefs.push(r.href);
            }
        }
        if hrefs.len() > MAX_CARDS {
            return Err(DavError::TooLarge);
        }
        for batch in hrefs.chunks(BATCH) {
            let mut body = String::from(
                r#"<c:addressbook-multiget xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:carddav"><d:prop><c:address-data/></d:prop>"#,
            );
            for h in batch {
                body.push_str(&format!("<d:href>{}</d:href>", escape(h)));
            }
            body.push_str("</c:addressbook-multiget>");
            let (_, cards) = self.ask("REPORT", &at, "1", &body).await?.ok_or(DavError::Server)?;
            // Deleted since it was listed: 404 is an answer too.
            if cards.iter().filter(|r| r.card.is_some() || r.status == Some(404)).count() < batch.len() {
                return Err(DavError::Server);
            }
            for text in cards.iter().filter_map(|r| r.card.as_deref()) {
                for e in crate::vcard::parse(text) {
                    let name: String = e.name.chars().take(MAX_NAME).collect();
                    let slot = out.entry(e.email).or_default();
                    if slot.is_empty() {
                        *slot = name;
                    }
                }
            }
            if out.len() > MAX_CARDS {
                return Err(DavError::TooLarge);
            }
        }
        Ok(())
    }
}

pub(crate) fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn multistatus(xml: &str) -> Result<Vec<Response>, DavError> {
    // roxmltree refuses DTDs, so no entity tricks.
    let doc = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')).map_err(|_| DavError::Server)?;
    let root = doc.root_element();
    if !root.has_tag_name((DAV, "multistatus")) {
        return Err(DavError::Server);
    }
    let code = |n: roxmltree::Node| {
        n.children()
            .find(|c| c.has_tag_name((DAV, "status")))
            .and_then(|s| s.text())
            .and_then(|t| t.split_whitespace().nth(1))
            .and_then(|c| c.parse::<u16>().ok())
    };
    let text = |n: roxmltree::Node| n.descendants().filter(|t| t.is_text()).filter_map(|t| t.text()).collect::<String>();
    let href_in = |n: roxmltree::Node| n.children().find(|c| c.has_tag_name((DAV, "href"))).map(text);
    let mut out = Vec::new();
    for r in root.children().filter(|c| c.has_tag_name((DAV, "response"))) {
        let mut x = Response { href: href_in(r).unwrap_or_default().trim().to_string(), status: code(r), takes_events: true, writable: true, ..Default::default() };
        for ps in r.children().filter(|c| c.has_tag_name((DAV, "propstat"))) {
            if code(ps).is_some_and(|c| c != 200) {
                // Servers also report a missing card this way.
                if ps.descendants().any(|n| n.has_tag_name((CARD, "address-data"))) {
                    x.status = x.status.or(code(ps));
                }
                continue;
            }
            for p in ps.children().filter(|c| c.has_tag_name((DAV, "prop"))).flat_map(|p| p.children()) {
                match (p.tag_name().namespace(), p.tag_name().name()) {
                    (Some(DAV), "resourcetype") => {
                        x.collection = p.children().any(|c| c.has_tag_name((DAV, "collection")));
                        x.calendar = p.children().any(|c| c.has_tag_name((CAL, "calendar")));
                        x.addressbook = p.children().any(|c| c.has_tag_name((CARD, "addressbook")));
                    }
                    (Some(DAV), "displayname") => x.name = Some(text(p).trim().to_string()).filter(|t| !t.is_empty()),
                    (Some(DAV), "getetag") => x.etag = Some(text(p).trim().to_string()).filter(|t| !t.is_empty()),
                    (Some(DAV), "current-user-privilege-set") => {
                        x.writable = ["all", "write", "write-content", "bind"].iter().any(|w| p.descendants().any(|n| n.has_tag_name((DAV, *w))));
                    }
                    (Some(CAL), "supported-calendar-component-set") => {
                        x.takes_events = p.children().any(|c| c.attribute("name").is_some_and(|n| n.eq_ignore_ascii_case("VEVENT")));
                    }
                    (Some(CAL), "calendar-home-set") => x.calendar_home = href_in(p),
                    (Some(CAL), "calendar-data") => x.events = Some(text(p)),
                    (Some(DAV), "current-user-principal") => x.principal = href_in(p),
                    (Some(CARD), "addressbook-home-set") => x.home = href_in(p),
                    (Some(CS), "getctag") => x.ctag = Some(text(p)).filter(|t| !t.is_empty()),
                    (Some(CARD), "address-data") => x.card = Some(text(p)),
                    _ => {}
                }
            }
        }
        out.push(x);
    }
    Ok(out)
}

/// Signs in and finds the address books, to check what the user typed.
pub async fn check(url: &Url, username: &str, password: &str) -> Result<(), DavError> {
    tokio::time::timeout(Duration::from_secs(12), Client::new(url.clone(), username, password)?.books())
        .await
        .map_err(|_| DavError::Unreachable)??;
    Ok(())
}

/// Addresses to names, and the books' change tags. `None` when those are
/// still `last`.
type Read = Option<(BTreeMap<String, String>, Option<String>)>;

async fn read_all(c: &Client, last: Option<&str>) -> Result<Read, DavError> {
    let books = c.books().await?;
    let tags: Option<Vec<String>> = books.iter().map(|b| b.ctag.as_ref().map(|t| format!("{} {t}", b.url))).collect();
    let fingerprint = tags.map(|t| t.join("\n"));
    if fingerprint.is_some() && fingerprint.as_deref() == last {
        return Ok(None);
    }
    let mut out = BTreeMap::new();
    for b in &books {
        c.read(b, &mut out).await?;
    }
    Ok(Some((out, fingerprint)))
}

/// Syncs one source and records how it went.
pub async fn sync(st: &AppState, user: UserId, id: uuid::Uuid) -> anyhow::Result<()> {
    let mut tx = st.store.user_tx(user).await?;
    let src: Source = store::get(&mut tx, id).await?;
    tx.commit().await?;
    let dek = st.keys.dek(&st.store, user).await?;
    let password = String::from_utf8(dek.decrypt(&src.password_enc, &carddav_aad(user))?)?;
    let read = match parse_url(&src.url).and_then(|u| Client::new(u, &src.username, &password)) {
        Ok(c) => tokio::time::timeout(SYNC_LIMIT, read_all(&c, src.fingerprint.as_deref()))
            .await
            .unwrap_or(Err(DavError::Unreachable)),
        Err(e) => Err(e),
    };
    let mut tx = st.store.user_tx(user).await?;
    match read {
        Ok(Some((cards, fingerprint))) => store::apply(&mut tx, user, id, &cards, fingerprint.as_deref()).await?,
        Ok(None) => store::checked(&mut tx, id, None).await?,
        Err(e) => {
            tracing::info!(source = %id, error = %e, "CardDAV sync failed");
            store::checked(&mut tx, id, Some(&e.to_string())).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            r = sync_due(&st) => if let Err(e) = r {
                tracing::warn!(error = ?e, "CardDAV sync failed");
            },
            _ = shutdown.changed() => return,
        }
        tokio::select! {
            _ = tokio::time::sleep(TICK) => {}
            _ = shutdown.changed() => return,
        }
    }
}

async fn sync_due(st: &AppState) -> anyhow::Result<()> {
    let mut tx = st.store.system_tx().await?;
    let due = store::due(&mut tx).await?;
    tx.commit().await?;
    for s in due {
        if let Err(e) = sync(st, s.user, s.id).await {
            // Removed meanwhile is fine; anything else must not come back
            // every tick or hold up the other sources.
            if !matches!(e.downcast_ref(), Some(StoreError::NotFound)) {
                tracing::warn!(source = %s.id, error = ?e, "CardDAV sync failed");
                let mut tx = st.store.user_tx(s.user).await?;
                store::checked(&mut tx, s.id, Some(&DavError::Server.to_string())).await?;
                tx.commit().await?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use axum::response::{IntoResponse, Response as Res};

    #[test]
    fn addresses_and_where_the_password_may_go() {
        let u = |s: &str| Url::parse(s).unwrap();
        assert_eq!(parse_url(" cloud.example.com/dav?x#y ").unwrap().as_str(), "https://cloud.example.com/dav");
        assert!(parse_url("http://127.0.0.1:5232/").is_ok());
        for bad in ["http://cloud.example.com", "https://u:p@cloud.example.com", "ftp://x.example", ""] {
            assert_eq!(parse_url(bad), Err(DavError::Url), "{bad}");
        }
        let icloud = u("https://contacts.icloud.com/");
        assert!(may_follow(&icloud, &u("https://p42-contacts.icloud.com/x")));
        assert!(!may_follow(&icloud, &u("http://contacts.icloud.com/")));
        assert!(!may_follow(&icloud, &u("https://evil.example/")));
        // Neighbours on a shared suffix or a private network are strangers.
        assert!(!may_follow(&u("https://a.github.io/"), &u("https://b.github.io/")));
        assert!(!may_follow(&u("https://nas.lan/"), &u("https://printer.lan/")));
        assert!(!may_follow(&u("https://10.0.0.1/"), &u("https://10.0.0.2/")));
    }

    fn multi(inner: &str) -> Res {
        let x = format!(r#"<x:multistatus xmlns:x="DAV:" xmlns:C="{CARD}" xmlns:S="{CS}">{inner}</x:multistatus>"#);
        (StatusCode::MULTI_STATUS, x).into_response()
    }

    fn found(href: &str, props: &str) -> String {
        format!("<x:response><x:href>{href}</x:href><x:propstat><x:prop>{props}</x:prop><x:status>HTTP/1.1 200 OK</x:status></x:propstat></x:response>")
    }

    /// A server with one book of two cards, found through /.well-known.
    async fn serve(req: Request<Body>) -> Res {
        // "u:p", or "cut:p" for a server that leaves cards out.
        let auth = req.headers().get("authorization").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        let cut = auth == "Basic Y3V0OnA=";
        if auth != "Basic dTpw" && !cut {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let depth = req.headers()["depth"].to_str().unwrap().to_string();
        let book = r#"<x:resourcetype><x:collection/><C:addressbook/></x:resourcetype><S:getctag>7</S:getctag>"#;
        match (req.method().as_str(), req.uri().path(), depth.as_str()) {
            (_, "/.well-known/carddav", _) => (StatusCode::MOVED_PERMANENTLY, [("location", "/dav/")]).into_response(),
            (_, "/away", _) => (StatusCode::FOUND, [("location", "https://evil.example/")]).into_response(),
            ("PROPFIND", "/dav/", _) => multi(&found("/dav/", "<x:current-user-principal><x:href>/dav/me/</x:href></x:current-user-principal>")),
            ("PROPFIND", "/dav/me/", _) => multi(&found("/dav/me/", "<C:addressbook-home-set><x:href>/dav/books/</x:href></C:addressbook-home-set>")),
            ("PROPFIND", "/dav/books/", "1") => multi(&[
                found("/dav/books/", "<x:resourcetype><x:collection/></x:resourcetype>"),
                found("/dav/books/main/", book),
                found("/dav/books/z-app-generated--recent/", book),
            ].concat()),
            ("PROPFIND", "/dav/books/main/", "0") => multi(&found("/dav/books/main/", book)),
            ("PROPFIND", "/dav/books/main/", "1") => multi(&[
                found("/dav/books/main/", book),
                found("/dav/books/main/a%20b.vcf", "<x:resourcetype/>"),
                found("/dav/books/main/2.vcf", "<x:resourcetype/>"),
                found("/dav/books/main/3.vcf", "<x:resourcetype/>"),
            ].concat()),
            ("REPORT", "/dav/books/main/", _) => {
                let one = found("/dav/books/main/a%20b.vcf", "<C:address-data>BEGIN:VCARD&#13;\nFN:Anna &amp; Co&#13;\nEMAIL:Anna@x.example&#13;\nEND:VCARD&#13;\n</C:address-data>");
                let two = found("/dav/books/main/2.vcf", "<C:address-data><![CDATA[BEGIN:VCARD\nN:Rossi;Bob;;;\nitem1.EMAIL:bob@x.example\nEND:VCARD\n]]></C:address-data>");
                let gone = "<x:response><x:href>/dav/books/main/3.vcf</x:href><x:status>HTTP/1.1 404 Not Found</x:status></x:response>";
                multi(&if cut { one } else { [one.as_str(), &two, gone].concat() })
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    #[tokio::test]
    async fn finds_and_reads_the_books() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = Url::parse(&format!("http://{}/", l.local_addr().unwrap())).unwrap();
        tokio::spawn(async move { axum::serve(l, axum::Router::new().fallback(serve)).await });
        let client = |path: &str, u: &str| Client::new(base.join(path).unwrap(), u, "p").unwrap();

        let (cards, tag) = read_all(&client("/", "u"), None).await.unwrap().unwrap();
        let want = [("anna@x.example", "Anna & Co"), ("bob@x.example", "Bob Rossi")];
        assert_eq!(cards, want.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect());
        // The book's own address works too, and unchanged tags stop there.
        assert!(read_all(&client("/dav/books/main/", "u"), tag.as_deref()).await.unwrap().is_none());

        assert_eq!(read_all(&client("/", "wrong"), None).await.unwrap_err(), DavError::Auth);
        assert_eq!(read_all(&client("/", "cut"), None).await.unwrap_err(), DavError::Server);
        assert_eq!(read_all(&client("/away", "u"), None).await.unwrap_err(), DavError::Server);
    }
}
