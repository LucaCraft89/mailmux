//! Address book built from mail headers, for recipient suggestions.

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::Serialize;
use sqlx::Row;

use crate::messages::NewMessage;
use crate::{Result, Tx};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Contact {
    pub email: String,
    pub name: String,
    pub sent_count: i32,
    pub recv_count: i32,
    pub last_at: Option<DateTime<Utc>>,
}

/// Counts a newly imported message: its recipients when the user sent it,
/// else its sender.
pub async fn record(tx: &mut Tx, user: UserId, msg: &NewMessage) -> Result<()> {
    let from = msg.from_addr.to_lowercase();
    let own: Vec<String> = sqlx::query_scalar("SELECT lower(email) FROM accounts").fetch_all(&mut **tx).await?;
    let is_own = |a: &str| own.iter().any(|o| o == a);
    if is_own(&from) {
        let mut seen = Vec::new();
        for a in msg.to_addrs.iter().chain(&msg.cc_addrs).chain(&msg.bcc_addrs) {
            let a = a.trim().to_lowercase();
            if !a.contains('@') || is_own(&a) || seen.contains(&a) {
                continue;
            }
            let name = msg.recipient_names.iter().find(|(e, _)| e.eq_ignore_ascii_case(&a)).map(|(_, n)| n.as_str()).unwrap_or("");
            bump(tx, user, &a, name, true, msg.date).await?;
            seen.push(a);
        }
    } else if from.contains('@') {
        bump(tx, user, &from, &msg.from_name, false, msg.date).await?;
    }
    Ok(())
}

async fn bump(tx: &mut Tx, user: UserId, email: &str, name: &str, sent: bool, at: Option<DateTime<Utc>>) -> Result<()> {
    sqlx::query(
        "INSERT INTO contacts (user_id, email, name, sent_count, recv_count, last_at)
         VALUES ($1, $2, $3, $4::int, 1 - $4::int, $5)
         ON CONFLICT (user_id, email) DO UPDATE SET
             sent_count = contacts.sent_count + $4::int,
             recv_count = contacts.recv_count + 1 - $4::int,
             -- The newest non-empty display name wins.
             name = CASE WHEN $3 <> '' AND (contacts.last_at IS NULL OR $5 IS NULL OR $5 >= contacts.last_at)
                         THEN $3 ELSE contacts.name END,
             last_at = greatest(contacts.last_at, $5),
             -- Writing to a hidden address brings it back.
             hidden = contacts.hidden AND $4::int = 0",
    )
    .bind(user.0)
    .bind(email)
    .bind(name.trim())
    .bind(i32::from(sent))
    .bind(at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Contacts whose address or any word of whose name starts with `q`.
/// People the user writes to come first, then by how often and how recently.
/// Automated senders the user never wrote to are left out.
pub async fn suggest(tx: &mut Tx, q: &str, limit: i64) -> Result<Vec<Contact>> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let pat: String = q.chars().flat_map(|c| if matches!(c, '%' | '_' | '\\') { vec!['\\', c] } else { vec![c] }).collect();
    let rows = sqlx::query(
        "SELECT email, name, sent_count, recv_count, last_at FROM contacts
         WHERE NOT hidden
           AND (email LIKE $1 || '%' OR (' ' || lower(unaccent(name))) LIKE '% ' || unaccent($1) || '%')
           AND (sent_count > 0 OR email !~ '^(no-?reply|do-?not-?reply|notifications?|mailer-daemon|bounces?)[@+.-]')
         ORDER BY sent_count > 0 DESC,
                  ln(1 + 5 * sent_count + recv_count)
                    - extract(epoch FROM now() - coalesce(last_at, now() - interval '5 years')) / (180 * 86400) DESC,
                  email
         LIMIT $2",
    )
    .bind(&pat)
    .bind(limit.clamp(1, 20))
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .iter()
        .map(|r| Contact {
            email: r.get("email"),
            name: r.get("name"),
            sent_count: r.get("sent_count"),
            recv_count: r.get("recv_count"),
            last_at: r.get("last_at"),
        })
        .collect())
}

/// Stops suggesting `email` (it may come back only if the user writes to it).
pub async fn hide(tx: &mut Tx, user: UserId, email: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO contacts (user_id, email, hidden) VALUES ($1, lower($2), true)
         ON CONFLICT (user_id, email) DO UPDATE SET hidden = true",
    )
    .bind(user.0)
    .bind(email.trim())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts;
    use crate::messages::ingest;
    use crate::users::{NewUser, Role};
    use mailmux_core::{Flags, ProviderKind};

    #[tokio::test]
    #[ignore]
    async fn built_from_mail_and_ranked() {
        let store = crate::testutil::store().await;
        let email = format!("c{}@example.com", uuid::Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "U", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let me = format!("me-{}@example.com", uuid::Uuid::new_v4());
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, &me, "Me", b"cfg").await.unwrap();
        let mut n = 0;
        let mut put = |from: &str, name: &str, to: &[&str], names: &[(&str, &str)]| {
            n += 1;
            NewMessage {
                blob_hash: format!("{n:064x}"),
                message_id_hdr: Some(format!("{n}-{}@x", uuid::Uuid::new_v4())),
                from_addr: from.into(),
                from_name: name.into(),
                to_addrs: to.iter().map(|s| s.to_string()).collect(),
                recipient_names: names.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
                date: Some(Utc::now()),
                ..Default::default()
            }
        };
        let msgs = [
            put("mario@example.org", "Mario Rossi", &[&me], &[]),
            put("noreply@shop.example", "Shop", &[&me], &[]),
            put("marta@example.org", "Marta", &[&me], &[]),
            put(&me, "Me", &["Maria@Example.org", "mario@example.org"], &[("Maria@Example.org", "Maria Bianchi")]),
        ];
        for (i, m) in msgs.iter().enumerate() {
            ingest(&mut tx, u.id, acc.id, &format!("INBOX\u{1F}1\u{1F}{i}"), &[], &Flags::default(), m).await.unwrap();
        }
        // Re-importing the same message (another copy) does not count twice.
        ingest(&mut tx, u.id, acc.id, "Sent\u{1F}1\u{1F}9", &[], &Flags::default(), &msgs[3]).await.unwrap();

        let got: Vec<String> = suggest(&mut tx, "mar", 10).await.unwrap().into_iter().map(|c| c.email).collect();
        // People written to first (maria, mario), then marta who only wrote.
        assert_eq!(got.len(), 3);
        assert_eq!(&got[2], "marta@example.org");
        let all = suggest(&mut tx, "mar", 10).await.unwrap();
        let maria = all.iter().find(|c| c.email == "maria@example.org").unwrap();
        assert_eq!((maria.name.as_str(), maria.sent_count), ("Maria Bianchi", 1));
        let mario = all.iter().find(|c| c.email == "mario@example.org").unwrap();
        assert_eq!((mario.sent_count, mario.recv_count, mario.name.as_str()), (1, 1, "Mario Rossi"));

        // Name words match too; automated senders and the user are left out.
        assert_eq!(suggest(&mut tx, "bian", 10).await.unwrap()[0].email, "maria@example.org");
        assert!(suggest(&mut tx, "noreply", 10).await.unwrap().is_empty());
        assert!(suggest(&mut tx, "me-", 10).await.unwrap().is_empty());
        assert!(suggest(&mut tx, "%", 10).await.unwrap().is_empty());

        hide(&mut tx, u.id, "Marta@example.org").await.unwrap();
        assert_eq!(suggest(&mut tx, "mar", 10).await.unwrap().len(), 2);
    }
}
