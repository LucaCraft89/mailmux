//! The reply sent on its own while the user is away: what it says, who got
//! it, and the new messages that may still get it.

use chrono::{DateTime, Utc};
use mailmux_core::{MessageId, UserId};
use serde::Serialize;
use sqlx::Row;
use uuid::Uuid;

use crate::groups::GroupAddress;
use crate::{Result, Tx};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Away {
    pub enabled: bool,
    pub starts: DateTime<Utc>,
    pub ends: DateTime<Utc>,
    pub subject: String,
    pub text: String,
    pub accounts: Vec<Uuid>,
    /// Addresses of further accounts.
    pub addresses: Vec<GroupAddress>,
    pub known_only: bool,
}

impl Away {
    /// Whether mail for this address gets it.
    pub fn covers(&self, account: Uuid, address: &str) -> bool {
        self.accounts.contains(&account)
            || self.addresses.iter().any(|a| a.account_id == account && a.address.eq_ignore_ascii_case(address))
    }

    pub fn on_at(&self, t: DateTime<Utc>) -> bool {
        self.enabled && self.starts <= t && t < self.ends
    }
}

pub async fn get(tx: &mut Tx, user: UserId) -> Result<Option<Away>> {
    let r = sqlx::query("SELECT * FROM away WHERE user_id = $1").bind(user.0).fetch_optional(&mut **tx).await?;
    Ok(r.map(|r| Away {
        enabled: r.get("enabled"),
        starts: r.get("starts"),
        ends: r.get("ends"),
        subject: r.get("subject"),
        text: r.get("text"),
        accounts: r.get("accounts"),
        addresses: serde_json::from_value(r.get("addresses")).unwrap_or_default(),
        known_only: r.get("known_only"),
    }))
}

/// Saves it. Turned on after it was off or over, everyone may get it again;
/// a change while it is on does not start anew.
pub async fn put(tx: &mut Tx, user: UserId, a: &Away) -> Result<()> {
    let goes_on = get(tx, user).await?.is_some_and(|old| old.enabled && old.ends > Utc::now());
    if a.enabled && !goes_on {
        sqlx::query("DELETE FROM away_replies WHERE user_id = $1").bind(user.0).execute(&mut **tx).await?;
    }
    if !a.enabled {
        sqlx::query("DELETE FROM away_queue WHERE user_id = $1").bind(user.0).execute(&mut **tx).await?;
    }
    sqlx::query(
        "INSERT INTO away (user_id, enabled, starts, ends, subject, text, accounts, known_only, addresses)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (user_id) DO UPDATE SET enabled = excluded.enabled, starts = excluded.starts, ends = excluded.ends,
             subject = excluded.subject, text = excluded.text, accounts = excluded.accounts, known_only = excluded.known_only,
             addresses = excluded.addresses",
    )
    .bind(user.0)
    .bind(a.enabled)
    .bind(a.starts)
    .bind(a.ends)
    .bind(&a.subject)
    .bind(&a.text)
    .bind(&a.accounts)
    .bind(a.known_only)
    .bind(sqlx::types::Json(&a.addresses))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// A new message that may get the reply. Not at once: rules and the spam
/// filter may still move it.
pub async fn enqueue(tx: &mut Tx, user: UserId, id: MessageId) -> Result<()> {
    sqlx::query(
        "INSERT INTO away_queue (message_id, user_id, next_at)
         SELECT $2, user_id, now() + interval '1 minute' FROM away
         WHERE user_id = $1 AND enabled AND starts <= now() AND ends > now()
         ON CONFLICT DO NOTHING",
    )
    .bind(user.0)
    .bind(id.0)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Messages to deal with now, oldest first (system transaction). Each comes
/// back in ten minutes unless [`dequeue`]d; after a day it is given up.
pub async fn due(tx: &mut Tx, limit: i64) -> Result<Vec<(UserId, MessageId)>> {
    sqlx::query("DELETE FROM away_queue WHERE created_at < now() - interval '1 day'").execute(&mut **tx).await?;
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "WITH d AS (SELECT message_id FROM away_queue WHERE next_at <= now() ORDER BY created_at LIMIT $1 FOR UPDATE SKIP LOCKED),
              u AS (UPDATE away_queue q SET next_at = now() + interval '10 minutes'
                    FROM d WHERE q.message_id = d.message_id RETURNING q.user_id, q.message_id, q.created_at)
         SELECT user_id, message_id FROM u ORDER BY created_at",
    )
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.into_iter().map(|(u, m)| (UserId(u), MessageId(m))).collect())
}

pub async fn dequeue(tx: &mut Tx, id: MessageId) -> Result<()> {
    sqlx::query("DELETE FROM away_queue WHERE message_id = $1").bind(id.0).execute(&mut **tx).await?;
    Ok(())
}

/// Notes that `email` gets the reply. False when it did before, or when
/// `most` went out in the last 24 hours.
pub async fn claim(tx: &mut Tx, user: UserId, email: &str, most: i64) -> Result<bool> {
    let n = sqlx::query(
        "INSERT INTO away_replies (user_id, email)
         SELECT $1, $2 WHERE (SELECT count(*) FROM away_replies WHERE user_id = $1 AND at > now() - interval '1 day') < $3
         ON CONFLICT DO NOTHING",
    )
    .bind(user.0)
    .bind(email)
    .bind(most)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    Ok(n == 1)
}

/// It was not sent after all.
pub async fn unclaim(tx: &mut Tx, user: UserId, email: &str) -> Result<()> {
    sqlx::query("DELETE FROM away_replies WHERE user_id = $1 AND email = $2").bind(user.0).bind(email).execute(&mut **tx).await?;
    Ok(())
}

