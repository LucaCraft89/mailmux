//! All files of the user's mail, found with the same words as mail.

use axum::extract::{Query, State};
use axum::Json;
use chrono::{DateTime, Utc};
use mailmux_store::{files, groups};
use serde::Deserialize;
use uuid::Uuid;

use super::auth::AuthUser;
use super::mail::{bind, scoped};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

#[derive(Deserialize)]
pub struct Params {
    /// As in `/search`: files of the messages it finds.
    #[serde(default)]
    q: String,
    kind: Option<String>,
    account: Option<Uuid>,
    group: Option<Uuid>,
    limit: Option<i64>,
    /// `date`, `message_id` and `n` of the last file already shown.
    before: Option<DateTime<Utc>>,
    before_id: Option<Uuid>,
    before_n: Option<i64>,
}

pub async fn list(State(st): State<AppState>, user: AuthUser, Query(p): Query<Params>) -> ApiResult<Json<Vec<files::File>>> {
    if p.kind.as_deref().is_some_and(|k| k != "other" && !crate::files::KINDS.contains(&k)) {
        return Err(ApiError::BadRequest("unknown kind".into()));
    }
    let node = mailmux_search::parse(&p.q).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let mut tx = st.store.user_tx(user.id).await?;
    let accounts = match (p.account, p.group) {
        (Some(a), _) => Some(vec![a]),
        (None, Some(g)) => Some(groups::get(&mut tx, g).await?.ok_or(ApiError::NotFound)?.account_ids),
        (None, None) => None,
    };
    let after = match (p.before, p.before_id, p.before_n) {
        (Some(date), Some(message_id), Some(n)) => Some(files::After { date, message_id, n }),
        _ => None,
    };
    let filter = mailmux_search::build_where(&node, files::FIRST_PLACEHOLDER);
    let where_sql = scoped(&filter.sql, &node, accounts);
    let limit = p.limit.unwrap_or(50).clamp(1, 200);
    let found = files::list(&mut tx, &where_sql, |q| bind(q, filter.params), p.kind.as_deref(), after, limit).await?;
    tx.commit().await?;
    Ok(Json(found))
}
