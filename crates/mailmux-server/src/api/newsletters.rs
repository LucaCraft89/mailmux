//! The senders one can unsubscribe from.

use axum::extract::State;
use axum::Json;
use chrono::{DateTime, Utc};
use futures::StreamExt;
use mailmux_core::{AccountId, BlobHash, UserId};
use mailmux_mime::ListUnsubscribe;
use mailmux_store::{accounts, newsletters};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::auth::AuthUser;
use crate::error::ApiResult;
use crate::state::AppState;

const DAYS: i32 = 90;
const MAX: i64 = 200;

#[derive(Serialize)]
pub struct Newsletter {
    account_id: Uuid,
    address: String,
    name: String,
    /// In the last [`DAYS`] days, and how many of them are read.
    messages: i64,
    read: i64,
    last_date: DateTime<Utc>,
    /// The latest message, and how it lets the user unsubscribe.
    message_id: Uuid,
    list_unsubscribe: ListUnsubscribe,
    unsubscribed_at: Option<DateTime<Utc>>,
    /// The sender took the request.
    accepted: bool,
}

pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let senders = newsletters::senders(&mut tx, DAYS, MAX).await?;
    tx.commit().await?;
    let all: Vec<Option<Newsletter>> = futures::stream::iter(senders).map(|s| read(&st, user.id, s)).buffered(8).collect().await;
    Ok(Json(json!({ "days": DAYS, "newsletters": all.into_iter().flatten().collect::<Vec<_>>() })))
}

/// None for a sender whose mail has no way to unsubscribe.
async fn read(st: &AppState, user: UserId, s: newsletters::Sender) -> Option<Newsletter> {
    let raw = crate::refetch::stored(st, user, &BlobHash(s.blob_hash)).await.ok()??;
    let list_unsubscribe = mailmux_mime::parse(head(&raw)).list_unsubscribe.filter(|u| !u.uris.is_empty())?;
    Some(Newsletter {
        account_id: s.account_id,
        address: s.address,
        name: s.name,
        messages: s.messages,
        read: s.read,
        last_date: s.last_date,
        message_id: s.message_id,
        list_unsubscribe,
        unsubscribed_at: s.unsubscribed_at,
        accepted: s.accepted.unwrap_or(false),
    })
}

/// The headers: a newsletter's text can be large.
fn head(raw: &[u8]) -> &[u8] {
    let crlf = raw.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4);
    let lf = raw.windows(2).position(|w| w == b"\n\n").map(|i| i + 2);
    &raw[..crlf.into_iter().chain(lf).min().unwrap_or(raw.len())]
}

#[derive(Deserialize)]
pub struct Started {
    account_id: Uuid,
    address: String,
}

/// The user goes on to unsubscribe in a mail or on a web page.
pub async fn started(State(st): State<AppState>, user: AuthUser, Json(req): Json<Started>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let acc = accounts::get_account(&mut tx, AccountId(req.account_id)).await?;
    let address: String = req.address.trim().chars().take(320).collect();
    newsletters::unsubscribed(&mut tx, user.id, acc.id, &address, false).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_headers() {
        assert_eq!(head(b"A: b\r\n\r\nx\n\ny"), b"A: b\r\n\r\n");
        assert_eq!(head(b"A: b\n\nx\r\n\r\ny"), b"A: b\n\n");
        assert_eq!(head(b"A: b"), b"A: b");
        let p = mailmux_mime::parse(head(b"List-Unsubscribe: <https://x/u>\r\nList-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n\r\nbody"));
        assert!(p.list_unsubscribe.unwrap().one_click);
    }
}
