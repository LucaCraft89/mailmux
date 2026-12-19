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
}
