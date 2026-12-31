//! The user's own inbox tabs, and which mail goes in another tab than its
//! headers say (see migration 0054).

use mailmux_core::{MessageId, UserId};
use serde::Serialize;
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, StoreError, Tx};

/// The tabs every inbox has.
pub const BUILT_IN: [&str; 5] = ["primary", "promotions", "social", "updates", "forums"];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Tab {
    pub id: Uuid,
    pub name: String,
}

/// All mail of `address` goes in `tab`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TabSender {
    pub address: String,
    pub tab: String,
}

/// The user's own tabs, oldest first.
pub async fn list(tx: &mut Tx) -> Result<Vec<Tab>> {
    let rows = sqlx::query("SELECT id, name FROM inbox_tabs ORDER BY created_at, id").fetch_all(&mut **tx).await?;
    Ok(rows.iter().map(|r| Tab { id: r.get("id"), name: r.get("name") }).collect())
}

pub async fn senders(tx: &mut Tx) -> Result<Vec<TabSender>> {
    let rows = sqlx::query("SELECT address, tab FROM tab_senders ORDER BY address").fetch_all(&mut **tx).await?;
    Ok(rows.iter().map(|r| TabSender { address: r.get("address"), tab: r.get("tab") }).collect())
}

/// Tabs whose mail does not notify.
pub async fn quiet(tx: &mut Tx) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar("SELECT tab FROM quiet_tabs ORDER BY tab").fetch_all(&mut **tx).await?)
}

pub async fn set_quiet(tx: &mut Tx, user: UserId, tab: &str, quiet: bool) -> Result<()> {
    let sql = if quiet {
        "INSERT INTO quiet_tabs (user_id, tab) VALUES ($1, $2) ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM quiet_tabs WHERE user_id = $1 AND tab = $2"
    };
    sqlx::query(sql).bind(user.0).bind(tab).execute(&mut **tx).await?;
    Ok(())
}

/// Is `tab` a built-in one or one of the user's?
pub async fn exists(tx: &mut Tx, tab: &str) -> Result<bool> {
    if BUILT_IN.contains(&tab) {
        return Ok(true);
    }
    let Ok(id) = tab.parse::<Uuid>() else { return Ok(false) };
    Ok(tab == id.to_string()
        && sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM inbox_tabs WHERE id = $1)").bind(id).fetch_one(&mut **tx).await?)
}

async fn name_taken(tx: &mut Tx, name: &str, but: Option<Uuid>) -> Result<()> {
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM inbox_tabs WHERE lower(name) = lower($1) AND id IS DISTINCT FROM $2)",
    )
    .bind(name)
    .bind(but)
    .fetch_one(&mut **tx)
    .await?;
    if taken {
        return Err(StoreError::Conflict("a tab with this name exists".into()));
    }
    Ok(())
}

pub async fn create(tx: &mut Tx, user: UserId, name: &str) -> Result<Tab> {
    name_taken(tx, name, None).await?;
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO inbox_tabs (id, user_id, name) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(user.0)
        .bind(name)
        .execute(&mut **tx)
        .await?;
    Ok(Tab { id, name: name.into() })
}

pub async fn rename(tx: &mut Tx, id: Uuid, name: &str) -> Result<Tab> {
    name_taken(tx, name, Some(id)).await?;
    let n = sqlx::query("UPDATE inbox_tabs SET name = $2 WHERE id = $1").bind(id).bind(name).execute(&mut **tx).await?;
    if n.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(Tab { id, name: name.into() })
}

