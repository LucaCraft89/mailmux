//! Conversation actions: archive, trash, spam, back to inbox, move.
//!
//! Each message copy is planned on its own, because the same conversation can
//! span a Gmail account (labels), an IMAP account (one folder per copy) and an
//! Outlook account (one folder per message). The local state changes at once;
//! the provider actions are queued and the next sync report is the final word.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use axum::extract::State;
use axum::Json;
use mailmux_core::{AccountId, MailboxId, ProviderKind, RemoteAction};
use mailmux_graph::folders::category_name;
use mailmux_imap::pop3::LOCAL_SENT_PREFIX;
use mailmux_store::accounts::{self, Mailbox};
use mailmux_store::messages;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

const MAX_THREADS: usize = 500;
/// `plan_copy` error: the stored reference predates an unsynced move.
const STALE: &str = "stale";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadOp {
    /// Leave the inbox (Gmail: drop the INBOX label; folders: move to Archive).
    Archive,
    /// Move to Trash (expunge where the account has none).
    Trash,
    /// Move to Spam/Junk.
    Spam,
    /// Back to the inbox from Archive, Trash or Spam (also "undo" for the above).
    Inbox,
    /// Move to `mailbox_id` (copies in other accounts are skipped). For an
    /// Outlook category this adds the category and leaves the folder alone.
    Move,
    /// Take the label `mailbox_id` off (Gmail labels, Outlook categories).
    Unlabel,
    /// Delete for good what is in Trash or Spam; other copies stay.
    Destroy,
    /// Put the label `mailbox_id` on and leave the inbox alone (Gmail
    /// labels, Outlook categories). Folder accounts can only move, so for
    /// them this is `Move`.
    Label,
    /// Undo of `Archive`, `Trash` and `Spam`: back to where it was, which for
    /// Gmail can be no place at all. Only from [`restore`].
    #[serde(skip)]
    Restore,
}

/// Where a message was before an action: (message, account, mailbox, moved
/// to). No mailbox: in none, which Gmail calls archived. The last one is for
/// `Move`: what to take it out of again.
type Was = (Uuid, Uuid, Option<Uuid>, Option<Uuid>);

