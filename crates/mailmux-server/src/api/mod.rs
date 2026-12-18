pub mod accounts;
pub mod auth;
pub mod mail;
pub mod oauth;
pub mod send;

use axum::extract::State;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde_json::json;
use axum::http::{header, HeaderValue, Method};
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

use crate::state::AppState;

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/setup", get(auth::setup_status).post(auth::setup))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/me", get(auth::me))
        .route("/auth/sessions", get(auth::list_sessions))
        .route("/auth/sessions/{id}", delete(auth::revoke_session))
        .route("/auth/totp", post(auth::totp_begin))
        .route("/auth/totp/confirm", post(auth::totp_confirm))
        .route("/admin/users", get(auth::admin_list_users).post(auth::admin_create_user))
        .route("/accounts", get(accounts::list).post(accounts::create))
        .route("/accounts/{id}", delete(accounts::delete))
        .route("/accounts/{id}/config", put(accounts::update_config))
        .route("/accounts/{id}/sync", post(accounts::sync_now))
        .route("/mailboxes", get(mail::list_mailboxes))
        .route("/threads", get(mail::list_threads))
        .route("/threads/{id}", get(mail::get_thread))
        .route("/threads/{id}/flags", post(mail::update_thread_flags))
        .route("/messages/{id}", get(mail::get_message))
        .route("/messages/{id}/raw", get(mail::get_raw))
        .route("/messages/{id}/attachments/{part}", get(mail::get_attachment))
        .route("/messages/{id}/flags", post(mail::update_flags))
        .route("/search", get(mail::search))
        .route("/send", post(send::send))
        .route("/oauth/google/status", get(oauth::google_status))
        .route("/oauth/google/start", post(oauth::google_start))
        .route("/oauth/google/callback", get(oauth::google_callback))
        .route("/admin/oauth/google", get(oauth::admin_get_google).put(oauth::admin_put_google))
        .route("/changes", get(mail::changes))
        .route("/events", get(mail::events));

    let web_dir = state.config.web_dir.clone();
    let web = ServeDir::new(&web_dir).fallback(ServeFile::new(web_dir.join("index.html")));
    let web = tower::ServiceBuilder::new()
        .layer(SetResponseHeaderLayer::if_not_present(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(APP_CSP)))
        .layer(SetResponseHeaderLayer::if_not_present(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")))
        .layer(SetResponseHeaderLayer::if_not_present(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer")))
        .service(web);

    let mut router = Router::new()
        .nest("/api/v1", api)
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(readyz))
        .fallback_service(web)
        .layer(RequestBodyLimitLayer::new(50 * 1024 * 1024))
        .layer(TraceLayer::new_for_http());
    if !state.config.cors_origins.is_empty() {
        let origins: Vec<HeaderValue> = state.config.cors_origins.iter().filter_map(|o| o.parse().ok()).collect();
        router = router.layer(
            CorsLayer::new()
                .allow_origin(AllowOrigin::list(origins))
                .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
                .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]),
        );
    }
    router.with_state(state)
}

/// CSP for the web app. Mail HTML is shown in sandboxed srcdoc iframes, which
/// inherit this policy, so remote content stays blocked there too.
const APP_CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; \
img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; frame-src 'self' blob: data: about:; \
object-src 'none'; base-uri 'self'; frame-ancestors 'none'; form-action 'self'";

async fn readyz(State(st): State<AppState>) -> (axum::http::StatusCode, Json<serde_json::Value>) {
    match sqlx::query_scalar::<_, i32>("SELECT 1").fetch_one(st.store.pool()).await {
        Ok(_) => (axum::http::StatusCode::OK, Json(json!({ "database": "ok" }))),
        Err(_) => (axum::http::StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "database": "unreachable" }))),
    }
}
