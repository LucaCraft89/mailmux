//! AI assistants connected over MCP: their keys and what they may read.

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::Serialize;
use sqlx::Row;
use uuid::Uuid;

use crate::groups::{address_filter, GroupAddress};
use crate::messages::{row_to_message, MessageRow, MESSAGE_COLS};
use crate::{Result, Store, Tx};

#[derive(Debug, Clone, Serialize)]
pub struct Agent {
    pub id: Uuid,
    #[serde(skip)]
    pub user_id: UserId,
    pub name: String,
    /// Accounts it may read; null: all of them.
    pub account_ids: Option<Vec<Uuid>>,
    /// Single addresses of further accounts.
    pub addresses: Vec<GroupAddress>,
    /// Only conversations with one of these labels; null: no such limit.
    pub label_ids: Option<Vec<Uuid>>,
    /// May also organise mail, write drafts and ask the user to send one;
    /// never send or delete by itself.
    pub can_change: bool,
    /// Does not see what the user keeps from AI outside this server.
    #[serde(skip)]
    pub outside: bool,
    pub created_at: DateTime<Utc>,
    pub last_used: Option<DateTime<Utc>>,
}

impl Agent {
    /// All mail of the account.
    pub fn reads_all(&self, account: Uuid) -> bool {
        self.account_ids.as_ref().is_none_or(|ids| ids.contains(&account))
    }

    /// Any mail of the account.
    pub fn may_read(&self, account: Uuid) -> bool {
        self.reads_all(account) || self.of(account).next().is_some()
    }

    /// The single addresses of the account it may read.
    pub fn of(&self, account: Uuid) -> impl Iterator<Item = &str> {
        self.addresses.iter().filter(move |a| a.account_id == account).map(|a| a.address.as_str())
    }

    /// SQL condition: mail of `account`, or the part of it that it may read.
    fn mail_of(&self, account: Uuid) -> String {
        if self.reads_all(account) {
            // A Uuid prints as hex and dashes: safe to inline.
            return format!("m.account_id = '{account}'::uuid");
        }
        let any: Vec<String> = self.of(account).map(|a| address_filter(account, a)).collect();
        if any.is_empty() { "false".into() } else { format!("({})", any.join(" OR ")) }
    }

    /// Its accounts, and never what is in Spam: nobody writes to assistants
    /// like people who send spam. Not yet the limits to single addresses and
    /// labels: see [`visible`].
    pub fn in_reach(&self, m: &MessageRow) -> bool {
        self.may_read(m.account_id.0) && !m.mailboxes.iter().any(|b| b.starts_with("spam:"))
    }
}

fn row_to_agent(r: &sqlx::postgres::PgRow) -> Agent {
    Agent {
        id: r.get("id"),
        user_id: UserId(r.get("user_id")),
        name: r.get("name"),
        account_ids: r.get("account_ids"),
        addresses: serde_json::from_value(r.get("addresses")).unwrap_or_default(),
        label_ids: r.get("label_ids"),
        can_change: r.get("can_change"),
        outside: true,
        created_at: r.get("created_at"),
        last_used: r.get("last_used"),
    }
}

pub async fn list(tx: &mut Tx) -> Result<Vec<Agent>> {
    let rows = sqlx::query("SELECT * FROM agents ORDER BY created_at").fetch_all(&mut **tx).await?;
    Ok(rows.iter().map(row_to_agent).collect())
}

