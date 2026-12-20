//! Blocked and allowed senders (see migration 0022): blocked mail goes to
//! Spam, allowed mail is taken out of it. Nothing is ever deleted.

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::Serialize;
use uuid::Uuid;

use crate::{Result, StoreError, Tx};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SenderEntry {
    /// A lowercase address, or `@domain` for a whole domain.
    pub pattern: String,
    /// `block` or `allow`.
    pub kind: String,
    pub created_at: DateTime<Utc>,
}

/// Normalises an address or `@domain`; `None` if it is neither.
pub fn normalize(pattern: &str) -> Option<String> {
    let p = pattern.trim().trim_matches(['<', '>']).to_lowercase();
    let domain_ok = |d: &str| {
        d.len() <= 253
            && d.contains('.')
            && d.split('.').all(|l| !l.is_empty() && l.len() <= 63 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    };
    match p.split_once('@') {
        Some(("", d)) => domain_ok(d).then(|| format!("@{d}")),
        Some((local, d)) => (!local.is_empty()
            && local.len() <= 64
            && !local.contains(char::is_whitespace)
            && !local.contains(['@', ',', ';', '"'])
            && domain_ok(d))
        .then(|| p.clone()),
        None => None,
    }
}

pub async fn list(tx: &mut Tx) -> Result<Vec<SenderEntry>> {
    let rows: Vec<(String, String, DateTime<Utc>)> =
        sqlx::query_as("SELECT pattern, kind, created_at FROM sender_lists ORDER BY kind, pattern")
            .fetch_all(&mut **tx)
            .await?;
    Ok(rows.into_iter().map(|(pattern, kind, created_at)| SenderEntry { pattern, kind, created_at }).collect())
}

/// Adds or moves a pattern to `kind`. The pattern must be normalised.
pub async fn set(tx: &mut Tx, user: UserId, pattern: &str, kind: &str) -> Result<SenderEntry> {
    if !matches!(kind, "block" | "allow") || normalize(pattern).as_deref() != Some(pattern) {
        return Err(StoreError::Conflict("not a sender address or @domain".into()));
    }
    let (pattern, kind, created_at): (String, String, DateTime<Utc>) = sqlx::query_as(
        "INSERT INTO sender_lists (user_id, pattern, kind) VALUES ($1, $2, $3)
         ON CONFLICT (user_id, pattern) DO UPDATE SET kind = EXCLUDED.kind, created_at = now()
         RETURNING pattern, kind, created_at",
    )
    .bind(user.0)
    .bind(pattern)
    .bind(kind)
    .fetch_one(&mut **tx)
    .await?;
    Ok(SenderEntry { pattern, kind, created_at })
}

/// Returns whether it was there.
pub async fn remove(tx: &mut Tx, pattern: &str) -> Result<bool> {
    Ok(sqlx::query("DELETE FROM sender_lists WHERE pattern = $1")
        .bind(pattern.trim().to_lowercase())
        .execute(&mut **tx)
        .await?
        .rows_affected()
        > 0)
}

/// Of `ids`, the messages from a sender on the `kind` list that sit in a
/// mailbox with role `role` (`inbox` for blocking, `spam` for allowing).
/// An address entry wins over its domain's: a blocked domain with one
/// allowed address lets that address through, and the other way round.
pub async fn matching(tx: &mut Tx, kind: &str, role: &str, ids: &[Uuid]) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT m.id FROM messages m
         WHERE m.id = ANY($3)
           AND EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                       WHERE mm.message_id = m.id AND mb.role = $2)
           AND (SELECT s.kind FROM sender_lists s WHERE mm_sender_match(s.pattern, m.from_addr)
                ORDER BY left(s.pattern, 1) = '@', length(s.pattern) DESC LIMIT 1) = $1",
    )
    .bind(kind)
    .bind(role)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await?)
}

/// The newest `limit` messages in a `role` mailbox from senders matching
/// `pattern`, for applying a new entry to mail already there.
pub async fn existing(tx: &mut Tx, pattern: &str, role: &str, limit: i64) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT m.id FROM messages m
         WHERE mm_sender_match($1, m.from_addr)
           AND EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                       WHERE mm.message_id = m.id AND mb.role = $2)
         ORDER BY m.date DESC NULLS LAST LIMIT $3",
    )
    .bind(pattern)
    .bind(role)
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?)
}

