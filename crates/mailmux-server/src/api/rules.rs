//! Mail rules: a search query (the search bar's language) and actions.
//! They run on new incoming mail as it syncs, and on request over the mail
//! already there. Actions go through the same planner as conversation
//! actions, so providers see ordinary moves, labels and flags.

use std::collections::{BTreeSet, HashMap};

use axum::extract::{Path, State};
use axum::Json;
use mailmux_core::{AccountId, Flags, MessageId, ProviderKind, RemoteAction, UserId};
use mailmux_store::rules::{self, Rule, RuleAction, RuleInput};
use mailmux_store::{accounts, actions as queue, messages, notices, senders, spam, Tx};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::actions::{plan_messages, ThreadOp};
use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, Event};

/// Most rules a user can have, and most messages one "apply now" touches.
const MAX_RULES: usize = 200;
const MAX_APPLY: i64 = 2000;

fn validate(input: &RuleInput) -> ApiResult<()> {
    if input.name.trim().is_empty() || input.name.len() > 200 {
        return Err(ApiError::BadRequest("name: 1 to 200 characters".into()));
    }
    if input.query.len() > 2000 {
        return Err(ApiError::BadRequest("query: at most 2000 characters".into()));
    }
    if input.address.as_deref().is_some_and(|a| input.account_id.is_none() || !a.contains('@') || a.len() > 320) {
        return Err(ApiError::BadRequest("address: one of the account account_id".into()));
    }
    let node = mailmux_search::parse(&input.query).map_err(|e| ApiError::BadRequest(format!("query: {e}")))?;
    if matches_everything(&node) && !all_of_account(&input.query, input.account_id) {
        return Err(ApiError::BadRequest("query: it would match every message".into()));
    }
    if input.actions.is_empty() || input.actions.len() > 10 {
        return Err(ApiError::BadRequest("actions: 1 to 10".into()));
    }
    let later: Vec<u16> = input.actions.iter().filter_map(|a| if let RuleAction::Later { days, .. } = a { Some(*days) } else { None }).collect();
    if later.len() > 1 || later.iter().any(|d| !(1..=3650).contains(d)) {
        return Err(ApiError::BadRequest("later: once, after 1 to 3650 days".into()));
    }
    Ok(())
}

/// A query with nothing to filter on (`""`, `from:`) matches all mail.
fn matches_everything(node: &mailmux_search::Node) -> bool {
    mailmux_search::build_where(node, 2).sql.trim() == "TRUE"
}

/// Left empty on purpose: every message of the account or address.
fn all_of_account(query: &str, account: Option<Uuid>) -> bool {
    query.trim().is_empty() && account.is_some()
}

