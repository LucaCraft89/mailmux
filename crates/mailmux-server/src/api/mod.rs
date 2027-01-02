pub mod app_login;
pub mod accounts;
pub mod away;
pub mod folders;
pub mod follow_ups;
pub(crate) mod actions;
pub mod activity;
mod arrange;
mod agents;
pub mod auth;
pub mod calendar;
mod carddav;
mod contact_groups;
mod contacts;
pub mod drafts;
pub mod avatars;
mod backups;
pub mod groups;
pub mod export;
pub mod import;
mod files;
mod keys;
mod labels;
mod tabs;
mod senders;
pub mod sso;
pub mod storage;
pub mod ask;
pub mod chat;
pub mod digest;
pub mod trash_requests;
pub mod ai;
pub mod prefs;
pub mod mail;
pub mod mcp;
pub mod mcp_auth;
pub mod newsletters;
pub mod oauth;
mod outbox;
mod parts;
pub mod passkeys;
pub mod push;
pub mod rules;
mod rules_import;
pub mod send;
pub mod hooks;
pub mod theme_files;
mod tracking;
mod updates;
pub mod uploads;

use axum::extract::State;
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use serde_json::json;
use axum::http::{header, Extensions, HeaderMap, HeaderValue, Method, StatusCode, Version};
use tower_http::compression::predicate::{Predicate, SizeAbove};
use tower_http::compression::CompressionLayer;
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
        .route("/auth/sessions", get(auth::list_sessions).delete(auth::revoke_others))
        .route("/activity", get(activity::list))
        .route("/auth/sessions/{id}", delete(auth::revoke_session))
        .route("/auth/totp", post(auth::totp_begin))
        .route("/auth/totp/confirm", post(auth::totp_confirm))
        .route("/auth/totp/disable", post(auth::totp_disable))
        .route("/auth/password", post(auth::change_password))
        .route("/auth/passkeys", get(passkeys::list).post(passkeys::add_start))
        .route("/auth/passkeys/confirm", post(passkeys::add_finish))
        .route("/auth/passkeys/{id}", delete(passkeys::remove))
        .route("/auth/passkeys/login", post(passkeys::login_start))
        .route("/auth/passkeys/login/confirm", post(passkeys::login_finish))
        .route("/auth/app", post(app_login::allow))
        .route("/auth/app/finish", post(app_login::finish))
        .route("/auth/sso", get(sso::status))
        .route("/auth/sso/login", post(sso::login_start))
        .route("/auth/sso/login/finish", post(sso::login_finish))
        .route("/auth/sso/link", post(sso::link_start).delete(sso::unlink))
        .route("/auth/sso/link/finish", post(sso::link_finish))
        .route("/auth/sso/callback", get(sso::callback))
        .route("/trash-requests", get(trash_requests::list))
        .route("/trash-requests/{id}", post(trash_requests::approve).delete(trash_requests::decline))
        .route("/admin/ai", get(ai::admin_get).put(ai::admin_put).delete(ai::admin_delete))
        .route("/admin/ai/writing", put(ai::admin_put_writing).delete(ai::admin_delete_writing))
        .route("/ai", get(ai::status))
        .route("/ai/summary", post(ai::summary))
        .route("/ai/draft", post(ai::draft))
        .route("/ai/ask", post(ask::answer))
        .route("/ai/private", get(ai::private_get).put(ai::private_put))
        .route("/ai/chat", post(chat::chat))
        .route("/ai/chat/confirm", post(chat::confirm))
        .route("/ai/digest", get(digest::get).post(digest::ask).delete(digest::clear))
        .route("/ai/digest/seen", post(digest::seen))
        .route("/ai/digest/daily", put(digest::daily).delete(digest::daily_off))
        .route("/admin/sso", get(sso::admin_get).put(sso::admin_put).delete(sso::admin_delete))
        .route("/auth/totp/recovery-codes", post(auth::recovery_codes_regenerate))
        .route("/admin/update", get(updates::get).post(updates::start))
        .route("/admin/update/check", post(updates::check))
        .route("/admin/users", get(auth::admin_list_users).post(auth::admin_create_user))
        .route("/admin/backups", get(backups::list).post(backups::create))
        .route("/admin/backups/copy", put(backups::put_copy).delete(backups::delete_copy))
        .route("/admin/backups/{name}", get(backups::download))
        .route("/admin/users/{id}", delete(auth::admin_delete_user))
        .route("/admin/users/{id}/totp/reset", post(auth::admin_reset_totp))
        .route("/admin/users/{id}/password", post(auth::admin_set_password))
        .route("/accounts", get(accounts::list).post(accounts::create))
        .route("/accounts/{id}", delete(accounts::delete))
        .route("/accounts/{id}/config", get(accounts::get_config).put(accounts::update_config))
        .route("/accounts/{id}/aliases", get(accounts::find_aliases).put(accounts::set_aliases))
        .route("/accounts/{id}/export", post(export::start))
        .route(
            "/accounts/{id}/import",
            post(import::add).layer(axum::extract::DefaultBodyLimit::max(import::MAX_BYTES)),
        )
        .route("/export/{ticket}", get(export::download))
        .route("/accounts/{id}/sync", post(accounts::sync_now))
        .route("/sync", post(accounts::look_now))
        .route("/version", get(version))
        .route("/accounts/{id}/spam-filter", axum::routing::put(accounts::set_spam_filter))
        .route("/spam-filter", get(accounts::spam_filter))
        .route("/mailboxes", get(mail::list_mailboxes))
        .route("/mailboxes/{id}", axum::routing::put(folders::rename).delete(folders::delete))
        .route("/accounts/{id}/folders", post(folders::create))
        .route("/threads", get(mail::list_threads))
        .route("/threads/ids", get(mail::list_ids))
        .route("/threads/flags", post(mail::update_many_flags))
        .route("/threads/{id}", get(mail::get_thread))
        .route("/threads/{id}/note", put(mail::set_note))
        .route("/threads/{id}/flags", post(mail::update_thread_flags))
        .route("/messages/{id}", get(mail::get_message))
        .route("/messages/{id}/unsubscribe", post(mail::unsubscribe))
        .route("/messages/{id}/receipt", post(mail::answer_receipt))
        .route("/messages/{id}/opens", get(tracking::opens))
        .route("/messages/{id}/signature/key", post(mail::find_signing_key))
        .route("/messages/{id}/invite/answer", post(mail::answer_invite))
        .route("/messages/{id}/bookings/{n}/calendar", post(calendar::add_booking))
        .route("/messages/{id}/plans/{n}/calendar", post(calendar::add_plan))
        .route("/messages/{id}/invite/calendar", post(calendar::add_invite))
        .route("/messages/{id}/raw", get(mail::get_raw))
        .route("/messages/{id}/attachments.zip", get(mail::attachments_zip))
        .route("/messages/{id}/attachments/{part}", get(mail::get_attachment))
        .route("/messages/{id}/attachments/{part}/text", get(mail::attachment_text))
        .route("/messages/{id}/attachments/{part}/thumbnail", get(mail::attachment_thumbnail))
        .route("/messages/{id}/viruses", get(mail::scan_attachments))
        .route("/messages/{id}/mail", get(mail::attached_mail))
        .route("/messages/{id}/flags", post(mail::update_flags))
        .route("/messages/{id}/draft", post(drafts::of_message))
        .route("/messages/{id}/forward-files", post(uploads::forward_files))
        .route("/search", get(mail::search))
        .route("/search/ids", get(mail::search_ids))
        .route("/unread", get(mail::unread))
        .route("/send", post(send::send))
        .route(
            "/uploads",
            post(uploads::create).layer(axum::extract::DefaultBodyLimit::max(uploads::MAX_UPLOAD_BYTES)),
        )
        .route("/uploads/{id}", get(uploads::get))
        .route("/avatars", get(avatars::get))
        .route("/prefs", get(prefs::get).patch(prefs::patch))
        .route("/theme/{kind}", axum::routing::put(theme_files::put).layer(axum::extract::DefaultBodyLimit::max(theme_files::MAX_UPLOAD)))
        .route("/theme/{kind}/{hash}", get(theme_files::get).delete(theme_files::delete))
        .route("/account-groups", get(groups::list).post(groups::create))
        .route("/account-groups/order", axum::routing::put(groups::reorder))
        .route("/account-groups/{id}", axum::routing::put(groups::update).delete(groups::delete))
        .route("/contacts", get(contacts::suggest))
        .route("/contact-groups", get(contact_groups::list).post(contact_groups::create))
        .route("/contact-groups/{id}", axum::routing::patch(contact_groups::update).delete(contact_groups::delete))
        .route("/files", get(files::list))
        .route("/storage", get(storage::overview))
        .route("/accounts/{id}/quota", get(storage::quota))
        .route("/newsletters", get(newsletters::list))
        .route("/newsletters/started", post(newsletters::started))
        .route("/follow-ups", get(follow_ups::list))
        .route("/follow-ups/{id}", delete(follow_ups::remove))
        .route("/away", get(away::get).put(away::put))
        .route("/calendar", get(calendar::get).put(calendar::connect).delete(calendar::disconnect))
        .route("/calendars", get(calendar::list))
        .route("/calendar/google", post(calendar::google_start))
        .route("/calendar/microsoft", post(calendar::microsoft_start))
        .route("/calendar/choose", post(calendar::choose))
        .route("/carddav", get(carddav::list).post(carddav::add))
        .route("/carddav/{id}", patch(carddav::update).delete(carddav::delete))
        .route("/carddav/{id}/sync", post(carddav::sync))
        .route("/contacts/book", get(contacts::book))
        .route("/contacts/export", get(contacts::export))
        .route("/contacts/duplicates", get(contacts::duplicates))
        .route(
            "/contacts/import",
            post(contacts::import).layer(axum::extract::DefaultBodyLimit::max(contacts::MAX_IMPORT_BYTES)),
        )
        .route("/contacts/{email}", axum::routing::put(contacts::save).delete(contacts::hide))
        .route("/outbox", get(outbox::list))
        .route("/outbox/{id}", delete(outbox::take))
        .route("/outbox/{id}/send", post(outbox::send_now))
        .route("/drafts", get(drafts::list).post(drafts::create))
        .route("/drafts/{id}", get(drafts::get).put(drafts::update).delete(drafts::delete))
        .route("/drafts/{id}/send", post(drafts::send))
        .route("/push/vapid-key", get(push::vapid_key))
        .route("/push/subscriptions", get(push::list).post(push::subscribe))
        .route("/push/subscriptions/{id}", axum::routing::delete(push::delete))
        .route("/push/unsubscribe", post(push::unsubscribe))
        .route("/push/app", post(push::subscribe_app).delete(push::unsubscribe_app))
        .route("/push/listen", get(push::listen))
        .route("/push/test", post(push::test))
        .route("/push/mail", get(push::mail))
        .route("/keys", get(keys::list).post(keys::add))
        .route("/keys/new", post(keys::create))
        .route("/keys/people", post(keys::people).put(keys::give))
        .route("/keys/{fingerprint}", axum::routing::delete(keys::delete))
        .route("/keys/{fingerprint}/export", post(keys::export))
        .route("/push/quiet", get(push::quiet).put(push::set_quiet))
        .route("/push/accounts", get(push::quiet_accounts).put(push::set_quiet_accounts))
        .route("/oauth/{idp}/status", get(oauth::status))
        .route("/oauth/{idp}/start", post(oauth::start))
        .route("/oauth/{idp}/callback", get(oauth::callback))
        .route("/admin/oauth/{idp}", get(oauth::admin_get).put(oauth::admin_put))
        .route("/threads/actions", post(actions::thread_actions))
        .route("/threads/restore", post(actions::restore))
        .route("/mailboxes/empty", post(actions::empty_mailbox))
        .route("/threads/snooze", post(mail::snooze_threads))
        .route("/threads/mute", post(actions::mute_threads))
        .route("/threads/merge", post(arrange::merge))
        .route("/threads/split", post(arrange::split))
        .route("/threads/arrange", post(arrange::arrange))
        .route("/threads/labels", post(labels::apply))
        .route("/threads/tab", post(tabs::move_threads))
        .route("/tabs", get(tabs::list).post(tabs::create))
        .route("/tabs/senders", post(tabs::set_sender))
        .route("/tabs/quiet", post(tabs::set_quiet))
        .route("/tabs/{id}", axum::routing::patch(tabs::rename).delete(tabs::delete))
        .route("/labels", get(labels::list).post(labels::create))
        .route("/senders", get(senders::list).post(senders::set))
        .route("/senders/{pattern}", delete(senders::remove))
        .route("/labels/{id}", axum::routing::patch(labels::update).delete(labels::delete))
        .route("/agents", get(agents::list).post(agents::create))
        .route("/agents/requests/{id}", get(mcp_auth::request).post(mcp_auth::approve).delete(mcp_auth::deny))
        .route("/agents/{id}", patch(agents::update).delete(agents::remove))
        .route("/rules", get(rules::list).post(rules::create))
        .route("/rules/order", axum::routing::put(rules::reorder))
        .route("/rules/import", post(rules::import))
        .route("/rules/webhook/test", post(rules::test_webhook))
        .route("/rules/{id}", axum::routing::put(rules::update).delete(rules::delete))
        .route("/rules/{id}/apply", post(rules::apply_now))
        .route("/changes", get(mail::changes))
        .route("/events", get(mail::events))
        .route("/pictures/{name}", get(tracking::picture))
        .route(
            "/hooks/graph",
            post(hooks::graph).layer(axum::extract::DefaultBodyLimit::max(1024 * 1024)),
        )
        .route(
            "/hooks/graph/lifecycle",
            post(hooks::graph_lifecycle).layer(axum::extract::DefaultBodyLimit::max(1024 * 1024)),
        )
        .layer(tower_http::catch_panic::CatchPanicLayer::new())
        .layer(axum::middleware::from_fn_with_state(state.clone(), parts::join));

    let web_dir = state.config.web_dir.clone();
    let web = ServeDir::new(&web_dir).fallback(ServeFile::new(web_dir.join("index.html")));
    let web = tower::ServiceBuilder::new()
        .layer(SetResponseHeaderLayer::if_not_present(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(APP_CSP)))
        .layer(SetResponseHeaderLayer::if_not_present(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")))
        .layer(SetResponseHeaderLayer::if_not_present(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer")))
        .service(web);

    let mut router = Router::new()
        .nest("/api/v1", api)
        .route("/mcp", post(mcp::handle).layer(axum::extract::DefaultBodyLimit::max(mcp::MAX_BODY)))
        .route("/.well-known/oauth-protected-resource", get(mcp_auth::resource_metadata))
        .route("/.well-known/oauth-protected-resource/mcp", get(mcp_auth::resource_metadata))
        .route("/.well-known/oauth-authorization-server", get(mcp_auth::server_metadata))
        .route("/oauth/authorize", get(mcp_auth::authorize))
        .route("/oauth/token", post(mcp_auth::token).layer(axum::extract::DefaultBodyLimit::max(mcp_auth::MAX_BODY)))
        .route("/oauth/register", post(mcp_auth::register).layer(axum::extract::DefaultBodyLimit::max(mcp_auth::MAX_BODY)))
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(readyz))
        .fallback_service(web)
        .layer(CompressionLayer::new().compress_when(SizeAbove::new(1024).and(compressible)))
        .layer(RequestBodyLimitLayer::new(parts::MAX_BODY))
        .layer(TraceLayer::new_for_http());
    if !state.config.cors_origins.is_empty() {
        let origins: Vec<HeaderValue> = state.config.cors_origins.iter().filter_map(|o| o.parse().ok()).collect();
        router = router.layer(
            CorsLayer::new()
                .allow_origin(AllowOrigin::list(origins))
                .allow_methods([Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::DELETE])
                .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE, parts::HEADER]),
        );
    }
    router.with_state(state)
}