#[derive(Deserialize)]
pub struct ThreadActionRequest {
    thread_ids: Vec<Uuid>,
    op: ThreadOp,
    mailbox_id: Option<Uuid>,
    /// Chosen offline by a client that knew the mail up to then: leave what
    /// has arrived since alone.
    as_of: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Debug, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Skipped {
    account_id: AccountId,
    reason: &'static str,
}

#[derive(Serialize)]
pub struct ThreadActionResponse {
    /// Messages changed (locally now, at the provider shortly).
    changed: usize,
    /// Emptying a folder: there is more to delete, ask again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    more: bool,
    /// Accounts where the action could not apply, once each.
    skipped: Vec<Skipped>,
    /// For `/threads/restore`, after an action it can take back.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    undo: Vec<Was>,
}

pub async fn thread_actions(
    State(st): State<AppState>,
    user: AuthUser,
    Json(req): Json<ThreadActionRequest>,
) -> ApiResult<Json<ThreadActionResponse>> {
    if req.thread_ids.is_empty() || req.thread_ids.len() > MAX_THREADS {
        return Err(ApiError::BadRequest(format!("thread_ids must hold 1 to {MAX_THREADS} ids")));
    }
    run(&st, &user, req.op, &Pick::Threads(&req)).await
}

#[derive(Deserialize)]
pub struct MuteRequest {
    thread_ids: Vec<Uuid>,
    muted: bool,
    /// As in `ThreadActionRequest`: newer mail stays in the inbox.
    as_of: Option<chrono::DateTime<chrono::Utc>>,
}

/// Mute conversations: they leave the inbox, and so does new mail in them
/// (see `rules::run_on_new`). Unmuting leaves the mail where it is;
/// `archived` says which ones an undo should bring back.
pub async fn mute_threads(
    State(st): State<AppState>,
    user: AuthUser,
    Json(req): Json<MuteRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    if req.thread_ids.is_empty() || req.thread_ids.len() > MAX_THREADS {
        return Err(ApiError::BadRequest(format!("thread_ids must hold 1 to {MAX_THREADS} ids")));
    }
    let mut tx = st.store.user_tx(user.id).await?;
    let changed = messages::mute_threads(&mut tx, user.id, &req.thread_ids, req.muted).await?.len();
    let inbox = if req.muted { messages::threads_in_inbox(&mut tx, &req.thread_ids).await? } else { Vec::new() };
    tx.commit().await?;
    if changed > 0 {
        st.notify(user.id, crate::state::Event::Changed { seq_hint: None });
    }
    let mut skipped = Vec::new();
    if !inbox.is_empty() {
        let archive = ThreadActionRequest { thread_ids: inbox.clone(), op: ThreadOp::Archive, mailbox_id: None, as_of: req.as_of };
        skipped = run(&st, &user, ThreadOp::Archive, &Pick::Threads(&archive)).await?.0.skipped;
    }
    Ok(Json(serde_json::json!({ "changed": changed, "archived": inbox, "skipped": skipped })))
}

/// Messages emptied at once; the caller asks again while `more`.
const MAX_EMPTY: i64 = 2000;

#[derive(Deserialize)]
pub struct EmptyRequest {
    /// `trash` or `spam`.
    role: String,
    /// One account, or the accounts of a group; all of them by default.
    account: Option<Uuid>,
    /// Only what is from or to this address of `account`.
    address: Option<String>,
    group: Option<Uuid>,
}

/// Delete for good everything in Trash or Spam.
pub async fn empty_mailbox(
    State(st): State<AppState>,
    user: AuthUser,
    Json(req): Json<EmptyRequest>,
) -> ApiResult<Json<ThreadActionResponse>> {
    if !matches!(req.role.as_str(), "trash" | "spam") {
        return Err(ApiError::BadRequest("role must be trash or spam".into()));
    }
    run(&st, &user, ThreadOp::Destroy, &Pick::Folder(&req)).await
}

/// What an action applies to.
enum Pick<'a> {
    Threads(&'a ThreadActionRequest),
    Folder(&'a EmptyRequest),
}

async fn run(st: &AppState, user: &AuthUser, op: ThreadOp, pick: &Pick<'_>) -> ApiResult<Json<ThreadActionResponse>> {
    // A copy whose stored IMAP reference predates an earlier, not yet synced
    // move cannot be addressed. Ask for a sync and plan again for a moment
    // (this is what makes "undo" right after "archive" work).
    let mut attempt = 0;
    loop {
        let mut tx = st.store.user_tx(user.id).await?;
        let planned = match pick {
            Pick::Threads(req) => plan_threads(&mut tx, req).await?,
            Pick::Folder(req) => plan_empty(&mut tx, req).await?,
        };
        if planned.stale.is_empty() || attempt >= STALE_RETRIES {
            let changed = planned.apply(&mut tx, user.id).await?;
            if op == ThreadOp::Spam {
                // The user's own word now, even where the filter had said it.
                let ids: Vec<Uuid> = planned.local.iter().map(|l| l.0 .0).collect();
                mailmux_store::spam::mark_filtered(&mut tx, &ids, false).await?;
            }
            let mut touched = BTreeSet::new();
            for (account, action) in &planned.queue {
                mailmux_store::actions::enqueue(&mut tx, user.id, *account, action).await?;
                touched.insert(*account);
            }
            tx.commit().await?;
            let mut skipped = planned.skipped;
            for account in planned.stale {
                skipped.insert(Skipped { account_id: account, reason: "still syncing an earlier change, try again" });
            }
            for account in touched {
                st.sync.actions_queued(account);
            }
            // POP3: its next sync deletes what is in no folder any more.
            for account in &planned.sweep {
                st.sync.sync_now(*account);
            }
            if changed > 0 {
                st.notify(user.id, crate::state::Event::Changed { seq_hint: None });
            }
            return Ok(Json(ThreadActionResponse { changed, more: planned.more, skipped: skipped.into_iter().collect(), undo: planned.undo }));
        }
        drop(tx);
        for account in &planned.stale {
            st.sync.sync_now(*account);
        }
        attempt += 1;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}

const STALE_RETRIES: u32 = 6;

#[derive(Deserialize)]
pub struct RestoreRequest {
    /// From `undo` of `/threads/actions`.
    moves: Vec<Was>,
}

#[derive(Serialize)]
pub struct RestoreResponse {
    changed: usize,
    /// Still on their way to where the action sent them: ask again with these.
    left: Vec<Was>,
}

const MAX_RESTORE: usize = 2000;

/// Puts messages back where they were before an action.
pub async fn restore(State(st): State<AppState>, user: AuthUser, Json(req): Json<RestoreRequest>) -> ApiResult<Json<RestoreResponse>> {
    if req.moves.is_empty() || req.moves.len() > MAX_RESTORE {
        return Err(ApiError::BadRequest(format!("moves must hold 1 to {MAX_RESTORE} entries")));
    }
    let mut tx = st.store.user_tx(user.id).await?;
    let kinds: HashMap<AccountId, ProviderKind> =
        accounts::list_accounts(&mut tx).await?.into_iter().map(|a| (a.id, a.provider)).collect();
    let all = accounts::list_mailboxes(&mut tx, None).await?;
    let mut by_place: BTreeMap<(Uuid, Option<Uuid>, Option<Uuid>), Vec<mailmux_core::MessageId>> = BTreeMap::new();
    for (msg, account, mailbox, moved) in req.moves {
        by_place.entry((account, mailbox, moved)).or_default().push(mailmux_core::MessageId(msg));
    }
    let (mut changed, mut left, mut touched, mut stale) = (0, Vec::new(), BTreeSet::new(), BTreeSet::new());
    for ((account, mailbox, moved), msgs) in by_place {
        let Some(kind) = kinds.get(&AccountId(account)) else { continue };
        let boxes: Vec<Mailbox> = all.iter().filter(|b| b.account_id.0 == account).cloned().collect();
        let target = mailbox.and_then(|m| boxes.iter().find(|b| b.id.0 == m).cloned());
        // The folder is gone, and with it the place to go back to.
        if mailbox.is_some() && target.is_none() {
            continue;
        }
        let only = HashMap::from([(AccountId(account), *kind)]);
        for (op, target) in back(*kind, &boxes, target, moved) {
            let planned = plan_messages(&mut tx, op, target.as_ref(), &only, boxes.clone(), &msgs).await?;
            let n = planned.apply(&mut tx, user.id).await?;
            changed = n.max(changed);
            for (account, action) in &planned.queue {
                mailmux_store::actions::enqueue(&mut tx, user.id, *account, action).await?;
                touched.insert(*account);
            }
            left.extend(planned.stale_msgs.iter().map(|m| (m.0, account, mailbox, moved)));
            stale.extend(planned.stale);
        }
    }
    tx.commit().await?;
    for account in touched {
        st.sync.actions_queued(account);
    }
    for account in stale {
        st.sync.sync_now(account);
    }
    if changed > 0 {
        st.notify(user.id, crate::state::Event::Changed { seq_hint: None });
    }
    Ok(Json(RestoreResponse { changed, left }))
}

/// The steps that put a message back into `target`, out of `moved`.
fn back(kind: ProviderKind, boxes: &[Mailbox], target: Option<Mailbox>, moved: Option<Uuid>) -> Vec<(ThreadOp, Option<Mailbox>)> {
    let Some(moved) = moved else { return vec![(ThreadOp::Restore, target)] };
    if kind != ProviderKind::Gmail {
        return vec![(ThreadOp::Move, target)];
    }
    // The label it got with the move goes after the way back.
    let mut steps = vec![(ThreadOp::Restore, target)];
    match boxes.iter().find(|b| b.id.0 == moved) {
        Some(b) if b.role == "inbox" => steps.push((ThreadOp::Archive, None)),
        Some(b) => steps.push((ThreadOp::Unlabel, Some(b.clone()))),
        None => {}
    }
    steps
}

pub(crate) struct Planned {
    /// (message, leave, join) local changes.
    local: Vec<(mailmux_core::MessageId, Vec<MailboxId>, Vec<MailboxId>)>,
    pub(crate) queue: Vec<(AccountId, RemoteAction)>,
    skipped: BTreeSet<Skipped>,
    stale: BTreeSet<AccountId>,
    stale_msgs: BTreeSet<mailmux_core::MessageId>,
    undo: Vec<Was>,
    /// POP3 accounts with mail to delete for good.
    sweep: BTreeSet<AccountId>,
    more: bool,
}

impl Planned {
    pub(crate) async fn apply(&self, tx: &mut mailmux_store::Tx, user: mailmux_core::UserId) -> ApiResult<usize> {
        for (msg, remove, add) in &self.local {
            messages::move_local(tx, user, *msg, remove, None).await?;
            for a in add {
                messages::move_local(tx, user, *msg, &[], Some(*a)).await?;
            }
        }
        Ok(self.local.len())
    }
}

async fn plan_threads(tx: &mut mailmux_store::Tx, req: &ThreadActionRequest) -> ApiResult<Planned> {
    let kinds: HashMap<AccountId, ProviderKind> =
        accounts::list_accounts(tx).await?.into_iter().map(|a| (a.id, a.provider)).collect();
    let all = accounts::list_mailboxes(tx, None).await?;
    let target = match (req.op, req.mailbox_id) {
        (ThreadOp::Move | ThreadOp::Label, Some(id)) => Some(all.iter().find(|m| m.id.0 == id).ok_or(ApiError::NotFound)?.clone()),
        (ThreadOp::Unlabel, Some(id)) => Some(all.iter().find(|m| m.id.0 == id).ok_or(ApiError::NotFound)?.clone()),
        (ThreadOp::Move | ThreadOp::Label | ThreadOp::Unlabel, None) => {
            return Err(ApiError::BadRequest("this action needs mailbox_id".into()))
        }
        _ => None,
    };
    let msgs = messages::stored_by(tx, &req.thread_ids, req.as_of).await?;
    plan_messages(tx, req.op, target.as_ref(), &kinds, all, &msgs).await
}

/// Plan deleting for good the mail in one kind of folder of some accounts.
async fn plan_empty(tx: &mut mailmux_store::Tx, req: &EmptyRequest) -> ApiResult<Planned> {
    let group = match req.group {
        Some(g) => Some(mailmux_store::groups::get(tx, g).await?.ok_or(ApiError::NotFound)?),
        None => None,
    };
    let within = super::mail::within(tx, req.account, req.address.as_deref(), req.group).await?;
    let mut kinds: HashMap<AccountId, ProviderKind> =
        accounts::list_accounts(tx).await?.into_iter().map(|a| (a.id, a.provider)).collect();
    kinds.retain(|id, _| req.account.is_none_or(|a| a == id.0) && group.as_ref().is_none_or(|g| g.touches(id.0)));
    let mut boxes = accounts::list_mailboxes(tx, None).await?;
    boxes.retain(|b| kinds.contains_key(&b.account_id));
    // Emptying Trash leaves a copy in Spam alone, and the other way round.
    for b in boxes.iter_mut().filter(|b| b.role != req.role) {
        b.role = "custom".into();
    }
    let mut skipped = BTreeSet::new();
    let mut able = Vec::new();
    for (id, kind) in &kinds {
        match cannot_destroy(*kind) {
            None => able.push(*id),
            Some(reason) => {
                if !messages::in_role(tx, &[*id], within.as_deref(), &req.role, 1).await?.is_empty() {
                    skipped.insert(Skipped { account_id: *id, reason });
                }
            }
        }
    }
    kinds.retain(|id, _| able.contains(id));
    let msgs = messages::in_role(tx, &able, within.as_deref(), &req.role, MAX_EMPTY).await?;
    let mut out = plan_messages(tx, ThreadOp::Destroy, None, &kinds, boxes, &msgs).await?;
    out.skipped.extend(skipped);
    out.more = msgs.len() as i64 == MAX_EMPTY && !out.local.is_empty();
    Ok(out)
}

/// Whether a copy's remote id starts with the folder it is in, and so changes
/// when it moves.
fn in_folder(kind: ProviderKind) -> bool {
    matches!(kind, ProviderKind::Imap | ProviderKind::Ews)
}

/// Why mail of this provider cannot be deleted for good from here.
fn cannot_destroy(kind: ProviderKind) -> Option<&'static str> {
    match kind {
        ProviderKind::Imap | ProviderKind::Pop3 | ProviderKind::Jmap | ProviderKind::Ews | ProviderKind::Graph => None,
        ProviderKind::Gmail => Some("Gmail deletes mail in Trash and Spam by itself after 30 days"),
        _ => Some("the provider empties this folder by itself"),
    }
}

/// Plan `op` for each of `msgs`, copy by copy.
pub(crate) async fn plan_messages(
    tx: &mut mailmux_store::Tx,
    op: ThreadOp,
    target: Option<&Mailbox>,
    kinds: &HashMap<AccountId, ProviderKind>,
    all: Vec<Mailbox>,
    msgs: &[mailmux_core::MessageId],
) -> ApiResult<Planned> {
    let mut by_account: HashMap<AccountId, Vec<Mailbox>> = HashMap::new();
    for m in all {
        by_account.entry(m.account_id).or_default().push(m);
    }
    let mut out = Planned { local: Vec::new(), queue: Vec::new(), skipped: BTreeSet::new(), stale: BTreeSet::new(), stale_msgs: BTreeSet::new(), undo: Vec::new(), sweep: BTreeSet::new(), more: false };
    {
        for &msg_id in msgs {
            let members = messages::message_mailbox_ids(tx, msg_id).await?;
            let mut remove = Vec::new();
            let mut add = Vec::new();
            let copies = messages::message_copies_with_mailboxes(tx, msg_id).await?;
            if copies.is_empty() {
                // IMAP: a sync has seen it leave one folder, not yet arrive in
                // the other.
                let account = messages::message_account(tx, msg_id).await?;
                let account = account.filter(|a| kinds.get(a).is_some_and(|k| in_folder(*k)));
                if let Some(a) = account {
                    out.stale.insert(a);
                    out.stale_msgs.insert(msg_id);
                }
            }
            for (account, remote_id, copy_boxes) in copies {
                let Some(kind) = kinds.get(&account) else { continue };
                let boxes = by_account.get(&account).map(Vec::as_slice).unwrap_or(&[]);
                // Outlook: two copies of one message (Sent Items and Inbox
                // for mail to yourself) are planned from their own folder,
                // so archiving the Inbox copy leaves the sent one alone.
                let copy_members: Vec<MailboxId>;
                let members = match (&copy_boxes, *kind) {
                    (Some(cb), ProviderKind::Graph | ProviderKind::Jmap) => {
                        copy_members = boxes.iter().filter(|b| cb.contains(&b.remote_id)).map(|b| b.id).collect();
                        &copy_members
                    }
                    _ => &members,
                };
                match plan_copy(op, *kind, &remote_id, boxes, members, target) {
                    Ok(p) => {
                        if op == ThreadOp::Destroy && *kind == ProviderKind::Pop3 && !p.remove.is_empty() {
                            out.sweep.insert(account);
                        }
                        out.undo.extend(was(op, *kind, boxes, members, &p).map(|(from, to)| (msg_id.0, account.0, from.map(|m| m.0), to.map(|m| m.0))));
                        out.queue.extend(p.action.map(|a| (account, a)));
                        remove.extend(p.remove);
                        add.extend(p.add);
                    }
                    Err(STALE) => {
                        out.stale.insert(account);
                        out.stale_msgs.insert(msg_id);
                    }
                    Err(reason) => {
                        out.skipped.insert(Skipped { account_id: account, reason });
                    }
                }
            }
            if !remove.is_empty() || !add.is_empty() {
                out.local.push((msg_id, remove, add));
            }
        }
    }
    Ok(out)
}

/// Where a copy goes when `p` is taken back; `None` if that cannot be done,
/// `(None, _)` if it was in no mailbox. Second: where `Move` put it.
fn was(op: ThreadOp, kind: ProviderKind, boxes: &[Mailbox], members: &[MailboxId], p: &CopyPlan) -> Option<(Option<MailboxId>, Option<MailboxId>)> {
    if !matches!(op, ThreadOp::Archive | ThreadOp::Trash | ThreadOp::Spam | ThreadOp::Move) || p.action.is_none() && p.add.is_none() {
        return None;
    }
    let to = p.add.filter(|t| op == ThreadOp::Move && !members.contains(t));
    let inbox = boxes.iter().find(|b| b.role == "inbox").map(|b| b.id);
    let mut left = p.remove.iter().filter(|m| members.contains(m));
    let from = left.clone().find(|m| Some(**m) == inbox).or(left.next()).copied();
    match kind {
        ProviderKind::Gmail => Some((from, to)),
        // Without a Trash it was deleted for good.
        _ if op != ThreadOp::Archive && p.add.is_none() => None,
        _ => from.map(|f| (Some(f), to)),
    }
}

/// What to do for one copy of a message.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct CopyPlan {
    action: Option<RemoteAction>,
    remove: Vec<MailboxId>,
    add: Option<MailboxId>,
}

/// Plan one copy. `boxes` are the copy's account mailboxes; `members` the
/// message's current memberships (any account). `Ok(default)` = nothing to do.
pub(crate) fn plan_copy(
    op: ThreadOp,
    kind: ProviderKind,
    remote_id: &str,
    boxes: &[Mailbox],
    members: &[MailboxId],
    target: Option<&Mailbox>,
) -> Result<CopyPlan, &'static str> {
    let role = |r: &str| boxes.iter().find(|m| m.role == r);
    let member = |m: &Mailbox| members.contains(&m.id);
    let rid = remote_id.to_string();
    let is_category = |m: &Mailbox| kind == ProviderKind::Graph && category_name(&m.remote_id).is_some();

