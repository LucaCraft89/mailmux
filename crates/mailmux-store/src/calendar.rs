//! The calendar that events from mail are added to.

use mailmux_core::{MessageId, UserId};
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, Tx};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Calendar {
    pub url: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Target {
    /// `caldav`, `google` or `microsoft`.
    pub kind: String,
    pub url: String,
    pub username: String,
    #[serde(skip)]
    /// Google, Microsoft: the refresh token.
    pub password_enc: Vec<u8>,
    pub calendars: Vec<Calendar>,
    /// The chosen one's `url` (Microsoft: its id).
    pub calendar: String,
    /// Events in new mail are added without being asked.
    pub auto: bool,
    /// Why that last failed: an API error code.
    pub error: Option<String>,
}

pub async fn get(tx: &mut Tx, user: UserId) -> Result<Option<Target>> {
    let r = sqlx::query("SELECT * FROM calendar_targets WHERE user_id = $1").bind(user.0).fetch_optional(&mut **tx).await?;
    Ok(r.map(|r| Target {
        kind: r.get("kind"),
        url: r.get("url"),
        username: r.get("username"),
        password_enc: r.get("password_enc"),
        calendars: r.get::<Json<Vec<Calendar>>, _>("calendars").0,
        calendar: r.get("calendar"),
        auto: r.get("auto"),
        error: r.get("error"),
    }))
}

/// Saves the target. What waits for it is tried again.
pub async fn put(tx: &mut Tx, user: UserId, t: &Target) -> Result<()> {
    sqlx::query(
        "INSERT INTO calendar_targets (user_id, url, username, password_enc, calendars, calendar, kind, auto, error)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (user_id) DO UPDATE SET url = excluded.url, username = excluded.username,
             password_enc = excluded.password_enc, calendars = excluded.calendars, calendar = excluded.calendar,
             kind = excluded.kind, auto = excluded.auto, error = excluded.error",
    )
    .bind(user.0)
    .bind(&t.url)
    .bind(&t.username)
    .bind(&t.password_enc)
    .bind(Json(&t.calendars))
    .bind(&t.calendar)
    .bind(&t.kind)
    .bind(t.auto)
    .bind(&t.error)
    .execute(&mut **tx)
    .await?;
    sqlx::query("UPDATE calendar_queue SET next_at = least(next_at, now()) WHERE user_id = $1").bind(user.0).execute(&mut **tx).await?;
    Ok(())
}

/// Keeps a newer refresh token for the same sign-in as `t`.
pub async fn set_secret(tx: &mut Tx, user: UserId, t: &Target, enc: &[u8]) -> Result<()> {
    sqlx::query("UPDATE calendar_targets SET password_enc = $4 WHERE user_id = $1 AND kind = $2 AND username = $3")
        .bind(user.0)
        .bind(&t.kind)
        .bind(&t.username)
        .bind(enc)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub async fn set_error(tx: &mut Tx, user: UserId, error: Option<&str>) -> Result<()> {
    sqlx::query("UPDATE calendar_targets SET error = $2 WHERE user_id = $1 AND error IS DISTINCT FROM $2")
        .bind(user.0)
        .bind(error)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Has the events of a new message added, when the user wants that. Not at
/// once: rules may still move it.
pub async fn enqueue(tx: &mut Tx, user: UserId, id: MessageId) -> Result<()> {
    sqlx::query(
        "INSERT INTO calendar_queue (message_id, user_id, next_at)
         SELECT $2, user_id, now() + interval '10 seconds' FROM calendar_targets WHERE user_id = $1 AND auto
         ON CONFLICT DO NOTHING",
    )
    .bind(user.0)
    .bind(id.0)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Messages to deal with now, oldest first (system transaction). Each
/// comes back later unless [`dequeue`]d; after a week it is given up.
pub async fn due(tx: &mut Tx, limit: i64) -> Result<Vec<(UserId, MessageId)>> {
    sqlx::query("DELETE FROM calendar_queue WHERE created_at < now() - interval '7 days'").execute(&mut **tx).await?;
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "WITH d AS (SELECT message_id FROM calendar_queue WHERE next_at <= now() ORDER BY created_at LIMIT $1 FOR UPDATE SKIP LOCKED),
              u AS (UPDATE calendar_queue q SET tries = tries + 1, next_at = now() + interval '1 minute' * least(power(3, least(tries, 6)), 360)
                    FROM d WHERE q.message_id = d.message_id RETURNING q.user_id, q.message_id, q.created_at)
         SELECT user_id, message_id FROM u ORDER BY created_at",
    )
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.into_iter().map(|(u, m)| (UserId(u), MessageId(m))).collect())
}

/// The user answered an invitation that was added on its own: the calendar
/// follows.
pub async fn answered(tx: &mut Tx, id: MessageId) -> Result<()> {
    sqlx::query(
        "INSERT INTO calendar_queue (message_id, user_id, next_at)
         SELECT m.id, m.user_id, now() FROM messages m JOIN calendar_targets t ON t.user_id = m.user_id AND t.auto
         WHERE m.id = $1 AND m.auto_calendar IS NOT NULL
         ON CONFLICT (message_id) DO UPDATE SET next_at = now(), created_at = now(), tries = 0",
    )
    .bind(id.0)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The message is dealt with; `calendar` is where its events went, if any.
pub async fn dequeue(tx: &mut Tx, id: MessageId, calendar: Option<&str>) -> Result<()> {
    sqlx::query("DELETE FROM calendar_queue WHERE message_id = $1").bind(id.0).execute(&mut **tx).await?;
    if let Some(name) = calendar {
        sqlx::query("UPDATE messages SET auto_calendar = $2 WHERE id = $1").bind(id.0).bind(name).execute(&mut **tx).await?;
    }
    Ok(())
}

/// The calendar the message's events went to on their own.
pub async fn auto_calendar(tx: &mut Tx, id: MessageId) -> Result<Option<String>> {
    Ok(sqlx::query_scalar("SELECT auto_calendar FROM messages WHERE id = $1").bind(id.0).fetch_optional(&mut **tx).await?.flatten())
}

pub async fn delete(tx: &mut Tx, user: UserId) -> Result<()> {
    sqlx::query("DELETE FROM calendar_targets WHERE user_id = $1").bind(user.0).execute(&mut **tx).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::{NewUser, Role};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn one_calendar_per_user() {
        let store = crate::testutil::store().await;
        let mut users = Vec::new();
        for _ in 0..2 {
            let email = format!("cal{}@example.com", uuid::Uuid::new_v4());
            let new = NewUser { id: UserId::new(), email: &email, display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
            users.push(store.create_user(new).await.unwrap().id);
        }
        let cal = |n: &str| Calendar { url: format!("https://x.example/{n}/"), name: n.into() };
        let mut t = Target {
            kind: "caldav".into(),
            url: "https://x.example/".into(),
            username: "u".into(),
            password_enc: vec![1],
            calendars: vec![cal("home"), cal("work")],
            calendar: cal("home").url,
            auto: false,
            error: Some("x".into()),
        };
        let mut tx = store.user_tx(users[0]).await.unwrap();
        put(&mut tx, users[0], &t).await.unwrap();
        t.calendar = cal("work").url;
        t.kind = "microsoft".into();
        t.auto = true;
        t.error = None;
        put(&mut tx, users[0], &t).await.unwrap();
        set_secret(&mut tx, users[0], &t, &[7]).await.unwrap();
        tx.commit().await.unwrap();
        // Nobody else's, whatever they ask for.
        let mut tx = store.user_tx(users[1]).await.unwrap();
        assert!(get(&mut tx, users[0]).await.unwrap().is_none());
        delete(&mut tx, users[0]).await.unwrap();
        tx.commit().await.unwrap();
        let mut tx = store.user_tx(users[0]).await.unwrap();
        let got = get(&mut tx, users[0]).await.unwrap().unwrap();
        assert_eq!(got.password_enc, [7]);
        assert_eq!((got.calendar, got.calendars, got.kind, got.auto, got.error), (t.calendar, t.calendars, t.kind, true, None));
        delete(&mut tx, users[0]).await.unwrap();
        assert!(get(&mut tx, users[0]).await.unwrap().is_none());
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn queues_only_for_who_wants_it() {
        use crate::messages::{ingest, NewMessage};
        use mailmux_core::{Flags, MailboxRole, ProviderKind, RemoteMailbox};
        let store = crate::testutil::store().await;
        let email = format!("calq{}@example.com", Uuid::new_v4());
        let new = NewUser { id: UserId::new(), email: &email, display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(new).await.unwrap().id;
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = crate::accounts::create_account(&mut tx, u, ProviderKind::Imap, &email, "", b"c").await.unwrap();
        let inbox = RemoteMailbox { remote_id: "INBOX".into(), name: "INBOX".into(), role: MailboxRole::Inbox, delimiter: None, selectable: true };
        crate::accounts::sync_mailboxes(&mut tx, u, acc.id, &[inbox]).await.unwrap();
        let m = NewMessage { blob_hash: email.clone(), ..Default::default() };
        let id = ingest(&mut tx, u, acc.id, "INBOX/1", &["INBOX".into()], &Flags::default(), &m).await.unwrap().message_id;
        let waiting = |r: Vec<(UserId, MessageId)>| r.contains(&(u, id));
        let soon = "UPDATE calendar_queue SET next_at = now()";

        enqueue(&mut tx, u, id).await.unwrap();
        let mut t = Target {
            kind: "caldav".into(), url: "u".into(), username: "u".into(), password_enc: vec![], calendars: vec![], calendar: "c".into(), auto: false, error: None,
        };
        put(&mut tx, u, &t).await.unwrap();
        enqueue(&mut tx, u, id).await.unwrap();
        sqlx::query(soon).execute(&mut *tx).await.unwrap();
        assert!(!waiting(due(&mut tx, 100).await.unwrap()), "off");
        t.auto = true;
        put(&mut tx, u, &t).await.unwrap();
        enqueue(&mut tx, u, id).await.unwrap();
        assert!(!waiting(due(&mut tx, 100).await.unwrap()), "rules go first");
        sqlx::query(soon).execute(&mut *tx).await.unwrap();
        assert!(waiting(due(&mut tx, 100).await.unwrap()));
        assert!(!waiting(due(&mut tx, 100).await.unwrap()), "later again");
        set_error(&mut tx, u, Some("caldav_auth")).await.unwrap();
        assert_eq!(get(&mut tx, u).await.unwrap().unwrap().error.as_deref(), Some("caldav_auth"));
        // A new sign-in retries at once.
        put(&mut tx, u, &t).await.unwrap();
        assert!(waiting(due(&mut tx, 100).await.unwrap()));
        assert_eq!(auto_calendar(&mut tx, id).await.unwrap(), None);
        dequeue(&mut tx, id, Some("Home")).await.unwrap();
        assert_eq!(auto_calendar(&mut tx, id).await.unwrap().as_deref(), Some("Home"));
        answered(&mut tx, id).await.unwrap();
        assert!(waiting(due(&mut tx, 100).await.unwrap()));
        dequeue(&mut tx, id, None).await.unwrap();
        put(&mut tx, u, &t).await.unwrap();
        assert!(!waiting(due(&mut tx, 100).await.unwrap()));
    }
}
