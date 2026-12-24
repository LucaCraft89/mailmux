//! What takes up the space of the user's mailboxes.

use serde::Serialize;
use uuid::Uuid;

use crate::{Result, Tx};

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Used {
    pub account_id: Uuid,
    pub messages: i64,
    pub bytes: i64,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Folder {
    #[serde(skip)]
    pub account_id: Uuid,
    pub mailbox_id: Uuid,
    pub role: String,
    pub name: String,
    pub messages: i64,
    pub bytes: i64,
}

/// By account.
pub async fn accounts(tx: &mut Tx) -> Result<Vec<Used>> {
    Ok(sqlx::query_as(
        "SELECT a.id AS account_id, count(m.id) AS messages, coalesce(sum(m.size), 0)::bigint AS bytes
         FROM accounts a LEFT JOIN messages m ON m.account_id = a.id GROUP BY a.id",
    )
    .fetch_all(&mut **tx)
    .await?)
}

/// Folders that hold mail, the largest first. A message in two of them
/// counts in both.
pub async fn folders(tx: &mut Tx) -> Result<Vec<Folder>> {
    Ok(sqlx::query_as(
        "SELECT b.account_id, b.id AS mailbox_id, b.role, b.name, count(*) AS messages, sum(m.size)::bigint AS bytes
         FROM mailboxes b JOIN message_mailboxes mm ON mm.mailbox_id = b.id JOIN messages m ON m.id = mm.message_id
         GROUP BY b.id ORDER BY bytes DESC, b.name",
    )
    .fetch_all(&mut **tx)
    .await?)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Large {
    pub thread_id: Uuid,
    pub subject: String,
    pub from: String,
    pub date: Option<chrono::DateTime<chrono::Utc>>,
    pub account_ids: Vec<Uuid>,
    pub messages: i64,
    pub bytes: i64,
}

/// The largest conversations, without what is in Trash already.
pub async fn largest(tx: &mut Tx, account: Option<Uuid>, limit: i64) -> Result<Vec<Large>> {
    Ok(sqlx::query_as(
        "SELECT t.id AS thread_id, t.subject, t.last_date AS date, s.account_ids, s.messages, s.bytes,
                coalesce((SELECT coalesce(nullif(m.from_name, ''), m.from_addr) FROM messages m
                          WHERE m.thread_id = t.id ORDER BY m.size DESC LIMIT 1), '') AS \"from\"
         FROM (SELECT m.thread_id, array_agg(DISTINCT m.account_id) AS account_ids, count(*) AS messages, sum(m.size)::bigint AS bytes
               FROM messages m
               WHERE m.thread_id IS NOT NULL AND ($1::uuid IS NULL OR m.account_id = $1)
                 AND NOT EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes b ON b.id = mm.mailbox_id
                                 WHERE mm.message_id = m.id AND b.role = 'trash')
               GROUP BY m.thread_id ORDER BY bytes DESC, m.thread_id LIMIT $2) s
         JOIN threads t ON t.id = s.thread_id
         ORDER BY s.bytes DESC, t.id",
    )
    .bind(account)
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{assign_thread, ingest, NewMessage};
    use crate::users::{NewUser, Role};
    use mailmux_core::{Flags, MailboxRole, ProviderKind, RemoteMailbox, ThreadId, UserId};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn finds_what_is_large() {
        let store = crate::testutil::store().await;
        let n = Uuid::new_v4().simple().to_string();
        let email = format!("st{n}@example.com");
        let new = NewUser { id: UserId::new(), email: &email, display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(new).await.unwrap().id;
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = crate::accounts::create_account(&mut tx, u, ProviderKind::Imap, &email, "", b"c").await.unwrap().id;
        let empty = crate::accounts::create_account(&mut tx, u, ProviderKind::Imap, &format!("b{email}"), "", b"c").await.unwrap().id;
        let boxes = [("INBOX", MailboxRole::Inbox), ("Trash", MailboxRole::Trash), ("Work", MailboxRole::Custom)]
            .map(|(n, role)| RemoteMailbox { remote_id: n.into(), name: n.into(), role, delimiter: None, selectable: true });
        crate::accounts::sync_mailboxes(&mut tx, u, acc, &boxes).await.unwrap();
        let t = [(); 3].map(|_| ThreadId(Uuid::new_v4()));
        // Conversation, folders, size.
        let mail: [(usize, &[&str], i64); 4] = [(0, &["INBOX"], 100), (0, &["INBOX", "Work"], 50), (1, &["INBOX"], 120), (2, &["Trash"], 900)];
        for (i, (th, folders, size)) in mail.into_iter().enumerate() {
            let m = NewMessage {
                blob_hash: format!("{n}{i}"),
                message_id_hdr: Some(format!("{n}{i}")),
                from_addr: format!("p{i}@x.example"),
                size,
                ..Default::default()
            };
            let folders: Vec<String> = folders.iter().map(|f| f.to_string()).collect();
            let r = ingest(&mut tx, u, acc, &format!("{i}"), &folders, &Flags::default(), &m).await.unwrap();
            assign_thread(&mut tx, u, r.message_id, t[th]).await.unwrap();
        }
        let a = accounts(&mut tx).await.unwrap();
        let of = |id: mailmux_core::AccountId| a.iter().find(|x| x.account_id == id.0).map(|x| (x.messages, x.bytes));
        assert_eq!((of(acc), of(empty)), (Some((4, 1170)), Some((0, 0))));
        let f: Vec<_> = folders(&mut tx).await.unwrap().into_iter().map(|f| (f.name, f.messages, f.bytes)).collect();
        assert_eq!(f, [("Trash".to_string(), 1, 900), ("INBOX".to_string(), 3, 270), ("Work".to_string(), 1, 50)]);
        let l = largest(&mut tx, None, 10).await.unwrap();
        let got: Vec<_> = l.iter().map(|x| (x.thread_id, x.messages, x.bytes, x.from.as_str())).collect();
        assert_eq!(got, [(t[0].0, 2, 150, "p0@x.example"), (t[1].0, 1, 120, "p2@x.example")], "not what is in Trash");
        assert!(largest(&mut tx, Some(empty.0), 10).await.unwrap().is_empty());
    }
}