/// Those of `all` the assistant may see.
pub async fn visible(tx: &mut Tx, agent: &Agent, mut all: Vec<MessageRow>) -> Result<Vec<MessageRow>> {
    all.retain(|m| agent.in_reach(m));
    let mut parts: Vec<Uuid> = all.iter().map(|m| m.account_id.0).filter(|a| !agent.reads_all(*a)).collect();
    parts.sort();
    parts.dedup();
    if !parts.is_empty() {
        let any: Vec<String> = parts.iter().map(|a| agent.mail_of(*a)).collect();
        let ids: Vec<Uuid> = all.iter().map(|m| m.id.0).collect();
        let sql = format!("SELECT m.id FROM messages m WHERE m.id = ANY($1) AND ({})", any.join(" OR "));
        let named: Vec<Uuid> = sqlx::query_scalar(&sql).bind(&ids).fetch_all(&mut **tx).await?;
        all.retain(|m| agent.reads_all(m.account_id.0) || named.contains(&m.id.0));
    }
    if agent.outside {
        let threads: Vec<Uuid> = all.iter().filter_map(|m| m.thread_id).map(|t| t.0).collect();
        let kept = crate::ai_private::among(tx, &threads).await?;
        all.retain(|m| m.thread_id.is_some_and(|t| !kept.contains(&t.0)));
    }
    if let Some(labels) = &agent.label_ids {
        let threads: Vec<Uuid> = all.iter().filter_map(|m| m.thread_id).map(|t| t.0).collect();
        let labelled: Vec<Uuid> = sqlx::query_scalar(
            "SELECT DISTINCT ml.thread_id FROM messages ml
             JOIN label_members lm ON lm.user_id = ml.user_id AND lm.msg_key = mm_msg_key(ml.message_id_hdr, ml.blob_hash)
             WHERE ml.thread_id = ANY($1) AND lm.label_id = ANY($2)",
        )
        .bind(&threads)
        .bind(labels)
        .fetch_all(&mut **tx)
        .await?;
        all.retain(|m| m.thread_id.is_some_and(|t| labelled.contains(&t.0)));
    }
    Ok(all)
}

/// What a new assistant may do.
#[derive(Debug, Default)]
pub struct Limits<'a> {
    pub accounts: Option<&'a [Uuid]>,
    /// Only with `accounts`, which can be empty then.
    pub addresses: &'a [GroupAddress],
    pub labels: Option<&'a [Uuid]>,
    pub can_change: bool,
}

pub async fn create(tx: &mut Tx, user: UserId, name: &str, token_hash: &[u8], limits: Limits<'_>) -> Result<Agent> {
    let row = sqlx::query("INSERT INTO agents (id, user_id, name, token_hash, account_ids, can_change, label_ids, addresses) VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING *")
        .bind(Uuid::now_v7())
        .bind(user.0)
        .bind(name)
        .bind(token_hash)
        .bind(limits.accounts)
        .bind(limits.can_change)
        .bind(limits.labels)
        .bind(sqlx::types::Json(limits.addresses))
        .fetch_one(&mut **tx)
        .await?;
    Ok(row_to_agent(&row))
}

