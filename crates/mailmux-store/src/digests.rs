//! The overview of new mail a language model writes: when to make one, and
//! the last one.

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use sqlx::Row;

use crate::{Result, Tx};

#[derive(Debug, Default, PartialEq)]
pub struct Digest {
    /// The next daily one; None: only when asked.
    pub next_at: Option<DateTime<Utc>>,
    /// One is being made.
    pub making: bool,
    /// Why the last one failed.
    pub error: Option<String>,
    pub made_at: Option<DateTime<Utc>>,
    pub seen: bool,
    pub body_enc: Option<Vec<u8>>,
}

/// One to make now.
#[derive(Debug, PartialEq)]
pub struct Due {
    pub user: UserId,
    pub lang: String,
    pub host: String,
    pub days: i32,
    pub daily: bool,
    /// 1 the first time.
    pub tries: i32,
}

pub async fn get(tx: &mut Tx) -> Result<Digest> {
    let r = sqlx::query("SELECT * FROM digests").fetch_optional(&mut **tx).await?;
    Ok(r.map_or_else(
        || Digest { seen: true, ..Default::default() },
        |r| Digest {
            next_at: r.get("next_at"),
            making: r.get::<Option<DateTime<Utc>>, _>("due_at").is_some(),
            error: r.get("error"),
            made_at: r.get("made_at"),
            seen: r.get("seen"),
            body_enc: r.get("body_enc"),
        },
    ))
}

/// Asks for one now. False when one is being made already.
pub async fn ask(tx: &mut Tx, user: UserId, days: i32, lang: &str, host: &str) -> Result<bool> {
    let n = sqlx::query(
        "INSERT INTO digests (user_id, lang, host, due_at, due_days) VALUES ($1, $2, $3, now(), $4)
         ON CONFLICT (user_id) DO UPDATE SET lang = $2, host = $3, due_at = now(), due_days = $4, due_daily = false, tries = 0, error = NULL
         WHERE digests.due_at IS NULL",
    )
    .bind(user.0)
    .bind(lang)
    .bind(host)
    .bind(days)
    .execute(&mut **tx)
    .await?;
    Ok(n.rows_affected() > 0)
}

pub async fn schedule(tx: &mut Tx, user: UserId, next_at: Option<DateTime<Utc>>, lang: &str, host: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO digests (user_id, next_at, lang, host) VALUES ($1, $2, $3, $4)
         ON CONFLICT (user_id) DO UPDATE SET next_at = $2, lang = $3, host = $4",
    )
    .bind(user.0)
    .bind(next_at)
    .bind(lang)
    .bind(host)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn set_seen(tx: &mut Tx) -> Result<()> {
    sqlx::query("UPDATE digests SET seen = true WHERE NOT seen").execute(&mut **tx).await?;
    Ok(())
}

/// Removes the last one; the schedule stays.
pub async fn clear(tx: &mut Tx) -> Result<()> {
    sqlx::query("UPDATE digests SET body_enc = NULL, made_at = NULL, error = NULL, seen = true").execute(&mut **tx).await?;
    Ok(())
}

/// Takes those due, of all users. Each comes again after `lease_secs`
/// unless `finish` or `fail` says how it went, as after a crash.
pub async fn take_due(tx: &mut Tx, lease_secs: f64) -> Result<Vec<Due>> {
    // The daily time comes round. Days missed are not made up for.
    sqlx::query(
        "UPDATE digests SET
           due_daily = due_daily OR due_at IS NULL,
           due_days = CASE WHEN due_at IS NULL THEN 1 ELSE due_days END,
           tries = CASE WHEN due_at IS NULL THEN 0 ELSE tries END,
           due_at = coalesce(due_at, now()),
           next_at = next_at + (floor(extract(epoch FROM now() - next_at) / 86400) + 1) * interval '1 day'
         WHERE next_at <= now()",
    )
    .execute(&mut **tx)
    .await?;
    let rows = sqlx::query(
        "UPDATE digests SET due_at = now() + make_interval(secs => $1), tries = tries + 1
         WHERE due_at <= now() RETURNING user_id, lang, host, due_days, due_daily, tries",
    )
    .bind(lease_secs)
    .fetch_all(&mut **tx)
    .await?;
    let one = |r: &sqlx::postgres::PgRow| Due {
        user: UserId(r.get("user_id")),
        lang: r.get("lang"),
        host: r.get("host"),
        days: r.get("due_days"),
        daily: r.get("due_daily"),
        tries: r.get("tries"),
    };
    Ok(rows.iter().map(one).collect())
}