/// The list's verdict for one address: `block`, `allow` or `None`.
pub async fn verdict(tx: &mut Tx, addr: &str) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT kind FROM sender_lists WHERE mm_sender_match(pattern, $1)
         ORDER BY left(pattern, 1) = '@', length(pattern) DESC LIMIT 1",
    )
    .bind(addr)
    .fetch_optional(&mut **tx)
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{ingest, NewMessage};
    use crate::users::{NewUser, Role};
    use crate::{accounts, testutil};
    use mailmux_core::{Flags, MailboxRole, ProviderKind, RemoteMailbox};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn block_and_allow_with_the_precise_entry_winning() {
        let store = testutil::store().await;
        let email = format!("s{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "S", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "s@x.example", "", b"c").await.unwrap();
        let mb = |r: &str, role| RemoteMailbox { remote_id: r.into(), name: r.into(), role, delimiter: None, selectable: true };
        accounts::sync_mailboxes(&mut tx, u.id, acc.id, &[mb("INBOX", MailboxRole::Inbox), mb("Junk", MailboxRole::Spam)]).await.unwrap();
        let mut n = 0;
        let mut put = async |from: &str, mb: &str| {
            n += 1;
            let m = NewMessage { blob_hash: format!("s{n}"), message_id_hdr: Some(format!("<s{n}@x>")), from_addr: from.into(), ..Default::default() };
            ingest(&mut tx, u.id, acc.id, &format!("{mb}\u{1F}1\u{1F}{n}"), &[mb.into()], &Flags::default(), &m).await.unwrap().message_id.0
        };
        let promo = put("Promo@News.Shop.example", "INBOX").await;
        let boss = put("boss@shop.example", "INBOX").await;
        let other = put("a@other.example", "INBOX").await;
        let friend = put("friend@mail.example", "Junk").await;
        drop(put);
        let all = [promo, boss, other, friend];

        set(&mut tx, u.id, "@shop.example", "block").await.unwrap();
        set(&mut tx, u.id, "boss@shop.example", "allow").await.unwrap();
        set(&mut tx, u.id, "friend@mail.example", "allow").await.unwrap();
        assert!(set(&mut tx, u.id, "Shop.example", "block").await.is_err());
        // Subdomains fall under the domain; the allowed address wins over it.
        assert_eq!(matching(&mut tx, "block", "inbox", &all).await.unwrap(), vec![promo]);
        assert_eq!(matching(&mut tx, "allow", "spam", &all).await.unwrap(), vec![friend]);
        assert!(matching(&mut tx, "allow", "inbox", &all).await.unwrap().contains(&boss));
        assert_eq!(existing(&mut tx, "@shop.example", "inbox", 10).await.unwrap().len(), 2);
        assert_eq!(verdict(&mut tx, "x@deep.news.shop.example").await.unwrap().as_deref(), Some("block"));
        assert_eq!(verdict(&mut tx, "a@other.example").await.unwrap(), None);

        // Moving an entry to the other list, and taking it off.
        set(&mut tx, u.id, "@shop.example", "allow").await.unwrap();
        assert!(matching(&mut tx, "block", "inbox", &all).await.unwrap().is_empty());
        assert!(remove(&mut tx, "@SHOP.example").await.unwrap());
        assert!(!remove(&mut tx, "@shop.example").await.unwrap());
        assert_eq!(list(&mut tx).await.unwrap().len(), 2);
    }

    #[test]
    fn patterns() {
        assert_eq!(normalize(" <Promo@Shop.Example> ").as_deref(), Some("promo@shop.example"));
        assert_eq!(normalize("@Shop.Example").as_deref(), Some("@shop.example"));
        for bad in ["shop.example", "@", "@localhost", "a b@x.example", "@x..example", "a@b@c.example", "@sh_op.example", "%@x.example,"] {
            assert_eq!(normalize(bad), None, "{bad}");
        }
    }
}
