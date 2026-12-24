//! Search by meaning: one vector per message, made by a language model.

use mailmux_core::{MessageId, ThreadId, UserId};
use sqlx::postgres::PgArguments;
use sqlx::query::Query;
use sqlx::Postgres;
use uuid::Uuid;

use crate::{Result, Tx};

/// Longer ones are cut: a row must fit a database page.
pub const MAX_DIMS: usize = 1024;

/// A message still to be read, with where its text is.
#[derive(Debug)]
pub struct Todo {
    pub user: UserId,
    pub id: MessageId,
    pub blob_hash: String,
    pub subject: String,
    pub from: String,
}

fn open(outside: bool) -> &'static str {
    if outside { crate::ai_private::OPEN } else { "true" }
}

/// Rules put labels on new mail a moment after it is stored. Where a label
/// keeps mail back, wait for them.
const SETTLED: &str = "(m.created_at < now() - interval '10 minutes'
    OR NOT EXISTS (SELECT 1 FROM ai_private s WHERE s.user_id = m.user_id AND s.label_ids <> '{}'))";

/// Messages without a vector of `model`, newest first, across users (system
/// transaction). For a model `outside` this server, none that are kept from it.
pub async fn todo(tx: &mut Tx, model: &str, limit: i64, outside: bool) -> Result<Vec<Todo>> {
    let rows: Vec<(Uuid, Uuid, String, String, String)> = sqlx::query_as(&format!(
        "SELECT m.user_id, m.id, m.blob_hash, m.subject, coalesce(nullif(m.from_name, ''), m.from_addr)
         FROM messages m LEFT JOIN message_vectors v ON v.message_id = m.id AND v.model = $1
         WHERE v.message_id IS NULL AND NOT m.is_draft AND {} AND {}
         ORDER BY m.date DESC NULLS LAST LIMIT $2",
        open(outside),
        if outside { SETTLED } else { "true" }
    ))
    .bind(model)
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    let todo = |(u, m, blob_hash, subject, from)| Todo { user: UserId(u), id: MessageId(m), blob_hash, subject, from };
    Ok(rows.into_iter().map(todo).collect())
}

/// How many of the user's messages have no vector of `model` yet.
pub async fn pending(tx: &mut Tx, model: &str, outside: bool) -> Result<i64> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT count(*) FROM messages m LEFT JOIN message_vectors v ON v.message_id = m.id AND v.model = $1
         WHERE v.message_id IS NULL AND NOT m.is_draft AND {}",
        open(outside)
    ))
    .bind(model)
    .fetch_one(&mut **tx)
    .await?)
}

fn text(v: &[f32]) -> String {
    let n: Vec<String> = v.iter().map(f32::to_string).collect();
    format!("[{}]", n.join(","))
}