    if op == ThreadOp::Label {
        let t = target.ok_or("no target")?;
        if kind != ProviderKind::Gmail || t.role != "custom" {
            return plan_copy(ThreadOp::Move, kind, remote_id, boxes, members, target);
        }
        if !boxes.iter().any(|b| b.id == t.id) {
            return Err("target mailbox is in another account");
        }
        if member(t) {
            return Ok(CopyPlan::default());
        }
        return Ok(CopyPlan {
            action: Some(RemoteAction::AddLabel { remote_id: rid, mailbox: t.remote_id.clone() }),
            remove: Vec::new(),
            add: Some(t.id),
        });
    }

    if op == ThreadOp::Unlabel {
        let t = target.ok_or("no target")?;
        if !boxes.iter().any(|b| b.id == t.id) {
            return Err("target mailbox is in another account");
        }
        let label = match kind {
            ProviderKind::Gmail => t.role == "custom",
            _ => is_category(t),
        };
        if !label {
            return Err("not a label");
        }
        if !member(t) {
            return Ok(CopyPlan::default());
        }
        return Ok(CopyPlan {
            action: Some(RemoteAction::RemoveLabel { remote_id: rid, mailbox: t.remote_id.clone() }),
            remove: vec![t.id],
            add: None,
        });
    }
    if let (ThreadOp::Move, Some(t)) = (op, target) {
        if is_category(t) {
            if !boxes.iter().any(|b| b.id == t.id) {
                return Err("target mailbox is in another account");
            }
            if member(t) {
                return Ok(CopyPlan::default());
            }
            return Ok(CopyPlan {
                action: Some(RemoteAction::AddLabel { remote_id: rid, mailbox: t.remote_id.clone() }),
                remove: Vec::new(),
                add: Some(t.id),
            });
        }
    }