/// Its mail goes back to the tabs the headers say.
pub async fn delete(tx: &mut Tx, user: UserId, id: Uuid) -> Result<()> {
    let n = sqlx::query("DELETE FROM inbox_tabs WHERE id = $1").bind(id).execute(&mut **tx).await?;
    if n.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    let tab = id.to_string();
    sqlx::query("DELETE FROM tab_senders WHERE tab = $1").bind(&tab).execute(&mut **tx).await?;
    sqlx::query("DELETE FROM tab_moves WHERE tab = $1").bind(&tab).execute(&mut **tx).await?;
    set_quiet(tx, user, &tab, false).await?;
    let ids: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM messages WHERE category_set = $1").bind(&tab).fetch_all(&mut **tx).await?;
    refresh(tx, user, &ids).await?;
    Ok(())
}

/// Works out the tab of these messages again. Returns the conversations
/// that changed.
async fn refresh(tx: &mut Tx, user: UserId, ids: &[Uuid]) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "WITH want AS (
             SELECT m.id, coalesce(
                 (SELECT tab FROM tab_moves v WHERE v.msg_key = mm_msg_key(m.message_id_hdr, m.blob_hash) AND v.user_id = $2),
                 (SELECT tab FROM tab_senders s WHERE s.address = lower(m.from_addr) AND s.user_id = $2)) AS tab
             FROM messages m WHERE m.id = ANY($1)),
         up AS (
             UPDATE messages m SET category_set = want.tab FROM want
             WHERE m.id = want.id AND m.category_set IS DISTINCT FROM want.tab
             RETURNING m.thread_id),
         log AS (
             INSERT INTO changes (user_id, entity, entity_id, op)
             SELECT DISTINCT $2::uuid, 'thread', thread_id, 'update' FROM up WHERE thread_id IS NOT NULL)
         SELECT DISTINCT thread_id FROM up WHERE thread_id IS NOT NULL",
    )
    .bind(ids)
    .bind(user.0)
    .fetch_all(&mut **tx)
    .await?)
}

/// The tab of a message that was just stored and threaded. An answer in a
/// conversation that was moved stays with it.
pub async fn assign(tx: &mut Tx, user: UserId, message: MessageId) -> Result<()> {
    sqlx::query(
        "INSERT INTO tab_moves (user_id, msg_key, tab)
         SELECT $2, mm_msg_key(m.message_id_hdr, m.blob_hash), v.tab
         FROM messages m,
              LATERAL (SELECT mm_msg_key(o.message_id_hdr, o.blob_hash) AS key FROM messages o
                       WHERE o.thread_id = m.thread_id AND o.id <> m.id
                       ORDER BY o.date DESC NULLS LAST LIMIT 1) last
              JOIN tab_moves v ON v.msg_key = last.key AND v.user_id = $2
         WHERE m.id = $1
         ON CONFLICT DO NOTHING",
    )
    .bind(message.0)
    .bind(user.0)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE messages m SET category_set = coalesce(
             (SELECT tab FROM tab_moves v WHERE v.msg_key = mm_msg_key(m.message_id_hdr, m.blob_hash) AND v.user_id = $2),
             (SELECT tab FROM tab_senders s WHERE s.address = lower(m.from_addr) AND s.user_id = $2))
         WHERE m.id = $1",
    )
    .bind(message.0)
    .bind(user.0)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Puts these messages in `tab`; `None`: where they would go by themselves.
/// Returns the conversations that changed.
pub async fn move_messages(tx: &mut Tx, user: UserId, ids: &[Uuid], tab: Option<&str>) -> Result<Vec<Uuid>> {
    match tab {
        Some(tab) => {
            sqlx::query(
                "INSERT INTO tab_moves (user_id, msg_key, tab)
                 SELECT DISTINCT $1::uuid, mm_msg_key(m.message_id_hdr, m.blob_hash), $3 FROM messages m WHERE m.id = ANY($2)
                 ON CONFLICT (user_id, msg_key) DO UPDATE SET tab = excluded.tab",
            )
            .bind(user.0)
            .bind(ids)
            .bind(tab)
            .execute(&mut **tx)
            .await?;
        }
        None => forget_moves(tx, user, ids).await?,
    }
    refresh(tx, user, ids).await
}

