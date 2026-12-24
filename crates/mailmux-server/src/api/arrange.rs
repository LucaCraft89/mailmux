//! Conversations split and merged by hand. Each answer carries an `undo`
//! object for `POST /threads/arrange`.

use axum::extract::State;
use axum::Json;
use mailmux_core::{MessageId, ThreadId};
use mailmux_store::messages;
use mailmux_threading::{Engine, Override, ThreadChanges};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::threads;

const MAX_MERGE: usize = 50;
/// Decisions kept for one user.
const MAX_OVERRIDES: usize = 5000;
/// Longest Message-ID they can name.
const MAX_KEY: usize = 1000;

#[derive(Deserialize)]
pub struct MergeRequest {
    thread_ids: Vec<Uuid>,
}

#[derive(Deserialize)]
pub struct SplitRequest {
    message_id: Uuid,
}

/// Decisions to take out and to put (back) in.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Arrangement {
    #[serde(default)]
    unset: Vec<Override>,
    #[serde(default)]
    set: Vec<Override>,
}

/// Join conversations into one.
pub async fn merge(State(st): State<AppState>, user: AuthUser, Json(req): Json<MergeRequest>) -> ApiResult<Json<serde_json::Value>> {
    if req.thread_ids.len() < 2 || req.thread_ids.len() > MAX_MERGE {
        return Err(ApiError::BadRequest(format!("thread_ids must hold 2 to {MAX_MERGE} ids")));
    }
    change(&st, &user, &req.thread_ids, |e| {
        // The ids change on the way: follow a message of each.
        let first = |t: &Uuid| e.thread_messages(ThreadId(*t)).first().copied().ok_or(ApiError::NotFound);
        let of: Vec<MessageId> = req.thread_ids.iter().map(first).collect::<Result<_, _>>()?;
        let mut changes = Vec::new();
        for m in &of[1..] {
            if let (Some(a), Some(b)) = (e.thread_of(of[0]), e.thread_of(*m)) {
                changes.extend(e.merge_threads(a, b));
            }
        }
        Ok((changes, Some(of[0])))
    })
    .await
}

/// Take a message, and the replies to it, out of its conversation.
pub async fn split(State(st): State<AppState>, user: AuthUser, Json(req): Json<SplitRequest>) -> ApiResult<Json<serde_json::Value>> {
    let id = MessageId(req.message_id);
    change(&st, &user, &[], |e| {
        let thread = e.thread_of(id).ok_or(ApiError::NotFound)?;
        // The others hang off the first one, so there is nothing to take out.
        if e.thread_messages(thread).first().and_then(|m| e.key(*m)) == e.key(id) {
            return Err(ApiError::BadRequest("the conversation starts with this message".into()));
        }
        let ch = e.split_off(id).ok_or_else(|| ApiError::BadRequest("the conversation has no other message".into()))?;
        Ok((vec![ch], Some(id)))
    })
    .await
}

/// Take back a merge or a split.
pub async fn arrange(State(st): State<AppState>, user: AuthUser, Json(req): Json<Arrangement>) -> ApiResult<Json<serde_json::Value>> {
    change(&st, &user, &[], |e| {
        let mut all = e.overrides().to_vec();
        all.retain(|o| !req.unset.contains(o) && !req.set.contains(o));
        all.extend(req.set.iter().cloned());
        Ok((vec![e.set_overrides(all)], None))
    })
    .await
}

async fn change(
    st: &AppState,
    user: &AuthUser,
    merged: &[Uuid],
    act: impl FnOnce(&mut Engine) -> ApiResult<(Vec<ThreadChanges>, Option<MessageId>)>,
) -> ApiResult<Json<serde_json::Value>> {
    let _turn = st.threads.by_hand().await;
    let engine = st.threads.engine(&st.store, user.id).await?;
    // Never held while waiting for the database: the sync holds rows while
    // it waits for the engine.
    let (changes, overrides, thread, undo) = {
        let mut e = engine.lock().await;
        let before = e.overrides().to_vec();
        let (changes, message) = act(&mut e)?;
        let after = e.overrides().to_vec();
        let long = |o: &Override| [o.pair().0, o.pair().1].iter().any(|k| k.len() > MAX_KEY || k.contains('\0'));
        if after.len() > MAX_OVERRIDES || after.iter().any(long) {
            e.set_overrides(before);
            return Err(ApiError::BadRequest("cannot keep this change".into()));
        }
        let undo = Arrangement {
            unset: after.iter().filter(|o| !before.contains(o)).cloned().collect(),
            set: before.iter().filter(|o| !after.contains(o)).cloned().collect(),
        };
        (changes, after, message.and_then(|m| e.thread_of(m)), undo)
    };
    let stored = async {
        let mut tx = st.store.user_tx(user.id).await?;
        let (muted, snoozed) = messages::all_muted_snoozed(&mut tx, merged).await?;
        threads::apply_by_hand(&mut tx, user.id, &changes, &overrides).await?;
        if let (false, Some(t)) = (merged.is_empty(), thread) {
            messages::settle_merged(&mut tx, t, muted, snoozed).await?;
        }
        tx.commit().await?;
        anyhow::Ok(())
    }
    .await;
    if let Err(e) = stored {
        // What it holds is not what is stored.
        st.threads.invalidate(user.id).await;
        return Err(e.into());
    }
    st.notify(user.id, crate::state::Event::Changed { seq_hint: None });
    Ok(Json(serde_json::json!({ "thread_id": thread, "undo": undo })))
}
