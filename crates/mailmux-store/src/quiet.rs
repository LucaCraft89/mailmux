//! Quiet hours: when notifications wait, and those that do.

use chrono::{DateTime, Datelike, TimeDelta, Timelike, Utc, Weekday};
use mailmux_core::UserId;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::groups::{self, GroupAddress};
use crate::{Result, Tx};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
pub struct Quiet {
    #[sqlx(rename = "is_on")]
    pub on: bool,
    /// Minutes after midnight where the user is.
    pub starts: i32,
    pub ends: i32,
    /// All of Saturday and Sunday too.
    pub weekends: bool,
    /// Minutes ahead of UTC.
    pub utc_offset: i32,
}

impl Quiet {
    pub fn valid(&self) -> bool {
        let minute = |m| (0..24 * 60).contains(&m);
        minute(self.starts) && minute(self.ends) && self.starts != self.ends && self.utc_offset.abs() <= 15 * 60
    }

    pub fn at(&self, now: DateTime<Utc>) -> bool {
        if !self.on {
            return false;
        }
        let here = now + TimeDelta::minutes(self.utc_offset.into());
        if self.weekends && matches!(here.weekday(), Weekday::Sat | Weekday::Sun) {
            return true;
        }
        let m = (here.hour() * 60 + here.minute()) as i32;
        if self.starts < self.ends {
            (self.starts..self.ends).contains(&m)
        } else {
            m >= self.starts || m < self.ends
        }
    }
}

const COLS: &str = "is_on, starts, ends, weekends, utc_offset";

pub async fn get(tx: &mut Tx) -> Result<Option<Quiet>> {
    Ok(sqlx::query_as(&format!("SELECT {COLS} FROM quiet_hours")).fetch_optional(&mut **tx).await?)
}

pub async fn set(tx: &mut Tx, user: UserId, q: &Quiet) -> Result<()> {
    sqlx::query(
        "INSERT INTO quiet_hours (user_id, is_on, starts, ends, weekends, utc_offset) VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (user_id) DO UPDATE SET is_on = $2, starts = $3, ends = $4, weekends = $5, utc_offset = $6",
    )
    .bind(user.0)
    .bind(q.on)
    .bind(q.starts)
    .bind(q.ends)
    .bind(q.weekends)
    .bind(q.utc_offset)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Accounts whose mail does not notify, and single addresses of others.
pub async fn accounts(tx: &mut Tx) -> Result<(Vec<Uuid>, Vec<GroupAddress>)> {
    let rows: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT account_id, address FROM quiet_accounts ORDER BY account_id, address").fetch_all(&mut **tx).await?;
    let (whole, some): (Vec<_>, Vec<_>) = rows.into_iter().partition(|(_, a)| a.is_empty());
    let some = some.into_iter().map(|(account_id, address)| GroupAddress { account_id, address }).collect();
    Ok((whole.into_iter().map(|(a, _)| a).collect(), some))
}

/// What is not the user's is left out.
pub async fn set_accounts(tx: &mut Tx, user: UserId, whole: &[Uuid], addresses: &[GroupAddress]) -> Result<()> {
    let whole = groups::own_accounts(tx, whole).await?;
    let addresses = groups::own_addresses(tx, &whole, addresses).await?;
    sqlx::query("DELETE FROM quiet_accounts").execute(&mut **tx).await?;
    let all = whole.into_iter().map(|a| (a, String::new())).chain(addresses.into_iter().map(|a| (a.account_id, a.address)));
    let (ids, names): (Vec<Uuid>, Vec<String>) = all.unzip();
    sqlx::query("INSERT INTO quiet_accounts (user_id, account_id, address) SELECT $1, * FROM unnest($2::uuid[], $3::text[])")
        .bind(user.0)
        .bind(ids)
        .bind(names)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// What waits for the end of the quiet hours.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Held {
    pub mail: u64,
    pub answers: u64,
    pub reauth: Vec<Uuid>,
}

/// Keeps `more` for later if it is quiet at `now`; false if it is not.
pub async fn hold(tx: &mut Tx, more: &Held, now: DateTime<Utc>) -> Result<bool> {
    // Locked, so that a release at the same time does not miss it.
    let q: Option<Quiet> = sqlx::query_as(&format!("SELECT {COLS} FROM quiet_hours FOR UPDATE")).fetch_optional(&mut **tx).await?;
    if !q.is_some_and(|q| q.at(now)) {
        return Ok(false);
    }
    // The mail came a little earlier than its notification.
    sqlx::query(
        "UPDATE quiet_hours SET held_since = coalesce(held_since, $1::timestamptz - interval '15 minutes'),
             held_mail = held_mail + $2, held_answers = held_answers + $3,
             held_reauth = ARRAY(SELECT DISTINCT unnest(held_reauth || $4))",
    )
    .bind(now)
    .bind(more.mail as i64)
    .bind(more.answers as i64)
    .bind(&more.reauth)
    .execute(&mut **tx)
    .await?;
    Ok(true)
}

/// Users with something waiting that no longer has to (system transaction).
pub async fn over(tx: &mut Tx, now: DateTime<Utc>) -> Result<Vec<UserId>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        user_id: Uuid,
        #[sqlx(flatten)]
        quiet: Quiet,
    }
    let rows: Vec<Row> =
        sqlx::query_as(&format!("SELECT user_id, {COLS} FROM quiet_hours WHERE held_since IS NOT NULL")).fetch_all(&mut **tx).await?;
    Ok(rows.into_iter().filter(|r| !r.quiet.at(now)).map(|r| UserId(r.user_id)).collect())
}

