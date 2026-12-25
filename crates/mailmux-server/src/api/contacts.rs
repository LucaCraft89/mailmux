//! The address book: built from mail during import, plus the addresses
//! the user adds, renames or imports from vCard files.

use axum::extract::{Path, Query, State};
use axum::Json;
use mailmux_store::carddav;
use mailmux_store::contacts::{self, Book, Contact};
use serde::Deserialize;
use serde_json::json;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

#[derive(Deserialize)]
pub struct SuggestParams {
    #[serde(default)]
    q: String,
    limit: Option<i64>,
}

pub async fn suggest(State(st): State<AppState>, user: AuthUser, Query(p): Query<SuggestParams>) -> ApiResult<Json<Vec<Contact>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let list = contacts::suggest(&mut tx, &p.q, p.limit.unwrap_or(8)).await?;
    tx.commit().await?;
    Ok(Json(list))
}

/// Stop suggesting an address.
pub async fn hide(State(st): State<AppState>, user: AuthUser, Path(email): Path<String>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    contacts::hide(&mut tx, user.id, &email).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct BookParams {
    #[serde(default)]
    q: String,
    /// Only contacts the user saved (added, edited or imported).
    #[serde(default)]
    saved: bool,
    /// Only people the user wrote to, the most often first.
    #[serde(default)]
    written: bool,
    limit: Option<i64>,
    offset: Option<i64>,
}

/// The address book, a page at a time.
pub async fn book(
    State(st): State<AppState>,
    user: AuthUser,
    Query(p): Query<BookParams>,
) -> ApiResult<Json<Vec<Contact>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let list = contacts::book(
        &mut tx,
        &p.q,
        match (p.saved, p.written) {
            (true, _) => Book::Saved,
            (_, true) => Book::WrittenTo,
            _ => Book::Everyone,
        },
        p.limit.unwrap_or(100),
        p.offset.unwrap_or(0),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(list))
}

#[derive(Deserialize)]
pub struct SaveContact {
    /// Empty hands the name back to what mail says.
    #[serde(default)]
    name: String,
    /// Every other address of the same person; unchanged when left out.
    others: Option<Vec<String>>,
}

/// Most addresses one person has.
const MAX_OTHERS: usize = 30;

/// Contacts that may be one person.
pub async fn duplicates(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<Vec<Contact>>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let list = contacts::duplicates(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(list))
}

/// Adds an address to the address book, renames it, or says which other
/// addresses are the same person's.
pub async fn save(
    State(st): State<AppState>,
    user: AuthUser,
    Path(email): Path<String>,
    Json(req): Json<SaveContact>,
) -> ApiResult<Json<Contact>> {
    if !crate::vcard::valid(&email.trim().to_lowercase()) {
        return Err(ApiError::BadRequest("not an email address".into()));
    }
    if req.name.chars().count() > MAX_NAME {
        return Err(ApiError::BadRequest(format!(
            "name: at most {MAX_NAME} characters"
        )));
    }
    let set = req.others.is_some();
    let others = req.others.unwrap_or_default();
    if others.len() > MAX_OTHERS {
        return Err(ApiError::BadRequest(format!("others: at most {MAX_OTHERS} addresses")));
    }
    if others.iter().any(|o| !crate::vcard::valid(&o.trim().to_lowercase())) {
        return Err(ApiError::BadRequest("others: not an email address".into()));
    }
    let mut tx = st.store.user_tx(user.id).await?;
    let mut c = contacts::save(&mut tx, user.id, &email, &req.name).await?;
    if set {
        contacts::set_others(&mut tx, user.id, &c.email, &others).await?;
    }
    c.others = contacts::others(&mut tx, &c.email).await?;
    let tell = carddav::hurry(&mut tx).await?;
    tx.commit().await?;
    if tell {
        crate::carddav::changed();
    }
    Ok(Json(c))
}

/// Longest display name kept.
const MAX_NAME: usize = 200;
/// Largest vCard file taken: Apple exports carry photos.
pub const MAX_IMPORT_BYTES: usize = 32 * 1024 * 1024;
/// Most addresses one import takes.
const MAX_IMPORT: usize = 20_000;

#[derive(Deserialize)]
pub struct ImportReq {
    /// The .vcf file's text.
    text: String,
}

/// Saves every address in a vCard file. A name the user already gave an
/// address is replaced by the card's; a card without a name leaves it.
pub async fn import(
    State(st): State<AppState>,
    user: AuthUser,
    Json(req): Json<ImportReq>,
) -> ApiResult<Json<serde_json::Value>> {
    let entries = crate::vcard::parse(&req.text);
    if entries.len() > MAX_IMPORT {
        return Err(ApiError::BadRequest(format!(
            "at most {MAX_IMPORT} addresses per import"
        )));
    }
    let mut tx = st.store.user_tx(user.id).await?;
    let mut seen = std::collections::HashSet::new();
    let mut imported = 0;
    for e in &entries {
        if !seen.insert(e.email.clone()) {
            continue;
        }
        let name: String = e.name.chars().take(MAX_NAME).collect();
        contacts::save(&mut tx, user.id, &e.email, &name).await?;
        imported += 1;
    }
    let tell = carddav::hurry(&mut tx).await?;
    tx.commit().await?;
    if tell {
        crate::carddav::changed();
    }
    Ok(Json(
        json!({ "imported": imported, "duplicates": entries.len() - imported }),
    ))
}
