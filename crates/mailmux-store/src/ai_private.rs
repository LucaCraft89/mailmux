//! Mail the user keeps from language models and assistants outside this
//! server (see migration 0047).

use mailmux_core::UserId;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, Tx};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Private {
    pub account_ids: Vec<Uuid>,
    pub label_ids: Vec<Uuid>,
    /// Lowercase addresses, or `@domain`.
    pub people: Vec<String>,
}

/// The conversations kept back.
macro_rules! kept {
    () => {
        "SELECT mp.thread_id FROM ai_private ap JOIN messages mp ON mp.user_id = ap.user_id
         WHERE mp.thread_id IS NOT NULL AND (mp.account_id = ANY(ap.account_ids)
           OR EXISTS (SELECT 1 FROM unnest(ap.people) AS who, unnest(mp.from_addr || mp.to_addrs || mp.cc_addrs || mp.bcc_addrs) AS a
                      WHERE mm_sender_match(who, a))
           OR EXISTS (SELECT 1 FROM label_members lp WHERE lp.user_id = mp.user_id AND lp.label_id = ANY(ap.label_ids)
                      AND lp.msg_key = mm_msg_key(mp.message_id_hdr, mp.blob_hash)))"
    };
}

/// SQL filter for messages `m`: none that are kept back, nor any that is in
/// no conversation yet, where it cannot be told.
pub const OPEN: &str = concat!("m.thread_id IS NOT NULL AND m.thread_id NOT IN (", kept!(), ")");

pub async fn get(tx: &mut Tx) -> Result<Private> {
    let r = sqlx::query("SELECT * FROM ai_private").fetch_optional(&mut **tx).await?;
    Ok(r.map(|r| Private { account_ids: r.get("account_ids"), label_ids: r.get("label_ids"), people: r.get("people") }).unwrap_or_default())
}

pub async fn set(tx: &mut Tx, user: UserId, p: &Private) -> Result<()> {
    sqlx::query(
        "INSERT INTO ai_private (user_id, account_ids, label_ids, people) VALUES ($1, $2, $3, $4)
         ON CONFLICT (user_id) DO UPDATE SET account_ids = $2, label_ids = $3, people = $4",
    )
    .bind(user.0)
    .bind(&p.account_ids)
    .bind(&p.label_ids)
    .bind(&p.people)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Those of these conversations that are kept back.
pub async fn among(tx: &mut Tx, threads: &[Uuid]) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(concat!("SELECT DISTINCT thread_id FROM (", kept!(), " AND mp.thread_id = ANY($1)) AS k"))
        .bind(threads)
        .fetch_all(&mut **tx)
        .await?)
}

#[cfg(test)]
mod tests {
    use mailmux_core::{Flags, ProviderKind, ThreadId};

    use super::*;
    use crate::messages::{assign_thread, ingest, NewMessage};
    use crate::users::{NewUser, Role};
    use crate::{accounts, agents, ask, labels, testutil};