/// Lists, mail bodies and the app itself. Not attachments and pictures (mostly
/// compressed already), nor event streams, which must go out as they come.
fn compressible(_: StatusCode, _: Version, headers: &HeaderMap, _: &Extensions) -> bool {
    let kind = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    let kind = kind.split(';').next().unwrap_or("").trim();
    !headers.contains_key(header::CONTENT_DISPOSITION)
        && matches!(
            kind,
            "application/json" | "text/html" | "text/css" | "text/javascript" | "application/javascript" | "application/wasm" | "font/otf" | "font/ttf"
        )
}

/// `Content-Disposition` for a file that is always saved, never shown. A header
/// is ASCII: other names are in it as RFC 6266 says, next to a plain one.
fn download_as(name: &str) -> String {
    let plain: String = name.chars().map(|c| if c.is_ascii() && !c.is_ascii_control() && !matches!(c, '"' | '\\' | '%') { c } else { '_' }).collect();
    if plain == name {
        return format!("attachment; filename=\"{name}\"");
    }
    let encoded: String =
        name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect();
    format!("attachment; filename=\"{plain}\"; filename*=UTF-8''{encoded}")
}

/// CSP for the web app. Mail HTML is shown in sandboxed srcdoc iframes, which
/// inherit this policy, so remote content stays blocked there too.
/// The PDF viewer starts its worker from a blob; that inherits this policy
/// as well.
const APP_CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; \
img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; worker-src 'self' blob:; frame-src 'self' blob: data: about:; \
object-src 'none'; base-uri 'self'; frame-ancestors 'none'; form-action 'self'";

