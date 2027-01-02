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
    /// In the address book (added, edited or imported by the user), not
    /// only picked up from mail.
    pub saved: bool,
    /// Other addresses of the same person. The counts of [`book`] include
    /// them.
    pub others: Vec<String>,
}

/// In a query on `contacts c`: `c` is listed under this other contact.
const HAS_MAIN: &str = "EXISTS (SELECT 1 FROM contacts m WHERE m.user_id = c.user_id AND m.email = c.main AND NOT m.hidden)";

/// Counts a newly imported message: its recipients when the user sent it,
/// else its sender.
pub async fn record(tx: &mut Tx, user: UserId, msg: &NewMessage) -> Result<()> {
    let from = msg.from_addr.to_lowercase();
    let own: Vec<String> = crate::accounts::own_addresses(tx).await?;
    let is_own = |a: &str| own.iter().any(|o| o == a);
    if is_own(&from) {
        // An out-of-office reply makes nobody known.
        if msg.automatic {
            return Ok(());
        }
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
             name = CASE WHEN NOT contacts.name_locked AND $3 <> ''
                          AND (contacts.last_at IS NULL OR $5 IS NULL OR $5 >= contacts.last_at)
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
        "SELECT email, name, sent_count, recv_count, last_at, saved FROM contacts c
         WHERE NOT hidden
           -- Another address of someone only when their main one does not match.
           AND NOT EXISTS (SELECT 1 FROM contacts m WHERE m.user_id = c.user_id AND m.email = c.main AND NOT m.hidden
               AND (m.email LIKE $1 || '%' OR (' ' || lower(unaccent(m.name))) LIKE '% ' || unaccent($1) || '%'))
           AND (email LIKE $1 || '%' OR (' ' || lower(unaccent(name))) LIKE '% ' || unaccent($1) || '%')
           AND (sent_count > 0 OR saved OR email !~ '^(no-?reply|do-?not-?reply|notifications?|mailer-daemon|bounces?)[@+.-]')
         ORDER BY sent_count > 0 OR saved DESC,
                  ln(1 + 5 * sent_count + recv_count)
                    - extract(epoch FROM now() - coalesce(last_at, now() - interval '5 years')) / (180 * 86400) DESC,
                  email
         LIMIT $2",
    )
    .bind(&pat)
    .bind(limit.clamp(1, 20))
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.iter().map(row_to_contact).collect())
}

/// Those of `emails` that are in some mail or in the address book.
pub async fn known(tx: &mut Tx, emails: &[String]) -> Result<Vec<String>> {
    let low: Vec<String> = emails.iter().map(|e| e.to_lowercase()).collect();
    Ok(sqlx::query_scalar(
        "SELECT lower(email) FROM contacts WHERE lower(email) = ANY($1)
         UNION SELECT email FROM own_addresses WHERE email = ANY($1)
         -- Others who got the same mail are no contacts yet.
         UNION SELECT lower(a) FROM messages, unnest(to_addrs || cc_addrs) AS a WHERE lower(a) = ANY($1)",
    )
    .bind(low)
    .fetch_all(&mut **tx)
    .await?)
}

/// Those of `emails` (lower case) the user has written to, or their own.
pub async fn written_to(tx: &mut Tx, emails: &[String]) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT email FROM contacts WHERE email = ANY($1) AND sent_count > 0
         UNION SELECT email FROM own_addresses WHERE email = ANY($1)",
    )
    .bind(emails)
    .fetch_all(&mut **tx)
    .await?)
}

fn row_to_contact(r: &sqlx::postgres::PgRow) -> Contact {
    Contact {
        email: r.get("email"),
        name: r.get("name"),
        sent_count: r.get("sent_count"),
        recv_count: r.get("recv_count"),
        last_at: r.get("last_at"),
        saved: r.get("saved"),
        others: r.try_get("others").unwrap_or_default(),
    }
}

/// Which contacts [`book`] lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Book {
    /// Everyone the user wrote to or heard from; saved and written-to first.
    Everyone,
    Saved,
    /// People the user wrote to, the most often first.
    WrittenTo,
}

