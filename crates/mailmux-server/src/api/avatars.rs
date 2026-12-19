//! `GET /avatars?email=…[&verified=true]`: the sender's picture as a PNG, or
//! 404 for the letter circle. `verified` (the thread summary's
//! `avatar_verified`) allows brand logos and site icons. Lookups that take
//! too long answer 404 this time.

use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::header;
use axum::response::IntoResponse;
use serde::Deserialize;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

#[derive(Deserialize)]
pub struct AvatarQuery {
    email: String,
    #[serde(default)]
    verified: bool,
}

pub async fn get(State(st): State<AppState>, _user: AuthUser, Query(q): Query<AvatarQuery>) -> ApiResult<impl IntoResponse> {
    let avatars = st.avatars.as_ref().ok_or(ApiError::NotFound)?;
    let png = match tokio::time::timeout(Duration::from_secs(10), avatars.lookup(&st.store, &q.email, q.verified)).await {
        Ok(r) => r?.ok_or(ApiError::NotFound)?,
        Err(_) => return Err(ApiError::NotFound),
    };
    Ok((
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "private, max-age=86400"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        png,
    ))
}
