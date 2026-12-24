//! A spam filter that learns from the user's own mail (see migration 0036).
//!
//! The examples are the mailboxes themselves: mail in a Spam folder is
//! spam, mail the user read and kept is not. So a report counts wherever it
//! was made, also in another mail program, and taking it back does too.
//! The words are those of the search index; how likely each one makes spam
//! and how they add up is Robinson's and Fisher's method, as in SpamBayes.

use mailmux_core::{AccountId, UserId};
use serde::Serialize;
use uuid::Uuid;

use crate::{Result, Tx};

/// Examples needed before the filter moves anything.
pub const MIN_SPAM: i64 = 20;
pub const MIN_HAM: i64 = 50;
/// Newest examples learned from.
const SAMPLE_SPAM: i64 = 2000;
const SAMPLE_HAM: i64 = 4000;
/// Scores run from 0 (certainly wanted) to 1 (certainly spam). Strict:
/// spam in the inbox is a nuisance, real mail in Spam a loss.
const SPAM_SCORE: f64 = 0.99;
/// Words that say most about a message; the rest is noise.
const MAX_WORDS: usize = 150;

const IS_SPAM: &str = "NOT m.spam_filtered AND EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
    WHERE mm.message_id = m.id AND mb.role = 'spam')";
/// Unread mail in the inbox may be spam nobody reported yet.
const IS_HAM: &str = "(m.is_seen OR m.is_flagged OR m.is_answered OR m.spam_filtered)
    AND EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                WHERE mm.message_id = m.id AND mb.role IN ('inbox', 'archive', 'custom'))
    AND NOT EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                    WHERE mm.message_id = m.id AND mb.role IN ('spam', 'trash', 'sent', 'drafts'))";
/// The words of message `m`, each once.
const WORDS: &str = "SELECT DISTINCT w FROM unnest(tsvector_to_array(coalesce(m.search_tsv, ''::tsvector))
    || ARRAY['from:' || split_part(m.from_addr, '@', 2), 'category:' || coalesce(m.category, '')]) w
    WHERE length(w) BETWEEN 2 AND 60";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Status {
    /// Examples in the user's mail now.
    pub spam: i64,
    pub other: i64,
    pub spam_needed: i64,
    pub other_needed: i64,
    /// Enough of both: new mail is filtered.
    pub ready: bool,
}

pub async fn status(tx: &mut Tx) -> Result<Status> {
    let count = |cond: &str, max: i64| format!("(SELECT count(*) FROM (SELECT 1 FROM messages m WHERE {cond} LIMIT {max}) x)");
    let (spam, other): (i64, i64) =
        sqlx::query_as(&format!("SELECT {}, {}", count(IS_SPAM, SAMPLE_SPAM), count(IS_HAM, SAMPLE_HAM))).fetch_one(&mut **tx).await?;
    let ready = spam >= MIN_SPAM && other >= MIN_HAM;
    Ok(Status { spam, other, spam_needed: MIN_SPAM, other_needed: MIN_HAM, ready })
}

/// Switches the filter for one account.
pub async fn set_enabled(tx: &mut Tx, account: AccountId, on: bool) -> Result<()> {
    sqlx::query("UPDATE accounts SET spam_filter = $2 WHERE id = $1").bind(account.0).bind(on).execute(&mut **tx).await?;
    Ok(())
}

/// Users with the filter on (system transaction).
pub async fn users(tx: &mut Tx) -> Result<Vec<UserId>> {
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT DISTINCT user_id FROM accounts WHERE spam_filter").fetch_all(&mut **tx).await?;
    Ok(ids.into_iter().map(UserId).collect())
}

