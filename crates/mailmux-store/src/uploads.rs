//! Composer uploads: attachments and inline images (`uploads`).

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::Serialize;
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, Tx};

#[derive(Debug, Clone, Serialize)]
pub struct UploadRow {
    pub id: Uuid,
    #[serde(skip)]
    pub blob_hash: String,
    pub filename: String,
    pub content_type: String,
    pub size: i64,
    pub created_at: DateTime<Utc>,
}

fn row(r: &sqlx::postgres::PgRow) -> UploadRow {
    UploadRow {
        id: r.get("id"),
        blob_hash: r.get("blob_hash"),
        filename: r.get("filename"),
        content_type: r.get("content_type"),
        size: r.get("size"),
        created_at: r.get("created_at"),
    }
}

pub async fn insert(tx: &mut Tx, user: UserId, blob_hash: &str, filename: &str, content_type: &str, size: i64) -> Result<UploadRow> {
    let r = sqlx::query(
        "INSERT INTO uploads (id, user_id, blob_hash, filename, content_type, size) \
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING *",
    )
    .bind(Uuid::now_v7())
    .bind(user.0)
    .bind(blob_hash)
    .bind(filename)
    .bind(content_type)
    .bind(size)
    .fetch_one(&mut **tx)
    .await?;
    Ok(row(&r))
}

pub async fn get(tx: &mut Tx, id: Uuid) -> Result<Option<UploadRow>> {
    let r = sqlx::query("SELECT * FROM uploads WHERE id = $1").bind(id).fetch_optional(&mut **tx).await?;
    Ok(r.as_ref().map(row))
}

/// The user's uploads among `ids`, in no particular order (others are absent).
pub async fn get_many(tx: &mut Tx, ids: &[Uuid]) -> Result<Vec<UploadRow>> {
    let rows = sqlx::query("SELECT * FROM uploads WHERE id = ANY($1)").bind(ids).fetch_all(&mut **tx).await?;
    Ok(rows.iter().map(row).collect())
}

/// Has the next cleanup take the uploads among `ids` that nothing refers to.
pub async fn expire(tx: &mut Tx, ids: &[Uuid]) -> Result<()> {
    sqlx::query("UPDATE uploads SET created_at = 'epoch' WHERE id = ANY($1)").bind(ids).execute(&mut **tx).await?;
    Ok(())
}

/// Advisory lock key that keeps blob writes and the upload cleanup apart.
/// Files are content-addressed per user, so a write of bytes that already
/// exist reuses the file the cleanup may be about to delete.
const BLOB_GC_LOCK: i64 = 0x6d61_696c_6d75_7801;

/// Takes the shared side of the blob lock for the rest of `tx`. Writers
/// (uploads, sync) call this before putting a blob and keep `tx` open until
/// the row that refers to it is committed.
pub async fn lock_blob_write(tx: &mut Tx) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared($1)").bind(BLOB_GC_LOCK).execute(&mut **tx).await?;
    Ok(())
}

/// Tries to take the exclusive side of the blob lock for the rest of `tx`,
/// without waiting: false while any writer holds it. The cleanup holds it
/// from choosing the files until they are deleted.
pub async fn try_lock_blob_gc(tx: &mut Tx) -> Result<bool> {
    let r = sqlx::query("SELECT pg_try_advisory_xact_lock($1) AS ok").bind(BLOB_GC_LOCK).fetch_one(&mut **tx).await?;
    Ok(r.get("ok"))
}