/// One page of the address book (hidden contacts left out), matching `q` in
/// the address or name.
pub async fn book(tx: &mut Tx, q: &str, which: Book, limit: i64, offset: i64) -> Result<Vec<Contact>> {
    let q = q.trim().to_lowercase();
    let pat: String = q.chars().flat_map(|c| if matches!(c, '%' | '_' | '\\') { vec!['\\', c] } else { vec![c] }).collect();
    let rows = sqlx::query(&format!(
        "WITH parts AS (
             SELECT main, array_agg(email ORDER BY email) AS others, sum(sent_count)::int AS sent, sum(recv_count)::int AS recv,
                    max(last_at) AS last, bool_or(saved) AS saved, string_agg(email || ' ' || lower(unaccent(name)), ' ') AS words
             FROM contacts WHERE main IS NOT NULL AND NOT hidden GROUP BY main
         ), people AS (
             SELECT c.email, c.name, c.sent_count + coalesce(p.sent, 0) AS sent_count, c.recv_count + coalesce(p.recv, 0) AS recv_count,
                    greatest(c.last_at, p.last) AS last_at, c.saved OR coalesce(p.saved, false) AS saved,
                    coalesce(p.others, '{{}}') AS others, p.words
             FROM contacts c LEFT JOIN parts p ON p.main = c.email
             WHERE NOT c.hidden AND (c.main IS NULL OR NOT {HAS_MAIN})
         )
         SELECT * FROM people
         WHERE (saved OR NOT $2) AND (sent_count > 0 OR NOT $5)
           AND ($1 = '' OR email LIKE '%' || $1 || '%' OR lower(unaccent(name)) LIKE '%' || unaccent($1) || '%'
                OR words LIKE '%' || unaccent($1) || '%')
         ORDER BY CASE WHEN $5 THEN sent_count END DESC, saved OR sent_count > 0 DESC, lower(coalesce(nullif(name, ''), email)), email
         LIMIT $3 OFFSET $4"
    ))
    .bind(&pat)
    .bind(which == Book::Saved)
    .bind(limit.clamp(1, 500))
    .bind(offset.max(0))
    .bind(which == Book::WrittenTo)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.iter().map(row_to_contact).collect())
}

/// Adds an address to the address book, or renames it. A non-empty `name`
/// is kept against display names in later mail; an empty one hands the
/// name back to mail. Brings a hidden address back.
pub async fn save(tx: &mut Tx, user: UserId, email: &str, name: &str) -> Result<Contact> {
    let email = email.trim().to_lowercase();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let r = sqlx::query(
        "INSERT INTO contacts (user_id, email, name, saved, name_locked) VALUES ($1, $2, $3, true, $3 <> '')
         ON CONFLICT (user_id, email) DO UPDATE SET
             name = CASE WHEN $3 <> '' THEN $3 ELSE contacts.name END,
             name_locked = $3 <> '', saved = true, hidden = false
         RETURNING email, name, sent_count, recv_count, last_at, saved",
    )
    .bind(user.0)
    .bind(&email)
    .bind(&name)
    .fetch_one(&mut **tx)
    .await?;
    Ok(row_to_contact(&r))
}

/// Leaves an address in the book as one that is only known from mail.
pub async fn unsave(tx: &mut Tx, email: &str) -> Result<()> {
    sqlx::query("UPDATE contacts SET saved = false, name_locked = false WHERE email = $1").bind(email).execute(&mut **tx).await?;
    Ok(())
}

/// The other addresses of the person whose main address is `email`.
pub async fn others(tx: &mut Tx, email: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar("SELECT email FROM contacts WHERE main = lower($1) AND NOT hidden ORDER BY email")
        .bind(email.trim())
        .fetch_all(&mut **tx)
        .await?)
}

