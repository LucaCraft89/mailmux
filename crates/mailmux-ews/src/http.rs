//! Requests to Exchange, signed in with NTLM or Basic.
//!
//! NTLM signs in a connection, not a request. So each [`Lane`] is a client
//! that keeps one connection and does one request at a time.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::Bytes;
use futures::StreamExt;
use hyper_util::client::legacy::connect::HttpInfo;
use rand::RngCore;
use reqwest::header::{HeaderMap, AUTHORIZATION, CONTENT_TYPE, WWW_AUTHENTICATE};
use reqwest::{Client, Response, StatusCode};
use tokio::sync::{Mutex, OwnedMutexGuard, OwnedSemaphorePermit, Semaphore};
use url::Url;

use crate::config::EwsConfig;
use crate::error::EwsError;
use crate::ntlm;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Messages can be tens of MB.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(300);
/// More than any answer we ask for.
const MAX_ANSWER: usize = 300 << 20;
/// Requests at once. Exchange allows an account about ten connections.
pub(crate) const LANES: usize = 4;

/// How the server wants us to sign in.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Scheme {
    Basic,
    Ntlm,
    /// NTLM under the other name IIS knows it by.
    Negotiate,
}

impl Scheme {
    fn from_u8(n: u8) -> Option<Self> {
        [None, Some(Scheme::Basic), Some(Scheme::Ntlm), Some(Scheme::Negotiate)][n as usize]
    }
    fn to_u8(self) -> u8 {
        match self {
            Scheme::Basic => 1,
            Scheme::Ntlm => 2,
            Scheme::Negotiate => 3,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Scheme::Basic => "Basic",
            Scheme::Ntlm => "NTLM",
            Scheme::Negotiate => "Negotiate",
        }
    }
}

/// What the server offers, best first: a password that does not leave us
/// before one that does.
fn offered(h: &HeaderMap) -> Vec<Scheme> {
    let all: Vec<&str> = h.get_all(WWW_AUTHENTICATE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).collect();
    let has = |s: &Scheme| all.iter().any(|o| o.split_whitespace().next().is_some_and(|w| w.eq_ignore_ascii_case(s.name())));
    let ntlm = [Scheme::Ntlm, Scheme::Negotiate].into_iter().find(has);
    ntlm.into_iter().chain(Some(Scheme::Basic).filter(has)).collect()
}

fn challenge(h: &HeaderMap, scheme: Scheme) -> Option<Vec<u8>> {
    h.get_all(WWW_AUTHENTICATE).iter().find_map(|v| {
        let (name, rest) = v.to_str().ok()?.split_once(' ')?;
        name.eq_ignore_ascii_case(scheme.name()).then(|| STANDARD.decode(rest.trim()).ok()).flatten()
    })
}

struct Lane {
    client: Client,
    /// Our end of the connection that is signed in.
    signed_in: Option<SocketAddr>,
}

fn our_end(r: &Response) -> Option<SocketAddr> {
    r.extensions().get::<HttpInfo>().map(HttpInfo::local_addr)
}

pub(crate) struct Http {
    cfg: EwsConfig,
    url: Url,
    lanes: Vec<Arc<Mutex<Lane>>>,
    free: Arc<Semaphore>,
    /// One more, for the connection that waits for news.
    events: Arc<Mutex<Lane>>,
    scheme: AtomicU8,
}

/// An answer still being read, with the connection it comes through.
pub(crate) struct Stream {
    pub response: Response,
    lane: Hold,
}