/// Makes it one that signed in: its key ends at `expires` unless renewed.
pub async fn set_oauth(tx: &mut Tx, id: Uuid, client_id: &str, refresh_hash: &[u8], expires: DateTime<Utc>) -> Result<()> {
    sqlx::query("UPDATE agents SET client_id = $2, refresh_hash = $3, expires_at = $4, refreshed_at = now() WHERE id = $1")
        .bind(id)
        .bind(client_id)
        .bind(refresh_hash)
        .bind(expires)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// How asking for a new key went.
#[derive(Debug, PartialEq)]
pub enum Refreshed {
    Yes,
    /// Unknown, another client's, or unused for 90 days.
    No,
    /// An old token came back: someone copied it. The assistant is removed.
    Reused { user: UserId, id: Uuid },
}

pub async fn set_can_change(tx: &mut Tx, id: Uuid, can_change: bool) -> Result<Option<Agent>> {
    let row = sqlx::query("UPDATE agents SET can_change = $2 WHERE id = $1 RETURNING *")
        .bind(id)
        .bind(can_change)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(row.as_ref().map(row_to_agent))
}

pub async fn remove(tx: &mut Tx, id: Uuid) -> Result<bool> {
    Ok(sqlx::query("DELETE FROM agents WHERE id = $1").bind(id).execute(&mut **tx).await?.rows_affected() > 0)
}

/// Where a page of [`search`] starts: the last message of the one before.
pub type Cursor = (DateTime<Utc>, Uuid);

/// SQL for the messages `m` the assistant may see, within `account` if
/// given; `None` when that is none at all. Holds no placeholders.
pub fn access_sql(agent: &Agent, account: Option<Uuid>) -> Option<String> {
    let list = |ids: &[Uuid]| format!("'{{{}}}'::uuid[]", ids.iter().map(Uuid::to_string).collect::<Vec<_>>().join(","));
    let mut sql = "NOT EXISTS (SELECT 1 FROM message_mailboxes mmx JOIN mailboxes mbx ON mbx.id = mmx.mailbox_id
                           WHERE mmx.message_id = m.id AND mbx.role = 'spam')"
        .to_string();
    if agent.outside {
        sql += " AND ";
        sql += crate::ai_private::OPEN;
    }
    match (account, &agent.account_ids) {
        (Some(a), _) if agent.may_read(a) => sql += &format!(" AND {}", agent.mail_of(a)),
        (Some(_), _) => return None,
        (None, None) => {}
        (None, Some(whole)) => {
            let mut any = vec![format!("m.account_id = ANY({})", list(whole))];
            any.extend(agent.addresses.iter().map(|a| address_filter(a.account_id, &a.address)));
            sql += &format!(" AND ({})", any.join(" OR "));
        }
    }
    if let Some(l) = &agent.label_ids {
        sql += &format!(
            " AND EXISTS (
                SELECT 1 FROM messages ml
                JOIN label_members lm ON lm.user_id = ml.user_id AND lm.msg_key = mm_msg_key(ml.message_id_hdr, ml.blob_hash)
                WHERE ml.thread_id = m.thread_id AND lm.label_id = ANY({}))",
            list(l)
        );
    }
    Some(sql)
}

/// Messages (not conversations: those can span accounts the assistant may
/// not read) matching a mailmux-search filter whose placeholders start at
/// `$4`, newest first.
pub async fn search(
    tx: &mut Tx,
    agent: &Agent,
    where_sql: &str,
    bind: impl FnOnce(
        sqlx::query::Query<'_, sqlx::Postgres, sqlx::postgres::PgArguments>,
    ) -> sqlx::query::Query<'_, sqlx::Postgres, sqlx::postgres::PgArguments>,
    account: Option<Uuid>,
    before: Option<Cursor>,
    limit: i64,
) -> Result<Vec<MessageRow>> {
    let Some(access) = access_sql(agent, account) else { return Ok(Vec::new()) };
    let sql = format!(
        "SELECT {MESSAGE_COLS} FROM messages m
         WHERE ({where_sql})
           AND ($2::timestamptz IS NULL OR m.date IS NULL OR (m.date, m.id) < ($2, $3::uuid))
           AND {access}
         ORDER BY m.date DESC NULLS LAST, m.id DESC LIMIT $1"
    );
    let q = sqlx::query(&sql).bind(limit).bind(before.map(|b| b.0)).bind(before.map(|b| b.1));
    let rows = bind(q).fetch_all(&mut **tx).await?;
    Ok(rows.iter().map(row_to_message).collect())
}

impl Store {
    /// The assistant a key belongs to; notes that it was used.
    pub async fn agent_by_token_hash(&self, token_hash: &[u8]) -> Result<Option<Agent>> {
        let mut tx = self.system_tx().await?;
        let row = sqlx::query(
            "UPDATE agents a SET last_used = now() FROM users u
             WHERE a.token_hash = $1 AND (a.expires_at IS NULL OR a.expires_at > now()) AND u.id = a.user_id AND NOT u.disabled RETURNING a.*",
        )
        .bind(token_hash)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(row.as_ref().map(row_to_agent))
    }