/// An address rules may call. One saved before the admin's list got
/// shorter fails when it is called.
fn check_webhooks(st: &AppState, input: &RuleInput) -> ApiResult<()> {
    for a in &input.actions {
        if let RuleAction::Webhook { url } = a {
            if url.len() > 2000 || !st.webhooks.may_call(url) {
                return Err(ApiError::BadRequest(
                    "webhook: only https addresses on the internet, or hosts the admin lists in MAILMUX_WEBHOOK_HOSTS".into(),
                ));
            }
        }
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct TestWebhook {
    url: String,
}

/// Call a webhook with an example.
pub async fn test_webhook(State(st): State<AppState>, _user: AuthUser, Json(req): Json<TestWebhook>) -> ApiResult<Json<serde_json::Value>> {
    let body = json!({
        "event": "test",
        "rule": {"id": null, "name": "Test"},
        "message": {
            "id": null, "thread_id": null, "account_id": null, "subject": "Test from Mailmux",
            "from_name": "Mailmux", "from_addr": "test@example.com", "to": [], "cc": [],
            "date": chrono::Utc::now(), "snippet": "This is a test.", "has_attachments": false,
        },
    });
    let error = st.webhooks.call(&req.url, Uuid::now_v7(), &body).await.err();
    Ok(Json(json!({ "error": error })))
}

async fn check_refs(tx: &mut Tx, input: &RuleInput) -> ApiResult<()> {
    if let Some(a) = input.account_id {
        if accounts::get_account(tx, AccountId(a)).await.is_err() {
            return Err(ApiError::BadRequest("unknown account_id".into()));
        }
    }
    let boxes = accounts::list_mailboxes(tx, None).await?;
    let labels = mailmux_store::labels::list(tx).await?;
    for a in &input.actions {
        if let RuleAction::AddLabel { label_id } = a {
            if !labels.iter().any(|l| l.id == *label_id) {
                return Err(ApiError::BadRequest("unknown label_id".into()));
            }
        }
        if let RuleAction::Tab { tab } = a {
            if !mailmux_store::tabs::exists(tx, tab).await? {
                return Err(ApiError::BadRequest("unknown tab".into()));
            }
        }
        if let RuleAction::Label { mailbox_id } = a {
            let Some(m) = boxes.iter().find(|b| b.id.0 == *mailbox_id) else {
                return Err(ApiError::BadRequest("unknown mailbox_id".into()));
            };
            if input.account_id.is_some_and(|acc| acc != m.account_id.0) {
                return Err(ApiError::BadRequest("mailbox_id belongs to another account".into()));
            }
        }
    }
    Ok(())
}

pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<Rule>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let out = rules::list(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(out))
}

pub async fn create(State(st): State<AppState>, user: AuthUser, Json(input): Json<RuleInput>) -> ApiResult<Json<Rule>> {
    validate(&input)?;
    check_webhooks(&st, &input)?;
    let mut tx = st.store.user_tx(user.id).await?;
    if rules::list(&mut tx).await?.len() >= MAX_RULES {
        return Err(ApiError::BadRequest(format!("at most {MAX_RULES} rules")));
    }
    check_refs(&mut tx, &input).await?;
    let r = rules::create(&mut tx, user.id, &input).await?;
    tx.commit().await?;
    Ok(Json(r))
}

pub async fn update(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<serde_json::Value>,
) -> ApiResult<Json<Rule>> {
    let old_app = req.get("address").is_none();
    let mut input: RuleInput = serde_json::from_value(req).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let mut tx = st.store.user_tx(user.id).await?;
    let old = rules::get(&mut tx, id).await?.ok_or(ApiError::NotFound)?;
    if old_app {
        // It does not know of the address: the rule must not grow to all
        // mail of the account.
        input.address = old.address.clone().filter(|_| old.account_id == input.account_id);
    }
    validate(&input)?;
    check_webhooks(&st, &input)?;
    check_refs(&mut tx, &input).await?;
    let r = rules::update(&mut tx, id, &input).await?.ok_or(ApiError::NotFound)?;
    if (&old.query, old.account_id, &old.address) != (&r.query, r.account_id, &r.address) {
        // What the rule no longer means must not be cleaned up by it.
        let waiting = rules::waiting(&mut tx, id).await?;
        if !waiting.is_empty() {
            let still = hits(&mut tx, user.id, &r, &waiting).await?;
            rules::keep_waiting(&mut tx, id, &still).await?;
        }
    }
    tx.commit().await?;
    Ok(Json(r))
}

pub async fn delete(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    if !rules::delete(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct Reorder {
    ids: Vec<Uuid>,
}

pub async fn reorder(State(st): State<AppState>, user: AuthUser, Json(req): Json<Reorder>) -> ApiResult<Json<Vec<Rule>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    rules::reorder(&mut tx, &req.ids).await?;
    let out = rules::list(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(out))
}

/// Run one rule over the mail already there (newest first, up to
/// `MAX_APPLY` messages; trash and spam left alone).
pub async fn apply_now(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let rule = rules::get(&mut tx, id).await?.ok_or(ApiError::NotFound)?;
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT m.id FROM messages m
         WHERE ($1::uuid IS NULL OR m.account_id = $1)
           AND NOT EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                           WHERE mm.message_id = m.id AND mb.role IN ('trash', 'spam'))
         ORDER BY m.date DESC NULLS LAST LIMIT $2",
    )
    .bind(rule.account_id)
    .bind(MAX_APPLY)
    .fetch_all(&mut *tx)
    .await?;
    let mut run = Run::default();
    let matched = run.rule(&mut tx, user.id, &rule, &ids).await?;
    tx.commit().await?;
    run.finish(&st, user.id);
    Ok(Json(json!({ "matched": matched })))
}