    if op == ThreadOp::Restore {
        let binned = boxes.iter().find(|m| member(m) && matches!(m.role.as_str(), "trash" | "spam") && Some(m.id) != target.map(|t| t.id));
        return match (kind, target, binned) {
            (_, Some(t), None) if member(t) => Ok(CopyPlan::default()),
            (ProviderKind::Gmail, Some(t), _) => Ok(CopyPlan {
                action: Some(RemoteAction::Move { remote_id: rid, to_mailbox: t.remote_id.clone() }),
                remove: binned.map(|m| m.id).into_iter().collect(),
                add: Some(t.id),
            }),
            (ProviderKind::Gmail, None, Some(b)) => Ok(CopyPlan {
                action: Some(RemoteAction::RemoveLabel { remote_id: rid, mailbox: b.remote_id.clone() }),
                remove: vec![b.id],
                add: None,
            }),
            // Archived: it stays in the other mailboxes it is filed in.
            (ProviderKind::Jmap, Some(t), None) if !boxes.iter().any(|m| member(m) && m.role == "archive") => Ok(CopyPlan {
                action: Some(RemoteAction::AddLabel { remote_id: rid, mailbox: t.remote_id.clone() }),
                remove: Vec::new(),
                add: Some(t.id),
            }),
            (_, Some(_), _) => plan_copy(ThreadOp::Move, kind, remote_id, boxes, members, target),
            (_, None, _) => Ok(CopyPlan::default()),
        };
    }

    if op == ThreadOp::Destroy {
        if let Some(reason) = cannot_destroy(kind) {
            return Err(reason);
        }
        let binned = |m: &&Mailbox| member(m) && matches!(m.role.as_str(), "trash" | "spam");
        if kind == ProviderKind::Pop3 {
            let remove = boxes.iter().filter(binned).map(|m| m.id).collect();
            return Ok(CopyPlan { action: None, remove, add: None });
        }
        if kind == ProviderKind::Graph {
            // One folder; the categories go with the message.
            let binned = boxes.iter().any(|m| binned(&m) && !is_category(m));
            let remove = boxes.iter().filter(|m| binned && member(m)).map(|m| m.id).collect();
            return Ok(CopyPlan { action: binned.then_some(RemoteAction::Destroy { remote_id: rid }), remove, add: None });
        }
        if kind == ProviderKind::Jmap {
            let at: Vec<MailboxId> = boxes.iter().filter(|b| member(b)).map(|b| b.id).collect();
            // Filed elsewhere too: it is not only in the bin.
            if at.is_empty() || at.len() != boxes.iter().filter(binned).count() {
                return Ok(CopyPlan::default());
            }
            return Ok(CopyPlan { action: Some(RemoteAction::Destroy { remote_id: rid }), remove: at, add: None });
        }
        let folder = remote_id.split('\u{1F}').next().unwrap_or("");
        if let Some(b) = boxes.iter().filter(binned).find(|m| m.remote_id == folder) {
            return Ok(CopyPlan { action: Some(RemoteAction::Destroy { remote_id: rid }), remove: vec![b.id], add: None });
        }
        // In Trash here, but the reference still names the folder it left.
        let moved = boxes.iter().any(|m| binned(&m)) && !boxes.iter().any(|m| m.remote_id == folder && member(m));
        return if moved { Err(STALE) } else { Ok(CopyPlan::default()) };
    }

    if kind == ProviderKind::Gmail {
        // Labels: membership is per message, the provider adds/removes labels.
        let inbox = role("inbox");
        let in_inbox = inbox.is_some_and(member);
        return Ok(match op {
            ThreadOp::Archive => match inbox {
                Some(i) if in_inbox => CopyPlan {
                    action: Some(RemoteAction::RemoveLabel { remote_id: rid, mailbox: i.remote_id.clone() }),
                    remove: vec![i.id],
                    add: None,
                },
                _ => CopyPlan::default(),
            },
            ThreadOp::Trash => {
                let trash = role("trash").ok_or("no Trash label")?;
                if member(trash) {
                    return Ok(CopyPlan::default());
                }
                CopyPlan {
                    action: Some(RemoteAction::Delete { remote_id: rid }),
                    remove: [inbox, role("spam")].into_iter().flatten().map(|m| m.id).collect(),
                    add: Some(trash.id),
                }
            }
            ThreadOp::Spam => {
                let spam = role("spam").ok_or("no Spam label")?;
                if member(spam) {
                    return Ok(CopyPlan::default());
                }
                CopyPlan {
                    action: Some(RemoteAction::Move { remote_id: rid, to_mailbox: spam.remote_id.clone() }),
                    remove: inbox.map(|m| m.id).into_iter().collect(),
                    add: Some(spam.id),
                }
            }
            ThreadOp::Inbox => {
                let inbox = inbox.ok_or("no Inbox")?;
                let binned: Vec<&Mailbox> = [role("trash"), role("spam")].into_iter().flatten().filter(|m| member(m)).collect();
                // A sent or draft message that was never in the inbox stays out of it.
                let own = [role("sent"), role("drafts")].into_iter().flatten().any(member);
                if in_inbox || (binned.is_empty() && own) {
                    return Ok(CopyPlan::default());
                }
                CopyPlan {
                    action: Some(RemoteAction::Move { remote_id: rid, to_mailbox: inbox.remote_id.clone() }),
                    remove: binned.iter().map(|m| m.id).collect(),
                    add: Some(inbox.id),
                }
            }
            ThreadOp::Unlabel | ThreadOp::Label | ThreadOp::Destroy | ThreadOp::Restore => unreachable!("handled above"),
            ThreadOp::Move => {
                let t = target.ok_or("no target")?;
                if !boxes.iter().any(|b| b.id == t.id) {
                    return Err("target mailbox is in another account");
                }
                let left: Vec<MailboxId> =
                    [inbox, role("trash"), role("spam")].into_iter().flatten().filter(|m| member(m) && m.id != t.id).map(|m| m.id).collect();
                if member(t) && left.is_empty() {
                    return Ok(CopyPlan::default());
                }
                CopyPlan {
                    action: Some(RemoteAction::Move { remote_id: rid, to_mailbox: t.remote_id.clone() }),
                    remove: left,
                    add: Some(t.id),
                }
            }
        });
    }

