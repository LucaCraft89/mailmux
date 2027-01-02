//! Mailmux labels: kept on the server and usable on mail of any account,
//! including IMAP and POP3, which cannot store labels themselves. They are
//! separate from Gmail labels and Outlook categories, which stay at the
//! provider and show up as mailboxes.

use axum::extract::{Path, State};
use axum::Json;
use mailmux_core::ThreadId;
use mailmux_store::ai_private;
use mailmux_store::labels::{self, Label};
use mailmux_store::{saved_queries, ui_prefs};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, Event};

const MAX_NAME: usize = 100;

fn clean_name(name: &str) -> ApiResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(ApiError::BadRequest(format!("name: 1 to {MAX_NAME} characters")));
    }
    Ok(name.to_string())
}

/// `#rrggbb`, or a named colour from the app's palette (letters only).
fn clean_color(c: &str) -> ApiResult<String> {
    let hex = c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit());
    let named = !c.is_empty() && c.len() <= 20 && c.bytes().all(|b| b.is_ascii_lowercase());
    if hex || named {
        Ok(c.to_string())
    } else {
        Err(ApiError::BadRequest("color: #rrggbb or a palette name".into()))
    }
}

pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<Label>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let l = labels::list(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(l))
}

#[derive(Deserialize)]
pub struct CreateLabel {
    name: String,
    color: Option<String>,
}

pub async fn create(State(st): State<AppState>, user: AuthUser, Json(req): Json<CreateLabel>) -> ApiResult<Json<Label>> {
    let name = clean_name(&req.name)?;
    let color = req.color.as_deref().map(clean_color).transpose()?;
    let mut tx = st.store.user_tx(user.id).await?;
    let l = labels::create(&mut tx, user.id, &name, color.as_deref()).await?;
    tx.commit().await?;
    st.notify(user.id, Event::Changed { seq_hint: None });
    Ok(Json(l))
}

#[derive(Deserialize)]
pub struct UpdateLabel {
    name: Option<String>,
    /// `null` clears the colour; leave it out to keep it.
    #[serde(default, with = "double_option")]
    color: Option<Option<String>>,
}

mod double_option {
    use serde::{Deserialize, Deserializer};
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
        Ok(Some(Option::deserialize(d)?))
    }
}

pub async fn update(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateLabel>,
) -> ApiResult<Json<Label>> {
    let name = req.name.as_deref().map(clean_name).transpose()?;
    let color = match req.color {
        Some(Some(c)) => Some(Some(clean_color(&c)?)),
        Some(None) => Some(None),
        None => None,
    };
    let mut tx = st.store.user_tx(user.id).await?;
    let l = labels::update(&mut tx, id, name.as_deref(), color.as_ref().map(|c| c.as_deref())).await?;
    let revision = ui_prefs::get(&mut tx).await?.revision;
    tx.commit().await?;
    // A saved search may name it.
    st.notify(user.id, Event::PrefsChanged { revision });
    st.notify(user.id, Event::Changed { seq_hint: None });
    Ok(Json(l))
}

pub async fn delete(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    if ai_private::get(&mut tx).await?.label_ids.contains(&id) {
        // Without it that mail would be open to them.
        return Err(ApiError::Conflict("label_keeps_mail_from_ai".into()));
    }
    if let Some(l) = labels::list(&mut tx).await?.into_iter().find(|l| l.id == id) {
        if saved_queries::in_a_rule(&mut tx, user.id, saved_queries::Named::Label, &l.name).await? {
            return Err(ApiError::Conflict("used_in_rule".into()));
        }
    }
    labels::delete(&mut tx, id).await?;
    tx.commit().await?;
    st.notify(user.id, Event::Changed { seq_hint: None });
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct ApplyLabel {
    thread_ids: Vec<Uuid>,
    label_id: Uuid,
    /// true puts the label on, false takes it off.
    add: bool,
}

/// Puts a label on conversations or takes it off. Instant and local: no
/// provider is told.
pub async fn apply(State(st): State<AppState>, user: AuthUser, Json(req): Json<ApplyLabel>) -> ApiResult<Json<serde_json::Value>> {
    if req.thread_ids.is_empty() || req.thread_ids.len() > 1000 {
        return Err(ApiError::BadRequest("thread_ids: 1 to 1000".into()));
    }
    let ids: Vec<ThreadId> = req.thread_ids.into_iter().map(ThreadId).collect();
    let mut tx = st.store.user_tx(user.id).await?;
    let changed = labels::set_on_threads(&mut tx, user.id, req.label_id, &ids, req.add).await?;
    tx.commit().await?;
    if !changed.is_empty() {
        st.notify(user.id, Event::Changed { seq_hint: None });
    }
    Ok(Json(json!({ "changed": changed.len() })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_colors() {
        assert_eq!(clean_name("  Work ").unwrap(), "Work");
        assert!(clean_name(" ").is_err());
        assert!(clean_name("a\nb").is_err());
        assert!(clean_name(&"x".repeat(101)).is_err());
        assert!(clean_color("#1a2B3c").is_ok());
        assert!(clean_color("teal").is_ok());
        assert!(clean_color("#12345").is_err());
        assert!(clean_color("red; x").is_err());
    }
}