/// Run every enabled rule on newly synced messages; only those that
/// arrived in an inbox count (not sent mail, not drafts). Returns how many
/// to notify about, and how many of those a rule asked for by itself.
pub async fn run_on_new(st: &AppState, user: UserId, ids: &[MessageId]) -> anyhow::Result<(u64, u64)> {
    if ids.is_empty() {
        return Ok((0, 0));
    }
    let mut tx = st.store.user_tx(user).await?;
    let raw: Vec<Uuid> = ids.iter().map(|m| m.0).collect();
    let mut run = Run { arriving: true, ..Default::default() };

    // Blocked and allowed senders come first: a blocked sender's mail goes
    // to Spam and no rule touches it; an allowed sender's mail comes out of
    // Spam (where the provider put it) and then meets the rules as usual.
    let blocked = senders::matching(&mut tx, "block", "inbox", &raw).await?;
    if !blocked.is_empty() {
        let msgs: Vec<MessageId> = blocked.iter().copied().map(MessageId).collect();
        run.op(&mut tx, user, ThreadOp::Spam, None, &msgs).await?;
        run.changed = true;
    }
    let allowed = senders::matching(&mut tx, "allow", "spam", &raw).await?;
    if !allowed.is_empty() {
        let msgs: Vec<MessageId> = allowed.iter().copied().map(MessageId).collect();
        run.op(&mut tx, user, ThreadOp::Inbox, None, &msgs).await?;
        run.changed = true;
    }

    // Then the filter that learns, for accounts that have it on. No rule
    // touches what it moves either.
    let filtered = spam::detect(&mut tx, &raw).await?;
    if !filtered.is_empty() {
        let msgs: Vec<MessageId> = filtered.iter().copied().map(MessageId).collect();
        run.op(&mut tx, user, ThreadOp::Spam, None, &msgs).await?;
        spam::mark_filtered(&mut tx, &filtered, true).await?;
        run.changed = true;
    }
    let spam_ids = [blocked, filtered].concat();

    let list: Vec<Rule> = rules::list(&mut tx).await?.into_iter().filter(|r| r.enabled).collect();
    let incoming: Vec<Uuid> = if list.is_empty() {
        Vec::new()
    } else {
        sqlx::query_scalar(
            "SELECT m.id FROM messages m WHERE m.id = ANY($1) AND NOT m.id = ANY($2)
               AND EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                           WHERE mm.message_id = m.id AND mb.role = 'inbox')",
        )
        .bind(&raw)
        .bind(&spam_ids)
        .fetch_all(&mut *tx)
        .await?
    };
    for rule in &list {
        if incoming.is_empty() {
            break;
        }
        // One that fails is undone by itself: the others, and the
        // notifications, go on.
        sqlx::query("SAVEPOINT rule").execute(&mut *tx).await?;
        match run.rule(&mut tx, user, rule, &incoming).await {
            Ok(_) => sqlx::query("RELEASE SAVEPOINT rule").execute(&mut *tx).await?,
            Err(e) => {
                tracing::warn!(rule = %rule.id, error = %e, "rule failed");
                sqlx::query("ROLLBACK TO SAVEPOINT rule").execute(&mut *tx).await?
            }
        };
    }
    run.silent.extend(&spam_ids);

    // Muted conversations: out of the inbox, whatever a rule said.
    let muted = messages::muted_in_inbox(&mut tx, &raw).await?;
    if !muted.is_empty() {
        let msgs: Vec<MessageId> = muted.iter().copied().map(MessageId).collect();
        run.op(&mut tx, user, ThreadOp::Archive, None, &msgs).await?;
        run.loud.retain(|id| !muted.contains(id));
        run.silent.extend(&muted);
        run.changed = true;
    }
    let ring = messages::to_notify(&mut tx, &raw, &run.loud, &run.silent).await?;
    let loud = messages::to_notify(&mut tx, &run.loud, &run.loud, &[]).await?;
    notices::add(&mut tx, user, &ring, &loud).await?;
    tx.commit().await?;
    run.finish(st, user);
    Ok((ring.len() as u64, loud.len() as u64))
}

