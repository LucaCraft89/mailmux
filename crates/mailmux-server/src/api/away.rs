//! The out-of-office reply's settings.

use axum::extract::State;
use axum::Json;
use chrono::{DateTime, TimeDelta, Utc};
use mailmux_core::AccountId;
use mailmux_store::away::{self as store, Away};
use mailmux_store::accounts;
use mailmux_store::groups::{own_addresses, GroupAddress};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

const MAX_TEXT: usize = 8000;
const MAX_SUBJECT: usize = 150;
/// How many of those who got it are named.
const NAMED: i64 = 100;

pub async fn get(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let Some(a) = store::get(&mut tx, user.id).await? else { return Ok(Json(json!(null))) };
    let (count, who) = store::answered(&mut tx, user.id, NAMED).await?;
    let mut v = serde_json::to_value(&a).map_err(anyhow::Error::from)?;
    v["active"] = json!(a.on_at(Utc::now()));
    v["answered"] = json!(count);
    v["answered_who"] = json!(who);
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct Put {
    enabled: bool,
    starts: DateTime<Utc>,
    ends: DateTime<Utc>,
    subject: String,
    text: String,
    accounts: Vec<Uuid>,
    /// Addresses of further accounts. Missing in older apps: as they are.
    addresses: Option<Vec<GroupAddress>>,
    #[serde(default)]
    known_only: bool,
}

fn check(req: &Put, now: DateTime<Utc>) -> Result<(), &'static str> {
    if req.subject.chars().count() > MAX_SUBJECT || req.text.chars().count() > MAX_TEXT {
        return Err("subject or text too long");
    }
    if req.starts >= req.ends || req.ends - req.starts > TimeDelta::days(2 * 366) {
        return Err("it must end after it starts, within two years");
    }
    if req.enabled {
        if req.ends <= now {
            return Err("the end is in the past");
        }
        if req.subject.trim().is_empty() || req.text.trim().is_empty() || (req.accounts.is_empty() && req.addresses.as_ref().is_none_or(Vec::is_empty)) {
            return Err("a subject, a text and an account are needed");
        }
    }
    Ok(())
}

pub async fn put(State(st): State<AppState>, user: AuthUser, Json(mut req): Json<Put>) -> ApiResult<Json<serde_json::Value>> {
    req.accounts.sort();
    req.accounts.dedup();
    let mut tx = st.store.user_tx(user.id).await?;
    let addresses = match req.addresses.take() {
        Some(l) => l,
        None => store::get(&mut tx, user.id).await?.map(|a| a.addresses).unwrap_or_default(),
    };
    req.addresses = Some(own_addresses(&mut tx, &req.accounts, &addresses).await?);
    check(&req, Utc::now()).map_err(|e| ApiError::BadRequest(e.into()))?;
    for a in &req.accounts {
        // 404 for an account that is not the user's.
        accounts::get_account(&mut tx, AccountId(*a)).await?;
    }
    let a = Away {
        enabled: req.enabled,
        starts: req.starts,
        ends: req.ends,
        subject: req.subject.trim().to_string(),
        text: req.text.trim().to_string(),
        accounts: req.accounts,
        addresses: req.addresses.unwrap_or_default(),
        known_only: req.known_only,
    };
    store::put(&mut tx, user.id, &a).await?;
    tx.commit().await?;
    get(State(st), user).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_turned_on_can_work() {
        let now = Utc::now();
        let put = |enabled, from: i64, to: i64, text: &str| Put {
            enabled,
            starts: now + TimeDelta::days(from),
            ends: now + TimeDelta::days(to),
            subject: "Away".into(),
            text: text.into(),
            accounts: vec![Uuid::nil()],
            addresses: None,
            known_only: false,
        };
        assert!(check(&put(true, -1, 1, "Back soon"), now).is_ok());
        assert!(check(&put(true, -3, -1, "Back soon"), now).is_err());
        assert!(check(&put(false, -3, -1, ""), now).is_ok());
        assert!(check(&put(true, 1, 1, "Back soon"), now).is_err());
        assert!(check(&put(true, 0, 1, " "), now).is_err());
        assert!(check(&put(false, 0, 1, &"x".repeat(MAX_TEXT + 1)), now).is_err());
        let mut p = put(true, 0, 1, "Back soon");
        p.accounts.clear();
        assert!(check(&p, now).is_err());
        p.addresses = Some(vec![]);
        assert!(check(&p, now).is_err());
        p.addresses = Some(vec![GroupAddress { account_id: Uuid::nil(), address: "a@x.example".into() }]);
        assert!(check(&p, now).is_ok());
    }
}