/// Makes `others` the other addresses of the person at `email`, a contact
/// already saved. Those left out stand on their own again; those that had
/// others bring them along. The user's own addresses are skipped.
pub async fn set_others(tx: &mut Tx, user: UserId, email: &str, others: &[String]) -> Result<()> {
    let main = email.trim().to_lowercase();
    let list: Vec<String> = others.iter().map(|o| o.trim().to_lowercase()).filter(|o| *o != main).collect();
    sqlx::query("UPDATE contacts SET main = NULL WHERE email = $1 OR (main = $1 AND email <> ALL($2))")
        .bind(&main)
        .bind(&list)
        .execute(&mut **tx)
        .await?;
    sqlx::query("UPDATE contacts SET main = $1 WHERE main = ANY($2)").bind(&main).bind(&list).execute(&mut **tx).await?;
    sqlx::query(
        "INSERT INTO contacts (user_id, email, main)
         SELECT $1, o, $2 FROM (SELECT DISTINCT unnest($3::text[]) AS o) l
         WHERE o NOT IN (SELECT email FROM own_addresses)
         ON CONFLICT (user_id, email) DO UPDATE SET main = $2, hidden = false",
    )
    .bind(user.0)
    .bind(&main)
    .bind(&list)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Lists `emails` under the first of them, or under who that one is listed
/// under. Those the user has joined already, to anyone, stay as they are.
pub async fn join(tx: &mut Tx, emails: &[String]) -> Result<()> {
    let Some(first) = emails.first() else { return Ok(()) };
    sqlx::query(
        "WITH target AS (SELECT coalesce((SELECT main FROM contacts WHERE email = $1), $1) AS email)
         UPDATE contacts c SET main = t.email FROM target t
         WHERE c.email = ANY($2) AND c.email <> t.email AND c.main IS NULL
           AND NOT EXISTS (SELECT 1 FROM contacts o WHERE o.main = c.email)
           AND c.email NOT IN (SELECT email FROM own_addresses)",
    )
    .bind(first)
    .bind(emails)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Contacts that look like one person: the same full name, whatever the
/// order of its words. Only among those the user wrote to or saved. A
/// stranger with a friend's name is what the trust score warns of, and must
/// not be offered as that friend. The most used address comes first.
pub async fn duplicates(tx: &mut Tx) -> Result<Vec<Vec<Contact>>> {
    let rows = sqlx::query(&format!(
        "SELECT email, name, sent_count, recv_count, last_at, saved, lower(unaccent(name)) AS key,
                coalesce((SELECT array_agg(o.email ORDER BY o.email) FROM contacts o WHERE o.user_id = c.user_id AND o.main = c.email AND NOT o.hidden), '{{}}') AS others
         FROM contacts c
         WHERE NOT hidden AND (sent_count > 0 OR saved) AND trim(name) LIKE '% %' AND name NOT LIKE '%@%'
           AND (main IS NULL OR NOT {HAS_MAIN})
         ORDER BY sent_count DESC, recv_count DESC, email"
    ))
    .fetch_all(&mut **tx)
    .await?;
    let mut same: std::collections::BTreeMap<String, Vec<Contact>> = Default::default();
    for r in &rows {
        let key: String = r.get("key");
        let mut words: Vec<&str> = key.split_whitespace().collect();
        words.sort_unstable();
        same.entry(words.join(" ")).or_default().push(row_to_contact(r));
    }
    Ok(same.into_values().filter(|l| l.len() > 1).collect())
}

/// Takes an address out of the address book and suggestions (the counts
/// stay, so writing to it again brings it back), with the others of the
/// same person.
pub async fn hide(tx: &mut Tx, user: UserId, email: &str) -> Result<()> {
    sqlx::query("UPDATE contacts SET hidden = true, saved = false, name_locked = false, main = NULL WHERE main = lower($1)")
        .bind(email.trim())
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "INSERT INTO contacts (user_id, email, hidden) VALUES ($1, lower($2), true)
         ON CONFLICT (user_id, email) DO UPDATE SET hidden = true, saved = false, name_locked = false, main = NULL",
    )
    .bind(user.0)
    .bind(email.trim())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The user wrote to this address, or has it in the address book.
pub async fn is_known(tx: &mut Tx, email: &str) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM contacts WHERE email = lower($1) AND (sent_count > 0 OR saved))")
        .bind(email)
        .fetch_one(&mut **tx)
        .await?)
}