/// Learns again when the user judged mail since the last time, or a day
/// passed. Returns whether it did.
pub async fn learn(tx: &mut Tx, user: UserId) -> Result<bool> {
    // Reports and rescued messages; which ones, not only how many.
    let verdicts: i64 = sqlx::query_scalar(&format!(
        "SELECT coalesce(sum(hashtext(m.id::text)::bigint), 0)::bigint FROM messages m
         WHERE ({IS_SPAM}) OR (m.spam_filtered AND {IS_HAM})"
    ))
    .fetch_one(&mut **tx)
    .await?;
    let fresh: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM spam_models WHERE user_id = $1 AND verdicts = $2 AND built_at > now() - interval '1 day')",
    )
    .bind(user.0)
    .bind(verdicts)
    .fetch_one(&mut **tx)
    .await?;
    if fresh {
        return Ok(false);
    }
    sqlx::query("DELETE FROM spam_words WHERE user_id = $1").bind(user.0).execute(&mut **tx).await?;
    // A word seen once says nothing yet.
    let (spam, ham): (i64, i64) = sqlx::query_as(&format!(
        "WITH spam AS (SELECT m.id FROM messages m WHERE {IS_SPAM} ORDER BY m.date DESC NULLS LAST LIMIT {SAMPLE_SPAM}),
              ham AS (SELECT m.id FROM messages m WHERE {IS_HAM} ORDER BY m.date DESC NULLS LAST LIMIT {SAMPLE_HAM}),
              sample AS (SELECT id, 1 AS s FROM spam UNION ALL SELECT id, 0 FROM ham),
              words AS (
                  INSERT INTO spam_words (user_id, word, spam, ham)
                  SELECT $1, w.w, sum(s), count(*) - sum(s)
                  FROM sample JOIN messages m USING (id), LATERAL ({WORDS}) w
                  GROUP BY w.w HAVING count(*) >= 2)
         SELECT (SELECT count(*) FROM spam), (SELECT count(*) FROM ham)"
    ))
    .bind(user.0)
    .fetch_one(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO spam_models (user_id, spam, ham, verdicts) VALUES ($1, $2, $3, $4)
         ON CONFLICT (user_id) DO UPDATE SET spam = $2, ham = $3, verdicts = $4, built_at = now()",
    )
    .bind(user.0)
    .bind(spam as i32)
    .bind(ham as i32)
    .bind(verdicts)
    .execute(&mut **tx)
    .await?;
    Ok(true)
}

/// Of `ids`, the messages to move to Spam: in the inbox of an account with
/// the filter on, from nobody the user knows, and scored as spam. Mail that
/// says it is from someone known but is likely forged gets no such pass.
pub async fn detect(tx: &mut Tx, ids: &[Uuid]) -> Result<Vec<Uuid>> {
    let model: Option<(i32, i32)> = sqlx::query_as("SELECT spam, ham FROM spam_models WHERE spam >= $1 AND ham >= $2")
        .bind(MIN_SPAM as i32)
        .bind(MIN_HAM as i32)
        .fetch_optional(&mut **tx)
        .await?;
    let Some((spam, ham)) = model else { return Ok(Vec::new()) };
    let candidates: Vec<Uuid> = sqlx::query_scalar(
        "SELECT m.id FROM messages m JOIN accounts a ON a.id = m.account_id
         WHERE m.id = ANY($1) AND a.spam_filter
           AND EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                       WHERE mm.message_id = m.id AND mb.role = 'inbox')
           AND NOT EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                           WHERE mm.message_id = m.id AND mb.role = 'sent')
           AND (SELECT s.kind FROM sender_lists s WHERE mm_sender_match(s.pattern, m.from_addr)
                ORDER BY left(s.pattern, 1) = '@', length(s.pattern) DESC LIMIT 1) IS DISTINCT FROM 'allow'
           AND (m.trust = 'suspicious' OR NOT (
                EXISTS (SELECT 1 FROM contacts c WHERE c.email = m.from_addr AND (c.sent_count > 0 OR c.saved))
                OR EXISTS (SELECT 1 FROM accounts o WHERE lower(o.email) = m.from_addr)))
           -- An answer to the user's own mail.
           AND NOT EXISTS (SELECT 1 FROM messages p JOIN message_mailboxes mm ON mm.message_id = p.id
                           JOIN mailboxes mb ON mb.id = mm.mailbox_id AND mb.role = 'sent'
                           WHERE p.message_id_hdr = ANY(m.in_reply_to))",
    )
    .bind(ids)
    .fetch_all(&mut **tx)
    .await?;
    let mut out = Vec::new();
    for id in candidates {
        let words: Vec<(i32, i32)> = sqlx::query_as(&format!(
            "SELECT spam, ham FROM spam_words WHERE word = ANY(ARRAY(SELECT w.w FROM messages m, LATERAL ({WORDS}) w WHERE m.id = $1))"
        ))
        .bind(id)
        .fetch_all(&mut **tx)
        .await?;
        if score(&words, spam, ham) >= SPAM_SCORE {
            out.push(id);
        }
    }
    Ok(out)
}

