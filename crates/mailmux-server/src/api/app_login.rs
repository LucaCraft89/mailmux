//! Signing in to a native app through the browser (RFC 8252 with PKCE).
//!
//! The app opens the web app with a challenge. There the user signs in in any
//! way the browser can (password, passkey, single sign-on) and lets the app
//! in. The code goes back to an address on the same device, so a link sent to
//! someone else brings its sender nothing.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use axum::Json;
use base64::prelude::{Engine, BASE64_URL_SAFE_NO_PAD};
use mailmux_core::UserId;
use mailmux_gmail::oauth::random_state;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::auth::{client_ip, open_session, AuthUser, LoginResponse};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

const LIFETIME: Duration = Duration::from_secs(60);

struct Code {
    at: Instant,
    challenge: String,
    user: UserId,
    /// The browser's session: a code ends with it.
    session: Uuid,
    device: String,
}

#[derive(Default)]
pub struct AppLogins {
    codes: Mutex<HashMap<String, Code>>,
}

impl AppLogins {
    fn put(&self, c: Code) -> String {
        let mut map = self.codes.lock().unwrap();
        // One at a time for each session, so nobody can fill the memory.
        map.retain(|_, o| o.at.elapsed() < LIFETIME && o.session != c.session);
        let code = random_state();
        map.insert(code.clone(), c);
        code
    }

    /// Each code is good for one try, by the app that asked.
    fn take(&self, code: &str, verifier: &str) -> Option<Code> {
        let c = self.codes.lock().unwrap().remove(code)?;
        let proof = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
        (c.at.elapsed() < LIFETIME && c.challenge == proof).then_some(c)
    }
}

#[derive(Deserialize)]
pub struct Allow {
    challenge: String,
    device_name: String,
}

/// The user, signed in in the browser, lets an app in.
pub async fn allow(State(st): State<AppState>, user: AuthUser, Json(req): Json<Allow>) -> ApiResult<Json<Value>> {
    if req.challenge.len() != 43 {
        return Err(ApiError::BadRequest("challenge must be S256".into()));
    }
    let code = st.app_logins.put(Code {
        at: Instant::now(),
        challenge: req.challenge,
        user: user.id,
        session: user.session_id,
        device: req.device_name.chars().filter(|c| !c.is_control()).take(100).collect(),
    });
    Ok(Json(json!({ "code": code })))
}

#[derive(Deserialize)]
pub struct Finish {
    code: String,
    verifier: String,
}

pub async fn finish(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<Finish>,
) -> ApiResult<Json<LoginResponse>> {
    let c = st.app_logins.take(&req.code, &req.verifier).ok_or(ApiError::Unauthorized)?;
    // Signed out, disabled or a new password in the meantime.
    if !st.store.list_sessions(c.user).await?.iter().any(|s| s.id == c.session) || st.store.user_by_id(c.user).await?.disabled {
        return Err(ApiError::Unauthorized);
    }
    let ip = client_ip(&st, peer, &headers);
    open_session(&st, c.user, &c.device, json!({ "browser": true }), &ip).await.map(Json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_work_once_and_only_for_the_app_that_asked() {
        let a = AppLogins::default();
        let code = |session| Code {
            at: Instant::now(),
            challenge: BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest("secret")),
            user: UserId::new(),
            session,
            device: String::new(),
        };
        let c = a.put(code(Uuid::new_v4()));
        assert!(a.take(&c, "secret").is_some() && a.take(&c, "secret").is_none());
        // A wrong guess uses it up.
        let c = a.put(code(Uuid::new_v4()));
        assert!(a.take(&c, "guess").is_none() && a.take(&c, "secret").is_none());
        let old = a.put(Code { at: Instant::now().checked_sub(LIFETIME * 2).unwrap(), ..code(Uuid::new_v4()) });
        assert!(a.take(&old, "secret").is_none());
        // A new one replaces the last of the same session.
        let s = Uuid::new_v4();
        let (first, second) = (a.put(code(s)), a.put(code(s)));
        assert!(a.take(&first, "secret").is_none() && a.take(&second, "secret").is_some());
    }
}
