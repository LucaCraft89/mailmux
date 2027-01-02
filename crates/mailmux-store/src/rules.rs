//! Mail rules (`rules`): a search query plus actions, run on new incoming
//! mail. Matching and acting live in the server; this is storage.

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, Tx};

/// What a rule does to a matching message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuleAction {
    /// Skip the inbox.
    Archive,
    MarkRead,
    Star,
    /// Add a label, or move to a folder (whatever the mailbox is).
    Label { mailbox_id: Uuid },
    /// Add a Mailmux label (kept on the server; any account).
    AddLabel { label_id: Uuid },
    /// Show in another inbox tab: a built-in one or the id of an own one.
    Tab { tab: String },
    Trash,
    Spam,
    /// Ring the phone, even if it skips the inbox or another rule says not to.
    Notify,
    /// Do not ring the phone.
    Silent,
    /// Archive or delete it some days after it came, unless the user starred
    /// the conversation or wrote in it.
    Later { then: Then, days: u16 },
    /// Tell another server. Only for mail that arrives.
    Webhook { url: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Then {
    Archive,
    Trash,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Rule {
    pub id: Uuid,
    pub name: String,
    pub enabled: bool,
    pub query: String,
    pub account_id: Option<Uuid>,
    /// Only mail from or to this address of the account.
    pub address: Option<String>,
    pub actions: Vec<RuleAction>,
    pub hits: i64,
    pub last_hit_at: Option<DateTime<Utc>>,
    /// Why its last webhook call failed, if it did.
    pub webhook_error: Option<String>,
}

/// The editable part of a rule.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RuleInput {
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    pub query: String,
    #[serde(default)]
    pub account_id: Option<Uuid>,
    #[serde(default)]
    pub address: Option<String>,
    pub actions: Vec<RuleAction>,
}

fn yes() -> bool {
    true
}

const SELECT: &str = "SELECT id, name, enabled, query, account_id, address, actions, hits, last_hit_at, webhook_error FROM rules";

fn row(r: &sqlx::postgres::PgRow) -> Rule {
    let actions: serde_json::Value = r.get("actions");
    Rule {
        id: r.get("id"),
        name: r.get("name"),
        enabled: r.get("enabled"),
        query: r.get("query"),
        account_id: r.get("account_id"),
        address: r.get("address"),
        // Unknown action types (from a newer server) are dropped, not fatal.
        actions: actions
            .as_array()
            .map(|a| a.iter().filter_map(|v| serde_json::from_value(v.clone()).ok()).collect())
            .unwrap_or_default(),
        hits: r.get("hits"),
        last_hit_at: r.get("last_hit_at"),
        webhook_error: r.get("webhook_error"),
    }
}

/// All rules, in the order they run.
pub async fn list(tx: &mut Tx) -> Result<Vec<Rule>> {
    let rows = sqlx::query(&format!("{SELECT} ORDER BY position, created_at")).fetch_all(&mut **tx).await?;
    Ok(rows.iter().map(row).collect())
}

pub async fn get(tx: &mut Tx, id: Uuid) -> Result<Option<Rule>> {
    let r = sqlx::query(&format!("{SELECT} WHERE id = $1")).bind(id).fetch_optional(&mut **tx).await?;
    Ok(r.as_ref().map(row))
}

pub async fn create(tx: &mut Tx, user: UserId, input: &RuleInput) -> Result<Rule> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO rules (id, user_id, name, enabled, query, account_id, address, actions, position)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, (SELECT coalesce(max(position) + 1, 0) FROM rules))",
    )
    .bind(id)
    .bind(user.0)
    .bind(&input.name)
    .bind(input.enabled)
    .bind(&input.query)
    .bind(input.account_id)
    .bind(&input.address)
    .bind(serde_json::to_value(&input.actions).unwrap_or_default())
    .execute(&mut **tx)
    .await?;
    Ok(get(tx, id).await?.expect("just inserted"))
}

pub async fn update(tx: &mut Tx, id: Uuid, input: &RuleInput) -> Result<Option<Rule>> {
    let n = sqlx::query(
        "UPDATE rules SET name = $2, enabled = $3, query = $4, account_id = $5, address = $6, actions = $7,
             webhook_error = CASE WHEN actions = $7 THEN webhook_error END WHERE id = $1",
    )
    .bind(id)
    .bind(&input.name)
    .bind(input.enabled)
    .bind(&input.query)
    .bind(input.account_id)
    .bind(&input.address)
    .bind(serde_json::to_value(&input.actions).unwrap_or_default())
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if n == 0 {
        return Ok(None);
    }
    if !input.actions.iter().any(|a| matches!(a, RuleAction::Later { .. })) {
        sqlx::query("DELETE FROM rule_later WHERE rule_id = $1").bind(id).execute(&mut **tx).await?;
    }
    get(tx, id).await
}

