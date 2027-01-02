//! The HTTP side of JMAP (RFC 8620): the session, method calls, blobs and
//! the event source.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use reqwest::{Client, RequestBuilder, Response};
use serde::Deserialize;
use serde_json::{json, Value};
use url::Url;

use crate::config::{check, JmapAuth, JmapConfig};
use crate::error::{self, JmapError};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// Messages can be tens of MB.
const BLOB_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_REDIRECTS: usize = 4;

pub(crate) const CORE: &str = "urn:ietf:params:jmap:core";
pub(crate) const MAIL: &str = "urn:ietf:params:jmap:mail";
pub(crate) const SUBMISSION: &str = "urn:ietf:params:jmap:submission";
pub(crate) const QUOTA: &str = "urn:ietf:params:jmap:quota";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSession {
    capabilities: HashMap<String, Value>,
    accounts: HashMap<String, Value>,
    #[serde(default)]
    primary_accounts: HashMap<String, String>,
    api_url: String,
    download_url: String,
    upload_url: String,
    #[serde(default)]
    event_source_url: String,
    #[serde(default)]
    state: String,
}

/// What the server told about itself and the account.
#[derive(Debug)]
pub(crate) struct Session {
    base: Url,
    pub account: String,
    /// The account mail is sent from, if sending is allowed.
    pub submission: Option<String>,
    pub read_only: bool,
    /// Whether it tells how full the account is (RFC 9425).
    pub quota: bool,
    pub max_get: usize,
    pub max_upload: u64,
    /// Downloads at once.
    pub concurrency: usize,
    api: Url,
    download: String,
    upload: String,
    events: String,
    state: String,
}

impl Session {
    fn new(base: Url, raw: RawSession) -> Result<Self, JmapError> {
        let core = raw.capabilities.get(CORE).cloned().unwrap_or_default();
        let limit = |k: &str| core[k].as_u64();
        let account = raw
            .primary_accounts
            .get(MAIL)
            .cloned()
            .ok_or_else(|| JmapError::Permanent("this sign-in has no access to mail (an API token needs the Email scope)".into()))?;
        let api = base.join(&raw.api_url).map_err(|_| JmapError::Permanent("the server gave an invalid apiUrl".into()))?;
        check(&api)?;
        Ok(Session {
            submission: raw.primary_accounts.get(SUBMISSION).cloned(),
            quota: raw.capabilities.contains_key(QUOTA),
            read_only: raw.accounts.get(&account).is_some_and(|a| a["isReadOnly"] == true),
            account,
            max_get: limit("maxObjectsInGet").unwrap_or(100).clamp(1, 100) as usize,
            max_upload: limit("maxSizeUpload").unwrap_or(u64::MAX),
            concurrency: limit("maxConcurrentRequests").unwrap_or(4).clamp(1, 4) as usize,
            api,
            download: raw.download_url,
            upload: raw.upload_url,
            events: raw.event_source_url,
            state: raw.state,
            base,
        })
    }

    /// Fills in one of the session's address templates.
    fn fill(&self, template: &str, values: &[(&str, &str)]) -> Result<Url, JmapError> {
        let mut s = template.to_string();
        for (k, v) in values {
            // More than form encoding escapes, as most go into the path.
            let v: String = v.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
            s = s.replace(&format!("{{{k}}}"), &v);
        }
        let u = self.base.join(&s).map_err(|_| JmapError::Permanent("the server gave an invalid address".into()))?;
        check(&u)?;
        Ok(u)
    }
}

pub(crate) struct Api {
    http: Client,
    cfg: JmapConfig,
    session: tokio::sync::Mutex<Option<Arc<Session>>>,
    /// The session's state as last seen in an answer.
    seen: Mutex<String>,
}