async fn forget_moves(tx: &mut Tx, user: UserId, ids: &[Uuid]) -> Result<()> {
    sqlx::query(
        "DELETE FROM tab_moves v USING messages m
         WHERE m.id = ANY($2) AND v.user_id = $1 AND v.msg_key = mm_msg_key(m.message_id_hdr, m.blob_hash)",
    )
    .bind(user.0)
    .bind(ids)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The messages of these conversations.
pub async fn messages_of(tx: &mut Tx, threads: &[Uuid]) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar("SELECT id FROM messages WHERE thread_id = ANY($1)").bind(threads).fetch_all(&mut **tx).await?)
}

/// Who wrote in these conversations, the user's own addresses left out.
pub async fn senders_of(tx: &mut Tx, threads: &[Uuid]) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT lower(m.from_addr) FROM messages m
         WHERE m.thread_id = ANY($1) AND m.from_addr LIKE '%@%'
           AND NOT EXISTS (SELECT 1 FROM own_addresses a WHERE a.email = lower(m.from_addr))
         ORDER BY 1",
    )
    .bind(threads)
    .fetch_all(&mut **tx)
    .await?)
}

/// Puts all mail of these senders, stored and to come, in `tab`; `None`:
/// back to what the headers say. Mail moved singly before goes along.
/// Returns the conversations that changed.
pub async fn set_senders(tx: &mut Tx, user: UserId, addresses: &[String], tab: Option<&str>) -> Result<Vec<Uuid>> {
    let addresses: Vec<String> = addresses.iter().map(|a| a.trim().to_lowercase()).collect();
    match tab {
        Some(tab) => {
            sqlx::query(
                "INSERT INTO tab_senders (user_id, address, tab) SELECT DISTINCT $1::uuid, a, $3 FROM unnest($2::text[]) a
                 ON CONFLICT (user_id, address) DO UPDATE SET tab = excluded.tab",
            )
            .bind(user.0)
            .bind(&addresses)
            .bind(tab)
            .execute(&mut **tx)
            .await?;
        }
        None => {
            sqlx::query("DELETE FROM tab_senders WHERE address = ANY($1)").bind(&addresses).execute(&mut **tx).await?;
        }
    }
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM messages WHERE lower(from_addr) = ANY($1)")
        .bind(&addresses)
        .fetch_all(&mut **tx)
        .await?;
    if tab.is_some() {
        forget_moves(tx, user, &ids).await?;
    }
    refresh(tx, user, &ids).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{assign_thread, ingest, list_threads, unread_counts, ThreadQuery};
    use crate::users::{NewUser, Role};
    use crate::{accounts, testutil};
    use mailmux_core::{Flags, MailboxRole, ProviderKind, RemoteMailbox, ThreadId};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn mail_goes_where_the_user_put_it() {
        let store = testutil::store().await;
        let email = format!("tab{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "T", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "me@x.example", "", b"c").await.unwrap();
        accounts::sync_mailboxes(&mut tx, u.id, acc.id, &[RemoteMailbox { remote_id: "INBOX".into(), name: "INBOX".into(), role: MailboxRole::Inbox, delimiter: None, selectable: true }]).await.unwrap();
        let put = async |tx: &mut Tx, mid: &str, from: &str, thread: Option<ThreadId>| {
            let mut m = crate::messages::tests::sample(mid, &format!("h{mid}"));
            m.from_addr = from.into();
            m.category = Some("promotions".into());
            let r = ingest(tx, u.id, acc.id, mid, &["INBOX".into()], &Flags::default(), &m).await.unwrap();
            let t = thread.unwrap_or_default();
            assign_thread(tx, u.id, r.message_id, t).await.unwrap();
            assign(tx, u.id, r.message_id).await.unwrap();
            t
        };
        async fn shown(tx: &mut Tx, tab: &str) -> Vec<ThreadId> {
            let q = ThreadQuery { role: Some("inbox"), limit: 50, category: Some(tab), ..Default::default() };
            let mut v: Vec<_> = list_threads(tx, &q).await.unwrap().into_iter().map(|t| t.id).collect();
            v.sort_by_key(|t| t.0);
            v
        }
        let sorted = |mut v: Vec<ThreadId>| {
            v.sort_by_key(|t| t.0);
            v
        };
        let a = put(&mut tx, "a", "Shop@x.example", None).await;
        let b = put(&mut tx, "b", "shop@x.example", None).await;
        let c = put(&mut tx, "c", "other@x.example", None).await;
        let work = create(&mut tx, u.id, "Work").await.unwrap();
        assert!(matches!(create(&mut tx, u.id, "work").await, Err(StoreError::Conflict(_))));
        let work_id = work.id.to_string();
        assert!(exists(&mut tx, &work_id).await.unwrap() && exists(&mut tx, "social").await.unwrap());
        assert!(!exists(&mut tx, "x").await.unwrap() && !exists(&mut tx, &Uuid::new_v4().to_string()).await.unwrap());

        // One conversation; what is answered in it stays with it.
        let ids = messages_of(&mut tx, &[c.0]).await.unwrap();
        assert_eq!(move_messages(&mut tx, u.id, &ids, Some(&work_id)).await.unwrap(), [c.0]);
        put(&mut tx, "c2", "third@x.example", Some(c)).await;
        assert_eq!(shown(&mut tx, &work_id).await, [c]);
        assert_eq!(shown(&mut tx, "promotions").await, sorted(vec![a, b]));
        assert_eq!(shown(&mut tx, "primary").await, []);
        assert_eq!(unread_counts(&mut tx).await.unwrap().categories.get(&work_id), Some(&1));

        // A sender: mail there is and mail to come.
        assert_eq!(senders_of(&mut tx, &[a.0]).await.unwrap(), ["shop@x.example"]);
        assert_eq!(set_senders(&mut tx, u.id, &["shop@x.example".into()], Some("primary")).await.unwrap().len(), 2);
        let d = put(&mut tx, "d", "SHOP@x.example", None).await;
        assert_eq!(shown(&mut tx, "primary").await, sorted(vec![a, b, d]));

        // A quiet tab: only what a rule is loud about.
        let all = messages_of(&mut tx, &[a.0, b.0, c.0, d.0]).await.unwrap();
        let of_c = messages_of(&mut tx, &[c.0]).await.unwrap();
        assert_eq!(all.len(), 5);
        let ring = async |tx: &mut Tx, loud: &[Uuid]| crate::messages::to_notify(tx, &all, loud, &[]).await.unwrap().len();
        assert_eq!(ring(&mut tx, &[]).await, 5);
        for _ in 0..2 {
            set_quiet(&mut tx, u.id, &work_id, true).await.unwrap();
        }
        assert_eq!(quiet(&mut tx).await.unwrap(), std::slice::from_ref(&work_id));
        assert_eq!(ring(&mut tx, &[]).await, 3);
        assert_eq!(ring(&mut tx, &of_c[..1]).await, 4);
        set_quiet(&mut tx, u.id, "primary", true).await.unwrap();
        assert_eq!(ring(&mut tx, &[]).await, 0);
        set_quiet(&mut tx, u.id, "primary", false).await.unwrap();
        assert_eq!(ring(&mut tx, &[]).await, 3);

        // Back to what the headers say.
        delete(&mut tx, u.id, work.id).await.unwrap();
        assert_eq!(shown(&mut tx, "promotions").await, [c]);
        assert!(quiet(&mut tx).await.unwrap().is_empty());
        set_senders(&mut tx, u.id, &["shop@x.example".into()], None).await.unwrap();
        assert_eq!(shown(&mut tx, "promotions").await, sorted(vec![a, b, c, d]));
        tx.rollback().await.unwrap();
    }
}
