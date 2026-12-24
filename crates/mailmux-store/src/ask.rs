//! Finds the mail a question is about.

use mailmux_core::{MessageId, ThreadId};
use sqlx::Row;

use crate::{Result, Tx};

/// SQL filter: what a model may be given for a question. No drafts, nothing
/// in Trash or Spam, nothing that looks dangerous.
const READABLE: &str = "NOT m.is_draft AND m.thread_id IS NOT NULL AND mm_trust_rank(m.trust) IS DISTINCT FROM 0
    AND NOT EXISTS (SELECT 1 FROM message_mailboxes mmr JOIN mailboxes mbr ON mbr.id = mmr.mailbox_id
      WHERE mmr.message_id = m.id AND mbr.role IN ('trash', 'spam'))";

/// The same, for a model that runs `outside` this server or not.
pub fn readable(outside: bool) -> String {
    if outside { format!("{READABLE} AND {}", crate::ai_private::OPEN) } else { READABLE.into() }
}

/// The conversations with the most of these words in one message, best first,
/// each with that message. Words count more the fewer messages have them, and those
/// far behind the best are left out; a word also stands for longer ones it starts. Letters and digits only.
pub async fn mentioning(tx: &mut Tx, words: &[String], limit: i64, outside: bool) -> Result<Vec<(ThreadId, MessageId)>> {
    let words: Vec<&String> = words.iter().filter(|w| !w.is_empty() && w.chars().all(char::is_alphanumeric)).collect();
    let readable = readable(outside);
    let rows = sqlx::query(&format!(
        "WITH hit AS (
             SELECT w.n AS word, m.id, m.thread_id, m.date
             FROM unnest($1::text[]) WITH ORDINALITY AS w(word, n)
             JOIN messages m ON m.search_tsv @@ to_tsquery('simple', unaccent(w.word) || ':*')
             WHERE {readable}),
         weight AS (SELECT word, ln(1 + (SELECT count(*) FROM messages)::float8 / count(*)) AS w FROM hit GROUP BY word
             -- One that is everywhere finds nothing.
             HAVING count(*) <= greatest(20, (SELECT count(*) FROM messages) / 5)),
         scored AS (SELECT h.id, h.thread_id, h.date, sum(weight.w) AS score FROM hit h JOIN weight USING (word) GROUP BY 1, 2, 3)
         SELECT thread_id, (array_agg(id ORDER BY score DESC, date DESC NULLS LAST))[1] AS id
         FROM scored WHERE score >= 0.35 * (SELECT max(score) FROM scored) GROUP BY thread_id ORDER BY max(score) DESC, max(date) DESC NULLS LAST, thread_id LIMIT $2"
    ))
    .bind(words)
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.iter().map(|r| (ThreadId(r.get("thread_id")), MessageId(r.get("id")))).collect())
}

#[cfg(test)]
mod tests {
    use mailmux_core::{Flags, MailboxRole, ProviderKind, RemoteMailbox, UserId};
    use uuid::Uuid;

    use super::*;
    use crate::messages::{assign_thread, ingest, NewMessage};
    use crate::users::{NewUser, Role};
    use crate::{accounts, testutil};

    #[tokio::test]
    #[ignore = "needs MAILMUX_TEST_DATABASE_URL"]
    async fn rare_words_count_most_and_trash_is_left_out() {
        let store = testutil::store().await;
        let email = format!("k{}@example.com", Uuid::new_v4());
        let new = NewUser { id: UserId::new(), email: &email, display_name: "K", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(new).await.unwrap().id;
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = accounts::create_account(&mut tx, u, ProviderKind::Imap, "k@x.example", "", b"c").await.unwrap();
        let mb = |n: &str, role| RemoteMailbox { remote_id: n.into(), name: n.into(), role, delimiter: None, selectable: true };
        accounts::sync_mailboxes(&mut tx, u, acc.id, &[mb("INBOX", MailboxRole::Inbox), mb("Trash", MailboxRole::Trash)]).await.unwrap();
        let mut ids = vec![];
        for (i, (text, folder)) in [
            ("the hotel in the city", "INBOX"),
            ("the bill", "INBOX"),
            ("the car", "INBOX"),
            ("prenotazióne hotel", "Trash"),
            ("prenotazióne", "INBOX"),
        ]
        .iter()
        .enumerate()
        {
            let m = NewMessage {
                blob_hash: format!("k{i}"),
                message_id_hdr: Some(format!("<k{i}@x>")),
                subject: text.to_string(),
                from_addr: "a@b.example".into(),
                date: Some(chrono::Utc::now()),
                ..Default::default()
            };
            let id = ingest(&mut tx, u, acc.id, &i.to_string(), &[folder.to_string()], &Flags::default(), &m).await.unwrap().message_id;
            assign_thread(&mut tx, u, id, ThreadId(Uuid::now_v7())).await.unwrap();
            ids.push(id);
        }
        let w = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let found = mentioning(&mut tx, &w(&["the", "hotel", "b | c"]), 9, false).await.unwrap();
        assert_eq!(found[0].1, ids[0]);
        assert_eq!(found.len(), 3);
        // Without its accent, and only the start of it.
        let found = mentioning(&mut tx, &w(&["prenotazion"]), 9, false).await.unwrap();
        assert_eq!(found.iter().map(|f| f.1).collect::<Vec<_>>(), [ids[4]]);
        assert!(mentioning(&mut tx, &[], 9, false).await.unwrap().is_empty());
    }
}
