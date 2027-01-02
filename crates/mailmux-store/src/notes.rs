//! Notes on conversations (see migration 0087). Joined conversations show the
//! notes of both, until one is written for the whole.

use mailmux_core::{ThreadId, UserId};
use uuid::Uuid;

use crate::{Result, StoreError, Tx};

async fn keys(tx: &mut Tx, thread: ThreadId) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar("SELECT DISTINCT mm_msg_key(message_id_hdr, blob_hash) FROM messages WHERE thread_id = $1")
        .bind(thread.0)
        .fetch_all(&mut **tx)
        .await?)
}

/// The note on a conversation; empty without one.
pub async fn get(tx: &mut Tx, thread: ThreadId) -> Result<String> {
    let keys = keys(tx, thread).await?;
    Ok(sqlx::query_scalar("SELECT coalesce(string_agg(body, E'\\n\\n' ORDER BY updated_at, id), '') FROM thread_notes WHERE msg_keys && $1")
        .bind(&keys)
        .fetch_one(&mut **tx)
        .await?)
}

/// Writes the note of a conversation; an empty one takes it away.
pub async fn set(tx: &mut Tx, user: UserId, thread: ThreadId, body: &str) -> Result<()> {
    let keys = keys(tx, thread).await?;
    if keys.is_empty() {
        return Err(StoreError::NotFound);
    }
    // One that also belongs to a conversation split off from this stays there.
    sqlx::query(
        "UPDATE thread_notes SET msg_keys = ARRAY(SELECT k FROM unnest(msg_keys) k WHERE k <> ALL($1)) WHERE msg_keys && $1",
    )
    .bind(&keys)
    .execute(&mut **tx)
    .await?;
    sqlx::query("DELETE FROM thread_notes WHERE cardinality(msg_keys) = 0").execute(&mut **tx).await?;
    if !body.is_empty() {
        sqlx::query("INSERT INTO thread_notes (id, user_id, msg_keys, body) VALUES ($1, $2, $3, $4)")
            .bind(Uuid::now_v7())
            .bind(user.0)
            .bind(&keys)
            .bind(body)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts;
    use crate::messages::{assign_thread, ingest, list_threads, merge_threads, tests::sample, ThreadQuery};
    use crate::testutil;
    use crate::users::{NewUser, Role};
    use mailmux_core::{Flags, MailboxRole, ProviderKind, RemoteMailbox};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn a_note_stays_with_its_messages() {
        let store = testutil::store().await;
        let email = format!("n{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "N", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "n@x.example", "", b"c").await.unwrap();
        let inbox = RemoteMailbox { remote_id: "INBOX".into(), name: "INBOX".into(), role: MailboxRole::Inbox, delimiter: None, selectable: true };
        accounts::sync_mailboxes(&mut tx, u.id, acc.id, &[inbox]).await.unwrap();
        let mut put = async |mid: &str, t: ThreadId| {
            let r = ingest(&mut tx, u.id, acc.id, mid, &["INBOX".into()], &Flags::default(), &sample(mid, mid)).await.unwrap();
            assign_thread(&mut tx, u.id, r.message_id, t).await.unwrap();
            r.message_id
        };
        let (a, b) = (ThreadId::new(), ThreadId::new());
        put("<a1@x>", a).await;
        let a2 = put("<a2@x>", a).await;
        put("<b1@x>", b).await;

        set(&mut tx, u.id, a, "Called them").await.unwrap();
        assert_eq!(get(&mut tx, a).await.unwrap(), "Called them");
        assert_eq!(get(&mut tx, b).await.unwrap(), "");
        let all = list_threads(&mut tx, &ThreadQuery { limit: 9, ..Default::default() }).await.unwrap();
        let note = |t: ThreadId| all.iter().find(|s| s.id == t).unwrap().note.clone();
        assert_eq!((note(a).as_deref(), note(b)), (Some("Called them"), None));
        assert!(matches!(set(&mut tx, u.id, ThreadId::new(), "x").await, Err(StoreError::NotFound)));

        // Split: both keep it, and writing in one leaves the other alone.
        let c = ThreadId::new();
        assign_thread(&mut tx, u.id, a2, c).await.unwrap();
        assert_eq!(get(&mut tx, c).await.unwrap(), "Called them");
        set(&mut tx, u.id, c, "Waiting").await.unwrap();
        assert_eq!(get(&mut tx, a).await.unwrap(), "Called them");

        // Joined: both are there, until one is written for the whole.
        merge_threads(&mut tx, u.id, c, a).await.unwrap();
        let both = get(&mut tx, a).await.unwrap();
        assert!(both.contains("Called them") && both.contains("\n\n") && both.contains("Waiting"));
        set(&mut tx, u.id, a, "Paid").await.unwrap();
        assert_eq!(get(&mut tx, a).await.unwrap(), "Paid");

        // Stored anew after a re-sync.
        sqlx::query("DELETE FROM messages WHERE id = $1").bind(a2.0).execute(&mut *tx).await.unwrap();
        let r = ingest(&mut tx, u.id, acc.id, "<a2@x>", &["INBOX".into()], &Flags::default(), &sample("<a2@x>", "<a2@x>")).await.unwrap();
        let d = ThreadId::new();
        assign_thread(&mut tx, u.id, r.message_id, d).await.unwrap();
        assert_eq!(get(&mut tx, d).await.unwrap(), "Paid");

        set(&mut tx, u.id, a, "").await.unwrap();
        assert_eq!(get(&mut tx, a).await.unwrap(), "");
        tx.rollback().await.unwrap();
        store.delete_user(u.id).await.unwrap();
    }
}