/// Keeps others off the connection.
pub(crate) struct Hold(#[allow(dead_code)] OwnedMutexGuard<Lane>);

impl Stream {
    pub fn split(self) -> (Response, Hold) {
        (self.response, self.lane)
    }
}

impl Http {
    pub fn new(cfg: EwsConfig) -> Result<Self, EwsError> {
        let url = cfg.endpoint()?;
        let lane = || {
            let client = Client::builder()
                .connect_timeout(CONNECT_TIMEOUT)
                .redirect(reqwest::redirect::Policy::none())
                .http1_only()
                .pool_max_idle_per_host(1)
                .tls_info(true)
                .user_agent("Mailmux")
                .build()?;
            Ok::<_, EwsError>(Arc::new(Mutex::new(Lane { client, signed_in: None })))
        };
        let lanes = (0..LANES).map(|_| lane()).collect::<Result<_, _>>()?;
        Ok(Http { cfg, url, lanes, free: Arc::new(Semaphore::new(LANES)), events: lane()?, scheme: AtomicU8::new(0) })
    }

    async fn lane(&self) -> (OwnedMutexGuard<Lane>, OwnedSemaphorePermit) {
        let permit = self.free.clone().acquire_owned().await.expect("never closed");
        for l in &self.lanes {
            if let Ok(g) = l.clone().try_lock_owned() {
                return (g, permit);
            }
        }
        (self.lanes[0].clone().lock_owned().await, permit)
    }

    /// Sends a request and reads the whole answer.
    pub async fn post(&self, body: Bytes) -> Result<(StatusCode, HeaderMap, Vec<u8>), EwsError> {
        let (mut lane, _permit) = self.lane().await;
        let r = self.signed(&mut lane, body, REQUEST_TIMEOUT).await?;
        let (status, headers) = (r.status(), r.headers().clone());
        let mut out = Vec::with_capacity(r.content_length().unwrap_or(0).min(MAX_ANSWER as u64) as usize);
        let mut parts = r.bytes_stream();
        while let Some(p) = parts.next().await {
            out.extend_from_slice(&p.map_err(EwsError::broken_off)?);
            if out.len() > MAX_ANSWER {
                return Err(EwsError::Permanent("the server's answer is too large".into()));
            }
        }
        Ok((status, headers, out))
    }

    /// Sends a request whose answer comes bit by bit, for `limit` at most.
    pub async fn stream(&self, body: Bytes, limit: Duration) -> Result<Stream, EwsError> {
        let mut lane = self.events.clone().lock_owned().await;
        let response = self.signed(&mut lane, body, limit).await?;
        Ok(Stream { response, lane: Hold(lane) })
    }

    async fn send(&self, lane: &Lane, body: Bytes, auth: Option<String>, limit: Duration) -> Result<Response, EwsError> {
        let mut r = lane.client.post(self.url.clone()).header(CONTENT_TYPE, "text/xml; charset=utf-8").timeout(limit).body(body);
        if let Some(a) = auth {
            r = r.header(AUTHORIZATION, a);
        }
        r.send().await.map_err(EwsError::broken_off)
    }

    async fn signed(&self, lane: &mut Lane, body: Bytes, limit: Duration) -> Result<Response, EwsError> {
        let known = Scheme::from_u8(self.scheme.load(Ordering::Relaxed));
        if let (Some(Scheme::Ntlm | Scheme::Negotiate), Some(end)) = (known, lane.signed_in) {
            let r = self.send(lane, body.clone(), None, limit).await?;
            if r.status() != StatusCode::UNAUTHORIZED {
                // Another connection that needed no sign-in, too.
                lane.signed_in = our_end(&r).or(Some(end));
                return Ok(r);
            }
            lane.signed_in = None;
            drain(r).await;
        }
        let schemes = match known {
            Some(s) => vec![s],
            None => {
                let r = self.send(lane, Bytes::new(), None, limit).await?;
                let l = offered(r.headers());
                let (status, headers) = (r.status(), r.headers().clone());
                drain(r).await;
                if status != StatusCode::UNAUTHORIZED {
                    return Err(match status.is_success() {
                        true => EwsError::Permanent("there is no Exchange (EWS) at this address".into()),
                        false => crate::error::http(status, &headers),
                    });
                }
                if l.is_empty() {
                    return Err(EwsError::Permanent("the server offers neither NTLM nor Basic sign-in".into()));
                }
                l
            }
        };
        let mut refused = EwsError::Auth("the server refused the username or password".into());
        for s in schemes {
            let r = match s {
                Scheme::Basic => {
                    let pair = STANDARD.encode(format!("{}:{}", self.cfg.login(), self.cfg.password()));
                    self.send(lane, body.clone(), Some(format!("Basic {pair}")), limit).await?
                }
                _ => match self.ntlm(lane, s, body.clone(), limit).await {
                    Ok(r) => r,
                    // A proxy in front may break NTLM; Basic comes next.
                    Err(e @ EwsError::Permanent(_)) => {
                        refused = e;
                        continue;
                    }
                    Err(e) => return Err(e),
                },
            };
            if r.status() != StatusCode::UNAUTHORIZED {
                self.scheme.store(s.to_u8(), Ordering::Relaxed);
                return Ok(r);
            }
            drain(r).await;
        }
        // Ask again next time: the admin may have changed what is offered.
        self.scheme.store(0, Ordering::Relaxed);
        Err(refused)
    }

    async fn ntlm(&self, lane: &mut Lane, scheme: Scheme, body: Bytes, limit: Duration) -> Result<Response, EwsError> {
        let word = |m: Vec<u8>| Some(format!("{} {}", scheme.name(), STANDARD.encode(m)));
        for _ in 0..4 {
            let first = self.send(lane, Bytes::new(), word(ntlm::negotiate()), limit).await?;
            let certificate = first.extensions().get::<reqwest::tls::TlsInfo>().and_then(|t| t.peer_certificate()).map(<[u8]>::to_vec);
            let (end, theirs, status) = (our_end(&first), challenge(first.headers(), scheme), first.status());
            let headers = first.headers().clone();
            drain(first).await;
            let Some(theirs) = theirs else {
                return Err(match status {
                    StatusCode::UNAUTHORIZED => EwsError::Permanent("the server broke off the NTLM sign-in".into()),
                    s => crate::error::http(s, &headers),
                });
            };
            let mut nonce = [0; 8];
            rand::thread_rng().fill_bytes(&mut nonce);
            let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
            let answer = ntlm::Answer {
                login: self.cfg.login(),
                password: self.cfg.password(),
                host: self.url.host_str().unwrap_or_default(),
                certificate: certificate.as_deref(),
                nonce,
                now: (unix.as_secs() + 11_644_473_600) * 10_000_000,
            };
            let last = ntlm::authenticate(&answer, &theirs).ok_or_else(|| EwsError::Permanent("the server's NTLM challenge is not valid".into()))?;
            let r = self.send(lane, body.clone(), word(last), limit).await?;
            if r.status() != StatusCode::UNAUTHORIZED {
                lane.signed_in = our_end(&r);
                return Ok(r);
            }
            // The first connection was closed or not free yet: that says
            // nothing about the password.
            if our_end(&r) == end {
                return Ok(r);
            }
            drain(r).await;
        }
        Err(EwsError::Transient("the server closes connections during the NTLM sign-in".into()))
    }
}

/// Reads an answer to its end, so that its connection can be used again.
async fn drain(r: Response) {
    let mut parts = r.bytes_stream();
    let mut n = 0;
    while let Some(Ok(p)) = parts.next().await {
        n += p.len();
        if n > 1 << 20 {
            return;
        }
    }
    drop(parts);
    // The connection goes back to the pool in a task of its own.
    tokio::task::yield_now().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_offered() {
        let of = |l: &[&'static str]| {
            let mut h = HeaderMap::new();
            l.iter().for_each(|v| {
                h.append(WWW_AUTHENTICATE, v.parse().unwrap());
            });
            offered(&h)
        };
        assert_eq!(of(&["Negotiate", "NTLM", "Basic realm=\"x\""]), [Scheme::Ntlm, Scheme::Basic]);
        assert_eq!(of(&["negotiate"]), [Scheme::Negotiate]);
        assert_eq!(of(&["Basic realm=\"NTLM\", Bearer"]), [Scheme::Basic]);
        assert!(of(&["Bearer"]).is_empty());
    }
}