/// Deletes uploads created before `older_than` that no draft or queued
/// message refers to. Returns the files (user, blob hash) that no other
/// upload or stored message uses, for the caller to delete from the blob
/// store after committing. Runs in a system transaction, while the caller
/// holds [`try_lock_blob_gc`] in another one.
pub async fn collect_garbage(tx: &mut Tx, older_than: DateTime<Utc>) -> Result<Vec<(UserId, String)>> {
    let rows = sqlx::query(
        "WITH gone AS (
             DELETE FROM uploads u
             WHERE u.created_at < $1
               AND NOT EXISTS (SELECT 1 FROM drafts d WHERE u.id = ANY(d.upload_ids))
               AND NOT EXISTS (SELECT 1 FROM outbox o WHERE u.id = ANY(o.upload_ids))
             RETURNING u.id, u.user_id, u.blob_hash)
         SELECT DISTINCT g.user_id, g.blob_hash FROM gone g
         WHERE NOT EXISTS (SELECT 1 FROM uploads k
                           WHERE k.user_id = g.user_id AND k.blob_hash = g.blob_hash
                             AND k.id NOT IN (SELECT id FROM gone))
           AND NOT EXISTS (SELECT 1 FROM blobs b WHERE b.user_id = g.user_id AND b.hash = g.blob_hash)",
    )
    .bind(older_than)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.iter().map(|r| (UserId(r.get("user_id")), r.get("blob_hash"))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::{NewUser, Role};

    async fn user(store: &crate::Store) -> UserId {
        let email = format!("up{}@example.com", Uuid::new_v4());
        store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "U", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap()
            .id
    }

    #[tokio::test]
    #[ignore = "needs Postgres"]
    async fn uploads_are_per_user() {
        let store = crate::testutil::store().await;
        let a = user(&store).await;
        let b = user(&store).await;
        let mut tx = store.user_tx(a).await.unwrap();
        let up = insert(&mut tx, a, "ab12cd34", "cat.png", "image/png", 3).await.unwrap();
        assert_eq!(get(&mut tx, up.id).await.unwrap().unwrap().filename, "cat.png");
        assert_eq!(get_many(&mut tx, &[up.id, Uuid::now_v7()]).await.unwrap().len(), 1);
        tx.commit().await.unwrap();
        let mut tx = store.user_tx(b).await.unwrap();
        assert!(get(&mut tx, up.id).await.unwrap().is_none());
    }

    #[tokio::test]
    #[ignore = "needs Postgres"]
    async fn garbage_is_unreferenced_old_uploads() {
        let store = crate::testutil::store().await;
        let u = user(&store).await;
        let mut tx = store.user_tx(u).await.unwrap();
        let in_draft = insert(&mut tx, u, "h-draft", "a", "x/y", 1).await.unwrap();
        let lone = insert(&mut tx, u, "h-lone", "b", "x/y", 1).await.unwrap();
        // Two uploads of the same file: the file stays while one is used.
        let twin_old = insert(&mut tx, u, "h-twin", "c", "x/y", 1).await.unwrap();
        let twin_new = insert(&mut tx, u, "h-twin", "c", "x/y", 1).await.unwrap();
        crate::drafts::create(&mut tx, u, Uuid::now_v7(), None, b"enc", &[in_draft.id], false).await.unwrap();
        let ids = [in_draft.id, lone.id, twin_old.id];
        sqlx::query("UPDATE uploads SET created_at = now() - interval '30 days' WHERE id = ANY($1)").bind(&ids[..]).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();

        let mut tx = store.system_tx().await.unwrap();
        let files = collect_garbage(&mut tx, Utc::now() - chrono::Duration::days(7)).await.unwrap();
        let mine: Vec<_> = files.iter().filter(|(owner, _)| *owner == u).map(|(_, h)| h.as_str()).collect();
        assert_eq!(mine, ["h-lone"]);
        tx.commit().await.unwrap();

        let mut tx = store.user_tx(u).await.unwrap();
        assert!(get(&mut tx, in_draft.id).await.unwrap().is_some());
        assert!(get(&mut tx, lone.id).await.unwrap().is_none());
        assert!(get(&mut tx, twin_old.id).await.unwrap().is_none());
        assert!(get(&mut tx, twin_new.id).await.unwrap().is_some());
    }

    #[tokio::test]
    #[ignore = "needs Postgres"]
    async fn blob_lock_excludes_gc_while_a_write_is_open() {
        let store = crate::testutil::store().await;
        let u = user(&store).await;
        let mut writer = store.user_tx(u).await.unwrap();
        lock_blob_write(&mut writer).await.unwrap();
        // A second writer is not blocked.
        let mut writer2 = store.user_tx(u).await.unwrap();
        lock_blob_write(&mut writer2).await.unwrap();
        writer2.commit().await.unwrap();

        let mut gc = store.tx().await.unwrap();
        assert!(!try_lock_blob_gc(&mut gc).await.unwrap());
        gc.rollback().await.unwrap();
        writer.commit().await.unwrap();

        let mut gc = store.tx().await.unwrap();
        assert!(try_lock_blob_gc(&mut gc).await.unwrap());
        // While the cleanup holds it, a writer waits.
        let waiting = tokio::spawn({
            let store = store.clone();
            async move {
                let mut w = store.user_tx(u).await.unwrap();
                lock_blob_write(&mut w).await.unwrap();
                w.commit().await.unwrap();
            }
        });
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert!(!waiting.is_finished());
        gc.rollback().await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), waiting).await.unwrap().unwrap();
    }
}