pub async fn finish(tx: &mut Tx, user: UserId, body_enc: &[u8], seen: bool) -> Result<()> {
    sqlx::query(
        "UPDATE digests SET body_enc = $2, made_at = now(), seen = $3, due_at = NULL, due_daily = false, error = NULL WHERE user_id = $1",
    )
    .bind(user.0)
    .bind(body_enc)
    .bind(seen)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// With `again_secs`, it is tried again then; else it failed for good.
pub async fn fail(tx: &mut Tx, user: UserId, error: &str, again_secs: Option<f64>) -> Result<()> {
    sqlx::query(
        "UPDATE digests SET due_at = now() + make_interval(secs => $2), due_daily = due_daily AND $2 IS NOT NULL,
           error = CASE WHEN $2 IS NULL THEN $3 END
         WHERE user_id = $1",
    )
    .bind(user.0)
    .bind(again_secs)
    .bind(error)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use chrono::Duration;
    use uuid::Uuid;

    use super::*;
    use crate::testutil;
    use crate::users::{NewUser, Role};

    #[tokio::test]
    #[ignore = "needs MAILMUX_TEST_DATABASE_URL"]
    async fn made_once_when_due_and_every_day() {
        let store = testutil::store().await;
        let email = format!("q{}@example.com", Uuid::new_v4());
        let new = NewUser { id: UserId::new(), email: &email, display_name: "T", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(new).await.unwrap().id;
        // Other tests share the database.
        async fn due(store: &crate::Store, u: UserId, lease: f64) -> Option<Due> {
            let mut tx = store.system_tx().await.unwrap();
            let l = take_due(&mut tx, lease).await.unwrap();
            tx.commit().await.unwrap();
            l.into_iter().find(|d| d.user == u)
        }
        macro_rules! own { ($e:expr) => {{ let mut tx = store.user_tx(u).await.unwrap(); #[allow(clippy::redundant_closure_call)] let r = $e(&mut tx).await.unwrap(); tx.commit().await.unwrap(); r }}; }

        assert_eq!(own!(async |tx: &mut Tx| get(tx).await), Digest { seen: true, ..Default::default() });
        assert!(own!(async |tx: &mut Tx| ask(tx, u, 7, "it", "h").await));
        assert!(!own!(async |tx: &mut Tx| ask(tx, u, 1, "en", "h").await), "one is being made");
        let want = |days, daily, tries| Some(Due { user: u, lang: "it".into(), host: "h".into(), days, daily, tries });
        assert_eq!(due(&store, u, 60.0).await, want(7, false, 1));
        assert_eq!(due(&store, u, 60.0).await, None, "taken");
        own!(async |tx: &mut Tx| finish(tx, u, b"x", false).await);
        let d = own!(async |tx: &mut Tx| get(tx).await);
        assert_eq!((d.making, d.seen, d.body_enc.as_deref()), (false, false, Some(&b"x"[..])));
        own!(async |tx: &mut Tx| set_seen(tx).await);

        // Two days late: once, and then tomorrow at the same time.
        let at = Utc::now() - Duration::hours(50);
        own!(async |tx: &mut Tx| schedule(tx, u, Some(at), "it", "h").await);
        assert_eq!(due(&store, u, 0.0).await, want(1, true, 1));
        let d = own!(async |tx: &mut Tx| get(tx).await);
        assert!((d.next_at.unwrap() - at - Duration::hours(72)).num_seconds().abs() < 1, "{:?}", d.next_at);
        // It crashed: again.
        assert_eq!(due(&store, u, 60.0).await, want(1, true, 2));
        own!(async |tx: &mut Tx| fail(tx, u, "e", Some(0.0)).await);
        assert_eq!(due(&store, u, 60.0).await, want(1, true, 3));
        own!(async |tx: &mut Tx| fail(tx, u, "e", None).await);
        let d = own!(async |tx: &mut Tx| get(tx).await);
        assert_eq!((d.making, d.error.as_deref(), d.body_enc.is_some()), (false, Some("e"), true), "the last one stays");
        own!(async |tx: &mut Tx| schedule(tx, u, None, "", "").await);
        assert_eq!(own!(async |tx: &mut Tx| get(tx).await).next_at, None);
        own!(async |tx: &mut Tx| clear(tx).await);
        assert_eq!(own!(async |tx: &mut Tx| get(tx).await).body_enc, None);
    }
}