/// Accounts with queued provider actions, and whether anything changed.
#[derive(Default)]
pub(crate) struct Run {
    pub(crate) touched: BTreeSet<AccountId>,
    pub(crate) changed: bool,
    /// Messages a rule wants a notification for, or none.
    loud: Vec<Uuid>,
    silent: Vec<Uuid>,
    /// The mail is new: webhooks are called.
    arriving: bool,
}

/// Which of `ids` the rule is about.
async fn hits(tx: &mut Tx, user: UserId, rule: &Rule, ids: &[Uuid]) -> ApiResult<Vec<Uuid>> {
    let node = mailmux_search::parse(&rule.query).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    if matches_everything(&node) && !all_of_account(&rule.query, rule.account_id) {
        return Ok(Vec::new());
    }
    let filter = mailmux_search::build_where(&node, 2);
    let mut where_sql = filter.sql;
    match (rule.account_id, &rule.address) {
        (Some(a), Some(x)) => where_sql.push_str(&format!(" AND {}", mailmux_store::groups::address_filter(a, x))),
        // A Uuid prints as hex and dashes: safe to inline.
        (Some(a), None) => where_sql.push_str(&format!(" AND m.account_id = '{a}'::uuid")),
        (None, _) => {}
    }
    let tz = super::mail::zone_for(tx, user, &filter.params).await?;
    let params = filter.params;
    let found = rules::matching(
        tx,
        &where_sql,
        move |mut q| {
            for p in params {
                q = match p {
                    mailmux_search::SqlParam::Text(s) => q.bind(s),
                    mailmux_search::SqlParam::Int4(i) => q.bind(i),
                    mailmux_search::SqlParam::Int8(i) => q.bind(i),
                    mailmux_search::SqlParam::Date(d) => q.bind(super::mail::day_text(d, tz.as_deref())),
                };
            }
            q
        },
        ids,
    )
    .await?;
    Ok(found)
}

impl Run {
    /// Match `rule` against `ids` and act on the matches. Returns how many matched.
    async fn rule(&mut self, tx: &mut Tx, user: UserId, rule: &Rule, ids: &[Uuid]) -> ApiResult<usize> {
        let hits = hits(tx, user, rule, ids).await?;
        if hits.is_empty() {
            return Ok(0);
        }
        let msgs: Vec<MessageId> = hits.iter().copied().map(MessageId).collect();
        for action in &rule.actions {
            if let RuleAction::Webhook { url } = action {
                if self.arriving {
                    mailmux_store::webhooks::enqueue(tx, user, rule, url, &hits).await?;
                }
                continue;
            }
            if let RuleAction::Later { .. } = action {
                rules::mark_later(tx, user, rule.id, &hits, self.arriving).await?;
                continue;
            }
            self.act(tx, user, action, &msgs).await?;
        }
        rules::record_hits(tx, rule.id, hits.len() as i64).await?;
        self.changed = true;
        Ok(hits.len())
    }

