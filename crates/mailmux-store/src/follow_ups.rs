//! Sent messages the user wants to hear about when nobody answers.

use chrono::{DateTime, Utc};
use mailmux_core::{AccountId, UserId};
use serde::Serialize;
use uuid::Uuid;

use crate::{Result, Tx};

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct FollowUp {
    pub id: Uuid,
    pub subject: String,
    pub recipients: Vec<String>,
    pub sent_at: DateTime<Utc>,
    pub due: DateTime<Utc>,
    /// Its time came and nobody had answered.
    pub raised: bool,
    /// None until the sent copy is here.
    pub message_id: Option<Uuid>,
    pub thread_id: Option<Uuid>,
}

pub struct New<'a> {
    pub message_id_hdr: &'a str,
    pub subject: &'a str,
    pub recipients: &'a [String],
    pub due: DateTime<Utc>,
}

pub async fn add(tx: &mut Tx, user: UserId, account: AccountId, f: &New<'_>) -> Result<()> {
    sqlx::query(
        "INSERT INTO follow_ups (id, user_id, account_id, message_id_hdr, subject, recipients, due) VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(Uuid::now_v7())
    .bind(user.0)
    .bind(account.0)
    .bind(f.message_id_hdr)
    .bind(f.subject)
    .bind(f.recipients)
    .bind(f.due)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// `m` is in Trash and nowhere else.
const DELETED: &str = "(EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes b ON b.id = mm.mailbox_id WHERE mm.message_id = m.id AND b.role = 'trash')
     AND NOT EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes b ON b.id = mm.mailbox_id
                     WHERE mm.message_id = m.id AND b.role IS DISTINCT FROM 'trash'))";

/// Those still waiting and those that came up, the oldest first. One that
/// came up is left out once anything new is in its conversation: an answer,
/// or the user's own reminder. Deleted messages are left out too.
pub async fn list(tx: &mut Tx) -> Result<Vec<FollowUp>> {
    Ok(sqlx::query_as(&format!(
        "SELECT f.id, f.subject, f.recipients, f.sent_at, f.due, f.raised_at IS NOT NULL AS raised, m.id AS message_id, m.thread_id
         FROM follow_ups f LEFT JOIN messages m ON m.user_id = f.user_id AND m.message_id_hdr = f.message_id_hdr
         WHERE (m.id IS NULL OR NOT {DELETED}) AND (f.raised_at IS NULL OR NOT EXISTS (
             SELECT 1 FROM messages r WHERE r.thread_id = m.thread_id AND r.id <> m.id AND r.created_at > f.raised_at))
         ORDER BY f.due, f.id LIMIT 500"
    ))
    .fetch_all(&mut **tx)
    .await?)
}

pub async fn remove(tx: &mut Tx, id: Uuid) -> Result<bool> {
    Ok(sqlx::query("DELETE FROM follow_ups WHERE id = $1").bind(id).execute(&mut **tx).await?.rows_affected() > 0)
}

/// Whose time has come, for all users (system transaction).
pub async fn due(tx: &mut Tx, limit: i64) -> Result<Vec<(UserId, Uuid)>> {
    let rows: Vec<(Uuid, Uuid)> =
        sqlx::query_as("SELECT user_id, id FROM follow_ups WHERE raised_at IS NULL AND due <= now() ORDER BY due LIMIT $1")
            .bind(limit)
            .fetch_all(&mut **tx)
            .await?;
    Ok(rows.into_iter().map(|(u, i)| (UserId(u), i)).collect())
}

/// The conversation's messages by others since it was sent (their blob
/// hashes, newest first). None if the user deleted the sent message.
pub async fn answers(tx: &mut Tx, id: Uuid) -> Result<Option<Vec<String>>> {
    let deleted: bool = sqlx::query_scalar(&format!(
        "SELECT EXISTS (
             SELECT 1 FROM follow_ups f JOIN messages m ON m.user_id = f.user_id AND m.message_id_hdr = f.message_id_hdr
             WHERE f.id = $1 AND {DELETED})"
    ))
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    if deleted {
        return Ok(None);
    }
    Ok(Some(
        sqlx::query_scalar(
            "SELECT r.blob_hash FROM follow_ups f
             JOIN messages m ON m.user_id = f.user_id AND m.message_id_hdr = f.message_id_hdr
             JOIN messages r ON r.thread_id = m.thread_id AND r.id <> m.id
             WHERE f.id = $1 AND r.created_at >= f.sent_at AND lower(r.from_addr) NOT IN (SELECT email FROM own_addresses)
             ORDER BY r.created_at DESC LIMIT 20",
        )
        .bind(id)
        .fetch_all(&mut **tx)
        .await?,
    ))
}

