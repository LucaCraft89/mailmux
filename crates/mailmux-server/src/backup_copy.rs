//! Copies each backup to another machine: a WebDAV folder (Nextcloud, a NAS)
//! or an S3 bucket. The files are encrypted with the master key already.
//! Only copies this server made are ever deleted there.

use std::time::Duration;

use anyhow::Context;
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use reqwest::{Method, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::backup::{self, BackupInfo};
use crate::carddav::secure;
use crate::error::{ApiError, ApiResult};
use crate::keys::setting_aad;
use crate::state::AppState;

const TARGET: &str = "backup_copy";
const STATE: &str = "backup_copy_state";
/// Admins are told after copying has failed for this long.
const PATIENCE: chrono::Duration = chrono::Duration::hours(24);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Webdav,
    S3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Target {
    pub kind: Kind,
    /// The folder; for S3 `https://server/bucket` with an optional folder.
    pub url: String,
    /// For S3 the access key id.
    pub username: String,
    #[serde(default)]
    pub region: String,
    #[serde(skip)]
    pub secret: String,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct State {
    /// Names of the copies there, oldest first.
    #[serde(default)]
    pub sent: Vec<String>,
    pub last_ok: Option<DateTime<Utc>>,
    /// Since when it does not work, and why.
    pub failing_since: Option<DateTime<Utc>>,
    pub error: Option<String>,
}

/// What does not work; true: admins are told.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Failing {
    pub backup: bool,
    pub copy: bool,
}

pub struct Health {
    failing: watch::Sender<Failing>,
    /// There may be something to copy.
    due: tokio::sync::Notify,
}

impl Default for Health {
    fn default() -> Self {
        Self { failing: watch::Sender::new(Failing::default()), due: Default::default() }
    }
}

impl Health {
    pub fn subscribe(&self) -> watch::Receiver<Failing> {
        self.failing.subscribe()
    }

    fn change(&self, f: impl FnOnce(&mut Failing)) {
        self.failing.send_if_modified(|v| {
            let before = *v;
            f(v);
            *v != before
        });
    }

    /// How making a backup went.
    pub fn backup(&self, ok: bool) {
        self.change(|f| f.backup = !ok);
        if ok {
            self.due.notify_one();
        }
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CopyError {
    #[error("copy_url")]
    Url,
    #[error("copy_unreachable")]
    Unreachable,
    /// Wrong user name, password or key, or no right to write there.
    #[error("copy_auth")]
    Auth,
    #[error("copy_not_found")]
    NotFound,
    #[error("copy_refused: {0}")]
    Refused(u16),
}

/// The address the admin typed, as a folder.
pub fn parse_url(kind: Kind, typed: &str) -> Result<String, CopyError> {
    let t = typed.trim();
    let full = if t.contains("://") { t.to_string() } else { format!("https://{t}") };
    let mut u = Url::parse(&full).map_err(|_| CopyError::Url)?;
    // WebDAV sends the password along; an S3 key never leaves the server.
    let safe = secure(&u) || (kind == Kind::S3 && u.scheme() == "http" && u.has_host());
    if !safe || !u.username().is_empty() || u.password().is_some() {
        return Err(CopyError::Url);
    }
    u.set_query(None);
    u.set_fragment(None);
    let path = format!("{}/", u.path().trim_end_matches('/'));
    if kind == Kind::S3 {
        // Signed as written, so only what needs no escaping.
        let plain = |c: char| c.is_ascii_alphanumeric() || "-._~/".contains(c);
        if path == "/" || path.contains("//") || !path.chars().all(plain) {
            return Err(CopyError::Url);
        }
    }
    u.set_path(&path);
    Ok(u.into())
}

fn hmac(key: &[u8], data: &str) -> Vec<u8> {
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("any length");
    m.update(data.as_bytes());
    m.finalize().into_bytes().to_vec()
}

/// AWS Signature Version 4. `headers`: lower case, sorted by name, with
/// `x-amz-content-sha256` among them.
fn authorization(t: &Target, method: &str, path: &str, headers: &[(&str, &str)], hash: &str, at: DateTime<Utc>) -> String {
    let names = headers.iter().map(|h| h.0).collect::<Vec<_>>().join(";");
    let lines: String = headers.iter().map(|(n, v)| format!("{n}:{v}\n")).collect();
    let request = format!("{method}\n{path}\n\n{lines}\n{names}\n{hash}");
    let day = at.format("%Y%m%d").to_string();
    let scope = format!("{day}/{}/s3/aws4_request", t.region);
    let text = format!(
        "AWS4-HMAC-SHA256\n{}\n{scope}\n{}",
        at.format("%Y%m%dT%H%M%SZ"),
        hex::encode(Sha256::digest(request.as_bytes()))
    );
    let mut key = hmac(format!("AWS4{}", t.secret).as_bytes(), &day);
    for part in [t.region.as_str(), "s3", "aws4_request"] {
        key = hmac(&key, part);
    }
    let signature = hex::encode(hmac(&key, &text));
    format!("AWS4-HMAC-SHA256 Credential={}/{scope},SignedHeaders={names},Signature={signature}", t.username)
}

impl Target {
    async fn ask(&self, method: &str, name: &str, body: Vec<u8>) -> Result<(), CopyError> {
        let url = Url::parse(&self.url).and_then(|u| u.join(name)).map_err(|_| CopyError::Url)?;
        let http = reqwest::Client::builder()
            .user_agent(concat!("mailmux/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(600))
            // The password must not follow a redirect.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| CopyError::Unreachable)?;
        let mut req = http.request(Method::from_bytes(method.as_bytes()).expect("a valid method"), url.clone());
        match self.kind {
            Kind::Webdav => req = req.basic_auth(&self.username, Some(&self.secret)),
            Kind::S3 => {
                let now = Utc::now();
                let hash = hex::encode(Sha256::digest(&body));
                let mut host = url.host_str().unwrap_or_default().to_string();
                if let Some(p) = url.port() {
                    host.push_str(&format!(":{p}"));
                }
                let date = now.format("%Y%m%dT%H%M%SZ").to_string();
                let headers = [("host", host.as_str()), ("x-amz-content-sha256", &hash), ("x-amz-date", &date)];
                let auth = authorization(self, method, url.path(), &headers, &hash, now);
                req = req.header("x-amz-content-sha256", &hash).header("x-amz-date", &date).header("authorization", auth);
            }
        }
        let res = req.body(body).send().await.map_err(|e| {
            tracing::debug!(error = %e.without_url(), "cannot reach the place for backup copies");
            CopyError::Unreachable
        })?;
        match res.status().as_u16() {
            200..=299 => Ok(()),
            401 | 403 => Err(CopyError::Auth),
            404 | 409 => Err(CopyError::NotFound),
            s => Err(CopyError::Refused(s)),
        }
    }

    async fn put(&self, name: &str, body: Vec<u8>) -> Result<(), CopyError> {
        match self.ask("PUT", name, body.clone()).await {
            // No such folder: make it (one level).
            Err(CopyError::NotFound) if self.kind == Kind::Webdav => {
                self.ask("MKCOL", "", Vec::new()).await?;
                self.ask("PUT", name, body).await
            }
            r => r,
        }
    }

    async fn delete(&self, name: &str) -> Result<(), CopyError> {
        match self.ask("DELETE", name, Vec::new()).await {
            Err(CopyError::NotFound) => Ok(()),
            r => r,
        }
    }

    /// Can it write there, and delete?
    pub async fn check(&self) -> Result<(), CopyError> {
        const NAME: &str = "mailmux-test.txt";
        self.put(NAME, b"Mailmux checks that it can write here.\n".to_vec()).await?;
        self.delete(NAME).await
    }
}

pub async fn target(st: &AppState) -> ApiResult<Option<Target>> {
    let Some(s) = st.store.get_setting(TARGET).await? else { return Ok(None) };
    let (Ok(mut t), Some(enc)) = (serde_json::from_value::<Target>(s.value), &s.secret_enc) else { return Ok(None) };
    let dek = st.keys.system_dek(&st.store).await?;
    let secret = dek.decrypt(enc, &setting_aad(TARGET)).map_err(anyhow::Error::from)?;
    t.secret = String::from_utf8(secret).map_err(anyhow::Error::from)?;
    Ok(Some(t))
}

pub async fn state(st: &AppState) -> ApiResult<State> {
    let s = st.store.get_setting(STATE).await?;
    Ok(s.and_then(|s| serde_json::from_value(s.value).ok()).unwrap_or_default())
}

async fn save_state(st: &AppState, s: &State) -> ApiResult<()> {
    Ok(st.store.put_setting(STATE, &serde_json::to_value(s).map_err(anyhow::Error::from)?, None).await?)
}

/// Changing the place and copying to it, one at a time.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Tries `t` and keeps it (None: no copies). Copies made so far stay.
pub async fn set(st: &AppState, t: Option<Target>) -> ApiResult<()> {
    if let Some(t) = &t {
        t.check().await.map_err(|e| ApiError::BadRequest(e.to_string()))?;
    }
    let _turn = TURN.lock().await;
    let before = target(st).await?;
    match &t {
        Some(t) => {
            let dek = st.keys.system_dek(&st.store).await?;
            let enc = dek.encrypt(t.secret.as_bytes(), &setting_aad(TARGET)).map_err(anyhow::Error::from)?;
            st.store.put_setting(TARGET, &serde_json::to_value(t).map_err(anyhow::Error::from)?, Some(&enc)).await?;
        }
        None => st.store.put_setting(TARGET, &serde_json::Value::Null, None).await?,
    }
    if before.map(|b| b.url) != t.map(|t| t.url) {
        save_state(st, &State::default()).await?;
    }
    st.backups.change(|f| f.copy = false);
    Ok(())
}

/// The backups to copy, oldest first: those newer than the last copy, or
/// just the newest when there is none yet.
fn missing(all: &[BackupInfo], sent: &[String]) -> Vec<String> {
    let last = sent.iter().filter_map(|n| backup::parse_name(n)).max();
    let mut new: Vec<String> = match last {
        None => all.iter().take(1).map(|b| b.name.clone()).collect(),
        Some(last) => {
            all.iter().filter(|b| b.created_at >= last && !sent.contains(&b.name)).map(|b| b.name.clone()).collect()
        }
    };
    new.reverse();
    new
}

async fn copy_new(st: &AppState) -> anyhow::Result<()> {
    let _turn = TURN.lock().await;
    let Some(t) = target(st).await? else { return Ok(()) };
    let mut s = state(st).await?;
    let dir = st.config.backup_dir();
    let mut result = Ok(());
    for name in missing(&backup::list(&dir).await?, &s.sent) {
        let data = match tokio::fs::read(dir.join(&name)).await {
            Ok(d) => d,
            // Deleted since, as an old one.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).context("reading a backup"),
        };
        result = t.put(&name, data).await;
        if result.is_err() {
            break;
        }
        tracing::info!(name, "backup copied");
        s.sent.push(name);
        s.last_ok = Some(Utc::now());
        // At once: a copy that is forgotten is never deleted.
        save_state(st, &s).await?;
    }
    while result.is_ok() && s.sent.len() > st.config.backup_keep.max(1) {
        result = t.delete(&s.sent[0]).await;
        if result.is_ok() {
            s.sent.remove(0);
        }
    }
    match &result {
        Ok(()) => (s.failing_since, s.error) = (None, None),
        Err(e) => {
            tracing::warn!(error = %e, "copying a backup failed; trying again in an hour");
            s.failing_since.get_or_insert_with(Utc::now);
            s.error = Some(e.to_string());
        }
    }
    save_state(st, &s).await?;
    st.backups.change(|f| f.copy = s.failing_since.is_some_and(|t| Utc::now() - t > PATIENCE));
    Ok(())
}

/// Copies now, but does not keep the admin waiting for a slow line.
pub async fn now(st: &AppState) {
    let st = st.clone();
    let copying = tokio::spawn(async move { copy_new(&st).await });
    if let Ok(Ok(Err(e))) = tokio::time::timeout(Duration::from_secs(15), copying).await {
        tracing::error!(error = ?e, "copying backups failed");
    }
}

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    loop {
        if let Err(e) = copy_new(&st).await {
            tracing::error!(error = ?e, "copying backups failed");
        }
        tokio::select! {
            _ = st.backups.due.notified() => {}
            _ = tokio::time::sleep(Duration::from_secs(3600)) => {}
            _ = shutdown.changed() => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_as_amazon_documents() {
        // "Example: GET Object" of the Signature Version 4 documentation.
        let t = Target {
            kind: Kind::S3,
            url: String::new(),
            username: "AKIAIOSFODNN7EXAMPLE".into(),
            region: "us-east-1".into(),
            secret: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
        };
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let headers = [
            ("host", "examplebucket.s3.amazonaws.com"),
            ("range", "bytes=0-9"),
            ("x-amz-content-sha256", empty),
            ("x-amz-date", "20130524T000000Z"),
        ];
        let a = authorization(&t, "GET", "/test.txt", &headers, empty, "2013-05-24T00:00:00Z".parse().unwrap());
        assert!(a.ends_with("Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"), "{a}");
        assert!(a.contains("Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request,"));
    }

    #[test]
    fn addresses() {
        use Kind::*;
        assert_eq!(parse_url(Webdav, "cloud.example/dav/Mail backups").unwrap(), "https://cloud.example/dav/Mail%20backups/");
        assert_eq!(parse_url(S3, "http://nas.lan:9000/bucket").unwrap(), "http://nas.lan:9000/bucket/");
        for (kind, bad) in [
            (Webdav, "http://nas.lan/dav"),
            (Webdav, "https://me:pw@cloud.example/dav"),
            (S3, "https://s3.example"),
            (S3, "https://s3.example/a b"),
            (S3, "ftp://s3.example/b"),
        ] {
            assert_eq!(parse_url(kind, bad), Err(CopyError::Url), "{bad}");
        }
    }

    #[test]
    fn copies_what_is_new() {
        let b = |d: u32| {
            let name = format!("mailmux-202612{d:02}T030000Z.mmbak");
            BackupInfo { created_at: backup::parse_name(&name).unwrap(), name, size: 1 }
        };
        let all = [b(5), b(4), b(3), b(2)];
        assert_eq!(missing(&all, &[]), [b(5).name]);
        assert_eq!(missing(&all, &[b(1).name, b(3).name]), [b(4).name, b(5).name]);
        assert!(missing(&all, &[b(5).name]).is_empty());
        assert!(missing(&[], &[]).is_empty());
    }
}