    /// Swaps the key and the refresh token for new ones. The token before is
    /// still taken for a minute, in case the answer got lost on its way.
    pub async fn refresh_agent(
        &self,
        refresh_hash: &[u8],
        client_id: &str,
        new_token_hash: &[u8],
        new_refresh_hash: &[u8],
        expires: DateTime<Utc>,
    ) -> Result<Refreshed> {
        let mut tx = self.system_tx().await?;
        let row = sqlx::query(
            "SELECT a.id, a.user_id, a.refresh_hash = $1 AS current, a.refreshed_at > now() - interval '1 minute' AS recent,
                    a.refreshed_at > now() - interval '90 days' AS alive
             FROM agents a JOIN users u ON u.id = a.user_id
             WHERE (a.refresh_hash = $1 OR a.prev_refresh_hash = $1) AND a.client_id = $2 AND NOT u.disabled
             FOR UPDATE OF a",
        )
        .bind(refresh_hash)
        .bind(client_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else { return Ok(Refreshed::No) };
        let (id, current): (Uuid, bool) = (row.get("id"), row.get("current"));
        if !current && !row.get::<bool, _>("recent") {
            sqlx::query("DELETE FROM agents WHERE id = $1").bind(id).execute(&mut *tx).await?;
            tx.commit().await?;
            return Ok(Refreshed::Reused { user: UserId(row.get("user_id")), id });
        }
        if !row.get::<bool, _>("alive") {
            return Ok(Refreshed::No);
        }
        // A repeat within the minute keeps the time of the first.
        sqlx::query(
            "UPDATE agents SET token_hash = $2, expires_at = $3, prev_refresh_hash = $4, refresh_hash = $5,
                    refreshed_at = CASE WHEN $6 THEN now() ELSE refreshed_at END WHERE id = $1",
        )
        .bind(id)
        .bind(new_token_hash)
        .bind(expires)
        .bind(refresh_hash)
        .bind(new_refresh_hash)
        .bind(current)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Refreshed::Yes)
    }