/// Who got it, newest first: how many, and the first `limit`.
pub async fn answered(tx: &mut Tx, user: UserId, limit: i64) -> Result<(i64, Vec<String>)> {
    let n = sqlx::query_scalar("SELECT count(*) FROM away_replies WHERE user_id = $1").bind(user.0).fetch_one(&mut **tx).await?;
    let who = sqlx::query_scalar("SELECT email FROM away_replies WHERE user_id = $1 ORDER BY at DESC, email LIMIT $2")
        .bind(user.0)
        .bind(limit)
        .fetch_all(&mut **tx)
        .await?;
    Ok((n, who))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{ingest, NewMessage};
    use crate::users::{NewUser, Role};
    use chrono::TimeDelta;
    use mailmux_core::{Flags, MailboxRole, ProviderKind, RemoteMailbox};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn everyone_gets_it_once_each_time_it_is_on() {
        let store = crate::testutil::store().await;
        let email = format!("away{}@example.com", Uuid::new_v4());
        let new = NewUser { id: UserId::new(), email: &email, display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(new).await.unwrap().id;
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = crate::accounts::create_account(&mut tx, u, ProviderKind::Imap, &email, "", b"c").await.unwrap();
        let inbox = RemoteMailbox { remote_id: "INBOX".into(), name: "INBOX".into(), role: MailboxRole::Inbox, delimiter: None, selectable: true };
        crate::accounts::sync_mailboxes(&mut tx, u, acc.id, &[inbox]).await.unwrap();
        let m = NewMessage { blob_hash: email.clone(), ..Default::default() };
        let id = ingest(&mut tx, u, acc.id, "INBOX/1", &["INBOX".into()], &Flags::default(), &m).await.unwrap().message_id;
        let soon = "UPDATE away_queue SET next_at = now() - interval '1 second'";
        let now = Utc::now();
        let mut a = Away {
            enabled: false,
            starts: now - TimeDelta::days(1),
            ends: now + TimeDelta::days(1),
            subject: "Away".into(),
            text: "Back soon".into(),
            accounts: vec![],
            addresses: vec![GroupAddress { account_id: acc.id.0, address: "shop@x.example".into() }],
            known_only: true,
        };
        let waits = |r: Vec<(UserId, MessageId)>| r.contains(&(u, id));

        enqueue(&mut tx, u, id).await.unwrap();
        put(&mut tx, u, &a).await.unwrap();
        enqueue(&mut tx, u, id).await.unwrap();
        a.enabled = true;
        a.starts = now + TimeDelta::hours(1);
        put(&mut tx, u, &a).await.unwrap();
        enqueue(&mut tx, u, id).await.unwrap();
        sqlx::query(soon).execute(&mut *tx).await.unwrap();
        assert!(!waits(due(&mut tx, 100).await.unwrap()), "off, or not yet");
        a.starts = now - TimeDelta::days(1);
        put(&mut tx, u, &a).await.unwrap();
        assert_eq!(get(&mut tx, u).await.unwrap().unwrap().addresses, a.addresses);
        assert!(a.covers(acc.id.0, "Shop@x.example") && !a.covers(acc.id.0, "b@x.example") && !a.covers(id.0, "shop@x.example"));
        enqueue(&mut tx, u, id).await.unwrap();
        assert!(!waits(due(&mut tx, 100).await.unwrap()), "rules go first");
        sqlx::query(soon).execute(&mut *tx).await.unwrap();
        assert!(waits(due(&mut tx, 100).await.unwrap()));
        assert!(!waits(due(&mut tx, 100).await.unwrap()), "later again");

        assert!(claim(&mut tx, u, "a@x.example", 2).await.unwrap());
        assert!(!claim(&mut tx, u, "a@x.example", 2).await.unwrap(), "once");
        assert!(claim(&mut tx, u, "b@x.example", 2).await.unwrap());
        assert!(!claim(&mut tx, u, "c@x.example", 2).await.unwrap(), "enough for a day");
        unclaim(&mut tx, u, "b@x.example").await.unwrap();
        assert!(claim(&mut tx, u, "c@x.example", 2).await.unwrap());
        a.text = "Back later".into();
        put(&mut tx, u, &a).await.unwrap();
        assert_eq!(answered(&mut tx, u, 1).await.unwrap().0, 2, "a new text is no new absence");
        a.enabled = false;
        put(&mut tx, u, &a).await.unwrap();
        sqlx::query(soon).execute(&mut *tx).await.unwrap();
        assert!(!waits(due(&mut tx, 100).await.unwrap()), "off");
        assert_eq!(answered(&mut tx, u, 1).await.unwrap().1.len(), 1, "still told");
        a.enabled = true;
        put(&mut tx, u, &a).await.unwrap();
        assert_eq!(answered(&mut tx, u, 9).await.unwrap(), (0, vec![]));

        // An automatic reply makes nobody known; a real one does.
        for (n, automatic) in [(1, true), (2, false)] {
            let m = NewMessage {
                blob_hash: format!("{email}{n}"),
                message_id_hdr: Some(format!("{n}{email}")),
                from_addr: email.clone(),
                to_addrs: vec!["New@x.example".into()],
                automatic,
                ..Default::default()
            };
            ingest(&mut tx, u, acc.id, &format!("INBOX/r{n}"), &["INBOX".into()], &Flags::default(), &m).await.unwrap();
            assert_eq!(crate::contacts::is_known(&mut tx, "new@X.example").await.unwrap(), !automatic);
        }
    }
}
