use axum::http::{header::RETRY_AFTER, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("unauthorized")]
    Unauthorized,
    #[error("forbidden")]
    Forbidden,
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    Conflict(String),
    #[error("too many attempts, try again later")]
    TooManyRequests,
    #[error("upstream provider error: {0}")]
    Upstream(String),
    #[error("internal error")]
    Internal(#[from] anyhow::Error),
}

impl From<mailmux_store::StoreError> for ApiError {
    fn from(e: mailmux_store::StoreError) -> Self {
        match e {
            mailmux_store::StoreError::NotFound => ApiError::NotFound,
            mailmux_store::StoreError::Conflict(m) => ApiError::Conflict(m),
            mailmux_store::StoreError::Db(e) => e.into(),
            other => ApiError::Internal(other.into()),
        }
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        // A NUL character, which Postgres cannot keep, came from the client.
        match e.as_database_error().and_then(|d| d.code()).as_deref() {
            Some("22021" | "22P05") => ApiError::BadRequest("invalid character".into()),
            // Only searches have a limit.
            Some("57014") => ApiError::BadRequest("this search takes too long".into()),
            _ => ApiError::Internal(e.into()),
        }
    }
}

/// The database is away or has no room for another connection.
fn database_away(e: &anyhow::Error) -> bool {
    e.chain().filter_map(|c| c.downcast_ref::<sqlx::Error>()).any(|e| match e {
        sqlx::Error::PoolTimedOut | sqlx::Error::PoolClosed | sqlx::Error::Io(_) => true,
        sqlx::Error::Database(d) => d.code().is_some_and(|c| c.starts_with("57P") || c.starts_with("08") || c == "53300"),
        _ => false,
    })
}

/// The server's disk, or the database's, has no room left.
fn disk_full(e: &anyhow::Error) -> bool {
    use std::io::ErrorKind::{QuotaExceeded, StorageFull};
    e.chain().any(|c| {
        c.downcast_ref::<std::io::Error>().is_some_and(|e| matches!(e.kind(), StorageFull | QuotaExceeded))
            || c.downcast_ref::<sqlx::Error>().and_then(|e| e.as_database_error()).and_then(|d| d.code()).is_some_and(|c| c == "53100")
    })
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if let ApiError::Internal(e) = &self {
            if database_away(e) {
                tracing::error!(error = ?e, "the database does not answer");
                // Not as JSON: the apps then take the server as away, as they
                // do for a proxy's 503. They show what they have and try again.
                return (StatusCode::SERVICE_UNAVAILABLE, [(RETRY_AFTER, "5")], "the database does not answer").into_response();
            }
        }
        if let ApiError::Internal(e) = &self {
            if disk_full(e) {
                tracing::error!(error = ?e, "the disk is full");
                return (StatusCode::INSUFFICIENT_STORAGE, Json(json!({ "error": "the server's disk is full" }))).into_response();
            }
        }
        let status = match &self {
            ApiError::Unauthorized => StatusCode::UNAUTHORIZED,
            ApiError::Forbidden => StatusCode::FORBIDDEN,
            ApiError::NotFound => StatusCode::NOT_FOUND,
            ApiError::BadRequest(_) => StatusCode::BAD_REQUEST,
            ApiError::Conflict(_) => StatusCode::CONFLICT,
            ApiError::TooManyRequests => StatusCode::TOO_MANY_REQUESTS,
            ApiError::Upstream(_) => StatusCode::BAD_GATEWAY,
            ApiError::Internal(e) => {
                tracing::error!(error = ?e, "internal error");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        (status, Json(json!({ "error": self.to_string() }))).into_response()
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_database_that_is_away_is_no_fault_in_here() {
        let status = |e: ApiError| e.into_response().status();
        for e in [sqlx::Error::PoolTimedOut, sqlx::Error::Io(std::io::ErrorKind::ConnectionReset.into())] {
            let e: ApiError = mailmux_store::StoreError::Db(e).into();
            assert_eq!(status(e), StatusCode::SERVICE_UNAVAILABLE);
        }
        let wrapped = anyhow::Error::from(mailmux_store::StoreError::Db(sqlx::Error::PoolTimedOut)).context("reading");
        assert_eq!(status(ApiError::Internal(wrapped)), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(status(ApiError::Internal(sqlx::Error::RowNotFound.into())), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(status(ApiError::Internal(anyhow::Error::from(std::io::Error::other("disk")))), StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[test]
    fn a_full_disk_says_so() {
        for kind in [std::io::ErrorKind::StorageFull, std::io::ErrorKind::QuotaExceeded] {
            let e: ApiError = mailmux_store::StoreError::Io(kind.into()).into();
            assert_eq!(e.into_response().status(), StatusCode::INSUFFICIENT_STORAGE);
        }
    }
}
