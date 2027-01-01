//! The calendars that events from mail are added to.

use chrono::{DateTime, Utc};
use mailmux_core::{MessageId, UserId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::types::Json;
use sqlx::Row;
use uuid::Uuid;

use crate::groups::GroupAddress;
use crate::{Result, Tx};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Calendar {
    pub url: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Target {
    pub id: Uuid,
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
    /// Mail accounts whose events go here rather than to the main target.
    pub accounts: Vec<Uuid>,
    /// The same for single addresses. They win over their account.
    pub addresses: Vec<GroupAddress>,
    /// Events in new mail are added without being asked.
    pub auto: bool,
    /// Why that last failed: an API error code.
    pub error: Option<String>,
}

/// The user's calendar accounts, the main one first.
pub async fn list(tx: &mut Tx, user: UserId) -> Result<Vec<Target>> {
    let rows = sqlx::query("SELECT * FROM calendar_targets WHERE user_id = $1 ORDER BY main DESC, created_at, id")
        .bind(user.0)
        .fetch_all(&mut **tx)
        .await?;
    Ok(rows
        .into_iter()
        .map(|r| Target {
            id: r.get("id"),
            kind: r.get("kind"),
            url: r.get("url"),
            username: r.get("username"),
            password_enc: r.get("password_enc"),
            calendars: r.get::<Json<Vec<Calendar>>, _>("calendars").0,
            calendar: r.get("calendar"),
            accounts: r.get("accounts"),
            addresses: serde_json::from_value(r.get("addresses")).unwrap_or_default(),
            auto: r.get("auto"),
            error: r.get("error"),
        })
        .collect())
}

/// Saves the target. What waits for a calendar is tried again.
pub async fn put(tx: &mut Tx, user: UserId, t: &Target) -> Result<()> {
    sqlx::query(
        "INSERT INTO calendar_targets (user_id, url, username, password_enc, calendars, calendar, kind, auto, error, id, accounts, addresses)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
         ON CONFLICT (id) DO UPDATE SET url = excluded.url, username = excluded.username,
             password_enc = excluded.password_enc, calendars = excluded.calendars, calendar = excluded.calendar,
             kind = excluded.kind, auto = excluded.auto, error = excluded.error, accounts = excluded.accounts,
             addresses = excluded.addresses",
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
    .bind(t.id)
    .bind(&t.accounts)
    .bind(Json(t.addresses.iter().filter(|a| !t.accounts.contains(&a.account_id)).collect::<Vec<_>>()))
    .execute(&mut **tx)
    .await?;
    // A mail account's events go to one place, and so do an address's.
    sqlx::query(
        "UPDATE calendar_targets SET accounts = array(SELECT a FROM unnest(accounts) a WHERE a <> ALL($3))
         WHERE user_id = $1 AND id <> $2 AND accounts && $3",
    )
    .bind(user.0)
    .bind(t.id)
    .bind(&t.accounts)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE calendar_targets SET addresses =
             (SELECT coalesce(jsonb_agg(a), '[]') FROM jsonb_array_elements(addresses) a WHERE NOT $3::jsonb @> jsonb_build_array(a))
         WHERE user_id = $1 AND id <> $2 AND addresses <> '[]'",
    )
    .bind(user.0)
    .bind(t.id)
    .bind(Json(&t.addresses))
    .execute(&mut **tx)
    .await?;
    sqlx::query("UPDATE calendar_queue SET next_at = least(next_at, now()) WHERE user_id = $1").bind(user.0).execute(&mut **tx).await?;
    Ok(())
}

/// Makes `id` the main one.
pub async fn set_main(tx: &mut Tx, user: UserId, id: Uuid) -> Result<()> {
    sqlx::query("UPDATE calendar_targets SET main = (id = $2) WHERE user_id = $1").bind(user.0).bind(id).execute(&mut **tx).await?;
    Ok(())
}

fn hashed(uid: &str) -> Vec<u8> {
    Sha256::digest(uid.as_bytes()).to_vec()
}

/// Which state of which event a message brings.
pub struct EventMail<'a> {
    pub uid: &'a str,
    pub occurrence: &'a str,
    pub sequence: i64,
    pub stamp: Option<DateTime<Utc>>,
    pub cancels: bool,
}

pub async fn set_event(tx: &mut Tx, user: UserId, id: MessageId, e: &EventMail<'_>) -> Result<()> {
    sqlx::query(
        "INSERT INTO event_mails (message_id, user_id, uid_hash, occurrence, sequence, stamp, cancels)
         VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (message_id) DO NOTHING",
    )
    .bind(id.0)
    .bind(user.0)
    .bind(hashed(e.uid))
    .bind(e.occurrence)
    .bind(e.sequence)
    .bind(e.stamp)
    .bind(e.cancels)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// What a later mail of the same sender did to the event in message `id`:
/// the date of that mail, and whether it called the event off.
pub async fn replaced_by(tx: &mut Tx, id: MessageId) -> Result<Option<(Option<DateTime<Utc>>, bool)>> {
    Ok(sqlx::query_as(
        "SELECT m.date, n.cancels
         FROM event_mails o JOIN messages om ON om.id = o.message_id
         JOIN event_mails n ON n.user_id = o.user_id AND n.uid_hash = o.uid_hash AND n.occurrence IN ('', o.occurrence)
         JOIN messages m ON m.id = n.message_id AND lower(m.from_addr) = lower(om.from_addr)
         WHERE o.message_id = $1 AND (n.sequence, coalesce(n.stamp, '-infinity')) > (o.sequence, coalesce(o.stamp, '-infinity'))
         ORDER BY n.sequence DESC, n.stamp DESC NULLS LAST LIMIT 1",
    )
    .bind(id.0)
    .fetch_optional(&mut **tx)
    .await?)
}

/// The target and calendar the event `uid` went to.
pub async fn place(tx: &mut Tx, user: UserId, uid: &str) -> Result<Option<(Uuid, String)>> {
    Ok(sqlx::query_as("SELECT target_id, calendar FROM calendar_places WHERE user_id = $1 AND uid_hash = $2")
        .bind(user.0)
        .bind(hashed(uid))
        .fetch_optional(&mut **tx)
        .await?)
}

/// Remembers where the event `uid` is now; nowhere with `None`.
pub async fn set_place(tx: &mut Tx, user: UserId, uid: &str, at: Option<&Target>) -> Result<()> {
    match at {
        // The account may have been disconnected in the meantime.
        Some(t) => {
            sqlx::query(
                "INSERT INTO calendar_places (user_id, uid_hash, target_id, calendar)
                 SELECT $1, $2, id, $4 FROM calendar_targets WHERE id = $3 AND user_id = $1
                 ON CONFLICT (user_id, uid_hash) DO UPDATE SET target_id = excluded.target_id, calendar = excluded.calendar",
            )
            .bind(user.0)
            .bind(hashed(uid))
            .bind(t.id)
            .bind(&t.calendar)
            .execute(&mut **tx)
            .await?
        }
        None => {
            sqlx::query("DELETE FROM calendar_places WHERE user_id = $1 AND uid_hash = $2")
                .bind(user.0)
                .bind(hashed(uid))
                .execute(&mut **tx)
                .await?
        }
    };
    Ok(())
}

/// Keeps a newer refresh token.
pub async fn set_secret(tx: &mut Tx, id: Uuid, enc: &[u8]) -> Result<()> {
    sqlx::query("UPDATE calendar_targets SET password_enc = $2 WHERE id = $1")
        .bind(id)
        .bind(enc)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub async fn set_error(tx: &mut Tx, id: Uuid, error: Option<&str>) -> Result<()> {
    sqlx::query("UPDATE calendar_targets SET error = $2 WHERE id = $1 AND error IS DISTINCT FROM $2")
        .bind(id)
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
         SELECT $2, $1, now() + interval '10 seconds' WHERE EXISTS (SELECT 1 FROM calendar_targets WHERE user_id = $1 AND auto)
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
         SELECT m.id, m.user_id, now() FROM messages m
         WHERE m.id = $1 AND m.auto_calendar IS NOT NULL
           AND EXISTS (SELECT 1 FROM calendar_targets t WHERE t.user_id = m.user_id AND t.auto)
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

pub async fn delete(tx: &mut Tx, user: UserId, id: Uuid) -> Result<()> {
    sqlx::query("DELETE FROM calendar_targets WHERE user_id = $1 AND id = $2").bind(user.0).bind(id).execute(&mut **tx).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::{NewUser, Role};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn several_calendars_and_where_events_went() {
        let store = crate::testutil::store().await;
        let mut users = Vec::new();
        for _ in 0..2 {
            let email = format!("cal{}@example.com", uuid::Uuid::new_v4());
            let new = NewUser { id: UserId::new(), email: &email, display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
            users.push(store.create_user(new).await.unwrap().id);
        }
        let cal = |n: &str| Calendar { url: format!("https://x.example/{n}/"), name: n.into() };
        let mut t = Target {
            id: Uuid::new_v4(),
            accounts: vec![users[0].0],
            addresses: vec![],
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
        set_secret(&mut tx, t.id, &[7]).await.unwrap();
        tx.commit().await.unwrap();
        let mut tx = store.user_tx(users[0]).await.unwrap();
        // A second one; the mail account moves to it, and it becomes the main one.
        let two = Target { id: Uuid::new_v4(), ..t.clone() };
        put(&mut tx, users[0], &two).await.unwrap();
        assert_eq!(list(&mut tx, users[0]).await.unwrap().iter().map(|t| (t.id, t.accounts.len())).collect::<Vec<_>>(), [(t.id, 0), (two.id, 1)]);
        // An address that moves; one under its whole account is not kept twice.
        let (a, b) = (GroupAddress { account_id: t.id, address: "a@x.example".into() }, GroupAddress { account_id: t.id, address: "b@x.example".into() });
        let one = Target { accounts: vec![], addresses: vec![a.clone(), b.clone()], ..t.clone() };
        put(&mut tx, users[0], &one).await.unwrap();
        put(&mut tx, users[0], &Target { addresses: vec![a], ..two.clone() }).await.unwrap();
        let both = list(&mut tx, users[0]).await.unwrap();
        assert_eq!((both[0].addresses.as_slice(), both[1].addresses.len()), (std::slice::from_ref(&b), 1));
        put(&mut tx, users[0], &Target { accounts: vec![t.id], ..one }).await.unwrap();
        let both = list(&mut tx, users[0]).await.unwrap();
        assert_eq!((both[0].addresses.len(), both[1].addresses.len()), (0, 0));
        set_secret(&mut tx, t.id, &[7]).await.unwrap();
        set_main(&mut tx, users[0], two.id).await.unwrap();
        assert_eq!(list(&mut tx, users[0]).await.unwrap()[0].id, two.id);
        set_place(&mut tx, users[0], "u-1", Some(&t)).await.unwrap();
        set_place(&mut tx, users[0], "u-1", Some(&two)).await.unwrap();
        assert_eq!(place(&mut tx, users[0], "u-1").await.unwrap(), Some((two.id, two.calendar.clone())));
        assert_eq!(place(&mut tx, users[0], "u-2").await.unwrap(), None);
        delete(&mut tx, users[0], two.id).await.unwrap();
        assert_eq!(place(&mut tx, users[0], "u-1").await.unwrap(), None);
        set_place(&mut tx, users[0], "u-1", Some(&two)).await.unwrap();
        assert_eq!(place(&mut tx, users[0], "u-1").await.unwrap(), None, "gone in the meantime");
        tx.commit().await.unwrap();
        // Nobody else's, whatever they ask for.
        let mut tx = store.user_tx(users[1]).await.unwrap();
        assert!(list(&mut tx, users[0]).await.unwrap().is_empty());
        delete(&mut tx, users[0], t.id).await.unwrap();
        tx.commit().await.unwrap();
        let mut tx = store.user_tx(users[0]).await.unwrap();
        let got = list(&mut tx, users[0]).await.unwrap().remove(0);
        assert_eq!(got.password_enc, [7]);
        assert_eq!((got.calendar, got.calendars, got.kind, got.auto, got.error), (t.calendar, t.calendars, t.kind, true, None));
        delete(&mut tx, users[0], t.id).await.unwrap();
        assert!(list(&mut tx, users[0]).await.unwrap().is_empty());
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn a_later_mail_replaces_an_invitation() {
        use crate::messages::{ingest, NewMessage};
        use mailmux_core::{Flags, MailboxRole, ProviderKind, RemoteMailbox};
        let store = crate::testutil::store().await;
        let email = format!("calr{}@example.com", Uuid::new_v4());
        let new = NewUser { id: UserId::new(), email: &email, display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(new).await.unwrap().id;
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = crate::accounts::create_account(&mut tx, u, ProviderKind::Imap, &email, "", b"c").await.unwrap();
        let inbox = RemoteMailbox { remote_id: "INBOX".into(), name: "INBOX".into(), role: MailboxRole::Inbox, delimiter: None, selectable: true };
        crate::accounts::sync_mailboxes(&mut tx, u, acc.id, &[inbox]).await.unwrap();
        let at = |n: i64| DateTime::from_timestamp(1_798_000_000 + n, 0);
        let mut ids = Vec::new();
        for (n, (from, uid, occurrence, sequence, stamp, cancels)) in [
            ("anna@x.example", "a", "", 0, 1, false),
            ("anna@x.example", "a", "d1", 0, 2, false),
            ("anna@x.example", "a", "d2", 1, 1, true),
            ("eve@x.example", "a", "", 9, 9, true),
            ("anna@x.example", "b", "", 9, 9, false),
            ("Anna@x.example", "a", "", 1, 0, false),
            ("anna@x.example", "a", "", 1, 3, true),
        ]
        .into_iter()
        .enumerate()
        {
            let m = NewMessage { blob_hash: format!("{email}{n}"), from_addr: from.into(), date: at(n as i64), ..Default::default() };
            let id = ingest(&mut tx, u, acc.id, &format!("INBOX/{n}"), &["INBOX".into()], &Flags::default(), &m).await.unwrap().message_id;
            set_event(&mut tx, u, id, &EventMail { uid, occurrence, sequence, stamp: at(stamp), cancels }).await.unwrap();
            ids.push(id);
            if n == 4 {
                // One date of it moving leaves the series; so do another
                // sender and another event.
                assert_eq!(replaced_by(&mut tx, ids[0]).await.unwrap(), None);
            }
            if n == 5 {
                assert_eq!(replaced_by(&mut tx, ids[0]).await.unwrap(), Some((at(5), false)));
            }
        }
        for n in [0, 1, 2, 5] {
            assert_eq!(replaced_by(&mut tx, ids[n]).await.unwrap(), Some((at(6), true)), "{n}");
        }
        for n in [3, 4, 6] {
            assert_eq!(replaced_by(&mut tx, ids[n]).await.unwrap(), None, "{n}");
        }
        tx.rollback().await.unwrap();
        store.delete_user(u).await.unwrap();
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
            id: Uuid::new_v4(), accounts: vec![], addresses: vec![], kind: "caldav".into(), url: "u".into(), username: "u".into(), password_enc: vec![], calendars: vec![], calendar: "c".into(), auto: false, error: None,
        };
        put(&mut tx, u, &t).await.unwrap();
        enqueue(&mut tx, u, id).await.unwrap();
        sqlx::query(soon).execute(&mut *tx).await.unwrap();
        assert!(!waiting(due(&mut tx, 100).await.unwrap()), "off");
        t.auto = true;
        put(&mut tx, u, &t).await.unwrap();
        put(&mut tx, u, &Target { id: Uuid::new_v4(), ..t.clone() }).await.unwrap();
        enqueue(&mut tx, u, id).await.unwrap();
        assert!(!waiting(due(&mut tx, 100).await.unwrap()), "rules go first");
        sqlx::query(soon).execute(&mut *tx).await.unwrap();
        assert!(waiting(due(&mut tx, 100).await.unwrap()));
        assert!(!waiting(due(&mut tx, 100).await.unwrap()), "later again");
        set_error(&mut tx, t.id, Some("caldav_auth")).await.unwrap();
        assert_eq!(list(&mut tx, u).await.unwrap().iter().find(|x| x.id == t.id).unwrap().error.as_deref(), Some("caldav_auth"));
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