/// Whether the filter (`true`) or the user called these spam.
pub async fn mark_filtered(tx: &mut Tx, ids: &[Uuid], filtered: bool) -> Result<()> {
    sqlx::query("UPDATE messages SET spam_filtered = $2 WHERE id = ANY($1)").bind(ids).bind(filtered).execute(&mut **tx).await?;
    Ok(())
}

pub async fn is_filtered(tx: &mut Tx, id: Uuid) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT spam_filtered FROM messages WHERE id = $1").bind(id).fetch_optional(&mut **tx).await?.unwrap_or(false))
}

/// `words`: in how many spam and other examples each word of the message
/// was, out of `spam` and `ham` examples.
fn score(words: &[(i32, i32)], spam: i32, ham: i32) -> f64 {
    // A rare word counts as if also seen this often without saying anything.
    const PRIOR: f64 = 0.45;
    let mut p: Vec<f64> = words
        .iter()
        .map(|&(s, h)| {
            let (rs, rh) = (f64::from(s) / f64::from(spam.max(1)), f64::from(h) / f64::from(ham.max(1)));
            let n = f64::from(s + h);
            (PRIOR * 0.5 + n * (rs / (rs + rh).max(f64::MIN_POSITIVE))) / (PRIOR + n)
        })
        .filter(|p| (p - 0.5).abs() >= 0.1)
        .collect();
    if p.is_empty() {
        return 0.5;
    }
    p.sort_by(|a, b| (b - 0.5).abs().total_cmp(&(a - 0.5).abs()));
    p.truncate(MAX_WORDS);
    let not_spam = chi2q(-2.0 * p.iter().map(|p| p.ln()).sum::<f64>(), p.len());
    let not_ham = chi2q(-2.0 * p.iter().map(|p| (1.0 - p).ln()).sum::<f64>(), p.len());
    (1.0 + not_spam - not_ham) / 2.0
}