    /// Ends every key of a user (their password changed).
    pub async fn remove_agents(&self, user: UserId) -> Result<u64> {
        let mut tx = self.user_tx(user).await?;
        let n = sqlx::query("DELETE FROM agents WHERE user_id = $1").bind(user.0).execute(&mut *tx).await?.rows_affected();
        tx.commit().await?;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn keys_of_signed_in_assistants_are_renewed_and_reuse_ends_them() {
        let store = testutil::store().await;
        let email = format!("o{}@example.com", Uuid::new_v4());
        let new = NewUser { id: UserId::new(), email: &email, display_name: "O", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(new).await.unwrap();
        let h = || Uuid::new_v4().as_bytes().to_vec();
        let (k1, r1, k2, r2, k3, r3) = (h(), h(), h(), h(), h(), h());
        let later = Utc::now() + chrono::Duration::hours(1);
        let mut tx = store.user_tx(u.id).await.unwrap();
        let a = create(&mut tx, u.id, "C", &k1, Limits::default()).await.unwrap();
        set_oauth(&mut tx, a.id, "client", &r1, later).await.unwrap();
        tx.commit().await.unwrap();
        assert!(store.agent_by_token_hash(&k1).await.unwrap().is_some());

        assert_eq!(store.refresh_agent(&r1, "other", &k2, &r2, later).await.unwrap(), Refreshed::No);
        assert_eq!(store.refresh_agent(&k1, "client", &k2, &r2, later).await.unwrap(), Refreshed::No);
        assert_eq!(store.refresh_agent(&r1, "client", &k2, &r2, later).await.unwrap(), Refreshed::Yes);
        assert!(store.agent_by_token_hash(&k1).await.unwrap().is_none());
        assert!(store.agent_by_token_hash(&k2).await.unwrap().is_some());
        // The answer got lost: the same token once more, at once.
        assert_eq!(store.refresh_agent(&r1, "client", &k3, &r3, Utc::now()).await.unwrap(), Refreshed::Yes);
        assert!(store.agent_by_token_hash(&k3).await.unwrap().is_none(), "expired");
        assert_eq!(store.refresh_agent(&r3, "client", &k3, &r2, later).await.unwrap(), Refreshed::Yes);
        assert!(store.agent_by_token_hash(&k3).await.unwrap().is_some());
        // Later it can only be a copy.
        let age = |i: &'static str| {
            let store = &store;
            async move {
                let mut tx = store.system_tx().await.unwrap();
                sqlx::query("UPDATE agents SET refreshed_at = now() - $2::interval WHERE id = $1").bind(a.id).bind(i).execute(&mut *tx).await.unwrap();
                tx.commit().await.unwrap();
            }
        };
        age("91 days").await;
        assert_eq!(store.refresh_agent(&r2, "client", &k1, &r1, later).await.unwrap(), Refreshed::No);
        age("2 minutes").await;
        assert_eq!(store.refresh_agent(&r3, "client", &k1, &r1, later).await.unwrap(), Refreshed::Reused { user: u.id, id: a.id });
        assert!(store.agent_by_token_hash(&k3).await.unwrap().is_none());
    }
    use crate::messages::{ingest, NewMessage};
    use crate::users::{NewUser, Role};
    use crate::{accounts, testutil};
    use mailmux_core::{Flags, MailboxRole, ProviderKind, RemoteMailbox};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn an_assistant_reads_only_its_accounts_and_no_spam() {
        let store = testutil::store().await;
        let email = format!("g{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "G", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let mb = |r: &str, role| RemoteMailbox { remote_id: r.into(), name: r.into(), role, delimiter: None, selectable: true };
        let mut ids = Vec::new();
        for (a, addr) in ["work@x.example", "home@x.example"].iter().enumerate() {
            let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, addr, "", b"c").await.unwrap();
            accounts::sync_mailboxes(&mut tx, u.id, acc.id, &[mb("INBOX", MailboxRole::Inbox), mb("Junk", MailboxRole::Spam)]).await.unwrap();
            for (n, folder) in ["INBOX", "INBOX", "Junk"].iter().enumerate() {
                let m = NewMessage {
                    blob_hash: format!("g{a}{n}"),
                    message_id_hdr: Some(format!("<g{a}{n}@x>")),
                    subject: format!("s{a}{n}"),
                    to_addrs: vec![if n == 1 { "shop@x.example".into() } else { addr.to_string() }],
                    date: Some("2026-12-01T10:00:00Z".parse().unwrap()),
                    ..Default::default()
                };
                let id = ingest(&mut tx, u.id, acc.id, &format!("{folder}\u{1F}1\u{1F}{n}"), &[folder.to_string()], &Flags::default(), &m).await.unwrap().message_id;
                crate::messages::assign_thread(&mut tx, u.id, id, mailmux_core::ThreadId(id.0)).await.unwrap();
            }
            ids.push(acc.id.0);
        }
        let hash = Uuid::new_v4().as_bytes().to_vec();
        let made = create(&mut tx, u.id, "Claude", &hash, Limits { accounts: Some(&ids[..1]), ..Default::default() }).await.unwrap();
        assert!(!made.can_change);
        assert!(set_can_change(&mut tx, made.id, true).await.unwrap().unwrap().can_change);
        assert!(set_can_change(&mut tx, Uuid::new_v4(), true).await.unwrap().is_none());
        tx.commit().await.unwrap();

        assert!(store.agent_by_token_hash(b"nope").await.unwrap().is_none());
        let a = store.agent_by_token_hash(&hash).await.unwrap().unwrap();
        assert!(a.can_change && a.user_id == u.id && a.last_used.is_some());
        let mut tx = store.user_tx(u.id).await.unwrap();
        let subjects = |l: &[MessageRow]| l.iter().map(|m| m.subject.clone()).collect::<Vec<_>>();
        let first = search(&mut tx, &a, "TRUE", |q| q, None, None, 1).await.unwrap();
        let next = (first[0].date.unwrap(), first[0].id.0);
        let rest = search(&mut tx, &a, "TRUE", |q| q, None, Some(next), 10).await.unwrap();
        let mut got = subjects(&[first, rest].concat());
        got.sort();
        assert_eq!(got, ["s00", "s01"]);
        assert!(search(&mut tx, &a, "TRUE", |q| q, Some(ids[1]), None, 10).await.unwrap().is_empty());
        let all = Agent { account_ids: None, ..a.clone() };
        let seen = search(&mut tx, &all, "m.subject = $4", |q| q.bind("s11".to_string()), None, None, 10).await.unwrap();
        assert_eq!(subjects(&seen), ["s11"]);
        assert!(all.in_reach(&seen[0]) && !a.in_reach(&seen[0]));

        // A single address of an account, alone and next to a whole one.
        sqlx::query("UPDATE accounts SET aliases = '{shop@x.example}' WHERE id = $1").bind(ids[1]).execute(&mut *tx).await.unwrap();
        let shop = |address: &str| vec![GroupAddress { account_id: ids[1], address: address.into() }];
        let every = search(&mut tx, &all, "TRUE", |q| q, None, None, 10).await.unwrap();
        for (whole, address, want) in [
            (vec![], "shop@x.example", vec!["s11"]),
            (vec![], "home@x.example", vec!["s10"]),
            (vec![], "other@x.example", vec![]),
            (vec![ids[0]], "shop@x.example", vec!["s00", "s01", "s11"]),
        ] {
            let some = Agent { account_ids: Some(whole.clone()), addresses: shop(address), ..a.clone() };
            for got in [search(&mut tx, &some, "TRUE", |q| q, None, None, 10).await.unwrap(), visible(&mut tx, &some, every.clone()).await.unwrap()] {
                let mut got = subjects(&got);
                got.sort();
                assert_eq!(got, want, "{whole:?} {address}");
            }
            let of = search(&mut tx, &some, "TRUE", |q| q, Some(ids[1]), None, 10).await.unwrap();
            assert_eq!(of.len(), usize::from(address != "other@x.example"));
            assert_eq!(search(&mut tx, &some, "TRUE", |q| q, Some(ids[0]), None, 10).await.unwrap().len(), whole.len() * 2);
        }
        let none = Agent { account_ids: Some(vec![]), addresses: vec![], ..a.clone() };
        assert!(search(&mut tx, &none, "TRUE", |q| q, None, None, 10).await.unwrap().is_empty());
        assert!(visible(&mut tx, &none, every).await.unwrap().is_empty());

        // With a label limit: only conversations that have the label.
        let label = crate::labels::create(&mut tx, u.id, "For AI", None).await.unwrap();
        let some = Agent { label_ids: Some(vec![label.id]), ..all.clone() };
        assert!(search(&mut tx, &some, "TRUE", |q| q, None, None, 10).await.unwrap().is_empty());
        assert!(visible(&mut tx, &some, seen.clone()).await.unwrap().is_empty());
        // s10 and s11 are one conversation; the label is on s11 only.
        let every = search(&mut tx, &all, "TRUE", |q| q, None, None, 10).await.unwrap();
        for m in &every {
            let thread = if m.subject.starts_with("s1") { seen[0].id.0 } else { m.id.0 };
            crate::messages::assign_thread(&mut tx, u.id, m.id, mailmux_core::ThreadId(thread)).await.unwrap();
        }
        let every = search(&mut tx, &all, "TRUE", |q| q, None, None, 10).await.unwrap();
        crate::labels::add_to_messages(&mut tx, u.id, label.id, &[seen[0].id.0]).await.unwrap();
        for got in [search(&mut tx, &some, "TRUE", |q| q, None, None, 10).await.unwrap(), visible(&mut tx, &some, every.clone()).await.unwrap()] {
            let mut got = subjects(&got);
            got.sort();
            assert_eq!(got, ["s10", "s11"]);
        }
        // Its accounts still count, and a deleted label opens nothing.
        let both = Agent { account_ids: a.account_ids.clone(), ..some.clone() };
        assert!(visible(&mut tx, &both, every.clone()).await.unwrap().is_empty());
        crate::labels::delete(&mut tx, label.id).await.unwrap();
        assert!(visible(&mut tx, &some, every).await.unwrap().is_empty());
        assert!(search(&mut tx, &some, "TRUE", |q| q, None, None, 10).await.unwrap().is_empty());
        tx.commit().await.unwrap();

        assert_eq!(store.remove_agents(u.id).await.unwrap(), 1);
        assert!(store.agent_by_token_hash(&hash).await.unwrap().is_none());
    }
}