/// Takes out what waited, less what the user has seen to since: mail read
/// or moved, accounts signed in again.
pub async fn release(tx: &mut Tx) -> Result<Held> {
    let row: Option<(DateTime<Utc>, i64, i64, Vec<Uuid>)> = sqlx::query_as(
        "SELECT held_since, held_mail, held_answers, held_reauth FROM quiet_hours WHERE held_since IS NOT NULL FOR UPDATE",
    )
    .fetch_optional(&mut **tx)
    .await?;
    let Some((since, mail, answers, reauth)) = row else { return Ok(Held::default()) };
    sqlx::query("UPDATE quiet_hours SET held_since = NULL, held_mail = 0, held_answers = 0, held_reauth = '{}'").execute(&mut **tx).await?;
    let unread: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM messages m WHERE m.created_at >= $1 AND NOT m.is_seen
           AND EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                       WHERE mm.message_id = m.id AND mb.role = 'inbox')",
    )
    .bind(since)
    .fetch_one(&mut **tx)
    .await?;
    let reauth = sqlx::query_scalar("SELECT id FROM accounts WHERE id = ANY($1) AND status = 'needs_reauth'").bind(reauth).fetch_all(&mut **tx).await?;
    Ok(Held { mail: mail.min(unread) as u64, answers: answers as u64, reauth })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{ingest, NewMessage};
    use crate::users::{NewUser, Role};
    use mailmux_core::{Flags, MailboxRole, ProviderKind, RemoteMailbox};

    #[test]
    fn knows_when_it_is_quiet() {
        let q = |starts, ends, weekends, utc_offset| Quiet { on: true, starts, ends, weekends, utc_offset };
        let at = |q: &Quiet, t: &str| q.at(t.parse().unwrap());
        // 22:00 to 7:30 in Rome in winter; the 24th is a Thursday.
        let night = q(22 * 60, 7 * 60 + 30, false, 60);
        for (t, quiet) in [("20:59", false), ("21:00", true), ("23:30", true), ("02:00", true), ("06:29", true), ("06:30", false)] {
            assert_eq!(at(&night, &format!("2026-12-24T{t}:00Z")), quiet, "{t}");
        }
        let noon = q(13 * 60, 14 * 60, true, -5 * 60);
        assert!(at(&noon, "2026-12-24T18:30:00Z") && !at(&noon, "2026-12-24T19:00:00Z"));
        // Saturday begins at 5:00 UTC there, Monday too.
        assert!(!at(&noon, "2026-12-26T04:59:00Z") && at(&noon, "2026-12-26T05:00:00Z"));
        assert!(at(&noon, "2026-12-28T04:59:00Z") && !at(&noon, "2026-12-28T05:00:00Z"));
        assert!(!at(&Quiet { on: false, ..noon.clone() }, "2026-12-26T12:00:00Z"));
        assert!(night.valid() && !q(5, 5, false, 0).valid() && !q(0, 1440, false, 0).valid() && !q(0, 5, false, 2000).valid());
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn keeps_and_gives_back() {
        let store = crate::testutil::store().await;
        let n = Uuid::new_v4().simple().to_string();
        let email = format!("q{n}@example.com");
        let new = NewUser { id: UserId::new(), email: &email, display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
        let u = store.create_user(new).await.unwrap().id;
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = crate::accounts::create_account(&mut tx, u, ProviderKind::Imap, &email, "", b"c").await.unwrap().id;
        let inbox = RemoteMailbox { remote_id: "INBOX".into(), name: "INBOX".into(), role: MailboxRole::Inbox, delimiter: None, selectable: true };
        crate::accounts::sync_mailboxes(&mut tx, u, acc, &[inbox]).await.unwrap();
        for i in 0..3 {
            let m = NewMessage { blob_hash: format!("{n}{i}"), message_id_hdr: Some(format!("{n}{i}")), from_addr: "a@x.example".into(), ..Default::default() };
            let flags = Flags { seen: i == 0, ..Default::default() };
            ingest(&mut tx, u, acc, &format!("{i}"), &["INBOX".into()], &flags, &m).await.unwrap();
        }
        let now = Utc::now();
        let mail = Held { mail: 2, answers: 1, reauth: vec![acc.0] };
        assert!(!hold(&mut tx, &mail, now).await.unwrap(), "no quiet hours");
        let minute = (now.hour() * 60 + now.minute()) as i32;
        let mut q = Quiet { on: true, starts: minute, ends: (minute + 60) % 1440, weekends: false, utc_offset: 0 };
        set(&mut tx, u, &q).await.unwrap();
        assert_eq!(get(&mut tx).await.unwrap(), Some(q.clone()));
        assert!(hold(&mut tx, &mail, now).await.unwrap() && hold(&mut tx, &mail, now).await.unwrap());
        tx.commit().await.unwrap();

        let mut tx = store.system_tx().await.unwrap();
        assert!(!over(&mut tx, now).await.unwrap().contains(&u));
        assert!(over(&mut tx, now + TimeDelta::minutes(60)).await.unwrap().contains(&u));
        tx.commit().await.unwrap();

        // Turned off: what waits need not wait any longer.
        let mut tx = store.user_tx(u).await.unwrap();
        q.on = false;
        set(&mut tx, u, &q).await.unwrap();
        tx.commit().await.unwrap();
        let mut tx = store.system_tx().await.unwrap();
        assert!(over(&mut tx, now).await.unwrap().contains(&u));
        tx.commit().await.unwrap();
        let mut tx = store.user_tx(u).await.unwrap();
        // One of the three was read, and the account works.
        assert_eq!(release(&mut tx).await.unwrap(), Held { mail: 2, answers: 2, reauth: vec![] });
        assert_eq!(release(&mut tx).await.unwrap(), Held::default());
    }
}