/// Chance that chi-squared with 2n degrees of freedom is at least `x`.
fn chi2q(x: f64, n: usize) -> f64 {
    let m = x / 2.0;
    // In logarithms: e^-m alone would be 0 for a long message.
    let mut term = -m;
    let mut sum = term.exp();
    for i in 1..n {
        term += (m / i as f64).ln();
        sum += term.exp();
    }
    sum.min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{ingest, move_local, NewMessage};
    use crate::users::{NewUser, Role};
    use crate::{accounts, contacts, testutil};
    use mailmux_core::{Flags, MailboxId, MailboxRole, MessageId, ProviderKind, RemoteMailbox};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn learns_from_the_mailboxes() {
        let store = testutil::store().await;
        let email = format!("f{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "F", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "f@x.example", "", b"c").await.unwrap();
        let mb = |r: &str, role| RemoteMailbox { remote_id: r.into(), name: r.into(), role, delimiter: None, selectable: true };
        accounts::sync_mailboxes(&mut tx, u.id, acc.id, &[mb("INBOX", MailboxRole::Inbox), mb("Junk", MailboxRole::Spam)]).await.unwrap();
        let boxes = accounts::list_mailboxes(&mut tx, Some(acc.id)).await.unwrap();
        let id_of = |role: &str| -> MailboxId { boxes.iter().find(|b| b.role == role).unwrap().id };
        let (inbox, junk) = (id_of("inbox"), id_of("spam"));
        let mut n = 0;
        let mut put = async |tx: &mut Tx, from: &str, mb: &str, seen: bool, text: &str| {
            n += 1;
            let m = NewMessage {
                blob_hash: format!("f{n}"),
                message_id_hdr: Some(format!("<f{n}@x>")),
                from_addr: from.into(),
                body_text: text.into(),
                ..Default::default()
            };
            let flags = Flags { seen, ..Default::default() };
            ingest(tx, u.id, acc.id, &format!("{mb}\u{1F}1\u{1F}{n}"), &[mb.into()], &flags, &m).await.unwrap().message_id.0
        };
        const BAD: &str = "cheap pills casino winner lottery prize bonus credit viagra unsubscribe";
        const GOOD: &str = "riunione progetto domani relazione esame lezione gruppo appunti orario aula";
        for i in 0..19 {
            put(&mut tx, &format!("a{i}@bad.example"), "Junk", false, BAD).await;
        }
        for i in 0..60 {
            put(&mut tx, &format!("b{i}@good.example"), "INBOX", true, GOOD).await;
        }
        // Unread mail in the inbox is no example, and 19 reports are too few.
        let spam = put(&mut tx, "new@else.example", "INBOX", false, BAD).await;
        assert!(learn(&mut tx, u.id).await.unwrap());
        let s = status(&mut tx).await.unwrap();
        assert_eq!((s.spam, s.other, s.ready), (19, 60, false));
        set_enabled(&mut tx, acc.id, true).await.unwrap();
        assert!(detect(&mut tx, &[spam]).await.unwrap().is_empty());

        put(&mut tx, "a@bad.example", "Junk", false, BAD).await;
        assert!(learn(&mut tx, u.id).await.unwrap());
        assert!(!learn(&mut tx, u.id).await.unwrap(), "nothing new");
        let good = put(&mut tx, "other@else.example", "INBOX", false, GOOD).await;
        let friend = put(&mut tx, "friend@else.example", "INBOX", false, BAD).await;
        let allowed = put(&mut tx, "x@allowed.example", "INBOX", false, BAD).await;
        contacts::save(&mut tx, u.id, "friend@else.example", "Friend").await.unwrap();
        crate::senders::set(&mut tx, u.id, "@allowed.example", "allow").await.unwrap();
        let all = [spam, good, friend, allowed];
        assert_eq!(detect(&mut tx, &all).await.unwrap(), [spam]);
        // A forged friend gets no pass.
        sqlx::query("UPDATE messages SET trust = 'suspicious' WHERE id = $1").bind(friend).execute(&mut *tx).await.unwrap();
        assert_eq!(detect(&mut tx, &all).await.unwrap().len(), 2);
        set_enabled(&mut tx, acc.id, false).await.unwrap();
        assert!(detect(&mut tx, &all).await.unwrap().is_empty());

        // Its own verdict teaches it nothing; the user's does.
        move_local(&mut tx, u.id, MessageId(spam), &[inbox], Some(junk)).await.unwrap();
        mark_filtered(&mut tx, &[spam], true).await.unwrap();
        assert!(is_filtered(&mut tx, spam).await.unwrap());
        assert!(!learn(&mut tx, u.id).await.unwrap());
        move_local(&mut tx, u.id, MessageId(spam), &[junk], Some(inbox)).await.unwrap();
        assert!(learn(&mut tx, u.id).await.unwrap());
        assert_eq!(status(&mut tx).await.unwrap().other, 61);
    }

    #[test]
    fn scores() {
        assert!((chi2q(2.0, 1) - (-1.0f64).exp()).abs() < 1e-9);
        assert_eq!(score(&[], 100, 100), 0.5);
        assert!(score(&[(50, 0); 10], 100, 100) > 0.99);
        assert!(score(&[(0, 50); 10], 100, 100) < 0.01);
        // Both kinds of evidence: undecided.
        let mixed = [[(50, 0); 10], [(0, 50); 10]].concat();
        assert!((score(&mixed, 100, 100) - 0.5).abs() < 0.1);
        // One rare word is not enough, and long messages stay finite.
        assert!(score(&[(2, 0)], 100, 100) < SPAM_SCORE);
        assert!(score(&vec![(1000, 0); 5000], 1000, 1000).is_finite());
    }
}