pub async fn delete(tx: &mut Tx, id: Uuid) -> Result<bool> {
    Ok(sqlx::query("DELETE FROM rules WHERE id = $1").bind(id).execute(&mut **tx).await?.rows_affected() > 0)
}

/// Set the running order: `ids` first, in that order; others keep theirs after.
pub async fn reorder(tx: &mut Tx, ids: &[Uuid]) -> Result<()> {
    sqlx::query(
        "UPDATE rules r SET position = s.pos
         FROM (SELECT id, (row_number() OVER (
                   ORDER BY coalesce(array_position($1::uuid[], id), 1000000 + position), created_at))::int AS pos
               FROM rules) s
         WHERE r.id = s.id",
    )
    .bind(ids)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Which of `ids` match a search filter from mailmux-search, whose
/// placeholders start at `$2` (`$1` is `ids`).
pub async fn matching(
    tx: &mut Tx,
    where_sql: &str,
    bind: impl FnOnce(
        sqlx::query::QueryScalar<'_, sqlx::Postgres, Uuid, sqlx::postgres::PgArguments>,
    ) -> sqlx::query::QueryScalar<'_, sqlx::Postgres, Uuid, sqlx::postgres::PgArguments>,
    ids: &[Uuid],
) -> Result<Vec<Uuid>> {
    let sql = format!("SELECT m.id FROM messages m WHERE m.id = ANY($1) AND ({where_sql})");
    let q = sqlx::query_scalar::<_, Uuid>(&sql).bind(ids);
    Ok(bind(q).fetch_all(&mut **tx).await?)
}

/// Count `n` more matches for a rule.
pub async fn record_hits(tx: &mut Tx, id: Uuid, n: i64) -> Result<()> {
    sqlx::query("UPDATE rules SET hits = hits + $2, last_hit_at = now() WHERE id = $1")
        .bind(id)
        .bind(n)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Remembers that `rule` cleans up `ids` later. The days count from now for
/// mail that just came, and from its date for mail already there.
pub async fn mark_later(tx: &mut Tx, user: UserId, rule: Uuid, ids: &[Uuid], arriving: bool) -> Result<()> {
    sqlx::query(
        &format!("INSERT INTO rule_later (user_id, rule_id, message_id, from_at, places)
         SELECT $1, $2, m.id, CASE WHEN $4 THEN now() ELSE least(coalesce(m.date, m.created_at), now()) END, {PLACES}
         FROM messages m WHERE m.id = ANY($3) ON CONFLICT DO NOTHING"),
    )
    .bind(user.0)
    .bind(rule)
    .bind(ids)
    .bind(arriving)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The user's folders and labels that message `m` is in.
const PLACES: &str = "ARRAY(SELECT mm.mailbox_id FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
           WHERE mm.message_id = m.id AND mb.role = 'custom'
           UNION SELECT lm.label_id FROM label_members lm WHERE lm.msg_key = mm_msg_key(m.message_id_hdr, m.blob_hash))";

/// What waits for `rule`.
pub async fn waiting(tx: &mut Tx, rule: Uuid) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar("SELECT message_id FROM rule_later WHERE rule_id = $1").bind(rule).fetch_all(&mut **tx).await?)
}

/// Only `ids` go on waiting for `rule`.
pub async fn keep_waiting(tx: &mut Tx, rule: Uuid, ids: &[Uuid]) -> Result<()> {
    sqlx::query("DELETE FROM rule_later WHERE rule_id = $1 AND NOT message_id = ANY($2)").bind(rule).bind(ids).execute(&mut **tx).await?;
    Ok(())
}

/// Users with mail whose time has come (system transaction).
pub async fn later_users(tx: &mut Tx) -> Result<Vec<UserId>> {
    let ids: Vec<Uuid> = sqlx::query_scalar(&format!("SELECT DISTINCT l.user_id FROM {DUE}")).fetch_all(&mut **tx).await?;
    Ok(ids.into_iter().map(UserId).collect())
}

/// Snoozed mail waits until it is back.
const DUE: &str = "rule_later l JOIN rules r ON r.id = l.rule_id JOIN messages m ON m.id = l.message_id
     CROSS JOIN LATERAL jsonb_array_elements(r.actions) a
     WHERE a->>'type' = 'later' AND r.enabled AND l.from_at + make_interval(days => (a->>'days')::int) <= now()
       AND NOT EXISTS (SELECT 1 FROM threads t WHERE t.id = m.thread_id AND t.snoozed_until > now())";

/// Takes up to `limit` messages whose time has come off the list. With each,
/// what to do; None: it stays, as the user starred the conversation, wrote in
/// it or a note on it, or filed the message in a folder or under a label that no rule uses.
pub async fn take_later(tx: &mut Tx, limit: i64) -> Result<Vec<(Uuid, Option<Then>)>> {
    let rows: Vec<(Uuid, String, bool)> = sqlx::query_as(&format!(
        "WITH due AS (SELECT l.rule_id, l.message_id, l.from_at, m.thread_id, a->>'then' AS what, l.places, {PLACES} AS now_in FROM {DUE} ORDER BY l.from_at LIMIT $1),
              gone AS (DELETE FROM rule_later l USING due d WHERE l.rule_id = d.rule_id AND l.message_id = d.message_id)
         SELECT d.message_id, d.what, (
             -- By the user and by others; mail only from the user is no answer.
             SELECT bool_or(o.is_flagged) OR count(DISTINCT lower(o.from_addr) IN (SELECT email FROM own_addresses)) = 2
             FROM messages o WHERE o.thread_id = d.thread_id OR o.id = d.message_id)
             OR EXISTS (SELECT 1 FROM messages o JOIN thread_notes tn ON mm_msg_key(o.message_id_hdr, o.blob_hash) = ANY(tn.msg_keys)
                        WHERE o.thread_id = d.thread_id)
             OR NOT d.now_in <@ (d.places || ARRAY(
                 SELECT coalesce(x->>'mailbox_id', x->>'label_id')::uuid FROM rules r CROSS JOIN LATERAL jsonb_array_elements(r.actions) x
                 WHERE x->>'type' IN ('label', 'add_label')))
         FROM due d"
    ))
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, what, keep)| (id, (!keep).then_some(if what == "trash" { Then::Trash } else { Then::Archive })))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{self, NewMessage};
    use crate::users::{NewUser, Role};
    use chrono::TimeDelta;
    use mailmux_core::{Flags, ProviderKind, ThreadId};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn mail_is_cleaned_up_later() {
        let store = crate::testutil::store().await;
        let email = format!("l{}@example.com", Uuid::new_v4());
        let new = NewUser { id: UserId::new(), email: &email, display_name: "L", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(new).await.unwrap().id;
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = crate::accounts::create_account(&mut tx, u, ProviderKind::Imap, "l@x.example", "", b"c").await.unwrap();
        let old = Utc::now() - TimeDelta::days(40);
        let mut ids = Vec::new();
        // Plain, starred, answered, its answer, snoozed.
        let threads = [ThreadId::new(), ThreadId::new(), ThreadId::new(), ThreadId::new()];
        for (n, (from, flagged, thread)) in
            [("a", false, 0), ("a", true, 1), ("a", false, 2), ("l", false, 2), ("a", false, 3)].into_iter().enumerate()
        {
            let m = NewMessage {
                blob_hash: format!("l{n}"),
                message_id_hdr: Some(format!("<l{n}@x>")),
                from_addr: format!("{from}@x.example"),
                date: Some(old),
                ..Default::default()
            };
            let flags = Flags { flagged, ..Default::default() };
            let id = messages::ingest(&mut tx, u, acc.id, &format!("INBOX\u{1F}1\u{1F}{n}"), &[], &flags, &m).await.unwrap().message_id;
            messages::assign_thread(&mut tx, u, id, threads[thread]).await.unwrap();
            ids.push(id.0);
        }
        let set = |sql: &'static str| sqlx::query(sql);
        set("UPDATE threads SET snoozed_until = now() + interval '1 day' WHERE id = $1").bind(threads[3].0).execute(&mut *tx).await.unwrap();
        let input = |then, days| RuleInput {
            name: "r".into(),
            enabled: true,
            query: "from:a".into(),
            account_id: None,
            address: None,
            actions: vec![RuleAction::Later { then, days }],
        };
        let r = create(&mut tx, u, &input(Then::Trash, 30)).await.unwrap();
        assert_eq!(r.actions, input(Then::Trash, 30).actions);
        let picked = [ids[0], ids[1], ids[2], ids[3], ids[4]];
        // It just came, whatever its date says: nothing is due.
        mark_later(&mut tx, u, r.id, &picked, true).await.unwrap();
        assert!(take_later(&mut tx, 10).await.unwrap().is_empty());
        // Without the action nothing waits any more.
        update(&mut tx, r.id, &RuleInput { actions: vec![RuleAction::Star], ..input(Then::Trash, 30) }).await.unwrap();
        // Mail already there counts from its date.
        mark_later(&mut tx, u, r.id, &picked, false).await.unwrap();
        assert!(take_later(&mut tx, 10).await.unwrap().is_empty());
        update(&mut tx, r.id, &input(Then::Trash, 50)).await.unwrap();
        assert!(take_later(&mut tx, 10).await.unwrap().is_empty());
        update(&mut tx, r.id, &RuleInput { enabled: false, ..input(Then::Trash, 30) }).await.unwrap();
        assert!(take_later(&mut tx, 10).await.unwrap().is_empty());
        update(&mut tx, r.id, &input(Then::Trash, 30)).await.unwrap();
        tx.commit().await.unwrap();
        let mut sys = store.system_tx().await.unwrap();
        assert!(later_users(&mut sys).await.unwrap().contains(&u));
        sys.commit().await.unwrap();
        let mut tx = store.user_tx(u).await.unwrap();
        let mut got = take_later(&mut tx, 10).await.unwrap();
        got.sort();
        assert_eq!(got, [(ids[0], Some(Then::Trash)), (ids[1], None), (ids[2], None), (ids[3], None)]);
        assert!(take_later(&mut tx, 10).await.unwrap().is_empty());
        // The snoozed one, once it is back.
        set("UPDATE threads SET snoozed_until = NULL WHERE id = $1").bind(threads[3].0).execute(&mut *tx).await.unwrap();
        assert_eq!(take_later(&mut tx, 10).await.unwrap(), [(ids[4], Some(Then::Trash))]);

        // Filed by the user: it stays. By a rule, or there from the start: not.
        let (mine, auto, work) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        for (id, name) in [(mine, "mine"), (auto, "auto")] {
            sqlx::query("INSERT INTO labels (id, user_id, name) VALUES ($1, $2, $3)").bind(id).bind(u.0).bind(name).execute(&mut *tx).await.unwrap();
        }
        sqlx::query("INSERT INTO mailboxes (id, user_id, account_id, remote_id, name, role) VALUES ($1, $2, $3, 'Work', 'Work', 'custom')")
            .bind(work).bind(u.0).bind(acc.id.0).execute(&mut *tx).await.unwrap();
        let labels = RuleInput { actions: vec![RuleAction::AddLabel { label_id: auto }], ..input(Then::Trash, 30) };
        create(&mut tx, u, &labels).await.unwrap();
        let id = ids[4];
        for (case, want) in [("label", None), ("rule", Some(Then::Trash)), ("folder", None), ("before", Some(Then::Trash))] {
            sqlx::query("DELETE FROM label_members").execute(&mut *tx).await.unwrap();
            if case != "before" {
                mark_later(&mut tx, u, r.id, &[id], false).await.unwrap();
            }
            match case {
                "label" => drop(crate::labels::add_to_messages(&mut tx, u, mine, &[id]).await.unwrap()),
                "rule" => drop(crate::labels::add_to_messages(&mut tx, u, auto, &[id]).await.unwrap()),
                "folder" => drop(sqlx::query("INSERT INTO message_mailboxes (user_id, message_id, mailbox_id) VALUES ($1, $2, $3)").bind(u.0).bind(id).bind(work).execute(&mut *tx).await.unwrap()),
                _ => mark_later(&mut tx, u, r.id, &[id], false).await.unwrap(),
            }
            assert_eq!(take_later(&mut tx, 10).await.unwrap(), [(id, want)], "{case}");
        }
        // With a note on the conversation it stays too.
        mark_later(&mut tx, u, r.id, &[id], false).await.unwrap();
        crate::notes::set(&mut tx, u, threads[3], "Ask them").await.unwrap();
        assert_eq!(take_later(&mut tx, 10).await.unwrap(), [(id, None)]);
        // A rule that changed lets go of what it no longer means.
        mark_later(&mut tx, u, r.id, &[ids[0], id], false).await.unwrap();
        keep_waiting(&mut tx, r.id, &[id]).await.unwrap();
        assert_eq!(waiting(&mut tx, r.id).await.unwrap(), [id]);
    }
}
