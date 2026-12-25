//! OAuth 2.0 consent-flow helpers for the account setup wizard
//! (Microsoft identity platform v2.0, authorization code + PKCE S256).
//!
//! The app registration must be a confidential client on the **Web** platform
//! (redirect URI under "Web", not "Single-page application", or refresh tokens
//! expire after 24 hours), with a client secret.

use std::fmt;

use base64::Engine;
use mailmux_core::ProviderError;
use rand::RngCore;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::api::{http_client, token_request, REQUEST_TIMEOUT};
use crate::config::{authorize_url_for_tenant, DEFAULT_API_BASE};
use crate::error::{classify_api, GraphError};

/// Delegated scopes: a refresh token (`offline_access`), the identity for the
/// account address, and read/write/send mail.
pub const SCOPES: &str = "offline_access openid email User.Read Mail.ReadWrite Mail.Send";

/// Scopes for adding events to the user's calendars; the mailbox settings name
/// their time zone.
pub const CALENDAR_SCOPES: &str = "offline_access openid email User.Read Calendars.ReadWrite MailboxSettings.Read";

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

/// Consent URL on `https://login.microsoftonline.com/{tenant}/oauth2/v2.0/authorize`.
/// `prompt=select_account` lets the user pick which Microsoft account to add
/// instead of silently reusing the browser's current sign-in.
pub fn authorization_url(
    scopes: &str,
    client_id: &str,
    tenant: &str,
    redirect_uri: &str,
    state: &str,
    pkce_challenge: &str,
) -> String {
    reqwest::Url::parse_with_params(
        &authorize_url_for_tenant(tenant),
        &[
            ("client_id", client_id),
            ("response_type", "code"),
            ("redirect_uri", redirect_uri),
            ("response_mode", "query"),
            ("scope", scopes),
            ("state", state),
            ("prompt", "select_account"),
            ("code_challenge", pkce_challenge),
            ("code_challenge_method", "S256"),
        ],
    )
    .expect("endpoint built from a sanitised tenant parses")
    .to_string()
}

/// Result of a successful code exchange. `Debug` redacts the tokens.
#[derive(Clone, PartialEq, Eq)]
pub struct OAuthTokens {
    pub refresh_token: String,
    pub access_token: String,
    /// The Microsoft account's address.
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

/// Exchange an authorization code for tokens. `token_url` is usually
/// [`crate::config::token_url_for_tenant`] of the tenant used for the consent.
///
/// The email comes from the `id_token` payload (`email`, else
/// `preferred_username` when it looks like an address). The JWT signature is
/// **not** verified: acceptable only because the token was received directly
/// from Microsoft's token endpoint over TLS in response to our own
/// authenticated request (OpenID Connect Core §3.1.3.7). The address is a
/// label for the account and must never be used to authorise anything: in
/// multi-tenant apps the `email` claim is tenant-controlled and unverified.
/// Without a usable claim, `GET /me` (`mail`, else `userPrincipalName`) is asked.
pub async fn exchange_code(
    scopes: &str,
    client_id: &str,
    client_secret: &str,
    redirect_uri: &str,
    code: &str,
    verifier: &str,
    token_url: &str,
) -> Result<OAuthTokens, ProviderError> {
    exchange_code_with_api_base(
        scopes,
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

/// [`exchange_code`] with a custom Graph API base for the `/me` fallback (tests).
#[allow(clippy::too_many_arguments)]
pub async fn exchange_code_with_api_base(
    scopes: &str,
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
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", verifier),
            ("scope", scopes),
        ],
    )
    .await?;
    let refresh_token = resp.refresh_token.filter(|t| !t.is_empty()).ok_or_else(|| {
        ProviderError::Permanent(
            "Microsoft returned no refresh token; the consent must include the offline_access scope".into(),
        )
    })?;
    let email = match resp.id_token.as_deref().and_then(email_from_id_token) {
        Some(e) => e,
        None => me_email(&http, api_base, &resp.access_token).await?,
    };
    Ok(OAuthTokens {
        refresh_token,
        access_token: resp.access_token,
        email,
    })
}

#[derive(Deserialize)]
struct IdClaims {
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    preferred_username: Option<String>,
}

/// Unverified decode of the JWT payload; see [`exchange_code`] for why that is acceptable here.
fn email_from_id_token(jwt: &str) -> Option<String> {
    let payload = jwt.split('.').nth(1)?;
    let cleaned: String = payload.chars().filter(|c| *c != '=').collect();
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(cleaned)
        .ok()?;
    let claims: IdClaims = serde_json::from_slice(&bytes).ok()?;
    let looks_like_address = |s: &String| s.contains('@') && !s.trim().is_empty();
    claims
        .email
        .filter(looks_like_address)
        .or(claims.preferred_username.filter(looks_like_address))
}

async fn me_email(
    http: &reqwest::Client,
    api_base: &str,
    access_token: &str,
) -> Result<String, GraphError> {
    let url = format!("{}/me", api_base.trim_end_matches('/'));
    let resp = http
        .get(url)
        .query(&[("$select", "mail,userPrincipalName")])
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
        .map_err(|e| GraphError::Permanent(format!("invalid /me response: {e}")))?;
    let pick = |k: &str| {
        v.get(k)
            .and_then(|e| e.as_str())
            .filter(|s| s.contains('@'))
            .map(str::to_owned)
    };
    pick("mail")
        .or_else(|| pick("userPrincipalName"))
        .ok_or_else(|| {
            GraphError::Permanent("/me response has no mail or userPrincipalName".into())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc7636_appendix_b_vector() {
        let p = Pkce::from_verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into());
        assert_eq!(p.challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert!(!format!("{p:?}").contains("dBjftJeZ"));
        let g = Pkce::generate();
        assert_eq!(g.verifier.len(), 43);
        assert_eq!(g.challenge, challenge_s256(&g.verifier));
        assert_ne!(random_state(), random_state());
    }

    #[test]
    fn id_token_email() {
        let enc = |v: serde_json::Value| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string())
        };
        let jwt = |claims| {
            format!(
                "{}.{}.sig",
                enc(serde_json::json!({"alg":"RS256"})),
                enc(claims)
            )
        };
        assert_eq!(
            email_from_id_token(&jwt(
                serde_json::json!({"email":"a@contoso.com","preferred_username":"b@contoso.com"})
            ))
            .as_deref(),
            Some("a@contoso.com")
        );
        assert_eq!(
            email_from_id_token(&jwt(
                serde_json::json!({"preferred_username":"b@outlook.com"})
            ))
            .as_deref(),
            Some("b@outlook.com")
        );
        assert_eq!(
            email_from_id_token(&jwt(serde_json::json!({"preferred_username":"+15551234"}))),
            None
        );
        assert_eq!(email_from_id_token("garbage"), None);
    }
}