    if kind == ProviderKind::Jmap {
        // A message can be in several mailboxes. Moving takes it out of all,
        // as in a folder; archiving only out of the Inbox if it is filed
        // elsewhere too.
        let inbox = role("inbox");
        let has = |r: &str| role(r).is_some_and(member);
        let to = match op {
            ThreadOp::Archive => {
                let Some(inbox) = inbox.filter(|m| member(m)) else { return Ok(CopyPlan::default()) };
                if boxes.iter().any(|b| member(b) && b.id != inbox.id) {
                    return Ok(CopyPlan {
                        action: Some(RemoteAction::RemoveLabel { remote_id: rid, mailbox: inbox.remote_id.clone() }),
                        remove: vec![inbox.id],
                        add: None,
                    });
                }
                role("archive").ok_or("no Archive folder")?
            }
            ThreadOp::Trash => role("trash").ok_or("no Trash folder")?,
            ThreadOp::Spam => role("spam").ok_or("no Spam folder")?,
            ThreadOp::Inbox if !["archive", "trash", "spam"].iter().any(|r| has(r)) => return Ok(CopyPlan::default()),
            ThreadOp::Inbox => inbox.ok_or("no Inbox")?,
            ThreadOp::Unlabel | ThreadOp::Label | ThreadOp::Destroy | ThreadOp::Restore => unreachable!("handled above"),
            ThreadOp::Move => {
                let t = target.ok_or("no target")?;
                boxes.iter().find(|b| b.id == t.id).ok_or("target mailbox is in another account")?
            }
        };
        let remove: Vec<MailboxId> = boxes.iter().filter(|b| member(b) && b.id != to.id).map(|b| b.id).collect();
        if member(to) && remove.is_empty() {
            return Ok(CopyPlan::default());
        }
        let action = match op {
            ThreadOp::Trash => RemoteAction::Delete { remote_id: rid },
            _ => RemoteAction::Move { remote_id: rid, to_mailbox: to.remote_id.clone() },
        };
        return Ok(CopyPlan { action: Some(action), remove, add: (!member(to)).then_some(to.id) });
    }

    if kind == ProviderKind::Pop3 {
        // The server has no folders: they are Mailmux's own, nothing to queue.
        let sent = remote_id.starts_with(LOCAL_SENT_PREFIX);
        let to = match op {
            ThreadOp::Archive if !role("inbox").is_some_and(member) => return Ok(CopyPlan::default()),
            ThreadOp::Archive => role("archive").ok_or("no Archive folder")?,
            ThreadOp::Trash => role("trash").ok_or("no Trash folder")?,
            ThreadOp::Spam => role("spam").ok_or("no Spam folder")?,
            ThreadOp::Inbox if !["archive", "trash", "spam"].iter().any(|r| role(r).is_some_and(member)) => {
                return Ok(CopyPlan::default())
            }
            // Mail sent from here goes back where it came from.
            ThreadOp::Inbox => role(if sent { "sent" } else { "inbox" }).ok_or("no Inbox")?,
            ThreadOp::Unlabel | ThreadOp::Label | ThreadOp::Destroy | ThreadOp::Restore => unreachable!("handled above"),
            ThreadOp::Move => {
                let t = target.ok_or("no target")?;
                boxes.iter().find(|b| b.id == t.id).ok_or("target mailbox is in another account")?
            }
        };
        if member(to) {
            return Ok(CopyPlan::default());
        }
        let remove = boxes.iter().filter(|b| member(b) && b.id != to.id).map(|b| b.id).collect();
        return Ok(CopyPlan { action: None, remove, add: Some(to.id) });
    }