/// `vec` as [`unit`] made it; None: nothing to find in this message.
pub async fn put(tx: &mut Tx, id: MessageId, model: &str, vec: Option<&[f32]>) -> Result<()> {
    // The message may be gone by now.
    sqlx::query(
        "INSERT INTO message_vectors (message_id, user_id, model, vec)
         SELECT id, user_id, $2, $3::text::vector FROM messages WHERE id = $1
         ON CONFLICT (message_id) DO UPDATE SET model = excluded.model, vec = excluded.vec",
    )
    .bind(id.0)
    .bind(model)
    .bind(vec.map(text))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Cut to [`MAX_DIMS`] and to length 1; None if it points nowhere.
pub fn unit(mut v: Vec<f32>) -> Option<Vec<f32>> {
    v.truncate(MAX_DIMS);
    let len = v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt() as f32;
    if !len.is_normal() {
        return None;
    }
    v.iter_mut().for_each(|x| *x /= len);
    Some(v)
}

/// The conversations closest to `to` among messages matching `where_sql`,
/// best first, each with its closest message and how close (1: the same). The filter's placeholders start
/// at `$1`; `next` is the first one it does not use.
pub async fn nearest(
    tx: &mut Tx,
    where_sql: &str,
    bind: impl FnOnce(Query<'_, Postgres, PgArguments>) -> Query<'_, Postgres, PgArguments>,
    next: usize,
    model: &str,
    to: &[f32],
    limit: i64,
) -> Result<Vec<(ThreadId, MessageId, f64)>> {
    let (vec, m, dims, lim) = (next, next + 1, next + 2, next + 3);
    // The CASE keeps vectors of another size (a model replaced under the
    // same name) from failing the whole search.
    let sql = format!(
        "SELECT thread_id, max(score) AS score, (array_agg(id ORDER BY score DESC, id))[1] AS id FROM (
             SELECT m.id, m.thread_id, CASE WHEN vector_dims(v.vec) = ${dims} THEN -(v.vec <#> ${vec}::text::vector) END AS score
             FROM message_vectors v JOIN messages m ON m.id = v.message_id
             WHERE v.model = ${m} AND v.vec IS NOT NULL AND m.thread_id IS NOT NULL AND ({where_sql})) s
         WHERE score IS NOT NULL GROUP BY thread_id ORDER BY 2 DESC, 1 LIMIT ${lim}"
    );
    let rows = bind(sqlx::query(&sql)).bind(text(to)).bind(model).bind(to.len() as i32).bind(limit).fetch_all(&mut **tx).await?;
    use sqlx::Row;
    Ok(rows.iter().map(|r| (ThreadId(r.get("thread_id")), MessageId(r.get("id")), r.get("score"))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{assign_thread, ingest, NewMessage};
    use crate::users::{NewUser, Role};
    use crate::{accounts, testutil, Store};
    use mailmux_core::{Flags, MailboxRole, ProviderKind, RemoteMailbox};

    async fn user(store: &Store, texts: &[&str]) -> (UserId, Vec<MessageId>) {
        let email = format!("v{}@example.com", Uuid::new_v4());
        let new = NewUser { id: UserId::new(), email: &email, display_name: "V", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(new).await.unwrap().id;
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = accounts::create_account(&mut tx, u, ProviderKind::Imap, "v@x.example", "", b"c").await.unwrap();
        let mb = RemoteMailbox { remote_id: "INBOX".into(), name: "INBOX".into(), role: MailboxRole::Inbox, delimiter: None, selectable: true };
        accounts::sync_mailboxes(&mut tx, u, acc.id, &[mb]).await.unwrap();
        let mut ids = vec![];
        for (i, t) in texts.iter().enumerate() {
            let m = NewMessage {
                blob_hash: format!("v{i}"),
                message_id_hdr: Some(format!("<v{i}@x>")),
                subject: t.to_string(),
                from_addr: "a@b.example".into(),
                date: Some(chrono::Utc::now()),
                ..Default::default()
            };
            let id = ingest(&mut tx, u, acc.id, &i.to_string(), &["INBOX".into()], &Flags::default(), &m).await.unwrap().message_id;
            assign_thread(&mut tx, u, id, ThreadId(id.0)).await.unwrap();
            ids.push(id);
        }
        tx.commit().await.unwrap();
        (u, ids)
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn finds_the_closest_of_the_users_own() {
        let store = testutil::store().await;
        let (a, ids) = user(&store, &["bill", "flight", "nothing", "old size"]).await;
        let (b, theirs) = user(&store, &["theirs"]).await;
        // Its own name: other tests' messages have no vector of it either.
        let model = format!("m{}", Uuid::new_v4());
        let mut tx = store.user_tx(a).await.unwrap();
        assert_eq!(pending(&mut tx, &model, false).await.unwrap(), 4);
        for (id, v) in ids.iter().zip([Some(vec![3.0, 4.0]), Some(vec![0.0, 2.0]), None, Some(vec![1.0, 0.0, 0.0])]) {
            put(&mut tx, *id, &model, v.and_then(unit).as_deref()).await.unwrap();
        }
        assert_eq!(pending(&mut tx, &model, false).await.unwrap(), 0);
        tx.commit().await.unwrap();
        let mut tx = store.user_tx(b).await.unwrap();
        put(&mut tx, theirs[0], &model, Some(&[1.0, 0.0])).await.unwrap();
        // Not one's own: no effect.
        put(&mut tx, ids[2], &model, Some(&[1.0, 0.0])).await.unwrap();
        tx.commit().await.unwrap();

        let mut tx = store.user_tx(a).await.unwrap();
        let found = nearest(&mut tx, "m.subject <> $1", |q| q.bind("x"), 2, &model, &[1.0, 0.0], 10).await.unwrap();
        let scores: Vec<f64> = found.iter().map(|f| (f.2 * 100.0).round()).collect();
        assert_eq!(scores, [60.0, 0.0]);
        let found = nearest(&mut tx, "m.subject <> $1", |q| q.bind("bill"), 2, &model, &[1.0, 0.0], 10).await.unwrap();
        assert_eq!(found.len(), 1);
        assert!(nearest(&mut tx, "true", |q| q, 1, "other", &[1.0, 0.0], 10).await.unwrap().is_empty());
        tx.commit().await.unwrap();

        let mut tx = store.system_tx().await.unwrap();
        let todo = todo(&mut tx, &model, 10_000, false).await.unwrap();
        assert!(!todo.iter().any(|t| ids.contains(&t.id)));
    }

    #[test]
    fn unit_vectors() {
        assert_eq!(unit(vec![3.0, 4.0]).unwrap(), [0.6, 0.8]);
        assert_eq!(unit(vec![1.0; 4000]).unwrap().len(), MAX_DIMS);
        assert!(unit(vec![0.0; 3]).is_none() && unit(vec![f32::NAN]).is_none() && unit(vec![]).is_none());
    }
}