    async fn act(&mut self, tx: &mut Tx, user: UserId, action: &RuleAction, msgs: &[MessageId]) -> ApiResult<()> {
        let (op, target) = match action {
            RuleAction::MarkRead => return self.flags(tx, user, msgs, Some(true), None).await,
            RuleAction::Star => return self.flags(tx, user, msgs, None, Some(true)).await,
            RuleAction::Notify => {
                self.loud.extend(msgs.iter().map(|m| m.0));
                return Ok(());
            }
            RuleAction::Silent => {
                self.silent.extend(msgs.iter().map(|m| m.0));
                return Ok(());
            }
            // Needs the rule: see there.
            RuleAction::Webhook { .. } | RuleAction::Later { .. } => return Ok(()),
            RuleAction::Archive => (ThreadOp::Archive, None),
            RuleAction::Trash => (ThreadOp::Trash, None),
            RuleAction::Spam => (ThreadOp::Spam, None),
            RuleAction::Label { mailbox_id } => (ThreadOp::Label, Some(*mailbox_id)),
            RuleAction::AddLabel { label_id } => {
                let ids: Vec<uuid::Uuid> = msgs.iter().map(|m| m.0).collect();
                // A label deleted since the rule was made adds nothing.
                mailmux_store::labels::add_to_messages(tx, user, *label_id, &ids).await?;
                return Ok(());
            }
            RuleAction::Tab { tab } => {
                let ids: Vec<uuid::Uuid> = msgs.iter().map(|m| m.0).collect();
                // Deleted since the rule was made: the mail stays where it is.
                if mailmux_store::tabs::exists(tx, tab).await? {
                    mailmux_store::tabs::move_messages(tx, user, &ids, Some(tab)).await?;
                }
                return Ok(());
            }
        };
        self.op(tx, user, op, target, msgs).await
    }

    /// Move messages like the thread actions do (local first, the provider
    /// told through the queue).
    pub(crate) async fn op(
        &mut self,
        tx: &mut Tx,
        user: UserId,
        op: ThreadOp,
        target: Option<Uuid>,
        msgs: &[MessageId],
    ) -> ApiResult<()> {
        let kinds: HashMap<AccountId, ProviderKind> =
            accounts::list_accounts(tx).await?.into_iter().map(|a| (a.id, a.provider)).collect();
        let all = accounts::list_mailboxes(tx, None).await?;
        let target = match target {
            Some(id) => match all.iter().find(|m| m.id.0 == id) {
                Some(m) => Some(m.clone()),
                // The mailbox went away since the rule was made.
                None => return Ok(()),
            },
            None => None,
        };
        let planned = plan_messages(tx, op, target.as_ref(), &kinds, all, msgs).await?;
        planned.apply(tx, user).await?;
        for (account, action) in &planned.queue {
            queue::enqueue(tx, user, *account, action).await?;
            self.touched.insert(*account);
        }
        Ok(())
    }

    pub(crate) async fn flags(
        &mut self,
        tx: &mut Tx,
        user: UserId,
        msgs: &[MessageId],
        seen: Option<bool>,
        flagged: Option<bool>,
    ) -> ApiResult<()> {
        for &id in msgs {
            messages::set_local_flags(tx, user, id, seen, flagged).await?;
            let row = match messages::get_message(tx, id).await {
                Ok(row) => row,
                // Deleted meanwhile.
                Err(mailmux_store::StoreError::NotFound) => continue,
                Err(e) => return Err(e.into()),
            };
            let flags = Flags {
                seen: row.is_seen,
                flagged: row.is_flagged,
                answered: row.is_answered,
                draft: row.is_draft,
                keywords: vec![],
            };
            for (account, remote_id) in messages::message_copies(tx, id).await? {
                queue::enqueue(tx, user, account, &RemoteAction::SetFlags { remote_id, flags: flags.clone() }).await?;
                self.touched.insert(account);
            }
        }
        Ok(())
    }

    pub(crate) fn finish(self, st: &AppState, user: UserId) {
        for account in self.touched {
            st.sync.actions_queued(account);
        }
        if self.changed {
            st.notify(user, Event::Changed { seq_hint: None });
        }
    }
}

#[derive(Deserialize)]
pub struct ImportRequest {
    /// "gmail" (the XML file Gmail's Settings › Filters exports) or
    /// "thunderbird" (a profile's msgFilterRules.dat).
    pub format: String,
    /// The file's text.
    #[serde(alias = "text")]
    pub xml: String,
    /// The account the rules are for; Gmail labels are looked up in it.
    #[serde(default)]
    pub account_id: Option<Uuid>,
}