    // Folders: each copy sits in exactly one mailbox.
    let current = if in_folder(kind) {
        let folder = remote_id.split('\u{1F}').next().unwrap_or("");
        boxes.iter().find(|m| m.remote_id == folder)
    } else {
        // Outlook: the folder, not one of the categories.
        boxes.iter().find(|m| member(m) && !is_category(m))
    };
    let Some(current) = current else { return Ok(CopyPlan::default()) };
    // The reference names the folder; if the message already left it
    // locally, an earlier move has not been synced back yet.
    if in_folder(kind) && !member(current) {
        return Err(STALE);
    }
    let move_to = |to: &Mailbox| CopyPlan {
        action: Some(RemoteAction::Move { remote_id: rid.clone(), to_mailbox: to.remote_id.clone() }),
        remove: vec![current.id],
        add: Some(to.id),
    };
    Ok(match op {
        ThreadOp::Archive => {
            if current.role != "inbox" {
                return Ok(CopyPlan::default());
            }
            move_to(role("archive").ok_or("no Archive folder")?)
        }
        ThreadOp::Trash => match role("trash") {
            Some(t) if t.id == current.id => CopyPlan::default(),
            Some(t) => CopyPlan { action: Some(RemoteAction::Delete { remote_id: rid.clone() }), ..move_to(t) },
            // No Trash: the provider expunges.
            None => CopyPlan { action: Some(RemoteAction::Delete { remote_id: rid }), remove: vec![current.id], add: None },
        },
        ThreadOp::Spam => {
            let spam = role("spam").ok_or("no Spam folder")?;
            if spam.id == current.id {
                return Ok(CopyPlan::default());
            }
            move_to(spam)
        }
        ThreadOp::Inbox => {
            if !matches!(current.role.as_str(), "archive" | "trash" | "spam" | "all") {
                return Ok(CopyPlan::default());
            }
            move_to(role("inbox").ok_or("no Inbox")?)
        }
        ThreadOp::Unlabel | ThreadOp::Label | ThreadOp::Destroy | ThreadOp::Restore => unreachable!("handled above"),
        ThreadOp::Move => {
            let t = target.ok_or("no target")?;
            if !boxes.iter().any(|b| b.id == t.id) {
                return Err("target mailbox is in another account");
            }
            if t.id == current.id {
                return Ok(CopyPlan::default());
            }
            move_to(t)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mb(account: AccountId, remote: &str, role: &str) -> Mailbox {
        Mailbox {
            id: MailboxId::new(),
            account_id: account,
            remote_id: remote.into(),
            name: remote.into(),
            role: role.into(),
            selectable: true,
        }
    }

    struct Acc {
        boxes: Vec<Mailbox>,
    }
    impl Acc {
        fn new(spec: &[(&str, &str)]) -> Self {
            let a = AccountId::new();
            Acc { boxes: spec.iter().map(|(r, role)| mb(a, r, role)).collect() }
        }
        fn get(&self, role: &str) -> &Mailbox {
            self.boxes.iter().find(|m| m.role == role).unwrap()
        }
    }

    fn gmail() -> Acc {
        Acc::new(&[("INBOX", "inbox"), ("TRASH", "trash"), ("SPAM", "spam"), ("SENT", "sent"), ("DRAFT", "drafts"), ("Label_1", "custom")])
    }
    fn imap(with_archive: bool) -> Acc {
        let mut v = vec![("INBOX", "inbox"), ("Trash", "trash"), ("Junk", "spam"), ("Sent", "sent"), ("Work", "custom")];
        if with_archive {
            v.push(("Archive", "archive"));
        }
        Acc::new(&v)
    }
    fn rid(folder: &str) -> String {
        format!("{folder}\u{1F}7\u{1F}42")
    }

    #[test]
    fn gmail_archive_removes_inbox_label_only_when_present() {
        let g = gmail();
        let inbox = g.get("inbox");
        let p = plan_copy(ThreadOp::Archive, ProviderKind::Gmail, "m1", &g.boxes, &[inbox.id], None).unwrap();
        assert_eq!(p.action, Some(RemoteAction::RemoveLabel { remote_id: "m1".into(), mailbox: "INBOX".into() }));
        assert_eq!(p.remove, vec![inbox.id]);
        assert_eq!(p.add, None);
        let sent = g.get("sent");
        assert_eq!(plan_copy(ThreadOp::Archive, ProviderKind::Gmail, "m1", &g.boxes, &[sent.id], None).unwrap(), CopyPlan::default());
    }

    #[test]
    fn gmail_trash_spam_and_back() {
        let g = gmail();
        let (inbox, trash, spam, sent) = (g.get("inbox"), g.get("trash"), g.get("spam"), g.get("sent"));
        let p = plan_copy(ThreadOp::Trash, ProviderKind::Gmail, "m1", &g.boxes, &[inbox.id], None).unwrap();
        assert!(matches!(p.action, Some(RemoteAction::Delete { .. })));
        assert_eq!(p.add, Some(trash.id));
        assert!(p.remove.contains(&inbox.id));

        let p = plan_copy(ThreadOp::Spam, ProviderKind::Gmail, "m1", &g.boxes, &[inbox.id], None).unwrap();
        assert_eq!(p.action, Some(RemoteAction::Move { remote_id: "m1".into(), to_mailbox: "SPAM".into() }));

        let p = plan_copy(ThreadOp::Inbox, ProviderKind::Gmail, "m1", &g.boxes, &[trash.id], None).unwrap();
        assert_eq!(p.action, Some(RemoteAction::Move { remote_id: "m1".into(), to_mailbox: "INBOX".into() }));
        assert_eq!(p.remove, vec![trash.id]);
        assert_eq!(p.add, Some(inbox.id));
        // archived received mail comes back; a sent reply does not
        assert!(plan_copy(ThreadOp::Inbox, ProviderKind::Gmail, "m1", &g.boxes, &[], None).unwrap().action.is_some());
        assert_eq!(plan_copy(ThreadOp::Inbox, ProviderKind::Gmail, "m1", &g.boxes, &[sent.id], None).unwrap(), CopyPlan::default());
        // but a trashed sent message is restored
        assert!(plan_copy(ThreadOp::Inbox, ProviderKind::Gmail, "m1", &g.boxes, &[sent.id, trash.id], None).unwrap().action.is_some());
        let _ = spam;
    }

    /// The memberships a synced IMAP copy in `folder` has.
    fn at(acc: &Acc, folder: &str) -> Vec<MailboxId> {
        vec![acc.boxes.iter().find(|m| m.remote_id == folder).unwrap().id]
    }

    #[test]
    fn imap_archive_needs_an_archive_folder() {
        let with = imap(true);
        let p = plan_copy(ThreadOp::Archive, ProviderKind::Imap, &rid("INBOX"), &with.boxes, &at(&with, "INBOX"), None).unwrap();
        assert_eq!(p.action, Some(RemoteAction::Move { remote_id: rid("INBOX"), to_mailbox: "Archive".into() }));
        assert_eq!(p.remove, vec![with.get("inbox").id]);
        assert_eq!(p.add, Some(with.get("archive").id));
        // a copy in Sent is not touched by archive
        assert_eq!(plan_copy(ThreadOp::Archive, ProviderKind::Imap, &rid("Sent"), &with.boxes, &at(&with, "Sent"), None).unwrap(), CopyPlan::default());
        let without = imap(false);
        assert_eq!(plan_copy(ThreadOp::Archive, ProviderKind::Imap, &rid("INBOX"), &without.boxes, &at(&without, "INBOX"), None), Err("no Archive folder"));
    }

    #[test]
    fn imap_trash_restore_and_move() {
        let a = imap(true);
        let p = plan_copy(ThreadOp::Trash, ProviderKind::Imap, &rid("INBOX"), &a.boxes, &at(&a, "INBOX"), None).unwrap();
        assert_eq!(p.action, Some(RemoteAction::Delete { remote_id: rid("INBOX") }));
        assert_eq!(p.add, Some(a.get("trash").id));
        let p = plan_copy(ThreadOp::Inbox, ProviderKind::Imap, &rid("Trash"), &a.boxes, &at(&a, "Trash"), None).unwrap();
        assert_eq!(p.action, Some(RemoteAction::Move { remote_id: rid("Trash"), to_mailbox: "INBOX".into() }));
        // restoring never pulls a Sent copy into the inbox
        assert_eq!(plan_copy(ThreadOp::Inbox, ProviderKind::Imap, &rid("Sent"), &a.boxes, &at(&a, "Sent"), None).unwrap(), CopyPlan::default());
        let work = a.get("custom");
        let p = plan_copy(ThreadOp::Move, ProviderKind::Imap, &rid("INBOX"), &a.boxes, &at(&a, "INBOX"), Some(work)).unwrap();
        assert_eq!(p.action, Some(RemoteAction::Move { remote_id: rid("INBOX"), to_mailbox: "Work".into() }));
        let other = imap(true);
        assert_eq!(
            plan_copy(ThreadOp::Move, ProviderKind::Imap, &rid("INBOX"), &a.boxes, &at(&a, "INBOX"), Some(other.get("custom"))),
            Err("target mailbox is in another account")
        );
    }

    #[test]
    fn imap_reference_left_behind_by_an_unsynced_move_is_stale() {
        let a = imap(true);
        // archived locally (now in Archive), but the copy still names INBOX
        for kind in [ProviderKind::Imap, ProviderKind::Ews] {
            assert_eq!(plan_copy(ThreadOp::Inbox, kind, &rid("INBOX"), &a.boxes, &at(&a, "Archive"), None), Err(STALE));
        }
    }

    /// Every message goes back to where it was, not to the inbox.
    #[test]
    fn undo_restores_the_place() {
        let there_and_back = |acc: &Acc, kind, op, from: Option<&Mailbox>, id: &str, then_id: &str| {
            let members: Vec<MailboxId> = from.map(|m| m.id).into_iter().collect();
            let p = plan_copy(op, kind, id, &acc.boxes, &members, None).unwrap();
            let back = was(op, kind, &acc.boxes, &members, &p).expect("can be undone");
            assert_eq!(back, (from.map(|m| m.id), None), "{kind:?} {op:?}");
            let now: Vec<MailboxId> = members.into_iter().filter(|m| !p.remove.contains(m)).chain(p.add).collect();
            let r = plan_copy(ThreadOp::Restore, kind, then_id, &acc.boxes, &now, from).unwrap();
            let after: Vec<MailboxId> = now.into_iter().filter(|m| !r.remove.contains(m)).chain(r.add).collect();
            assert_eq!(after, from.map(|m| m.id).into_iter().collect::<Vec<_>>(), "{kind:?} {op:?}");
            r.action
        };
        let g = gmail();
        // Archived in Gmail: out of Trash, and not into the inbox.
        let a = there_and_back(&g, ProviderKind::Gmail, ThreadOp::Trash, None, "m1", "m1");
        assert_eq!(a, Some(RemoteAction::RemoveLabel { remote_id: "m1".into(), mailbox: "TRASH".into() }));
        for op in [ThreadOp::Archive, ThreadOp::Trash, ThreadOp::Spam] {
            there_and_back(&g, ProviderKind::Gmail, op, Some(g.get("inbox")), "m1", "m1");
        }
        let i = imap(true);
        for (op, folder) in [(ThreadOp::Trash, "Trash"), (ThreadOp::Spam, "Junk")] {
            for role in ["inbox", "archive", "sent", "custom"] {
                let from = i.get(role);
                let (id, then) = (rid(&from.remote_id), rid(folder));
                there_and_back(&i, ProviderKind::Imap, op, Some(from), &id, &then);
                there_and_back(&i, ProviderKind::Pop3, op, Some(from), "x", "x");
                there_and_back(&i, ProviderKind::Graph, op, Some(from), "x", "x");
                there_and_back(&i, ProviderKind::Jmap, op, Some(from), "x", "x");
            }
        }
        for kind in [ProviderKind::Pop3, ProviderKind::Graph, ProviderKind::Jmap] {
            there_and_back(&i, kind, ThreadOp::Archive, Some(i.get("inbox")), "x", "x");
        }
        // Filed in a folder too: archiving only took it out of the inbox.
        let (inbox, work) = (i.get("inbox"), i.get("custom"));
        let p = plan_copy(ThreadOp::Archive, ProviderKind::Jmap, "x", &i.boxes, &[inbox.id, work.id], None).unwrap();
        assert_eq!(was(ThreadOp::Archive, ProviderKind::Jmap, &i.boxes, &[inbox.id, work.id], &p), Some((Some(inbox.id), None)));
        let r = plan_copy(ThreadOp::Restore, ProviderKind::Jmap, "x", &i.boxes, &[work.id], Some(inbox)).unwrap();
        assert_eq!((r.remove, r.add), (vec![], Some(inbox.id)));
        // Nothing changed, nothing to undo; and a deleted one is gone.
        assert_eq!(was(ThreadOp::Archive, ProviderKind::Imap, &i.boxes, &[inbox.id], &CopyPlan::default()), None);
        let gone = CopyPlan { action: Some(RemoteAction::Delete { remote_id: "x".into() }), remove: vec![inbox.id], add: None };
        assert_eq!(was(ThreadOp::Trash, ProviderKind::Imap, &i.boxes, &[inbox.id], &gone), None);
    }

    /// "Move to…" taken back: out of the new folder or label, unless it had
    /// that before.
    #[test]
    fn undo_of_a_move() {
        let there_and_back = |acc: &Acc, kind, at: &[&str], to: &str, id: &str, then_id: &str| {
            let before: Vec<MailboxId> = at.iter().map(|r| acc.get(r).id).collect();
            let apply = |now: &[MailboxId], p: &CopyPlan| -> Vec<MailboxId> {
                let mut v: Vec<_> = now.iter().copied().filter(|m| !p.remove.contains(m) && p.add != Some(*m)).collect();
                v.extend(p.add);
                v
            };
            let p = plan_copy(ThreadOp::Move, kind, id, &acc.boxes, &before, Some(acc.get(to))).unwrap();
            let (from, moved) = was(ThreadOp::Move, kind, &acc.boxes, &before, &p).expect("can be undone");
            let mut now = apply(&before, &p);
            let target = from.map(|f| acc.boxes.iter().find(|b| b.id == f).unwrap().clone());
            for (op, t) in back(kind, &acc.boxes, target, moved.map(|m| m.0)) {
                let r = plan_copy(op, kind, then_id, &acc.boxes, &now, t.as_ref()).unwrap();
                now = apply(&now, &r);
            }
            let (mut a, mut b) = (now, before);
            a.sort();
            b.sort();
            assert_eq!(a, b, "{kind:?} {at:?} to {to}");
        };
        let g = gmail();
        for at in [&["inbox"][..], &[], &["sent"], &["trash"], &["spam"], &["inbox", "custom"], &["trash", "custom"]] {
            there_and_back(&g, ProviderKind::Gmail, at, "custom", "m", "m");
        }
        there_and_back(&g, ProviderKind::Gmail, &["custom"], "inbox", "m", "m");
        let i = imap(true);
        for from in ["inbox", "sent", "archive", "trash", "spam"] {
            there_and_back(&i, ProviderKind::Imap, &[from], "custom", &rid(&i.get(from).remote_id), &rid("Work"));
            for kind in [ProviderKind::Pop3, ProviderKind::Graph, ProviderKind::Jmap] {
                there_and_back(&i, kind, &[from], "custom", "x", "x");
            }
        }
    }

    #[test]
    fn graph_uses_membership_for_the_current_folder() {
        let a = Acc::new(&[("AAInbox", "inbox"), ("AAArchive", "archive"), ("AADeleted", "trash"), ("AAJunk", "spam")]);
        let p = plan_copy(ThreadOp::Archive, ProviderKind::Graph, "msg-1", &a.boxes, &[a.get("inbox").id], None).unwrap();
        assert_eq!(p.action, Some(RemoteAction::Move { remote_id: "msg-1".into(), to_mailbox: "AAArchive".into() }));
    }

    #[test]
    fn destroy_only_touches_trash_and_spam() {
        let a = Acc::new(&[("INBOX", "inbox"), ("Trash", "trash"), ("Junk", "spam")]);
        let (inbox, trash) = (a.get("inbox").id, a.get("trash").id);
        let plan = |kind, rid: &str, at: &[MailboxId]| plan_copy(ThreadOp::Destroy, kind, rid, &a.boxes, at, None);
        let destroy = |rid: &str| CopyPlan {
            action: Some(RemoteAction::Destroy { remote_id: rid.into() }),
            remove: vec![trash],
            add: None,
        };
        let (t, i) = ("Trash\u{1F}1\u{1F}7", "INBOX\u{1F}1\u{1F}7");
        assert_eq!(plan(ProviderKind::Imap, t, &[trash]), Ok(destroy(t)));
        assert_eq!(plan(ProviderKind::Imap, i, &[inbox]), Ok(CopyPlan::default()));
        // A copy in each: only the one in Trash goes.
        assert_eq!(plan(ProviderKind::Imap, i, &[inbox, trash]), Ok(CopyPlan::default()));
        assert_eq!(plan(ProviderKind::Imap, i, &[trash]), Err(STALE), "moved a moment ago");
        assert_eq!(plan(ProviderKind::Pop3, "u", &[trash]), Ok(CopyPlan { action: None, remove: vec![trash], add: None }));
        assert_eq!(plan(ProviderKind::Pop3, "u", &[inbox]), Ok(CopyPlan::default()));
        assert!(plan(ProviderKind::Gmail, "g", &[trash]).is_err());
        assert_eq!(plan(ProviderKind::Graph, "m", &[trash]), Ok(destroy("m")));
        assert_eq!(plan(ProviderKind::Graph, "m", &[inbox]), Ok(CopyPlan::default()));
    }

    #[test]
    fn jmap_messages_can_be_in_several_mailboxes() {
        let a = Acc::new(&[("i", "inbox"), ("t", "trash"), ("j", "spam"), ("a", "archive"), ("w", "custom")]);
        let id = |r: &str| a.get(r).id;
        let plan = |op, at: &[&str], to: Option<&str>| {
            let at: Vec<_> = at.iter().map(|r| id(r)).collect();
            plan_copy(op, ProviderKind::Jmap, "M", &a.boxes, &at, to.map(|r| a.get(r))).unwrap()
        };
        let moved = |to: &str| Some(RemoteAction::Move { remote_id: "M".into(), to_mailbox: to.into() });
        assert_eq!(plan(ThreadOp::Archive, &["inbox"], None), CopyPlan { action: moved("a"), remove: vec![id("inbox")], add: Some(id("archive")) });
        let off = RemoteAction::RemoveLabel { remote_id: "M".into(), mailbox: "i".into() };
        assert_eq!(plan(ThreadOp::Archive, &["inbox", "custom"], None), CopyPlan { action: Some(off), remove: vec![id("inbox")], add: None });
        assert_eq!(plan(ThreadOp::Archive, &["custom"], None), CopyPlan::default());
        let bin = RemoteAction::Delete { remote_id: "M".into() };
        assert_eq!(plan(ThreadOp::Trash, &["inbox", "custom"], None), CopyPlan { action: Some(bin), remove: vec![id("inbox"), id("custom")], add: Some(id("trash")) });
        assert_eq!(plan(ThreadOp::Trash, &["trash"], None), CopyPlan::default());
        assert_eq!(plan(ThreadOp::Inbox, &["spam"], None), CopyPlan { action: moved("i"), remove: vec![id("spam")], add: Some(id("inbox")) });
        assert_eq!(plan(ThreadOp::Inbox, &["custom"], None), CopyPlan::default());
        assert_eq!(plan(ThreadOp::Move, &["inbox", "custom"], Some("custom")), CopyPlan { action: moved("w"), remove: vec![id("inbox")], add: None });
        let gone = RemoteAction::Destroy { remote_id: "M".into() };
        assert_eq!(plan(ThreadOp::Destroy, &["trash"], None), CopyPlan { action: Some(gone), remove: vec![id("trash")], add: None });
        assert_eq!(plan(ThreadOp::Destroy, &["trash", "custom"], None), CopyPlan::default());
        assert_eq!(plan(ThreadOp::Destroy, &["inbox"], None), CopyPlan::default());
    }

    #[test]
    fn pop3_folders_are_local() {
        let a = Acc::new(&[("INBOX", "inbox"), ("Sent", "sent"), ("Archive", "archive"), ("Spam", "spam"), ("Trash", "trash")]);
        let id = |r: &str| a.boxes.iter().find(|b| b.remote_id == r).unwrap().id;
        let plan = |op, rid: &str, at: &str| plan_copy(op, ProviderKind::Pop3, rid, &a.boxes, &[id(at)], None).unwrap();
        for (op, to) in [(ThreadOp::Archive, "Archive"), (ThreadOp::Trash, "Trash"), (ThreadOp::Spam, "Spam")] {
            let p = plan(op, "uid1", "INBOX");
            assert_eq!(p, CopyPlan { action: None, remove: vec![id("INBOX")], add: Some(id(to)) });
            assert_eq!(plan(op, "uid1", to), CopyPlan::default());
            assert_eq!(plan(ThreadOp::Inbox, "uid1", to).add, Some(id("INBOX")));
        }
        assert_eq!(plan(ThreadOp::Archive, "local-sent:1", "Sent"), CopyPlan::default());
        assert_eq!(plan(ThreadOp::Inbox, "local-sent:1", "Sent"), CopyPlan::default());
        assert_eq!(plan(ThreadOp::Inbox, "local-sent:1", "Trash").add, Some(id("Sent")));
        // Before the first sync after an upgrade nothing is deleted for want of a Trash.
        let old = Acc::new(&[("INBOX", "inbox")]);
        assert!(plan_copy(ThreadOp::Trash, ProviderKind::Pop3, "u", &old.boxes, &[old.boxes[0].id], None).is_err());
    }

    #[test]
    fn graph_categories_are_labels_not_folders() {
        let a = Acc::new(&[("AAInbox", "inbox"), ("AAArchive", "archive"), ("category:Work", "custom"), ("category:Red", "custom")]);
        let (inbox, work, red) = (&a.boxes[0], &a.boxes[2], &a.boxes[3]);
        let rid = |m: &Mailbox| m.remote_id.clone();
        // A category listed first among memberships is not taken for the folder.
        let p = plan_copy(ThreadOp::Archive, ProviderKind::Graph, "m", &a.boxes, &[work.id, inbox.id], None).unwrap();
        assert_eq!(p.action, Some(RemoteAction::Move { remote_id: "m".into(), to_mailbox: "AAArchive".into() }));
        assert_eq!(p.remove, vec![inbox.id]);
        // "Move" to a category adds it and keeps the folder.
        let p = plan_copy(ThreadOp::Move, ProviderKind::Graph, "m", &a.boxes, &[inbox.id], Some(red)).unwrap();
        assert_eq!(p, CopyPlan { action: Some(RemoteAction::AddLabel { remote_id: "m".into(), mailbox: rid(red) }), remove: vec![], add: Some(red.id) });
        assert_eq!(plan_copy(ThreadOp::Move, ProviderKind::Graph, "m", &a.boxes, &[inbox.id, red.id], Some(red)).unwrap(), CopyPlan::default());
        // Unlabel removes it; a folder is not a label.
        let p = plan_copy(ThreadOp::Unlabel, ProviderKind::Graph, "m", &a.boxes, &[inbox.id, work.id], Some(work)).unwrap();
        assert_eq!(p, CopyPlan { action: Some(RemoteAction::RemoveLabel { remote_id: "m".into(), mailbox: rid(work) }), remove: vec![work.id], add: None });
        assert_eq!(plan_copy(ThreadOp::Unlabel, ProviderKind::Graph, "m", &a.boxes, &[inbox.id], Some(work)).unwrap(), CopyPlan::default());
        assert_eq!(plan_copy(ThreadOp::Unlabel, ProviderKind::Graph, "m", &a.boxes, &[inbox.id], Some(inbox)), Err("not a label"));
    }

    #[test]
    fn gmail_unlabel_only_for_user_labels() {
        let g = gmail();
        let label = g.get("custom");
        let p = plan_copy(ThreadOp::Unlabel, ProviderKind::Gmail, "m", &g.boxes, &[g.get("inbox").id, label.id], Some(label)).unwrap();
        assert_eq!(p.action, Some(RemoteAction::RemoveLabel { remote_id: "m".into(), mailbox: "Label_1".into() }));
        assert_eq!(plan_copy(ThreadOp::Unlabel, ProviderKind::Gmail, "m", &g.boxes, &[g.get("inbox").id], Some(g.get("inbox"))), Err("not a label"));
        let i = imap(false);
        assert_eq!(plan_copy(ThreadOp::Unlabel, ProviderKind::Imap, &rid("INBOX"), &i.boxes, &[i.get("inbox").id], Some(i.get("custom"))), Err("not a label"));
    }

    #[test]
    fn label_keeps_gmail_inbox_and_moves_on_folders() {
        let g = gmail();
        let (inbox, label) = (g.get("inbox"), g.get("custom"));
        let p = plan_copy(ThreadOp::Label, ProviderKind::Gmail, "m", &g.boxes, &[inbox.id], Some(label)).unwrap();
        assert_eq!(
            p,
            CopyPlan {
                action: Some(RemoteAction::AddLabel { remote_id: "m".into(), mailbox: "Label_1".into() }),
                remove: vec![],
                add: Some(label.id)
            }
        );
        let done = plan_copy(ThreadOp::Label, ProviderKind::Gmail, "m", &g.boxes, &[inbox.id, label.id], Some(label));
        assert_eq!(done.unwrap(), CopyPlan::default());
        // A folder account can only move.
        let i = imap(false);
        let at_inbox = [i.get("inbox").id];
        let moved = plan_copy(ThreadOp::Move, ProviderKind::Imap, &rid("INBOX"), &i.boxes, &at_inbox, Some(i.get("custom")));
        let labelled = plan_copy(ThreadOp::Label, ProviderKind::Imap, &rid("INBOX"), &i.boxes, &at_inbox, Some(i.get("custom")));
        assert_eq!(labelled, moved);
    }
}