/// What the address book says about a sender, for the trust score.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SenderFacts {
    /// The address is one of the user's accounts.
    pub own: bool,
    /// Times the user wrote to it.
    pub sent_count: i64,
    /// Messages received from it, this one included.
    pub recv_count: i64,
    /// Another address the user wrote to under this same display name,
    /// unless the user said that both are one person.
    pub same_name_other_address: Option<String>,
    /// Domains the user has written to.
    pub known_domains: Vec<String>,
    /// The display name is the user's own name (or an address of theirs
    /// without its digits: "lucacraft" for lucacraft89@) on someone else's
    /// address: a classic way to look like a message to oneself.
    pub own_name: bool,
}

/// Looks the sender up (user transaction). `name` is only matched when it
/// reads as a person's full name (two words or more): "Info" or "Support"
/// are shared by too many senders to mean anything.
pub async fn sender_facts(tx: &mut Tx, email: &str, name: &str) -> Result<SenderFacts> {
    let email = email.trim().to_lowercase();
    let own: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM own_addresses WHERE email = $1)")
        .bind(&email)
        .fetch_one(&mut **tx)
        .await?;
    let counts: Option<(i32, i32)> = sqlx::query_as("SELECT sent_count, recv_count FROM contacts WHERE email = $1")
        .bind(&email)
        .fetch_optional(&mut **tx)
        .await?;
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let same_name_other_address = if name.split_whitespace().count() >= 2 && !name.contains('@') {
        sqlx::query_scalar(
            "SELECT email FROM contacts WHERE sent_count > 0 AND email <> $1
               AND lower(regexp_replace(trim(name), '\\s+', ' ', 'g')) = lower($2)
               AND coalesce(main, email) <> coalesce((SELECT main FROM contacts WHERE email = $1), $1)
             ORDER BY sent_count DESC LIMIT 1",
        )
        .bind(&email)
        .bind(&name)
        .fetch_optional(&mut **tx)
        .await?
    } else {
        None
    };
    let known_domains: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT lower(split_part(email, '@', 2)) FROM contacts WHERE sent_count > 0 AND email LIKE '%@%' LIMIT 5000",
    )
    .fetch_all(&mut **tx)
    .await?;
    // Single words only from an address ("lucacraft"): a first name alone
    // ("Luca") is shared by too many people.
    let own_name = !own
        && !name.is_empty()
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (
                 SELECT 1 FROM (
                     SELECT display_name AS n FROM accounts
                     UNION ALL SELECT display_name FROM users WHERE id = nullif(current_setting('mailmux.user_id', true), '')::uuid
                 ) d WHERE position(' ' in trim(n)) > 0 AND lower(regexp_replace(trim(n), '\\s+', ' ', 'g')) = lower($1)
                 UNION ALL
                 SELECT 1 FROM own_addresses a,
                     LATERAL (VALUES (split_part(lower(a.email), '@', 1)),
                                     (regexp_replace(split_part(lower(a.email), '@', 1), '[0-9._-]+$', ''))) l(n)
                 WHERE length(l.n) >= 5 AND l.n = lower($1))",
        )
        .bind(&name)
        .fetch_one(&mut **tx)
        .await?;
    let (sent, recv) = counts.unwrap_or_default();
    Ok(SenderFacts {
        own,
        sent_count: sent.into(),
        recv_count: recv.into(),
        same_name_other_address,
        known_domains,
        own_name,
    })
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
            put("marta@example.org", "Marta", &[&me, "Third@example.org"], &[]),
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

        let asked = ["THIRD@example.org", "marta@example.org", "made-up@example.org", me.as_str()].map(String::from);
        let mut got = known(&mut tx, &asked).await.unwrap();
        got.sort();
        assert_eq!(got, ["marta@example.org", me.as_str(), "third@example.org"]);

        // Sender facts for the trust score.
        let f = sender_facts(&mut tx, "Mario@example.org", "").await.unwrap();
        assert_eq!((f.own, f.sent_count, f.recv_count), (false, 1, 1));
        assert_eq!(f.known_domains, ["example.org"]);
        let f = sender_facts(&mut tx, "mario.rossi.80@gmail.example", "mario  ROSSI").await.unwrap();
        assert_eq!((f.sent_count, f.same_name_other_address.as_deref()), (0, Some("mario@example.org")));
        // One word is not a full name; the user is their own.
        assert_eq!(sender_facts(&mut tx, "x@y.example", "Maria").await.unwrap().same_name_other_address, None);
        assert!(sender_facts(&mut tx, &me.to_uppercase(), "Me").await.unwrap().own);
        // The user's own address, minus its digits, as someone else's name.
        let local = me.split('@').next().unwrap().to_string();
        assert!(sender_facts(&mut tx, "scam@gmail.example", &local).await.unwrap().own_name);
        assert!(!sender_facts(&mut tx, "scam@gmail.example", "Mario").await.unwrap().own_name);
        assert!(!sender_facts(&mut tx, &me, &local).await.unwrap().own_name);

        // Written to: not who only wrote, the most often first.
        sqlx::query("UPDATE contacts SET sent_count = 5 WHERE email = 'mario@example.org'").execute(&mut *tx).await.unwrap();
        let to: Vec<String> = book(&mut tx, "", Book::WrittenTo, 10, 0).await.unwrap().into_iter().map(|c| c.email).collect();
        assert_eq!(to, ["mario@example.org", "maria@example.org"]);
        sqlx::query("UPDATE contacts SET sent_count = 1 WHERE email = 'mario@example.org'").execute(&mut *tx).await.unwrap();

        hide(&mut tx, u.id, "Marta@example.org").await.unwrap();
        assert_eq!(suggest(&mut tx, "mar", 10).await.unwrap().len(), 2);

        // The address book: saving names a contact for good, later mail
        // does not rename it; an empty name hands it back to mail.
        let c = save(&mut tx, u.id, " Mario@Example.org ", "  Zio   Mario ").await.unwrap();
        assert_eq!((c.email.as_str(), c.name.as_str(), c.saved, c.sent_count), ("mario@example.org", "Zio Mario", true, 1));
        let later = put("mario@example.org", "Mario R.", &[me.as_str()], &[]);
        ingest(&mut tx, u.id, acc.id, "INBOX\u{1F}1\u{1F}50", &[], &Flags::default(), &later).await.unwrap();
        let book_all = book(&mut tx, "", Book::Everyone, 100, 0).await.unwrap();
        assert_eq!(book_all.iter().find(|c| c.email == "mario@example.org").unwrap().name, "Zio Mario");
        assert!(book_all.iter().all(|c| c.email != "marta@example.org"), "hidden stays out");
        // A new address, saved only; search by name ignores accents and case.
        save(&mut tx, u.id, "nicolo@example.net", "Nicolò Ferri").await.unwrap();
        let saved: Vec<String> = book(&mut tx, "", Book::Saved, 100, 0).await.unwrap().into_iter().map(|c| c.email).collect();
        assert_eq!(saved, ["nicolo@example.net", "mario@example.org"]);
        assert_eq!(book(&mut tx, "NICOLO", Book::Everyone, 100, 0).await.unwrap()[0].email, "nicolo@example.net");
        assert_eq!(suggest(&mut tx, "nic", 10).await.unwrap()[0].name, "Nicolò Ferri");
        // Saving a hidden address brings it back; hiding drops it from the book.
        save(&mut tx, u.id, "marta@example.org", "").await.unwrap();
        assert!(book(&mut tx, "marta", Book::Saved, 10, 0).await.unwrap()[0].saved);
        hide(&mut tx, u.id, "nicolo@example.net").await.unwrap();
        assert!(book(&mut tx, "nicolo", Book::Everyone, 10, 0).await.unwrap().is_empty());

        // One person, several addresses. A stranger with the name is no
        // duplicate.
        save(&mut tx, u.id, "mario@example.org", "Mario Rossi").await.unwrap();
        save(&mut tx, u.id, "m.rossi@work.example", "Rossi Mario").await.unwrap();
        let fake = put("mario@fake.example", "Mario Rossi", &[me.as_str()], &[]);
        ingest(&mut tx, u.id, acc.id, "INBOX\u{1F}1\u{1F}60", &[], &Flags::default(), &fake).await.unwrap();
        let d = duplicates(&mut tx).await.unwrap();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].iter().map(|c| c.email.as_str()).collect::<Vec<_>>(), ["mario@example.org", "m.rossi@work.example"]);
        let list = ["M.Rossi@work.example", "rossi@old.example", me.as_str(), "mario@example.org"].map(String::from);
        set_others(&mut tx, u.id, "mario@example.org", &list).await.unwrap();
        assert!(duplicates(&mut tx).await.unwrap().is_empty());
        assert_eq!(others(&mut tx, "Mario@example.org").await.unwrap(), ["m.rossi@work.example", "rossi@old.example"]);
        for q in ["rossi@old", "mario"] {
            let b = book(&mut tx, q, Book::Saved, 10, 0).await.unwrap();
            assert_eq!((b.len(), b[0].email.as_str(), b[0].others.len()), (1, "mario@example.org", 2), "{q}");
        }
        // Joining leaves alone what the user joined, and who has others.
        let addr = |l: &[&str]| l.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        for a in ["p1@y.example", "p2@y.example"] {
            save(&mut tx, u.id, a, "Pia").await.unwrap();
        }
        join(&mut tx, &addr(&["p1@y.example", "p2@y.example", "m.rossi@work.example", "mario@example.org", me.as_str()])).await.unwrap();
        assert_eq!(others(&mut tx, "p1@y.example").await.unwrap(), ["p2@y.example"]);
        assert_eq!(others(&mut tx, "mario@example.org").await.unwrap().len(), 2);
        save(&mut tx, u.id, "p3@y.example", "Pia").await.unwrap();
        join(&mut tx, &addr(&["p2@y.example", "p1@y.example", "p3@y.example"])).await.unwrap();
        assert_eq!(others(&mut tx, "p1@y.example").await.unwrap(), ["p2@y.example", "p3@y.example"]);
        hide(&mut tx, u.id, "p1@y.example").await.unwrap();
        // Suggested once by name; by its own address when only that matches.
        let hits = |l: Vec<Contact>| l.into_iter().map(|c| c.email).collect::<Vec<_>>();
        assert_eq!(hits(suggest(&mut tx, "rossi", 10).await.unwrap()), ["mario@example.org", "mario@fake.example"]);
        assert_eq!(hits(suggest(&mut tx, "m.rossi", 10).await.unwrap()), ["m.rossi@work.example"]);
        // The person's other address raises no alarm, a stranger's does.
        assert_eq!(sender_facts(&mut tx, "rossi@old.example", "Mario Rossi").await.unwrap().same_name_other_address, None);
        assert!(sender_facts(&mut tx, "mario@fake.example", "Mario Rossi").await.unwrap().same_name_other_address.is_some());
        // Another main address takes the rest along; one left out is free.
        set_others(&mut tx, u.id, "m.rossi@work.example", &["mario@example.org".into()]).await.unwrap();
        assert_eq!(others(&mut tx, "m.rossi@work.example").await.unwrap(), ["mario@example.org", "rossi@old.example"]);
        assert!(others(&mut tx, "mario@example.org").await.unwrap().is_empty());
        set_others(&mut tx, u.id, "m.rossi@work.example", &["mario@example.org".into()]).await.unwrap();
        assert_eq!(others(&mut tx, "m.rossi@work.example").await.unwrap(), ["mario@example.org"]);
        hide(&mut tx, u.id, "m.rossi@work.example").await.unwrap();
        assert!(book(&mut tx, "mario@example", Book::Everyone, 10, 0).await.unwrap().is_empty());
    }
}