/// May the password follow a redirect from one host to the other? Only
/// within a name: `example.com` and `mail.example.com`.
fn related(a: &Url, b: &Url) -> bool {
    let (Some(x), Some(y)) = (a.host_str(), b.host_str()) else { return false };
    if x == y {
        return a.port_or_known_default() == b.port_or_known_default() || a.scheme() == "https" && b.scheme() == "https";
    }
    let below = |x: &str, y: &str| x.strip_suffix(y).is_some_and(|r| r.ends_with('.')) && y.contains('.');
    a.domain().is_some() && b.domain().is_some() && (below(x, y) || below(y, x))
}

impl Api {
    pub fn new(cfg: JmapConfig) -> Result<Self, JmapError> {
        let http = Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("mailmux/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Api { http, cfg, session: Default::default(), seen: Default::default() })
    }

    pub fn config(&self) -> &JmapConfig {
        &self.cfg
    }

    fn signed(&self, r: RequestBuilder) -> RequestBuilder {
        let JmapAuth::Password { password } = &self.cfg.auth;
        match self.cfg.username.trim() {
            "" => r.bearer_auth(password.trim()),
            u => r.basic_auth(u, Some(password)),
        }
    }

    async fn send(&self, r: RequestBuilder) -> Result<Response, JmapError> {
        let r = self.signed(r).send().await.map_err(JmapError::broken_off)?;
        if r.status().is_success() {
            return Ok(r);
        }
        if r.status().is_redirection() {
            return Err(JmapError::Permanent("the server redirected a request".into()));
        }
        let (status, headers) = (r.status(), r.headers().clone());
        let e = error::http(status, &headers, &r.text().await.unwrap_or_default());
        if matches!(e, JmapError::NotFound(_)) {
            // Its addresses may have changed.
            *self.session.lock().await = None;
        }
        Err(e)
    }

    async fn find_session(&self) -> Result<Session, JmapError> {
        let mut at = self.cfg.session_url()?;
        for _ in 0..MAX_REDIRECTS {
            let r = self.signed(self.http.get(at.clone()).timeout(REQUEST_TIMEOUT)).send().await?;
            if r.status().is_redirection() {
                let to = r.headers().get(reqwest::header::LOCATION).and_then(|l| at.join(l.to_str().ok()?).ok());
                let to = to.ok_or_else(|| JmapError::Permanent("the server redirected to an invalid address".into()))?;
                check(&to)?;
                if !related(&at, &to) {
                    return Err(JmapError::Permanent(format!(
                        "this server sends JMAP to {}; enter that address if you trust it",
                        to.host_str().unwrap_or_default()
                    )));
                }
                at = to;
                continue;
            }
            if !r.status().is_success() {
                let (status, headers) = (r.status(), r.headers().clone());
                return Err(match error::http(status, &headers, &r.text().await.unwrap_or_default()) {
                    JmapError::NotFound(_) => JmapError::Permanent("there is no JMAP server at this address".into()),
                    e => e,
                });
            }
            return Session::new(at, r.json().await?);
        }
        Err(JmapError::Permanent("the server redirects in circles".into()))
    }

    pub async fn session(&self) -> Result<Arc<Session>, JmapError> {
        let mut held = self.session.lock().await;
        if let Some(s) = held.as_ref() {
            let seen = self.seen.lock().unwrap();
            if seen.is_empty() || *seen == s.state {
                return Ok(s.clone());
            }
        }
        let s = Arc::new(self.find_session().await?);
        // Not compared again before the next answer: some servers never agree
        // with themselves.
        self.seen.lock().unwrap().clear();
        *held = Some(s.clone());
        Ok(s)
    }

    /// Runs method calls. Gives each call's answer in order; the first error
    /// fails all.
    pub async fn call(&self, calls: Vec<(&str, Value)>) -> Result<Vec<Value>, JmapError> {
        let all = self.try_call(calls).await?;
        all.into_iter().collect()
    }

    pub async fn try_call(&self, calls: Vec<(&str, Value)>) -> Result<Vec<Result<Value, JmapError>>, JmapError> {
        let s = self.session().await?;
        let mut using = vec![CORE, MAIL];
        if calls.iter().any(|(n, _)| n.starts_with("Identity/") || n.starts_with("EmailSubmission/")) {
            using.push(SUBMISSION);
        }
        if calls.iter().any(|(n, _)| n.starts_with("Quota/")) {
            using.push(QUOTA);
        }
        let n = calls.len();
        let list: Vec<Value> = calls.into_iter().enumerate().map(|(i, (name, args))| json!([name, args, i.to_string()])).collect();
        let body = json!({ "using": using, "methodCalls": list });
        let r = self.send(self.http.post(s.api.clone()).timeout(REQUEST_TIMEOUT).json(&body)).await?;
        let answer = r.bytes().await.map_err(JmapError::broken_off)?;
        let mut answer: Value = serde_json::from_slice(&answer).map_err(|e| JmapError::Permanent(format!("this does not look like a JMAP server: {e}")))?;
        if let Some(state) = answer["sessionState"].as_str() {
            *self.seen.lock().unwrap() = state.to_string();
        }
        let mut out: Vec<Option<Result<Value, JmapError>>> = (0..n).map(|_| None).collect();
        for r in answer["methodResponses"].as_array_mut().map(std::mem::take).unwrap_or_default() {
            let Some(slot) = r[2].as_str().and_then(|i| out.get_mut(i.parse::<usize>().ok()?)) else { continue };
            // A second answer to a call is the one it implies (`onSuccess…`).
            if slot.is_none() {
                *slot = Some(if r[0] == "error" { Err(error::method(&r[1])) } else { Ok(r[1].clone()) });
            }
        }
        let missing = || Err(JmapError::Transient("the server left a request unanswered".into()));
        Ok(out.into_iter().map(|o| o.unwrap_or_else(missing)).collect())
    }

    pub async fn download(&self, blob: &str) -> Result<Bytes, JmapError> {
        let s = self.session().await?;
        let u = s.fill(&s.download, &[("accountId", &s.account), ("blobId", blob), ("name", "message.eml"), ("type", "application/octet-stream")])?;
        Ok(self.send(self.http.get(u).timeout(BLOB_TIMEOUT)).await?.bytes().await?)
    }

    /// Stores a message on the server; gives its blob id.
    pub async fn upload(&self, raw: &[u8]) -> Result<String, JmapError> {
        let s = self.session().await?;
        if raw.len() as u64 > s.max_upload {
            return Err(JmapError::Permanent(format!("the message is larger than the {} MB the server takes", s.max_upload / 1_000_000)));
        }
        let u = s.fill(&s.upload, &[("accountId", &s.account)])?;
        let r = self.http.post(u).timeout(BLOB_TIMEOUT).header("content-type", "message/rfc822").body(raw.to_vec());
        let v: Value = self.send(r).await?.json().await?;
        v["blobId"].as_str().map(str::to_string).ok_or_else(|| JmapError::Permanent("the server did not take the message".into()))
    }

    /// Opens the event source, or None if the server has none.
    pub async fn events(&self) -> Result<Option<Response>, JmapError> {
        let s = self.session().await?;
        if s.events.is_empty() {
            return Ok(None);
        }
        let u = s.fill(&s.events, &[("types", "Email,Mailbox"), ("closeafter", "state"), ("ping", "60")])?;
        Ok(Some(self.send(self.http.get(u).header("accept", "text/event-stream")).await?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_password_stays_with_its_server() {
        let ok = |a: &str, b: &str| related(&Url::parse(a).unwrap(), &Url::parse(b).unwrap());
        assert!(ok("https://x.example/a", "https://x.example/b"));
        assert!(ok("https://x.example", "https://jmap.x.example/s"));
        assert!(ok("https://www.x.example", "https://x.example"));
        assert!(!ok("https://x.example", "https://evilx.example"));
        assert!(!ok("https://x.example", "https://evil.example"));
        assert!(!ok("https://x.example", "https://example"));
        assert!(!ok("http://127.0.0.1:80", "http://127.0.0.1:81"));
        assert!(!ok("https://1.2.3.4", "https://3.4"));
    }
}
