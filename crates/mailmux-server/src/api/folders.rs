//! Creating, renaming and deleting folders at the provider.

use axum::extract::{Path, State};
use axum::Json;
use mailmux_core::{AccountId, FolderChange, ProviderError, FOLDER_BAD_NAME, FOLDER_EXISTS, FOLDER_NOT_EMPTY};
use mailmux_store::accounts::{self, Account, Mailbox};
use mailmux_store::saved_queries;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, Event};

#[derive(Deserialize)]
pub struct NewFolder {
    name: String,
    /// The folder it goes in.
    parent_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct NewName {
    name: String,
}

fn name(s: &str) -> ApiResult<String> {
    let s = s.trim();
    let ok = !s.is_empty() && s.chars().count() <= 100 && !s.contains('/') && !s.chars().any(char::is_control) && !s.eq_ignore_ascii_case("inbox");
    ok.then(|| s.to_string()).ok_or_else(|| ApiError::BadRequest(FOLDER_BAD_NAME.into()))
}

pub async fn create(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(req): Json<NewFolder>) -> ApiResult<Json<Mailbox>> {
    let name = name(&req.name)?;
    let mut tx = st.store.user_tx(user.id).await?;
    let acc = accounts::get_account(&mut tx, AccountId(id)).await?;
    let boxes = accounts::list_mailboxes(&mut tx, Some(acc.id)).await?;
    tx.commit().await?;
    let parent = match req.parent_id {
        Some(p) => Some(boxes.into_iter().find(|b| b.id.0 == p).ok_or(ApiError::NotFound)?.remote_id),
        None => None,
    };
    let made = change(&st, &user, acc, FolderChange::Create { name, parent }).await?;
    Ok(Json(made.ok_or(ApiError::NotFound)?))
}

pub async fn rename(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(req): Json<NewName>) -> ApiResult<Json<Mailbox>> {
    let name = name(&req.name)?;
    let (acc, b) = own(&st, &user, id).await?;
    let now = change(&st, &user, acc, FolderChange::Rename { remote_id: b.remote_id, name }).await?;
    Ok(Json(now.ok_or(ApiError::NotFound)?))
}

pub async fn delete(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let (acc, b) = own(&st, &user, id).await?;
    let mut tx = st.store.user_tx(user.id).await?;
    let used: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM rules WHERE actions @> $1)")
        .bind(json!([{ "mailbox_id": id }]))
        .fetch_one(&mut *tx)
        .await
        .map_err(anyhow::Error::from)?;
    let used = used || saved_queries::in_a_rule(&mut tx, user.id, saved_queries::Named::Folder, &b.name).await?;
    tx.commit().await?;
    if used {
        return Err(ApiError::Conflict("folder_in_rule".into()));
    }
    change(&st, &user, acc, FolderChange::Delete { remote_id: b.remote_id }).await?;
    Ok(Json(json!({ "ok": true })))
}

/// A folder the user made, not the Inbox, Sent and the like.
async fn own(st: &AppState, user: &AuthUser, id: Uuid) -> ApiResult<(Account, Mailbox)> {
    let mut tx = st.store.user_tx(user.id).await?;
    let b = accounts::list_mailboxes(&mut tx, None).await?.into_iter().find(|b| b.id.0 == id).ok_or(ApiError::NotFound)?;
    let acc = accounts::get_account(&mut tx, b.account_id).await?;
    tx.commit().await?;
    match b.role.as_str() {
        "custom" => Ok((acc, b)),
        _ => Err(ApiError::BadRequest("folder_fixed".into())),
    }
}

/// Returns the folder as it is now.
async fn change(st: &AppState, user: &AuthUser, acc: Account, change: FolderChange) -> ApiResult<Option<Mailbox>> {
    let provider = super::import::provider(st, &acc).await?;
    // To its end also when the app stops waiting: a new name has to be known
    // here before the next sync sees it.
    let (st, user) = (st.clone(), user.id);
    let run = tokio::spawn(async move {
        let now = provider.change_folder(&change).await.map_err(refusal)?;
        let mut tx = st.store.user_tx(user).await?;
        if let (FolderChange::Rename { remote_id, .. }, Some(now)) = (&change, &now) {
            accounts::move_mailbox(&mut tx, acc.id, remote_id, now).await?;
        }
        // The change is made; without the list it shows after the next sync.
        let prefs = match provider.list_mailboxes().await {
            Ok(list) => accounts::sync_mailboxes(&mut tx, user, acc.id, &list).await?,
            Err(e) => {
                tracing::warn!(error = %e, "cannot list the folders after a change");
                None
            }
        };
        let all = accounts::list_mailboxes(&mut tx, Some(acc.id)).await?;
        tx.commit().await?;
        st.sync.sync_now(acc.id);
        st.notify(user, Event::Changed { seq_hint: None });
        if let Some(revision) = prefs {
            st.notify(user, Event::PrefsChanged { revision });
        }
        Ok::<_, ApiError>(now.and_then(|now| all.into_iter().find(|b| b.remote_id == now)))
    });
    run.await.map_err(anyhow::Error::from)?
}

fn refusal(e: ProviderError) -> ApiError {
    match e {
        ProviderError::Permanent(m) if m.contains(FOLDER_EXISTS) => ApiError::Conflict(FOLDER_EXISTS.into()),
        ProviderError::Permanent(m) if m.contains(FOLDER_NOT_EMPTY) => ApiError::Conflict(FOLDER_NOT_EMPTY.into()),
        ProviderError::Permanent(m) if m.contains(FOLDER_BAD_NAME) => ApiError::BadRequest(FOLDER_BAD_NAME.into()),
        ProviderError::Unsupported(_) => ApiError::BadRequest("folders_unsupported".into()),
        e => ApiError::Upstream(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(name("  Città & co ").unwrap(), "Città & co");
        for bad in ["", "  ", "a/b", "a\nb", "Inbox", &"x".repeat(101)] {
            assert!(name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn refusals() {
        // The IMAP error carries more words.
        assert!(matches!(refusal(ProviderError::Permanent(format!("invalid: {FOLDER_NOT_EMPTY}"))), ApiError::Conflict(m) if m == FOLDER_NOT_EMPTY));
        assert!(matches!(refusal(ProviderError::Unsupported("x")), ApiError::BadRequest(m) if m == "folders_unsupported"));
    }
}