/// Turn a Gmail or Thunderbird filters export into rules. Filters that cannot be carried
/// over are listed in `skipped`, with the reason; parts of a filter that
/// were dropped (forwarding, categories) are listed in `notes`.
pub async fn import(
    State(st): State<AppState>,
    user: AuthUser,
    Json(req): Json<ImportRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let (filters, prefix) = match req.format.as_str() {
        "gmail" => (super::rules_import::parse_gmail_filters(&req.xml), "Gmail"),
        "thunderbird" => (super::rules_import::parse_thunderbird_filters(&req.xml), "Thunderbird"),
        _ => return Err(ApiError::BadRequest("format: \"gmail\" or \"thunderbird\"".into())),
    };
    let filters = filters.map_err(ApiError::BadRequest)?;
    let mut tx = st.store.user_tx(user.id).await?;
    if let Some(a) = req.account_id {
        if accounts::get_account(&mut tx, AccountId(a)).await.is_err() {
            return Err(ApiError::BadRequest("unknown account_id".into()));
        }
    }
    let boxes = match req.account_id {
        Some(a) => accounts::list_mailboxes(&mut tx, Some(AccountId(a))).await?,
        None => Vec::new(),
    };
    let mut room = MAX_RULES.saturating_sub(rules::list(&mut tx).await?.len());
    let (mut created, mut skipped, mut notes) = (Vec::new(), Vec::new(), Vec::new());
    for f in filters {
        let mut actions = f.actions;
        let dropped = f.dropped;
        if let Some(label) = &f.label {
            let hit = boxes
                .iter()
                .find(|b| b.role == "custom" && b.name.eq_ignore_ascii_case(label));
            match (hit, req.account_id) {
                (Some(b), _) => {
                    actions.insert(0, RuleAction::Label { mailbox_id: b.id.0 });
                    if f.label_moves && !actions.contains(&RuleAction::Archive) {
                        actions.insert(1, RuleAction::Archive);
                    }
                }
                // No such folder or label at the provider: a Mailmux label
                // of that name does the job on any account.
                (None, _) => {
                    let l = match mailmux_store::labels::find_by_name(&mut tx, label).await? {
                        Some(l) => l,
                        None => {
                            let name: String = label.trim().chars().take(100).collect();
                            mailmux_store::labels::create(&mut tx, user.id, &name, None).await?
                        }
                    };
                    actions.insert(0, RuleAction::AddLabel { label_id: l.id });
                    if f.label_moves && !actions.contains(&RuleAction::Archive) {
                        actions.insert(1, RuleAction::Archive);
                    }
                }
            }
        }
        actions.truncate(10);
        let input = RuleInput {
            name: match &f.name {
                Some(n) if !n.trim().is_empty() => n.chars().take(200).collect(),
                _ => format!("{prefix}: {}", f.query.chars().take(180).collect::<String>()),
            },
            enabled: true,
            query: f.query.clone(),
            account_id: req.account_id,
            address: None,
            actions,
        };
        if input.actions.is_empty() {
            skipped.push(
                json!({"query": f.query, "reason": "no action Mailmux can do", "dropped": dropped}),
            );
            continue;
        }
        if let Err(ApiError::BadRequest(why)) = validate(&input) {
            skipped.push(json!({"query": f.query, "reason": why}));
            continue;
        }
        if room == 0 {
            skipped.push(json!({"query": f.query, "reason": format!("at most {MAX_RULES} rules")}));
            continue;
        }
        room -= 1;
        let r = rules::create(&mut tx, user.id, &input).await?;
        if !dropped.is_empty() {
            notes.push(json!({"rule_id": r.id, "dropped": dropped}));
        }
        created.push(r);
    }
    tx.commit().await?;
    Ok(Json(
        json!({"created": created, "skipped": skipped, "notes": notes}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_queries_are_refused() {
        for q in ["", "from:", "from:(", "   "] {
            assert!(matches_everything(&mailmux_search::parse(q).unwrap()), "{q:?}");
        }
        assert!(all_of_account(" ", Some(Uuid::nil())));
        assert!(!all_of_account("", None) && !all_of_account("from:", Some(Uuid::nil())));
        for q in ["hello", "from:a@b.c", "-from:x", "is:unread"] {
            assert!(!matches_everything(&mailmux_search::parse(q).unwrap()), "{q:?}");
        }
    }
}