pub async fn raise(tx: &mut Tx, id: Uuid) -> Result<()> {
    sqlx::query("UPDATE follow_ups SET raised_at = now() WHERE id = $1").bind(id).execute(&mut **tx).await?;
    Ok(())
}

/// Forgets those that came up over a month ago (system transaction).
pub async fn prune(tx: &mut Tx) -> Result<()> {
    sqlx::query("DELETE FROM follow_ups WHERE raised_at < now() - interval '30 days'").execute(&mut **tx).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{assign_thread, ingest, NewMessage};
    use crate::users::{NewUser, Role};
    use mailmux_core::{Flags, MailboxRole, ProviderKind, RemoteMailbox, ThreadId};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn comes_up_until_someone_writes() {
        let store = crate::testutil::store().await;
        let n = Uuid::new_v4().simple().to_string();
        let email = format!("fu{n}@example.com");
        let new = NewUser { id: UserId::new(), email: &email, display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(new).await.unwrap().id;
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = crate::accounts::create_account(&mut tx, u, ProviderKind::Imap, &email, "", b"c").await.unwrap();
        let boxes = [("Sent", MailboxRole::Sent), ("INBOX", MailboxRole::Inbox), ("Trash", MailboxRole::Trash)]
            .map(|(n, role)| RemoteMailbox { remote_id: n.into(), name: n.into(), role, delimiter: None, selectable: true });
        crate::accounts::sync_mailboxes(&mut tx, u, acc.id, &boxes).await.unwrap();
        let to = ["Rita".to_string()];
        let new = New { message_id_hdr: &n, subject: "Hi", recipients: &to, due: Utc::now() };
        add(&mut tx, u, acc.id, &new).await.unwrap();
        let l = list(&mut tx).await.unwrap();
        assert!(l.len() == 1 && !l[0].raised && l[0].thread_id.is_none(), "the sent copy is not here yet");
        let id = l[0].id;
        assert_eq!(answers(&mut tx, id).await.unwrap(), Some(vec![]));

        let t = ThreadId(Uuid::new_v4());
        for (i, from) in [email.as_str(), "rita@x.example"].iter().enumerate() {
            let hdr = if i == 0 { n.clone() } else { format!("{n}{i}") };
            let m = NewMessage { blob_hash: format!("{n}{i}"), message_id_hdr: Some(hdr), from_addr: from.to_string(), ..Default::default() };
            let folder = if i == 0 { "Sent" } else { "INBOX" };
            let r = ingest(&mut tx, u, acc.id, &format!("{folder}/{i}"), &[folder.to_string()], &Flags::default(), &m).await.unwrap();
            assign_thread(&mut tx, u, r.message_id, t).await.unwrap();
        }
        assert_eq!(answers(&mut tx, id).await.unwrap(), Some(vec![format!("{n}1")]), "not the user's own");
        tx.commit().await.unwrap();

        let mut tx = store.system_tx().await.unwrap();
        assert!(due(&mut tx, 1000).await.unwrap().contains(&(u, id)));
        tx.commit().await.unwrap();
        let mut tx = store.user_tx(u).await.unwrap();
        raise(&mut tx, id).await.unwrap();
        let l = list(&mut tx).await.unwrap();
        assert!(l[0].raised && l[0].thread_id == Some(t.0));
        tx.commit().await.unwrap();

        let mut tx = store.user_tx(u).await.unwrap();
        let m = NewMessage { blob_hash: format!("{n}9"), message_id_hdr: Some(format!("{n}9")), from_addr: email.clone(), ..Default::default() };
        let r = ingest(&mut tx, u, acc.id, "Sent/9", &["Sent".into()], &Flags::default(), &m).await.unwrap();
        assign_thread(&mut tx, u, r.message_id, t).await.unwrap();
        assert!(list(&mut tx).await.unwrap().is_empty(), "the user wrote again");

        let sent: Uuid = l[0].message_id.unwrap();
        let mb = crate::accounts::list_mailboxes(&mut tx, Some(acc.id)).await.unwrap();
        let of = |n: &str| mb.iter().find(|b| b.name == n).unwrap().id;
        crate::messages::move_local(&mut tx, u, mailmux_core::MessageId(sent), &[of("Sent")], Some(of("Trash"))).await.unwrap();
        assert!(answers(&mut tx, id).await.unwrap().is_none(), "deleted by the user");
        sqlx::query("UPDATE follow_ups SET raised_at = NULL WHERE id = $1").bind(id).execute(&mut *tx).await.unwrap();
        assert!(list(&mut tx).await.unwrap().is_empty());
        assert!(remove(&mut tx, id).await.unwrap());
        assert!(!remove(&mut tx, id).await.unwrap());
    }
}
