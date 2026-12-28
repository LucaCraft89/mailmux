//! OAuth 2.0 consent-flow helpers for the account setup wizard
//! (authorization code + PKCE, RFC 7636 S256).

use std::fmt;

use base64::Engine;
use mailmux_core::ProviderError;
use rand::RngCore;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::api::{decode_b64url, http_client, token_request, REQUEST_TIMEOUT};
use crate::config::DEFAULT_API_BASE;
use crate::error::{classify_api, GmailError};

/// Google's authorization endpoint.
pub const AUTH_ENDPOINT: &str = "https://accounts.google.com/o/oauth2/v2/auth";
/// Scopes requested: read/label/trash/send Gmail, plus the identity for the account address.
pub const SCOPES: &str = "https://www.googleapis.com/auth/gmail.modify openid email";
/// Scopes for adding events to the user's calendars over CalDAV.
pub const CALENDAR_SCOPES: &str = "https://www.googleapis.com/auth/calendar openid email";

/// A PKCE verifier and its S256 challenge.
#[derive(Clone, PartialEq, Eq)]
pub struct Pkce {
    /// Keep server-side (with `state`) until the callback; never send it to the browser.
    pub verifier: String,
    /// Goes into the authorization URL.
    pub challenge: String,
}

impl Pkce {
    /// 32 random bytes → 43-character base64url verifier (RFC 7636 §4.1).
    pub fn generate() -> Self {
        let mut bytes = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        Self::from_verifier(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
    }

    pub fn from_verifier(verifier: String) -> Self {
        let challenge = challenge_s256(&verifier);
        Pkce {
            verifier,
            challenge,
        }
    }
}

impl fmt::Debug for Pkce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pkce")
            .field("verifier", &"<redacted>")
            .field("challenge", &self.challenge)
            .finish()
    }
}

/// `BASE64URL(SHA256(ASCII(verifier)))` without padding.
pub fn challenge_s256(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Random opaque value for the `state` parameter (CSRF protection).
pub fn random_state() -> String {
    let mut bytes = [0u8; 24];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Consent URL. `access_type=offline` + `prompt=consent` make Google return a
/// refresh token on every consent, not just the first one. `select_account`
/// lets the user pick another account than the browser's.
pub fn authorization_url(
    scopes: &str,
    client_id: &str,
    redirect_uri: &str,
    state: &str,
    pkce_challenge: &str,
) -> String {
    reqwest::Url::parse_with_params(
        AUTH_ENDPOINT,
        &[
            ("client_id", client_id),
            ("redirect_uri", redirect_uri),
            ("response_type", "code"),
            ("scope", scopes),
            ("access_type", "offline"),
            ("prompt", "select_account consent"),
            ("state", state),
            ("code_challenge", pkce_challenge),
            ("code_challenge_method", "S256"),
        ],
    )
    .expect("static endpoint parses")
    .to_string()
}

/// Result of a successful code exchange. `Debug` redacts the tokens.
#[derive(Clone, PartialEq, Eq)]
pub struct OAuthTokens {
    pub refresh_token: String,
    pub access_token: String,
    /// The Google account's address.
    pub email: String,
}

impl fmt::Debug for OAuthTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthTokens")
            .field("refresh_token", &"<redacted>")
            .field("access_token", &"<redacted>")
            .field("email", &self.email)
            .finish()
    }
}

/// Exchange an authorization code for tokens.
///
/// The email comes from the `id_token` payload. The JWT signature is **not**
/// verified: that is acceptable only because the token was received directly
/// from Google's token endpoint over TLS in response to our own authenticated
/// request (OpenID Connect Core §3.1.3.7 allows skipping validation in this
/// case). Never use this decoding on an id_token from any other source. If no
/// usable email is present, `users.getProfile` is asked instead.
pub async fn exchange_code(
    client_id: &str,
    client_secret: &str,
    redirect_uri: &str,
    code: &str,
    verifier: &str,
    token_url: &str,
) -> Result<OAuthTokens, ProviderError> {
    exchange_code_with_api_base(
        client_id,
        client_secret,
        redirect_uri,
        code,
        verifier,
        token_url,
        DEFAULT_API_BASE,
    )
    .await
}

/// [`exchange_code`] with a custom Gmail API base for the `getProfile` fallback (tests).
pub async fn exchange_code_with_api_base(
    client_id: &str,
    client_secret: &str,
    redirect_uri: &str,
    code: &str,
    verifier: &str,
    token_url: &str,
    api_base: &str,
) -> Result<OAuthTokens, ProviderError> {
    let http = http_client()?;
    let resp = token_request(
        &http,
        token_url,
        client_id,
        client_secret,
        &[
            ("redirect_uri", redirect_uri),
            ("code", code),
            ("code_verifier", verifier),
            ("grant_type", "authorization_code"),
        ],
    )
    .await?;
    let refresh_token = resp.refresh_token.filter(|t| !t.is_empty()).ok_or_else(|| {
        ProviderError::Permanent(
            "Google returned no refresh token; start the consent again (the URL must use access_type=offline and prompt=consent)"
                .into(),
        )
    })?;
    let email = match resp.id_token.as_deref().and_then(email_from_id_token) {
        Some(e) => e,
        None => profile_email(&http, api_base, &resp.access_token).await?,
    };
    Ok(OAuthTokens {
        refresh_token,
        access_token: resp.access_token,
        email,
    })
}