async fn readyz(State(st): State<AppState>) -> (axum::http::StatusCode, Json<serde_json::Value>) {
    match sqlx::query_scalar::<_, i32>("SELECT 1").fetch_one(st.store.pool()).await {
        Ok(_) => (axum::http::StatusCode::OK, Json(json!({ "database": "ok" }))),
        Err(_) => (axum::http::StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "database": "unreachable" }))),
    }
}

/// For problem reports. Only for users: strangers need not know it.
async fn version(_: auth::AuthUser) -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({ "version": env!("CARGO_PKG_VERSION") }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_keeps_its_name() {
        assert_eq!(download_as("bill 1.pdf"), "attachment; filename=\"bill 1.pdf\"");
        assert_eq!(download_as("perché 50%.pdf"), "attachment; filename=\"perch_ 50_.pdf\"; filename*=UTF-8''perch%C3%A9%2050%25.pdf");
        for name in ["città\r\nX: y", "\"quoted\\\"", "日本語\0", "😀"] {
            assert!(HeaderValue::try_from(download_as(name)).is_ok(), "{name}");
        }
    }

    #[test]
    fn compresses_text_but_not_streams_or_files() {
        let check = |kind: &str, attachment: bool| {
            let mut h = HeaderMap::new();
            h.insert(header::CONTENT_TYPE, kind.parse().unwrap());
            if attachment {
                h.insert(header::CONTENT_DISPOSITION, HeaderValue::from_static("attachment"));
            }
            compressible(StatusCode::OK, Version::HTTP_11, &h, &Extensions::new())
        };
        assert!(check("application/json", false));
        assert!(check("text/html; charset=utf-8", false));
        assert!(!check("text/event-stream", false));
        assert!(!check("image/png", false));
        assert!(!check("text/html", true));
    }
}
