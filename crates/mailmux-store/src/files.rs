//! The files attached to the user's mail, as one list.

use chrono::{DateTime, Utc};
use mailmux_core::{MessageId, UserId};
use serde::Serialize;
use sqlx::FromRow;
use uuid::Uuid;

use crate::{Result, Tx};

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct File {
    pub message_id: Uuid,
    pub thread_id: Option<Uuid>,
    pub account_id: Uuid,
    pub subject: String,
    pub from: String,
    pub date: Option<DateTime<Utc>>,
    /// Place in the message, from 1; part of the cursor.
    pub n: i64,
    pub part_index: i32,
    pub filename: Option<String>,
    pub content_type: String,
    pub size: i64,
    pub kind: String,
}

/// The last file already listed.
#[derive(Debug, Clone, Copy)]
pub struct After {
    pub date: DateTime<Utc>,
    pub message_id: Uuid,
    pub n: i64,
}

/// Placeholders that [`list`] uses itself; those of its filter follow.
pub const FIRST_PLACEHOLDER: usize = 6;

type Query<'q> = sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>;

/// Files of the messages `m` that `where_sql` picks, the newest first.
/// Drafts are not mail yet.
pub async fn list(
    tx: &mut Tx,
    where_sql: &str,
    bind: impl for<'q> FnOnce(Query<'q>) -> Query<'q>,
    kind: Option<&str>,
    after: Option<After>,
    limit: i64,
) -> Result<Vec<File>> {
    let sql = format!(
        "SELECT m.id AS message_id, m.thread_id, m.account_id, m.subject,
                coalesce(nullif(m.from_name, ''), m.from_addr) AS \"from\", m.date, f.n,
                (f.v->>'part')::int AS part_index, f.v->>'name' AS filename, f.v->>'type' AS content_type,
                (f.v->>'size')::bigint AS size, f.v->>'kind' AS kind
         FROM messages m CROSS JOIN LATERAL jsonb_array_elements(m.files) WITH ORDINALITY f(v, n)
         WHERE m.has_attachments AND NOT m.is_draft AND m.date IS NOT NULL
           AND ($1::text IS NULL OR f.v->>'kind' = $1)
           AND ($3::timestamptz IS NULL OR (m.date, m.id) <= ($3, $4) AND (m.date, m.id, -f.n) < ($3, $4, -$5::bigint))
           AND ({where_sql})
         ORDER BY m.date DESC, m.id DESC, f.n LIMIT $2"
    );
    let q = sqlx::query(&sql)
        .bind(kind)
        .bind(limit)
        .bind(after.map(|a| a.date))
        .bind(after.map(|a| a.message_id))
        .bind(after.map(|a| a.n));
    let rows = bind(q).fetch_all(&mut **tx).await?;
    Ok(rows.iter().map(File::from_row).collect::<sqlx::Result<_>>()?)
}

/// Messages whose files are not known yet, newest first, across users
/// (system transaction): `(user, message, blob hash)`.
pub async fn unknown(tx: &mut Tx, limit: i64) -> Result<Vec<(UserId, MessageId, String)>> {
    let rows: Vec<(Uuid, Uuid, String)> =
        sqlx::query_as("SELECT user_id, id, blob_hash FROM messages WHERE files IS NULL AND has_attachments ORDER BY created_at DESC LIMIT $1")
            .bind(limit)
            .fetch_all(&mut **tx)
            .await?;
    Ok(rows.into_iter().map(|(u, m, h)| (UserId(u), MessageId(m), h)).collect())
}

/// `names` of all that is attached, with whether any of it is a file of its
/// own: a later version may find more in a message than the one that stored it.
pub async fn set(tx: &mut Tx, id: MessageId, files: &serde_json::Value, names: Option<(&[String], bool)>) -> Result<()> {
    sqlx::query("UPDATE messages SET files = $2, attachment_names = coalesce($3, attachment_names), has_attachments = coalesce($4, has_attachments) WHERE id = $1")
        .bind(id.0)
        .bind(files)
        .bind(names.map(|n| n.0))
        .bind(names.map(|n| n.1))
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{ingest, NewMessage};
    use crate::users::{NewUser, Role};
    use mailmux_core::ProviderKind;
    use serde_json::json;

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn lists_page_by_page() {
        let store = crate::testutil::store().await;
        let n = Uuid::new_v4().simple().to_string();
        let email = format!("fi{n}@example.com");
        let new = NewUser { id: UserId::new(), email: &email, display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(new).await.unwrap().id;
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = crate::accounts::create_account(&mut tx, u, ProviderKind::Imap, &email, "", b"c").await.unwrap().id;
        let file = |name: &str, kind: &str| json!({"part": 2, "name": name, "type": "x/y", "size": 7, "kind": kind});
        let mail = [
            // The first two at the same moment.
            (5, Some(json!([file("a", "pdf"), file("b", "image"), file("c", "pdf")]))),
            (5, Some(json!([file("d", "pdf")]))),
            (9, Some(json!([file("e", "image")]))),
            (3, None),
        ];
        let mut ids = vec![];
        for (i, (day, files)) in mail.into_iter().enumerate() {
            let m = NewMessage {
                blob_hash: format!("{n}{i}"),
                message_id_hdr: Some(format!("{n}{i}")),
                from_addr: "p@x.example".into(),
                date: format!("2026-01-0{day}T10:00:00Z").parse().ok(),
                has_attachments: true,
                files,
                ..Default::default()
            };
            ids.push(ingest(&mut tx, u, acc, &format!("r{i}"), &[], &Default::default(), &m).await.unwrap().message_id);
        }
        let mut names = vec![];
        let mut after = None;
        loop {
            let page = list(&mut tx, "m.from_addr = $6", |q| q.bind("p@x.example"), None, after, 2).await.unwrap();
            let Some(l) = page.last() else { break };
            after = Some(After { date: l.date.unwrap(), message_id: l.message_id, n: l.n });
            names.extend(page.into_iter().map(|f| f.filename.unwrap()));
        }
        // Of two at once, the later id comes first.
        assert_eq!(names.concat(), "edabc");
        let pdf = list(&mut tx, "TRUE", |q| q, Some("pdf"), None, 9).await.unwrap();
        assert_eq!(pdf.iter().map(|f| f.filename.clone().unwrap()).collect::<String>(), "dac");
        assert_eq!((pdf[0].size, pdf[0].part_index), (7, 2));

        // The one that is not known yet.
        set(&mut tx, ids[3], &json!([file("z", "other")]), None).await.unwrap();
        assert_eq!(list(&mut tx, "TRUE", |q| q, None, None, 9).await.unwrap().len(), 6);
        set(&mut tx, ids[3], &json!([file("z", "other")]), Some((&["z".into()], true))).await.unwrap();
        assert_eq!(crate::messages::get_message(&mut tx, ids[3]).await.unwrap().attachment_names, ["z"]);
        tx.commit().await.unwrap();
        let mut sys = store.system_tx().await.unwrap();
        assert!(!unknown(&mut sys, 100_000).await.unwrap().iter().any(|(user, ..)| *user == u));
    }
}