/// A fresh access token for a stored refresh token.
pub async fn refresh_access_token(
    client_id: &str,
    client_secret: &str,
    refresh_token: &str,
    token_url: &str,
) -> Result<String, ProviderError> {
    let form = [("refresh_token", refresh_token), ("grant_type", "refresh_token")];
    let resp = token_request(&http_client()?, token_url, client_id, client_secret, &form).await?;
    Ok(resp.access_token)
}

#[derive(Deserialize)]
struct IdClaims {
    email: Option<String>,
    #[serde(default)]
    email_verified: Option<serde_json::Value>,
}

/// Unverified decode of the JWT payload; see [`exchange_code`] for why that is acceptable here.
fn email_from_id_token(jwt: &str) -> Option<String> {
    let payload = jwt.split('.').nth(1)?;
    let claims: IdClaims = serde_json::from_slice(&decode_b64url(payload).ok()?).ok()?;
    let verified = match claims.email_verified {
        None => true,
        Some(serde_json::Value::Bool(b)) => b,
        Some(serde_json::Value::String(s)) => s == "true",
        Some(_) => false,
    };
    claims.email.filter(|e| verified && e.contains('@'))
}

async fn profile_email(
    http: &reqwest::Client,
    api_base: &str,
    access_token: &str,
) -> Result<String, GmailError> {
    let url = format!(
        "{}/gmail/v1/users/me/profile",
        api_base.trim_end_matches('/')
    );
    let resp = http
        .get(url)
        .bearer_auth(access_token)
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await?;
    let status = resp.status();
    let headers = resp.headers().clone();
    let body = resp.text().await?;
    if !status.is_success() {
        return Err(classify_api(status, &headers, &body));
    }
    let v: serde_json::Value = serde_json::from_str(&body)
        .map_err(|e| GmailError::Permanent(format!("invalid profile response: {e}")))?;
    v.get("emailAddress")
        .and_then(|e| e.as_str())
        .map(str::to_owned)
        .ok_or_else(|| GmailError::Permanent("profile response has no emailAddress".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc7636_appendix_b_vector() {
        let p = Pkce::from_verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into());
        assert_eq!(p.challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert!(!format!("{p:?}").contains("dBjftJeZ"));
    }

    #[test]
    fn generated_verifier_is_valid() {
        let a = Pkce::generate();
        let b = Pkce::generate();
        assert_ne!(a.verifier, b.verifier);
        assert_eq!(a.verifier.len(), 43);
        assert!(a
            .verifier
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        assert_eq!(a.challenge, challenge_s256(&a.verifier));
        assert_eq!(a.challenge.len(), 43);
    }

    #[test]
    fn authorization_url_contents() {
        let u = authorization_url(
            SCOPES,
            "cid.apps.googleusercontent.com",
            "https://mail.example/oauth/cb",
            "st&x",
            "chal",
        );
        let url = reqwest::Url::parse(&u).unwrap();
        assert_eq!(url.host_str(), Some("accounts.google.com"));
        assert_eq!(url.path(), "/o/oauth2/v2/auth");
        let q: std::collections::HashMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(q["client_id"], "cid.apps.googleusercontent.com");
        assert_eq!(q["redirect_uri"], "https://mail.example/oauth/cb");
        assert_eq!(q["response_type"], "code");
        assert_eq!(
            q["scope"],
            "https://www.googleapis.com/auth/gmail.modify openid email"
        );
        assert_eq!(q["access_type"], "offline");
        assert_eq!(q["prompt"], "select_account consent");
        assert!(!q.contains_key("include_granted_scopes"));
        assert_eq!(q["state"], "st&x");
        assert_eq!(q["code_challenge"], "chal");
        assert_eq!(q["code_challenge_method"], "S256");
    }

    #[test]
    fn id_token_email() {
        let enc = |v: serde_json::Value| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string())
        };
        let jwt = format!(
            "{}.{}.sig",
            enc(serde_json::json!({"alg":"RS256"})),
            enc(serde_json::json!({"email":"a@gmail.com","email_verified":true}))
        );
        assert_eq!(email_from_id_token(&jwt).as_deref(), Some("a@gmail.com"));
        let unverified = format!(
            "h.{}.s",
            enc(serde_json::json!({"email":"a@gmail.com","email_verified":false}))
        );
        assert_eq!(email_from_id_token(&unverified), None);
        assert_eq!(email_from_id_token("garbage"), None);
    }
}
