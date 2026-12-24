//! Large requests in pieces. A reverse proxy may refuse a large body (nginx:
//! over 1 MB unless told otherwise) and a slow line may not get it through in
//! time. So the app uploads the pieces as files (`POST /uploads`) and then
//! makes the request without a body but with their ids in `X-Body-Parts`;
//! here the body is put together again, before the request is handled.

use axum::body::Body;
use axum::extract::{FromRequestParts, Request, State};
use axum::http::{header, HeaderName};
use axum::middleware::Next;
use axum::response::Response;
use mailmux_store::uploads;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

pub const HEADER: HeaderName = HeaderName::from_static("x-body-parts");
/// As for a body sent whole.
pub const MAX_BODY: usize = 50 * 1024 * 1024;
const MAX_PARTS: usize = 200;

fn ids(v: &str) -> Option<Vec<Uuid>> {
    let ids = v.split(',').map(|s| s.trim().parse().ok()).collect::<Option<Vec<Uuid>>>()?;
    (ids.len() <= MAX_PARTS).then_some(ids)
}

pub async fn join(State(st): State<AppState>, req: Request, next: Next) -> ApiResult<Response> {
    let Some(v) = req.headers().get(&HEADER) else {
        return Ok(next.run(req).await);
    };
    let ids = v.to_str().ok().and_then(ids).ok_or_else(|| ApiError::BadRequest("X-Body-Parts: upload ids are needed".into()))?;
    let (mut parts, _) = req.into_parts();
    let user = AuthUser::from_request_parts(&mut parts, &st).await?.id;
    let mut tx = st.store.user_tx(user).await?;
    let rows = uploads::get_many(&mut tx, &ids).await?;
    tx.commit().await?;
    let find = |id: &Uuid| rows.iter().find(|r| r.id == *id).ok_or_else(|| ApiError::BadRequest(format!("unknown upload: {id}")));
    let rows = ids.iter().map(find).collect::<ApiResult<Vec<_>>>()?;
    // Before any is read: one piece may be named many times.
    let size: i64 = rows.iter().map(|r| r.size).sum();
    if size > MAX_BODY as i64 {
        return Err(ApiError::BadRequest("the request is too large".into()));
    }
    let mut body = Vec::with_capacity(size as usize);
    for row in rows {
        body.extend(super::uploads::read(&st, user, row).await?);
    }
    parts.headers.remove(&HEADER);
    parts.headers.insert(header::CONTENT_LENGTH, body.len().into());
    let res = next.run(Request::from_parts(parts, Body::from(body))).await;
    // Not worth failing for: they would go in a week.
    let done = async {
        let mut tx = st.store.user_tx(user).await?;
        uploads::expire(&mut tx, &ids).await?;
        Ok::<_, mailmux_store::StoreError>(tx.commit().await?)
    };
    if let Err(e) = done.await {
        tracing::warn!(error = %e, "cannot expire the pieces of a request");
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ids() {
        let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
        assert_eq!(ids(&format!("{a}, {b}")), Some(vec![a, b]));
        assert_eq!(ids(""), None);
        assert_eq!(ids(&format!("{a},x")), None);
        assert_eq!(ids(&vec![a.to_string(); MAX_PARTS + 1].join(",")), None);
    }
}