    #[tokio::test]
    #[ignore = "needs MAILMUX_TEST_DATABASE_URL"]
    async fn a_conversation_is_kept_whole() {
        let store = testutil::store().await;
        let email = format!("p{}@example.com", Uuid::new_v4());
        let new = NewUser { id: UserId::new(), email: &email, display_name: "P", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(new).await.unwrap().id;
        let mut tx = store.user_tx(u).await.unwrap();
        let a = accounts::create_account(&mut tx, u, ProviderKind::Imap, "a@x.example", "", b"c").await.unwrap().id;
        let b = accounts::create_account(&mut tx, u, ProviderKind::Imap, "b@x.example", "", b"c").await.unwrap().id;
        let threads: Vec<Uuid> = (0..4).map(|_| Uuid::now_v7()).collect();
        let mut ids = vec![];
        for (i, (acc, from, to, t)) in [
            (a, "doc@clinic.example", "a@x.example", 0),
            (a, "friend@y.example", "a@x.example", 0),
            (a, "a@x.example", "Doc2@ward.clinic.example", 1),
            (b, "shop@y.example", "b@x.example", 2),
            (a, "friend@y.example", "a@x.example", 3),
        ]
        .into_iter()
        .enumerate()
        {
            let m = NewMessage {
                blob_hash: format!("p{i}"),
                message_id_hdr: Some(format!("<p{i}@x>")),
                subject: "zebra".into(),
                from_addr: from.into(),
                to_addrs: vec![to.into()],
                date: Some(chrono::Utc::now()),
                ..Default::default()
            };
            let id = ingest(&mut tx, u, acc, &i.to_string(), &[], &Flags::default(), &m).await.unwrap().message_id;
            assign_thread(&mut tx, u, id, ThreadId(threads[t])).await.unwrap();
            ids.push(id.0);
        }
        let agent = agents::create(&mut tx, u, "x", Uuid::new_v4().as_bytes(), agents::Limits::default()).await.unwrap();
        let mut left = async |p: Private| {
            set(&mut tx, u, &p).await.unwrap();
            assert_eq!(get(&mut tx).await.unwrap(), p);
            let mut open = threads.clone();
            let kept = among(&mut tx, &threads).await.unwrap();
            open.retain(|t| !kept.contains(t));
            // The other ways to ask agree.
            let mut found: Vec<Uuid> = ask::mentioning(&mut tx, &["zebra".into()], 9, true).await.unwrap().iter().map(|f| f.0 .0).collect();
            found.sort();
            assert_eq!(found, open);
            let mut seen: Vec<Uuid> =
                agents::search(&mut tx, &agent, "$4", |q| q.bind(true), None, None, 9).await.unwrap().iter().map(|m| m.thread_id.unwrap().0).collect();
            let seen_all = seen.len();
            seen.sort();
            seen.dedup();
            assert_eq!(seen, open);
            let mut all = vec![];
            for t in &threads {
                all.extend(crate::messages::thread_messages(&mut tx, ThreadId(*t)).await.unwrap());
            }
            let mut read: Vec<Uuid> = agents::visible(&mut tx, &agent, all).await.unwrap().iter().map(|m| m.thread_id.unwrap().0).collect();
            read.sort();
            read.dedup();
            assert_eq!(read, open);
            // Nor the mail that shows how the user writes.
            let own = ["a@x.example".to_string()];
            let sent = crate::messages::sent_to(&mut tx, &own, "doc2@ward.clinic.example", None, true, 9).await.unwrap();
            assert_eq!(sent.len(), usize::from(open.contains(&threads[1])));
            assert_eq!(crate::messages::sent_to(&mut tx, &own, "doc2@ward.clinic.example", None, false, 9).await.unwrap().len(), 1);
            assert!(crate::messages::sent_to(&mut tx, &own, "doc2@ward.clinic.example", Some(threads[1]), false, 9).await.unwrap().is_empty());
            // Nor does a model for search by meaning get them.
            let mut unread = crate::vectors::todo(&mut tx, "none", 100_000, true).await.unwrap();
            unread.retain(|t| t.user == u);
            assert_eq!(unread.len(), seen_all);
            open.iter().map(|t| threads.iter().position(|x| x == t).unwrap()).collect::<Vec<_>>()
        };
        assert_eq!(left(Private::default()).await, [0, 1, 2, 3]);
        assert_eq!(left(Private { people: vec!["@clinic.example".into()], ..Default::default() }).await, [2, 3]);
        assert_eq!(left(Private { people: vec!["doc@clinic.example".into()], ..Default::default() }).await, [1, 2, 3]);
        assert_eq!(left(Private { account_ids: vec![b.0], ..Default::default() }).await, [0, 1, 3]);
        let label = labels::create(&mut tx, u, "Private", None).await.unwrap();
        labels::add_to_messages(&mut tx, u, label.id, &ids[4..]).await.unwrap();
        // Borrowed anew: the label came in between.
        set(&mut tx, u, &Private { label_ids: vec![label.id], ..Default::default() }).await.unwrap();
        assert_eq!(among(&mut tx, &threads).await.unwrap(), [threads[3]]);
        // New mail waits for the rules, which may still label it.
        let mut unread = async |outside| {
            let all = crate::vectors::todo(&mut tx, "none", 100_000, outside).await.unwrap();
            all.iter().filter(|t| t.user == u).count()
        };
        assert_eq!((unread(true).await, unread(false).await), (0, 5));
        sqlx::query("UPDATE messages SET created_at = now() - interval '11 minutes'").execute(&mut *tx).await.unwrap();
        let ready = crate::vectors::todo(&mut tx, "none", 100_000, true).await.unwrap();
        assert_eq!(ready.iter().filter(|t| t.user == u).count(), 4);
    }
}
