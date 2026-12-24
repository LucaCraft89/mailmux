//! Who sends the user newsletters, and which they asked to stop.

use chrono::{DateTime, Utc};
use mailmux_core::{AccountId, UserId};
use uuid::Uuid;

use crate::{Result, Tx};

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Sender {
    pub account_id: Uuid,
    pub address: String,
    pub name: String,
    pub messages: i64,
    pub read: i64,
    pub last_date: DateTime<Utc>,
    pub message_id: Uuid,
    pub blob_hash: String,
    pub unsubscribed_at: Option<DateTime<Utc>>,
    pub accepted: Option<bool>,
}

/// Those that sent mail by machine in the last `days` days, the most
/// frequent first. Mail deleted since counts too; spam and suspicious mail,
/// whose sender may not be who it says, do not.
pub async fn senders(tx: &mut Tx, days: i32, limit: i64) -> Result<Vec<Sender>> {
    Ok(sqlx::query_as(
        "SELECT s.*, l.from_name AS name, l.blob_hash, u.at AS unsubscribed_at, u.accepted
         FROM (SELECT m.account_id, m.from_addr AS address, count(*) AS messages, count(*) FILTER (WHERE m.is_seen) AS read, max(m.date) AS last_date,
                      (array_agg(m.id ORDER BY m.date DESC))[1] AS message_id
               FROM messages m
               WHERE m.date > now() - make_interval(days => $1) AND m.category IS DISTINCT FROM 'primary' AND m.trust IS DISTINCT FROM 'suspicious' AND m.from_addr <> ''
                 AND NOT EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes b ON b.id = mm.mailbox_id
                                 WHERE mm.message_id = m.id AND b.role IN ('spam', 'sent', 'drafts'))
               GROUP BY m.account_id, m.from_addr
               ORDER BY messages DESC, last_date DESC LIMIT $2) s
         JOIN messages l ON l.id = s.message_id
         LEFT JOIN unsubscribed u ON u.account_id = s.account_id AND u.address = s.address
         ORDER BY s.messages DESC, s.last_date DESC",
    )
    .bind(days)
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?)
}

/// `accepted`: the sender took the request.
pub async fn unsubscribed(tx: &mut Tx, user: UserId, account: AccountId, address: &str, accepted: bool) -> Result<()> {
    sqlx::query(
        "INSERT INTO unsubscribed (user_id, account_id, address, accepted) VALUES ($1, $2, lower($3), $4)
         ON CONFLICT (account_id, address) DO UPDATE SET at = now(), accepted = EXCLUDED.accepted",
    )
    .bind(user.0)
    .bind(account.0)
    .bind(address)
    .bind(accepted)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{ingest, NewMessage};
    use crate::users::{NewUser, Role};
    use mailmux_core::{Flags, MailboxRole, ProviderKind, RemoteMailbox};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn counts_who_writes_most() {
        let store = crate::testutil::store().await;
        let n = Uuid::new_v4().simple().to_string();
        let email = format!("nl{n}@example.com");
        let new = NewUser { id: UserId::new(), email: &email, display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(new).await.unwrap().id;
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = crate::accounts::create_account(&mut tx, u, ProviderKind::Imap, &email, "", b"c").await.unwrap().id;
        let boxes = [("INBOX", MailboxRole::Inbox), ("Trash", MailboxRole::Trash), ("Spam", MailboxRole::Spam)]
            .map(|(n, role)| RemoteMailbox { remote_id: n.into(), name: n.into(), role, delimiter: None, selectable: true });
        crate::accounts::sync_mailboxes(&mut tx, u, acc, &boxes).await.unwrap();
        // Sender, category, folder, days ago, read.
        let mail = [
            ("News@x.example", "promotions", "INBOX", 1, true),
            ("news@x.example", "promotions", "Trash", 9, false),
            ("news@x.example", "promotions", "INBOX", 200, false),
            ("list@y.example", "forums", "INBOX", 2, false),
            ("rita@x.example", "primary", "INBOX", 1, false),
            ("bad@z.example", "promotions", "Spam", 1, false),
            ("forged@z.example", "promotions", "INBOX", 1, false),
        ];
        for (i, (from, category, folder, days, seen)) in mail.into_iter().enumerate() {
            let m = NewMessage {
                blob_hash: format!("{n}{i}"),
                message_id_hdr: Some(format!("{n}{i}")),
                from_addr: from.into(),
                from_name: format!("N{i}"),
                category: Some(category.into()),
                date: Some(Utc::now() - chrono::Duration::days(days)),
                ..Default::default()
            };
            let flags = Flags { seen, ..Default::default() };
            ingest(&mut tx, u, acc, &format!("{folder}/{i}"), &[folder.to_string()], &flags, &m).await.unwrap();
        }
        sqlx::query("UPDATE messages SET trust = 'suspicious' WHERE from_addr = 'forged@z.example'").execute(&mut *tx).await.unwrap();
        unsubscribed(&mut tx, u, acc, "News@x.example", false).await.unwrap();
        unsubscribed(&mut tx, u, acc, "news@x.example", true).await.unwrap();
        let l = senders(&mut tx, 90, 10).await.unwrap();
        let got: Vec<_> = l.iter().map(|s| (s.address.as_str(), s.name.as_str(), s.messages, s.read, s.accepted)).collect();
        assert_eq!(got, [("news@x.example", "N0", 2, 1, Some(true)), ("list@y.example", "N3", 1, 0, None)]);
        assert_eq!(l[0].blob_hash, format!("{n}0"));
    }
}
