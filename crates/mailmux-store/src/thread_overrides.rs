//! Conversations split or merged by hand. The threading engine works with
//! them; this only keeps them, in order.

use mailmux_core::UserId;

use crate::{Result, Tx};

/// Messages by Message-ID; `together`, or else apart.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ThreadOverride {
    pub together: bool,
    pub message_a: String,
    pub message_b: String,
}

pub async fn list(tx: &mut Tx) -> Result<Vec<ThreadOverride>> {
    Ok(sqlx::query_as("SELECT kind = 'together' AS together, message_a, message_b FROM thread_overrides ORDER BY position")
        .fetch_all(&mut **tx)
        .await?)
}

/// Replace them all: there are few.
pub async fn replace(tx: &mut Tx, user: UserId, all: &[ThreadOverride]) -> Result<()> {
    sqlx::query("DELETE FROM thread_overrides WHERE user_id = $1").bind(user.0).execute(&mut **tx).await?;
    let kinds: Vec<&str> = all.iter().map(|o| if o.together { "together" } else { "apart" }).collect();
    let a: Vec<&str> = all.iter().map(|o| o.message_a.as_str()).collect();
    let b: Vec<&str> = all.iter().map(|o| o.message_b.as_str()).collect();
    sqlx::query(
        "INSERT INTO thread_overrides (user_id, kind, message_a, message_b, position)
         SELECT $1, k, a, b, n FROM unnest($2::text[], $3::text[], $4::text[]) WITH ORDINALITY AS t(k, a, b, n)
         ON CONFLICT DO NOTHING",
    )
    .bind(user.0)
    .bind(&kinds)
    .bind(&a)
    .bind(&b)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::{NewUser, Role};
    use crate::{messages, testutil};
    use mailmux_core::ThreadId;
    use uuid::Uuid;

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn kept_in_order_per_user_and_a_merge_hides_nothing() {
        let store = testutil::store().await;
        let mut users = Vec::new();
        for _ in 0..2 {
            let email = format!("o{}@example.com", Uuid::new_v4());
            users.push(
                store
                    .create_user(NewUser { id: UserId::new(), email: &email, display_name: "O", password_hash: None, role: Role::User, wrapped_dek: b"k" })
                    .await
                    .unwrap()
                    .id,
            );
        }
        let o = |together, a: &str, b: &str| ThreadOverride { together, message_a: a.into(), message_b: b.into() };
        let mine = vec![o(true, "z@x", "a@x"), o(false, "b@x", "\u{1}synthetic:1")];
        let mut tx = store.user_tx(users[0]).await.unwrap();
        replace(&mut tx, users[0], &mine).await.unwrap();
        tx.commit().await.unwrap();
        let mut tx = store.user_tx(users[1]).await.unwrap();
        assert!(list(&mut tx).await.unwrap().is_empty());
        replace(&mut tx, users[1], &mine[..1]).await.unwrap();
        tx.commit().await.unwrap();

        let mut tx = store.user_tx(users[0]).await.unwrap();
        assert_eq!(list(&mut tx).await.unwrap(), mine);
        replace(&mut tx, users[0], &mine[1..]).await.unwrap();
        assert_eq!(list(&mut tx).await.unwrap(), mine[1..]);

        let (a, b) = (ThreadId::new(), ThreadId::new());
        for t in [a, b] {
            sqlx::query("INSERT INTO threads (id, user_id, snoozed_until) VALUES ($1, $2, now() + interval '1 day')")
                .bind(t.0)
                .bind(users[0].0)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        messages::mute_threads(&mut tx, users[0], &[a.0], true).await.unwrap();
        assert_eq!(messages::all_muted_snoozed(&mut tx, &[a.0]).await.unwrap(), (true, false));
        assert_eq!(messages::all_muted_snoozed(&mut tx, &[b.0]).await.unwrap(), (false, true));
        assert_eq!(messages::all_muted_snoozed(&mut tx, &[a.0, b.0]).await.unwrap(), (false, false));
        assert_eq!(messages::all_muted_snoozed(&mut tx, &[]).await.unwrap(), (false, false));
        messages::merge_threads(&mut tx, users[0], a, b).await.unwrap();
        messages::settle_merged(&mut tx, b, false, false).await.unwrap();
        assert!(!messages::thread_muted(&mut tx, b).await.unwrap());
        assert_eq!(messages::all_muted_snoozed(&mut tx, &[b.0]).await.unwrap(), (false, false));
        tx.rollback().await.unwrap();
    }
}
