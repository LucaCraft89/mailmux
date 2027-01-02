//! All files of the user's mail, found with the same words as mail.

use axum::extract::{Query, State};
use axum::Json;
use chrono::{DateTime, Utc};
use mailmux_store::files;
use serde::Deserialize;
use uuid::Uuid;

use super::auth::AuthUser;
use super::mail::{bind, scoped, within};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

#[derive(Deserialize)]
pub struct Params {
    /// As in `/search`: files of the messages it finds.
    #[serde(default)]
    q: String,
    kind: Option<String>,
    account: Option<Uuid>,
    address: Option<String>,
    group: Option<Uuid>,
    limit: Option<i64>,
    /// `date`, `message_id` and `n` of the last file already shown.
    before: Option<DateTime<Utc>>,
    before_id: Option<Uuid>,
    before_n: Option<i64>,
    /// As for a search.
    tz: Option<String>,
}

pub async fn list(State(st): State<AppState>, user: AuthUser, Query(p): Query<Params>) -> ApiResult<Json<Vec<files::File>>> {
    if p.kind.as_deref().is_some_and(|k| k != "other" && !crate::files::KINDS.contains(&k)) {
        return Err(ApiError::BadRequest("unknown kind".into()));
    }
    let node = mailmux_search::parse(&p.q).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let mut tx = st.store.search_tx(user.id).await?;
    let within = within(&mut tx, p.account, p.address.as_deref(), p.group).await?;
    let after = match (p.before, p.before_id, p.before_n) {
        (Some(date), Some(message_id), Some(n)) => Some(files::After { date, message_id, n }),
        _ => None,
    };
    let filter = mailmux_search::build_where(&node, files::FIRST_PLACEHOLDER);
    let where_sql = scoped(&filter.sql, &node, within.as_deref());
    let limit = p.limit.unwrap_or(50).clamp(1, 200);
    let found = files::list(&mut tx, &where_sql, |q| bind(q, filter.params, p.tz.as_deref()), p.kind.as_deref(), after, limit).await?;
    tx.commit().await?;
    Ok(Json(found))
}
