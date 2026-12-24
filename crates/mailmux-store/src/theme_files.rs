//! Pictures and fonts of the users' own themes. The store only sees
//! encrypted data.

use mailmux_core::UserId;

use crate::{Result, Tx};

/// Files of a kind kept per user: devices can have different themes, and a
/// change can be taken back.
pub const KEEP: i64 = 4;

/// Adds a file, or makes it the newest, and drops the oldest ones.
pub async fn put(tx: &mut Tx, user: UserId, kind: &str, hash: &str, data_enc: &[u8]) -> Result<()> {
    sqlx::query(
        "INSERT INTO theme_files (user_id, kind, hash, data_enc) VALUES ($1, $2, $3, $4)
         ON CONFLICT (user_id, kind, hash) DO UPDATE SET data_enc = EXCLUDED.data_enc, created_at = clock_timestamp()",
    )
    .bind(user.0)
    .bind(kind)
    .bind(hash)
    .bind(data_enc)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "DELETE FROM theme_files WHERE user_id = $1 AND kind = $2 AND hash NOT IN
           (SELECT hash FROM theme_files WHERE user_id = $1 AND kind = $2 ORDER BY hash = $3 DESC, created_at DESC LIMIT $4)",
    )
    .bind(user.0)
    .bind(kind)
    .bind(hash)
    .bind(KEEP)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn get(tx: &mut Tx, kind: &str, hash: &str) -> Result<Option<Vec<u8>>> {
    Ok(sqlx::query_scalar("SELECT data_enc FROM theme_files WHERE kind = $1 AND hash = $2").bind(kind).bind(hash).fetch_optional(&mut **tx).await?)
}

pub async fn delete(tx: &mut Tx, kind: &str, hash: &str) -> Result<bool> {
    Ok(sqlx::query("DELETE FROM theme_files WHERE kind = $1 AND hash = $2").bind(kind).bind(hash).execute(&mut **tx).await?.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;
    use crate::users::{NewUser, Role};

    #[tokio::test]
    #[ignore = "needs MAILMUX_TEST_DATABASE_URL"]
    async fn keeps_the_newest_of_each_kind_per_user() {
        let store = testutil::store().await;
        let mut users = vec![];
        for _ in 0..2 {
            let email = format!("t{}@example.com", uuid::Uuid::new_v4());
            let new = NewUser { id: UserId::new(), email: &email, display_name: "T", password_hash: None, role: Role::User, wrapped_dek: b"k" };
            users.push(store.create_user(new).await.unwrap().id);
        }
        let u = users[0];
        for i in 0..6 {
            let mut tx = store.user_tx(u).await.unwrap();
            put(&mut tx, u, "background", &format!("h{i}"), &[i]).await.unwrap();
            put(&mut tx, u, "font", "f", &[i]).await.unwrap();
            tx.commit().await.unwrap();
        }
        let mut tx = store.user_tx(u).await.unwrap();
        assert_eq!(get(&mut tx, "background", "h1").await.unwrap(), None);
        assert_eq!(get(&mut tx, "background", "h2").await.unwrap(), Some(vec![2]));
        assert_eq!(get(&mut tx, "font", "f").await.unwrap(), Some(vec![5]));
        assert_eq!(get(&mut tx, "font", "h2").await.unwrap(), None);
        tx.commit().await.unwrap();
        let mut tx = store.user_tx(users[1]).await.unwrap();
        assert_eq!(get(&mut tx, "font", "f").await.unwrap(), None);
        assert!(!delete(&mut tx, "font", "f").await.unwrap());
        tx.commit().await.unwrap();
    }
}
