//! Message ingest, provider-copy tracking, threads and the change feed.

use chrono::{DateTime, Utc};
use mailmux_core::{words, AccountId, BlobHash, Flags, MailboxId, MessageId, ThreadId, UserId};
use serde::Serialize;
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, StoreError, Tx};

/// Parsed fields of a message ready to store. Built by the server from
/// `mailmux-mime` output so the store stays independent of the parser.
#[derive(Debug, Clone, Default)]
pub struct NewMessage {
    pub blob_hash: String,
    pub size: i64,
    pub message_id_hdr: Option<String>,
    pub in_reply_to: Vec<String>,
    pub references: Vec<String>,
    pub subject: String,
    pub normalized_subject: String,
    pub from_addr: String,
    pub from_name: String,
    pub to_addrs: Vec<String>,
    pub cc_addrs: Vec<String>,
    pub bcc_addrs: Vec<String>,
    pub date: Option<DateTime<Utc>>,
    pub snippet: String,
    pub body_text: String,
    pub has_attachments: bool,
    pub attachment_names: Vec<String>,
    /// See `files.rs`; none when it is not known yet.
    pub files: Option<serde_json::Value>,
    /// Display names of recipients, `(address, name)`, for the address book only.
    pub recipient_names: Vec<(String, String)>,
    /// The receiving server reported a DMARC pass for the From domain.
    pub sender_verified: bool,
    /// Inbox category from the headers (`primary`, `updates`, ...).
    pub category: Option<String>,
    /// Sent by a machine (`Auto-Submitted`): it does not mean that the user
    /// wrote to anyone.
    pub automatic: bool,
    /// A one-time code to sign in or confirm with.
    pub code: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct IngestOutcome {
    pub message_id: MessageId,
    /// False when the message already existed (same Message-ID or same raw bytes)
    /// and only a new provider copy was recorded.
    pub created: bool,
    /// The message is the later state of a draft already here, whose content it took over.
    pub replaced: bool,
    /// The sender had used the Message-ID for another mail: stored without it.
    pub id_taken: bool,
}

/// Characters of a text that go into the search index.
const MAX_INDEXED: usize = 200_000;

/// Mail dated further apart than this is not the same, whatever its Message-ID:
/// copies keep the date of the original.
const SAME_MAIL_MINUTES: i64 = 10;

/// What a message with a Message-ID already here is to the one that has it.
#[derive(Debug, PartialEq)]
enum Known {
    /// A copy: in another folder or account, or through a mailing list.
    Copy,
    /// Mail programs keep the id of a draft while it is written and when it is sent.
    Later,
    /// Scanners, scripts and the like may give all their mail the same id.
    Other,
}

fn known(old: (&str, bool, Option<DateTime<Utc>>), new: (&str, bool, Option<DateTime<Utc>>)) -> Known {
    let ((old_hash, old_draft, old_date), (hash, draft, date)) = (old, new);
    let both = old_date.zip(date);
    match (old_draft, draft) {
        _ if old_hash == hash => Known::Copy,
        (true, true) if both.is_some_and(|(o, n)| n < o) => Known::Copy,
        (true, _) => Known::Later,
        // What is left of the draft of something sent.
        (false, true) => Known::Copy,
        (false, false) if both.is_some_and(|(o, n)| (n - o).num_minutes().abs() >= SAME_MAIL_MINUTES) => Known::Other,
        (false, false) => Known::Copy,
    }
}

pub(crate) async fn record_change(tx: &mut Tx, user: UserId, entity: &str, id: Uuid, op: &str) -> Result<()> {
    sqlx::query("INSERT INTO changes (user_id, entity, entity_id, op) VALUES ($1,$2,$3,$4)")
        .bind(user.0)
        .bind(entity)
        .bind(id)
        .bind(op)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Is a provider copy already known? Lets the sync engine skip fetching/parsing.
pub async fn copy_exists(tx: &mut Tx, account: AccountId, remote_id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM message_copies WHERE account_id = $1 AND remote_id = $2)")
        .bind(account.0)
        .bind(remote_id)
        .fetch_one(&mut **tx)
        .await?)
}

/// Store a message (or attach a new provider copy to an existing one) and set
/// its flags and mailbox memberships for this account.
pub async fn ingest(
    tx: &mut Tx,
    user: UserId,
    account: AccountId,
    remote_id: &str,
    mailboxes: &[String],
    flags: &Flags,
    msg: &NewMessage,
) -> Result<IngestOutcome> {
    sqlx::query("INSERT INTO blobs (user_id, hash, size) VALUES ($1,$2,$3) ON CONFLICT DO NOTHING")
        .bind(user.0)
        .bind(&msg.blob_hash)
        .bind(msg.size)
        .execute(&mut **tx)
        .await?;

    let draft = flags.draft
        || sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM mailboxes WHERE account_id = $1 AND remote_id = ANY($2) AND role = 'drafts')")
            .bind(account.0)
            .bind(mailboxes)
            .fetch_one(&mut **tx)
            .await?;
    let mut message_id_hdr = msg.message_id_hdr.as_deref();
    let mut existing: Option<Uuid> = None;
    let mut replaced = false;
    let mut leftover = false;
    if let Some(mid) = message_id_hdr {
        let old: Option<(Uuid, String, bool, Option<DateTime<Utc>>)> = sqlx::query_as(
            "SELECT m.id, m.blob_hash, m.is_draft OR EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                 WHERE mm.message_id = m.id AND mb.role = 'drafts'), m.date
             FROM messages m WHERE m.message_id_hdr = $1",
        )
        .bind(mid)
        .fetch_optional(&mut **tx)
        .await?;
        if let Some((id, hash, was_draft, date)) = old {
            match known((&hash, was_draft, date), (&msg.blob_hash, draft, msg.date)) {
                Known::Copy => {
                    existing = Some(id);
                    leftover = draft && !was_draft;
                }
                Known::Later => (existing, replaced) = (Some(id), true),
                Known::Other => message_id_hdr = None,
            }
        }
    }
    if message_id_hdr.is_none() {
        existing = sqlx::query_scalar("SELECT id FROM messages WHERE message_id_hdr IS NULL AND blob_hash = $1 LIMIT 1")
            .bind(&msg.blob_hash)
            .fetch_optional(&mut **tx)
            .await?;
    }

    let created = existing.is_none();
    let id = existing.unwrap_or_else(|| MessageId::new().0);
    if created || replaced {
        let indexed: String = msg.body_text.chars().take(MAX_INDEXED).collect();
        let parts = words::parts(&[&msg.subject, &msg.from_addr, &msg.from_name, &msg.attachment_names.join(" "), &indexed].map(|s| s.as_str()).join(" "));
        sqlx::query(
            "INSERT INTO messages (id, user_id, account_id, blob_hash, message_id_hdr, in_reply_to, references_hdr,
                subject, normalized_subject, from_addr, from_name, to_addrs, cc_addrs, bcc_addrs, date, size,
                snippet, has_attachments, attachment_names, sender_verified, category, files, code, search_tsv, parts_indexed)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,lower($10),$11,$12,$13,$14,$15,$16,$17,$18,$19,$21,$22,$23,$24,
                mm_index(coalesce($8,''), $11 || ' ' || $10, array_to_string($19, ' '), $20, $25), true)
             ON CONFLICT (id) DO UPDATE SET blob_hash = EXCLUDED.blob_hash, in_reply_to = EXCLUDED.in_reply_to,
                references_hdr = EXCLUDED.references_hdr, subject = EXCLUDED.subject,
                normalized_subject = EXCLUDED.normalized_subject, from_addr = EXCLUDED.from_addr,
                from_name = EXCLUDED.from_name, to_addrs = EXCLUDED.to_addrs, cc_addrs = EXCLUDED.cc_addrs,
                bcc_addrs = EXCLUDED.bcc_addrs, date = EXCLUDED.date, size = EXCLUDED.size, snippet = EXCLUDED.snippet,
                has_attachments = EXCLUDED.has_attachments, attachment_names = EXCLUDED.attachment_names,
                sender_verified = EXCLUDED.sender_verified, category = EXCLUDED.category, files = EXCLUDED.files,
                code = EXCLUDED.code, search_tsv = EXCLUDED.search_tsv, parts_indexed = true",
        )
        .bind(id)
        .bind(user.0)
        .bind(account.0)
        .bind(&msg.blob_hash)
        .bind(message_id_hdr)
        .bind(&msg.in_reply_to)
        .bind(&msg.references)
        .bind(&msg.subject)
        .bind(&msg.normalized_subject)
        .bind(&msg.from_addr)
        .bind(&msg.from_name)
        .bind(lower_all(&msg.to_addrs))
        .bind(lower_all(&msg.cc_addrs))
        .bind(lower_all(&msg.bcc_addrs))
        .bind(msg.date)
        .bind(msg.size)
        .bind(&msg.snippet)
        .bind(msg.has_attachments)
        .bind(&msg.attachment_names)
        .bind(&msg.body_text)
        .bind(msg.sender_verified)
        .bind(&msg.category)
        .bind(&msg.files)
        .bind(&msg.code)
        .bind(parts)
        .execute(&mut **tx)
        .await?;
        if replaced {
            sqlx::query("DELETE FROM message_vectors WHERE message_id = $1").bind(id).execute(&mut **tx).await?;
        }
        // Nobody was written to yet.
        if !draft {
            crate::contacts::record(tx, user, msg).await?;
        }
    }

    sqlx::query(
        "INSERT INTO message_copies (user_id, account_id, remote_id, message_id, mailboxes) VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT (account_id, remote_id)
         DO UPDATE SET message_id = EXCLUDED.message_id, seen_in_rescan = true, mailboxes = EXCLUDED.mailboxes",
    )
    .bind(user.0)
    .bind(account.0)
    .bind(remote_id)
    .bind(id)
    .bind(mailboxes)
    .execute(&mut **tx)
    .await?;

    // What was sent is no draft for a draft of it left behind.
    let flags = &Flags { draft: flags.draft && !leftover, ..flags.clone() };
    apply_state(tx, user, account, remote_id, MessageId(id), mailboxes, flags, !created).await?;
    record_change(tx, user, "message", id, "upsert").await?;
    Ok(IngestOutcome { message_id: MessageId(id), created, replaced, id_taken: msg.message_id_hdr.is_some() && message_id_hdr.is_none() })
}

fn lower_all(v: &[String]) -> Vec<String> {
    v.iter().map(|s| s.to_lowercase()).collect()
}

/// Set flags and replace this account's mailbox memberships for a message.
/// `additive` keeps memberships from other copies in the same account
/// (IMAP: one copy per folder). What the user changed and the provider has not
/// been told yet stays as the user wants it.
#[allow(clippy::too_many_arguments)]
async fn apply_state(
    tx: &mut Tx,
    user: UserId,
    account: AccountId,
    remote_id: &str,
    id: MessageId,
    mailboxes: &[String],
    flags: &Flags,
    additive: bool,
) -> Result<()> {
    let (marking, moving): (bool, bool) = sqlx::query_as(
        "SELECT coalesce(bool_or(action->>'op' = 'set_flags'), false), coalesce(bool_or(action->>'op' <> 'set_flags'), false)
         FROM pending_actions WHERE account_id = $1 AND action->>'remote_id' = $2",
    )
    .bind(account.0)
    .bind(remote_id)
    .fetch_one(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE messages SET is_seen = CASE WHEN $7 THEN is_seen ELSE $2 END, is_flagged = CASE WHEN $7 THEN is_flagged ELSE $3 END,
             is_answered = is_answered OR $4, is_draft = $5, keywords = $6
         WHERE id = $1",
    )
    .bind(id.0)
    .bind(flags.seen)
    .bind(flags.flagged)
    .bind(flags.answered)
    .bind(flags.draft)
    .bind(&flags.keywords)
    .bind(marking)
    .execute(&mut **tx)
    .await?;
    if moving {
        return Ok(());
    }
    set_places(tx, user, account, id, mailboxes, additive).await
}

/// Put a message in `mailboxes` of `account`; unless `additive`, in no other.
async fn set_places(tx: &mut Tx, user: UserId, account: AccountId, id: MessageId, mailboxes: &[String], additive: bool) -> Result<()> {
    if !additive {
        sqlx::query(
            "DELETE FROM message_mailboxes mm USING mailboxes mb
             WHERE mm.message_id = $1 AND mb.id = mm.mailbox_id AND mb.account_id = $2 AND NOT (mb.remote_id = ANY($3))",
        )
        .bind(id.0)
        .bind(account.0)
        .bind(mailboxes)
        .execute(&mut **tx)
        .await?;
    }
    sqlx::query(
        "INSERT INTO message_mailboxes (user_id, message_id, mailbox_id)
         SELECT $1, $2, mb.id FROM mailboxes mb WHERE mb.account_id = $3 AND mb.remote_id = ANY($4)
         ON CONFLICT DO NOTHING",
    )
    .bind(user.0)
    .bind(id.0)
    .bind(account.0)
    .bind(mailboxes)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Flags or labels changed at the provider for a known copy.
pub async fn update_copy(
    tx: &mut Tx,
    user: UserId,
    account: AccountId,
    remote_id: &str,
    mailboxes: &[String],
    flags: &Flags,
    authoritative: bool,
) -> Result<Option<MessageId>> {
    let id: Option<Uuid> = sqlx::query_scalar(
        "UPDATE message_copies SET seen_in_rescan = true, mailboxes = $3
         WHERE account_id = $1 AND remote_id = $2 RETURNING message_id",
    )
    .bind(account.0)
    .bind(remote_id)
    .bind(mailboxes)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(id) = id else { return Ok(None) };
    // `authoritative`: the copy's mailbox list is the full truth for that
    // copy (Gmail labels; Graph, whose ids survive moves), so the message is
    // in the union of its copies' lists. Otherwise (IMAP, one copy per
    // folder) each copy only adds its own folder.
    if authoritative {
        let all = copies_mailboxes(tx, id, account).await?;
        apply_state(tx, user, account, remote_id, MessageId(id), &all, flags, false).await?;
    } else {
        apply_state(tx, user, account, remote_id, MessageId(id), mailboxes, flags, true).await?;
    }
    record_change(tx, user, "message", id, "upsert").await?;
    Ok(Some(MessageId(id)))
}

/// A change the provider refused: back to the mailboxes it last reported.
pub async fn as_reported(tx: &mut Tx, user: UserId, account: AccountId, remote_id: &str) -> Result<()> {
    let id: Option<Uuid> = sqlx::query_scalar("SELECT message_id FROM message_copies WHERE account_id = $1 AND remote_id = $2")
        .bind(account.0)
        .bind(remote_id)
        .fetch_optional(&mut **tx)
        .await?;
    let Some(id) = id else { return Ok(()) };
    let all = copies_mailboxes(tx, id, account).await?;
    if !all.is_empty() {
        set_places(tx, user, account, MessageId(id), &all, false).await?;
        record_change(tx, user, "message", id, "upsert").await?;
    }
    Ok(())
}

/// Every mailbox any copy of message `id` in `account` is in, as last
/// reported (copies from before that was recorded are left out).
async fn copies_mailboxes(tx: &mut Tx, id: Uuid, account: AccountId) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT unnest(mailboxes) FROM message_copies
         WHERE message_id = $1 AND account_id = $2 AND mailboxes IS NOT NULL",
    )
    .bind(id)
    .bind(account.0)
    .fetch_all(&mut **tx)
    .await?)
}

/// Start of a full re-list: clear the seen mark on every copy of the account.
pub async fn begin_rescan(tx: &mut Tx, account: AccountId) -> Result<u64> {
    Ok(sqlx::query("UPDATE message_copies SET seen_in_rescan = false WHERE account_id = $1")
        .bind(account.0)
        .execute(&mut **tx)
        .await?
        .rows_affected())
}

/// End of a full re-list: remote ids of copies the provider did not report.
pub async fn unseen_after_rescan(tx: &mut Tx, account: AccountId) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar("SELECT remote_id FROM message_copies WHERE account_id = $1 AND NOT seen_in_rescan")
        .bind(account.0)
        .fetch_all(&mut **tx)
        .await?)
}

/// Result of dropping a provider copy.
#[derive(Debug, Clone, Copy, Default)]
pub struct RemoveOutcome {
    /// Set when the last copy went and the message itself was deleted.
    pub deleted: Option<MessageId>,
    /// Thread that needs a refresh.
    pub thread: Option<ThreadId>,
}

/// A provider copy disappeared. Deletes the message when no copy remains.
/// Remove one provider copy. With `defer_orphan`, a message left without
/// copies is kept for now: on IMAP a copy vanishing from one folder is
/// usually a move, and the copy in the new folder arrives later in the same
/// sync pass (matched back by Message-ID). Run [`gc_orphans`] after the pass.
pub async fn remove_copy(
    tx: &mut Tx,
    user: UserId,
    account: AccountId,
    remote_id: &str,
    defer_orphan: bool,
) -> Result<RemoveOutcome> {
    let removed: Option<(Uuid, Option<Vec<String>>)> = sqlx::query_as(
        "DELETE FROM message_copies WHERE account_id = $1 AND remote_id = $2 RETURNING message_id, mailboxes",
    )
    .bind(account.0)
    .bind(remote_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((id, copy_boxes)) = removed else { return Ok(RemoveOutcome::default()) };
    // Drop the mailboxes the copy was in that no other copy is in.
    if let Some(boxes) = copy_boxes {
        sqlx::query(
            "DELETE FROM message_mailboxes mm USING mailboxes mb
             WHERE mm.message_id = $1 AND mb.id = mm.mailbox_id AND mb.account_id = $2 AND mb.remote_id = ANY($3)
               AND NOT EXISTS (SELECT 1 FROM message_copies c
                               WHERE c.message_id = $1 AND c.account_id = $2 AND mb.remote_id = ANY(c.mailboxes))",
        )
        .bind(id)
        .bind(account.0)
        .bind(&boxes)
        .execute(&mut **tx)
        .await?;
    }
    // Drop the membership of the folder this copy lived in (IMAP and Exchange remote ids start with the folder).
    if let Some((folder, _)) = remote_id.split_once('\u{1F}') {
        sqlx::query(
            "DELETE FROM message_mailboxes mm USING mailboxes mb
             WHERE mm.message_id = $1 AND mb.id = mm.mailbox_id AND mb.account_id = $2 AND mb.remote_id = $3",
        )
        .bind(id)
        .bind(account.0)
        .bind(folder)
        .execute(&mut **tx)
        .await?;
    }
    // No copy left in this account: none of its mailboxes hold the message any
    // more (matters when another account still has a copy of it).
    sqlx::query(
        "DELETE FROM message_mailboxes mm USING mailboxes mb
         WHERE mm.message_id = $1 AND mb.id = mm.mailbox_id AND mb.account_id = $2
           AND NOT EXISTS (SELECT 1 FROM message_copies c WHERE c.message_id = $1 AND c.account_id = $2)",
    )
    .bind(id)
    .bind(account.0)
    .execute(&mut **tx)
    .await?;
    if defer_orphan {
        let thread: Option<Uuid> = sqlx::query_scalar("SELECT thread_id FROM messages WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?
            .flatten();
        record_change(tx, user, "message", id, "upsert").await?;
        return Ok(RemoveOutcome { deleted: None, thread: thread.map(ThreadId) });
    }
    delete_if_orphan(tx, user, id).await
}

async fn delete_if_orphan(tx: &mut Tx, user: UserId, id: Uuid) -> Result<RemoveOutcome> {
    let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM message_copies WHERE message_id = $1")
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
    let thread: Option<Uuid> = sqlx::query_scalar("SELECT thread_id FROM messages WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .flatten();
    let mut out = RemoveOutcome { deleted: None, thread: thread.map(ThreadId) };
    if remaining == 0 {
        sqlx::query("DELETE FROM messages WHERE id = $1").bind(id).execute(&mut **tx).await?;
        record_change(tx, user, "message", id, "delete").await?;
        out.deleted = Some(MessageId(id));
    } else {
        record_change(tx, user, "message", id, "upsert").await?;
    }
    Ok(out)
}

/// IMAP UIDVALIDITY changed: forget the folder's copies but keep the
/// messages, so the re-sync matches them back by Message-ID and their
/// labels and threads survive. Call [`gc_orphans`] once the re-sync finishes.
pub async fn reset_mailbox(tx: &mut Tx, account: AccountId, mailbox_remote_id: &str) -> Result<u64> {
    let prefix = format!("{mailbox_remote_id}\u{1F}");
    let r = sqlx::query("DELETE FROM message_copies WHERE account_id = $1 AND starts_with(remote_id, $2)")
        .bind(account.0)
        .bind(prefix)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "DELETE FROM message_mailboxes mm USING mailboxes mb
         WHERE mb.id = mm.mailbox_id AND mb.account_id = $1 AND mb.remote_id = $2",
    )
    .bind(account.0)
    .bind(mailbox_remote_id)
    .execute(&mut **tx)
    .await?;
    Ok(r.rows_affected())
}

/// Delete messages of an account that no provider copy refers to any more.
pub async fn gc_orphans(tx: &mut Tx, user: UserId, account: AccountId) -> Result<Vec<RemoveOutcome>> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT m.id FROM messages m WHERE m.account_id = $1
         AND NOT EXISTS (SELECT 1 FROM message_copies c WHERE c.message_id = m.id)",
    )
    .bind(account.0)
    .fetch_all(&mut **tx)
    .await?;
    let mut out = Vec::new();
    for id in ids {
        out.push(delete_if_orphan(tx, user, id).await?);
    }
    Ok(out)
}

// ---------------------------------------------------------------- threads

/// Whether the account has the message (by its Message-ID, else its bytes).
pub async fn in_account(tx: &mut Tx, account: AccountId, message_id_hdr: Option<&str>, blob_hash: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM messages m JOIN message_copies c ON c.message_id = m.id
         WHERE c.account_id = $1 AND CASE WHEN $2::text IS NULL THEN m.blob_hash = $3 ELSE m.message_id_hdr = $2 END)",
    )
    .bind(account.0)
    .bind(message_id_hdr)
    .bind(blob_hash)
    .fetch_one(&mut **tx)
    .await?)
}

/// Fields the threading engine needs, for rebuilding its in-memory state.
#[derive(Debug, Clone)]
pub struct ThreadingRow {
    pub id: MessageId,
    pub account_id: AccountId,
    pub thread_id: Option<ThreadId>,
    pub message_id_hdr: Option<String>,
    pub in_reply_to: Vec<String>,
    pub references: Vec<String>,
    pub normalized_subject: String,
    pub participants: Vec<String>,
    pub date: Option<DateTime<Utc>>,
}

pub async fn threading_rows(tx: &mut Tx) -> Result<Vec<ThreadingRow>> {
    let rows = sqlx::query(
        "SELECT id, account_id, thread_id, message_id_hdr, in_reply_to, references_hdr, normalized_subject,
                array_prepend(from_addr, to_addrs || cc_addrs) AS participants, date
         FROM messages ORDER BY date NULLS FIRST",
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .iter()
        .map(|r| ThreadingRow {
            id: MessageId(r.get("id")),
            account_id: AccountId(r.get("account_id")),
            thread_id: r.get::<Option<Uuid>, _>("thread_id").map(ThreadId),
            message_id_hdr: r.get("message_id_hdr"),
            in_reply_to: r.get("in_reply_to"),
            references: r.get("references_hdr"),
            normalized_subject: r.get("normalized_subject"),
            participants: r.get("participants"),
            date: r.get("date"),
        })
        .collect())
}

/// Assign a message to a thread, creating the thread row if needed.
pub async fn assign_thread(tx: &mut Tx, user: UserId, message: MessageId, thread: ThreadId) -> Result<()> {
    sqlx::query("INSERT INTO threads (id, user_id) VALUES ($1,$2) ON CONFLICT DO NOTHING")
        .bind(thread.0)
        .bind(user.0)
        .execute(&mut **tx)
        .await?;
    sqlx::query("UPDATE messages SET thread_id = $2 WHERE id = $1")
        .bind(message.0)
        .bind(thread.0)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Move every message of `from` into `into` and delete `from`.
pub async fn merge_threads(tx: &mut Tx, user: UserId, from: ThreadId, into: ThreadId) -> Result<()> {
    sqlx::query("INSERT INTO threads (id, user_id) VALUES ($1,$2) ON CONFLICT DO NOTHING")
        .bind(into.0)
        .bind(user.0)
        .execute(&mut **tx)
        .await?;
    sqlx::query("UPDATE threads SET muted = true WHERE id = $2 AND EXISTS (SELECT 1 FROM threads WHERE id = $1 AND muted)")
        .bind(from.0)
        .bind(into.0)
        .execute(&mut **tx)
        .await?;
    sqlx::query("UPDATE messages SET thread_id = $2 WHERE thread_id = $1")
        .bind(from.0)
        .bind(into.0)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM threads WHERE id = $1").bind(from.0).execute(&mut **tx).await?;
    record_change(tx, user, "thread", from.0, "delete").await?;
    Ok(())
}

/// Recompute a thread's subject and date; delete it when empty.
pub async fn refresh_thread(tx: &mut Tx, user: UserId, thread: ThreadId) -> Result<()> {
    let r = sqlx::query(
        "UPDATE threads t SET
            last_date = greatest(s.last_date, t.woke_at),
            subject = s.subject
         FROM (SELECT max(date) AS last_date,
                      (array_agg(subject ORDER BY date NULLS LAST))[1] AS subject
               FROM messages WHERE thread_id = $1) s
         WHERE t.id = $1 AND s.last_date IS NOT NULL",
    )
    .bind(thread.0)
    .execute(&mut **tx)
    .await?;
    if r.rows_affected() == 0 {
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM messages WHERE thread_id = $1")
            .bind(thread.0)
            .fetch_one(&mut **tx)
            .await?;
        if n == 0 {
            sqlx::query("DELETE FROM threads WHERE id = $1").bind(thread.0).execute(&mut **tx).await?;
            record_change(tx, user, "thread", thread.0, "delete").await?;
            return Ok(());
        }
    }
    record_change(tx, user, "thread", thread.0, "upsert").await?;
    Ok(())
}

// ---------------------------------------------------------------- queries

#[derive(Debug, Clone, Serialize)]
pub struct ThreadSummary {
    pub id: ThreadId,
    pub subject: String,
    pub last_date: Option<DateTime<Utc>>,
    pub snippet: String,
    pub participants: Vec<String>,
    pub message_count: i64,
    pub unread_count: i64,
    pub flagged: bool,
    pub has_attachments: bool,
    pub account_ids: Vec<Uuid>,
    /// Whose picture the row shows (see `AVATAR_ADDR`).
    pub avatar_addr: String,
    /// That sender's display name (may be empty).
    pub avatar_name: String,
    /// That message passed DMARC, so a brand logo may be shown for it.
    pub avatar_verified: bool,
    /// The user's address that message is for or from.
    pub own: Option<crate::groups::GroupAddress>,
    /// Hidden from the inbox until then.
    pub snoozed_until: Option<DateTime<Utc>>,
    /// New mail in it skips the inbox and does not notify.
    pub muted: bool,
    /// Inbox tab: the category of the latest message from someone else.
    pub category: String,
    /// Mailmux labels on any of its messages.
    pub labels: Vec<Uuid>,
    /// The start of the user's note on it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Worst trust badge among messages from others when they arrived
    /// (`suspicious`, `caution`, `normal`, `trusted`).
    pub trust: String,
    /// The one-time code of the latest message, for a day.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The first files of the latest messages with any, for the row.
    pub files: Vec<ThreadFile>,
    /// All of them; one that was sent back and forth counts once.
    pub file_count: usize,
    /// Whether the latest message sent with a picture for it was opened:
    /// `opened`, `auto` (only a program loaded it) or `no`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opens: Option<String>,
    /// Who the latest message went to, when the user wrote all of them: the
    /// row names these, and shows the first one's picture.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<String>,
}

/// A file in a [`ThreadSummary`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThreadFile {
    pub message_id: Uuid,
    pub part_index: i64,
    pub filename: Option<String>,
    pub content_type: String,
    pub size: i64,
    pub kind: String,
}

/// How many files a [`ThreadSummary`] names.
const SHOWN_FILES: usize = 2;

/// From `[{"m": message, "f": messages.files}]`, the latest message first.
fn thread_files(messages: &[serde_json::Value]) -> (Vec<ThreadFile>, usize) {
    let mut seen = std::collections::HashSet::new();
    let mut shown = Vec::new();
    for m in messages {
        let Some(message_id) = m["m"].as_str().and_then(|s| s.parse().ok()) else { continue };
        for f in m["f"].as_array().into_iter().flatten() {
            let (name, size) = (f["name"].as_str(), f["size"].as_i64().unwrap_or(0));
            if !seen.insert((name, size)) || shown.len() == SHOWN_FILES {
                continue;
            }
            shown.push(ThreadFile {
                message_id,
                part_index: f["part"].as_i64().unwrap_or(0),
                filename: name.map(str::to_owned),
                content_type: f["type"].as_str().unwrap_or_default().to_owned(),
                size,
                kind: f["kind"].as_str().unwrap_or("other").to_owned(),
            });
        }
    }
    (shown, seen.len())
}

/// Filter for thread listing. `where_sql` comes from mailmux-search and must use
/// placeholders starting at `$3` (`$1` = mailbox role, `$2` = before cursor).
#[derive(Debug, Default)]
pub struct ThreadQuery<'a> {
    pub role: Option<&'a str>,
    /// Only messages this SQL condition on `m` holds for: a group's or an
    /// address's (`crate::groups`).
    pub within: Option<&'a str>,
    /// Only threads with a message in this folder/label.
    pub mailbox: Option<MailboxId>,
    pub before: Option<DateTime<Utc>>,
    /// Tie-breaker for `before`: id of the last thread on the previous page.
    pub before_id: Option<ThreadId>,
    /// The other way round, oldest first; `before` then means after.
    pub oldest: bool,
    pub limit: i64,
    /// Only snoozed threads, in any mailbox. Otherwise the inbox leaves
    /// them out.
    pub snoozed: bool,
    /// Only threads with a starred message, in any mailbox but Trash and Spam.
    pub starred: bool,
    /// Only threads with an unread message.
    pub unread: bool,
    /// Only threads in this inbox category (see [`ThreadSummary::category`]).
    pub category: Option<&'a str>,
    /// Only threads with this Mailmux label, in any mailbox.
    pub label: Option<Uuid>,
}

/// The address (and name) a thread's picture is for: its latest sender that
/// is not one of the user's accounts, else its latest sender.
/// SQL filter: the message was not sent by one of the user's accounts.
macro_rules! not_self {
    () => {
        "lower(m.from_addr) <> ALL(coalesce((SELECT array_agg(o.email) FROM own_addresses o), '{}'))"
    };
}

/// The latest of `col` over the thread's messages from others, else over all.
macro_rules! latest_other {
    ($col:literal, $default:literal, $alias:literal) => {
        concat!(
            "coalesce((array_agg(", $col, " ORDER BY m.date DESC NULLS LAST) FILTER (WHERE ", not_self!(), "))[1], ",
            "(array_agg(", $col, " ORDER BY m.date DESC NULLS LAST))[1], ", $default, ") AS ", $alias
        )
    };
}

/// A message's inbox category: where the user put it, else Gmail's tab, else
/// what the headers say (see migrations 0019 and 0054).
macro_rules! msg_category {
    () => {
        "coalesce(m.category_set, mm_category(m.keywords, m.category))"
    };
}

/// A thread's category, as an expression (no alias).
macro_rules! thread_category {
    () => {
        concat!(
            "coalesce((array_agg(", msg_category!(), " ORDER BY m.date DESC NULLS LAST) FILTER (WHERE ", not_self!(), "))[1], ",
            "(array_agg(", msg_category!(), " ORDER BY m.date DESC NULLS LAST))[1], 'primary')"
        )
    };
}

/// Something about those the latest message went to, when all are the user's.
macro_rules! written_to {
    ($what:literal, $alias:literal) => {
        concat!(
            "CASE WHEN NOT bool_or(", not_self!(), ") THEN (SELECT ", $what, " FROM messages x
                CROSS JOIN LATERAL unnest(x.to_addrs || x.cc_addrs || x.bcc_addrs) WITH ORDINALITY r(addr, n)
                LEFT JOIN contacts c ON c.user_id = x.user_id AND c.email = r.addr
               WHERE x.id = (array_agg(m.id ORDER BY m.date DESC NULLS LAST))[1] AND r.n <= 10
                 AND NOT EXISTS (SELECT 1 FROM own_addresses o WHERE o.email = r.addr)) END AS ", $alias
        )
    };
}

const AVATAR_ADDR: &str = concat!(
    written_to!("array_agg(coalesce(nullif(c.name, ''), r.addr) ORDER BY r.n)", "to_names"),
    ", ",
    written_to!("(array_agg(r.addr ORDER BY r.n))[1]", "to_first"),
    ", ",
    latest_other!("m.from_addr", "''", "avatar_addr"),
    ", ",
    latest_other!("m.from_name", "''", "avatar_name"),
    ", ",
    latest_other!("m.sender_verified", "false", "avatar_verified"),
    ", ",
    latest_other!("m.account_id", "NULL", "own_account"),
    ", ",
    latest_other!(
        "(SELECT (mm_own(array_prepend(lower(oa.email), oa.aliases), m.from_addr, m.to_addrs || m.cc_addrs || m.bcc_addrs))[1]
          FROM accounts oa WHERE oa.id = m.account_id)",
        "NULL",
        "own_address"
    ),
    ", ",
    thread_category!(),
    " AS category, ",
    "CASE min(mm_trust_rank(m.trust)) FILTER (WHERE ", not_self!(), ") ",
    "WHEN 0 THEN 'suspicious' WHEN 1 THEN 'caution' WHEN 3 THEN 'trusted' ELSE 'normal' END AS trust, ",
    "coalesce((SELECT array_agg(DISTINCT lm.label_id) FROM label_members lm ",
    "WHERE lm.msg_key = ANY(array_agg(mm_msg_key(m.message_id_hdr, m.blob_hash)))), '{}') AS labels, ",
    "(SELECT left(string_agg(tn.body, E'\\n\\n' ORDER BY tn.updated_at, tn.id), 300) FROM thread_notes tn ",
    "WHERE tn.msg_keys && array_agg(mm_msg_key(m.message_id_hdr, m.blob_hash))) AS note",
);

/// A listed thread's columns, from `threads t` and its `messages m` grouped
/// by `t.id`. Costly per message: only for the threads of one page.
const SUMMARY: &str = "t.id, t.subject, t.last_date, t.snoozed_until, t.muted,
                (SELECT CASE WHEN s.opened_at IS NOT NULL THEN 'opened' WHEN s.auto_at IS NOT NULL THEN 'auto' ELSE 'no' END
                   FROM messages x JOIN sent_tracking s ON s.user_id = x.user_id AND s.message_id_hdr = x.message_id_hdr
                  WHERE x.thread_id = t.id ORDER BY s.sent_at DESC LIMIT 1) AS opens,
                (array_agg(m.snippet ORDER BY m.date DESC NULLS LAST))[1] AS snippet,
                CASE WHEN max(m.date) > now() - interval '1 day' THEN (array_agg(m.code ORDER BY m.date DESC NULLS LAST))[1] END AS code,
                array_agg(DISTINCT coalesce(nullif(m.from_name, ''), m.from_addr)) AS participants,
                count(*) AS message_count,
                count(*) FILTER (WHERE NOT m.is_seen) AS unread_count,
                bool_or(m.is_flagged) AS flagged,
                bool_or(m.has_attachments) AS has_attachments,
                array_agg(jsonb_build_object('m', m.id, 'f', m.files) ORDER BY m.date DESC NULLS LAST)
                    FILTER (WHERE m.has_attachments AND m.files IS NOT NULL) AS files,
                array_agg(DISTINCT m.account_id) AS account_ids";

/// The query behind [`list_threads`]. It first picks the page's threads in
/// order along `threads_page`, and stops when the page is full. Only the
/// conditions in use are written out, so that the planner can also start from
/// a small folder.
/// The threads of `q`, or only their ids.
/// `much_unread`: too much to gather all of it first.
fn list_sql(q: &ThreadQuery<'_>, ids: bool, much_unread: bool) -> String {
    let mut msgs = String::new();
    if let Some(within) = q.within {
        msgs += &format!(" AND {within}");
    }
    let has = |more: &str| {
        format!(" AND EXISTS (SELECT 1 FROM messages m WHERE m.thread_id = t.id{msgs} AND {more})")
    };
    let folder = |which: &str| {
        format!(
            " AND EXISTS (SELECT 1 FROM messages m JOIN message_mailboxes mm ON mm.message_id = m.id
                 WHERE m.thread_id = t.id{msgs} AND {which})"
        )
    };
    let mut cond = String::new();
    let order = if q.oldest { "t.last_date ASC NULLS FIRST, t.id ASC" } else { "t.last_date DESC NULLS LAST, t.id DESC" };
    if q.oldest {
        // Without a date there is no place in this order.
        cond += " AND t.last_date IS NOT NULL";
        if q.before.is_some() {
            cond += " AND (t.last_date, t.id) > ($2, coalesce($4::uuid, '00000000-0000-0000-0000-000000000000'::uuid))";
        }
    } else if q.before.is_some() {
        cond += " AND (t.last_date, t.id) < ($2, coalesce($4::uuid, 'ffffffff-ffff-ffff-ffff-ffffffffffff'::uuid))";
    }
    if q.snoozed {
        cond += " AND t.snoozed_until > now()";
    } else if q.role == Some("inbox") {
        cond += " AND (t.snoozed_until IS NULL OR t.snoozed_until <= now())";
    }
    if q.role.is_some() && !q.snoozed {
        cond += &folder("mm.mailbox_id = ANY($1)");
    }
    if q.mailbox.is_some() {
        cond += &folder("mm.mailbox_id = $5");
    }
    if q.label.is_some() {
        cond += &has(
            "mm_msg_key(m.message_id_hdr, m.blob_hash) IN (SELECT lm.msg_key FROM label_members lm WHERE lm.label_id = $8)",
        );
        // Like Gmail: a label view leaves out conversations in Trash or Spam.
        cond += &folder(
            "mm.mailbox_id IN (SELECT mb.id FROM mailboxes mb WHERE mb.role NOT IN ('trash', 'spam'))",
        );
    }
    if q.starred {
        // An array, so that the page starts from the few there are.
        cond += &format!(
            " AND t.id = ANY(ARRAY(SELECT m.thread_id FROM messages m WHERE m.is_flagged{msgs} AND EXISTS (
                 SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                 WHERE mm.message_id = m.id AND mb.role NOT IN ('trash', 'spam'))))"
        );
    }
    if q.unread && much_unread {
        cond += &has("NOT m.is_seen");
    } else if q.unread {
        cond += &format!(" AND t.id = ANY(ARRAY(SELECT m.thread_id FROM messages m WHERE NOT m.is_seen{msgs}))");
    }
    if let Some(c) = q.category {
        if c != "primary" {
            // Implied by the next condition, and quick to rule threads out with.
            cond += &has(concat!(msg_category!(), " = $7"));
        }
        // Said the other way round, the planner expects most threads to pass.
        let test = if c == "primary" { "<> ALL($6)" } else { "= $7" };
        cond += &format!(
            " AND (SELECT {} FROM messages m WHERE m.thread_id = t.id{msgs}) {test}",
            thread_category!()
        );
    }
    let any = has("true");
    if ids {
        return format!(
            "SELECT t.id FROM threads t
             WHERE t.user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid{any}{cond}
             ORDER BY {order}
             LIMIT $3"
        );
    }
    format!(
        "WITH page AS MATERIALIZED (
             SELECT t.id FROM threads t
             WHERE t.user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid{any}{cond}
             ORDER BY {order}
             LIMIT $3)
         SELECT {SUMMARY}, {AVATAR_ADDR}
         FROM page JOIN threads t ON t.id = page.id JOIN messages m ON m.thread_id = t.id{msgs}
         GROUP BY t.id
         ORDER BY {order}"
    )
}

pub async fn list_threads(tx: &mut Tx, q: &ThreadQuery<'_>) -> Result<Vec<ThreadSummary>> {
    Ok(list_rows(tx, q, false, q.limit.clamp(1, 200)).await?.iter().map(row_to_summary).collect())
}

/// The ids of all threads [`list_threads`] would page through, up to `q.limit`.
pub async fn list_thread_ids(tx: &mut Tx, q: &ThreadQuery<'_>) -> Result<Vec<Uuid>> {
    Ok(list_rows(tx, q, true, q.limit).await?.iter().map(|r| r.get("id")).collect())
}

/// The accounts with mail in `threads`.
pub async fn thread_accounts(tx: &mut Tx, threads: &[Uuid]) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar("SELECT DISTINCT account_id FROM messages WHERE thread_id = ANY($1)").bind(threads).fetch_all(&mut **tx).await?)
}

async fn list_rows(tx: &mut Tx, q: &ThreadQuery<'_>, ids: bool, limit: i64) -> Result<Vec<sqlx::postgres::PgRow>> {
    // The folders of the role, by id: the planner knows how full each one is.
    let folders: Vec<Uuid> = match q.role {
        Some(role) if !q.snoozed => {
            let boxes = sqlx::query_scalar("SELECT id FROM mailboxes WHERE role = $1").bind(role).fetch_all(&mut **tx).await?;
            if boxes.is_empty() {
                return Ok(Vec::new());
            }
            boxes
        }
        _ => Vec::new(),
    };
    // Every tab but Primary.
    let mut others: Vec<String> = Vec::new();
    if q.category == Some("primary") {
        others.extend(crate::tabs::BUILT_IN.iter().filter(|t| **t != "primary").map(|t| t.to_string()));
        others.extend(crate::tabs::list(tx).await?.iter().map(|t| t.id.to_string()));
    }
    let much_unread = q.unread
        && sqlx::query_scalar::<_, i64>("SELECT count(*) FROM (SELECT 1 FROM messages WHERE NOT is_seen LIMIT 2001) x")
            .fetch_one(&mut **tx)
            .await?
            > 2000;
    let sql = list_sql(q, ids, much_unread);
    Ok(sqlx::query(&sql)
    .bind(folders)
    .bind(q.before)
    .bind(limit)
    .bind(q.before_id.map(|t| t.0))
    .bind(q.mailbox.map(|m| m.0))
    .bind(others)
    .bind(q.category)
    .bind(q.label)
    .fetch_all(&mut **tx)
    .await?)
}

fn row_to_summary(r: &sqlx::postgres::PgRow) -> ThreadSummary {
    let to: Vec<String> = r.try_get::<Option<_>, _>("to_names").ok().flatten().unwrap_or_default();
    let (files, file_count) = thread_files(&r.get::<Option<Vec<serde_json::Value>>, _>("files").unwrap_or_default());
    ThreadSummary {
        id: ThreadId(r.get("id")),
        subject: r.get("subject"),
        last_date: r.get("last_date"),
        snippet: r.get::<Option<String>, _>("snippet").unwrap_or_default(),
        participants: r.get("participants"),
        message_count: r.get("message_count"),
        unread_count: r.get("unread_count"),
        flagged: r.get("flagged"),
        has_attachments: r.get("has_attachments"),
        account_ids: r.get("account_ids"),
        avatar_addr: r.try_get::<Option<_>, _>("to_first").ok().flatten().unwrap_or_else(|| r.get("avatar_addr")),
        avatar_name: to.first().cloned().unwrap_or_else(|| r.get("avatar_name")),
        avatar_verified: to.is_empty() && r.get::<bool, _>("avatar_verified"),
        own: r
            .get::<Option<Uuid>, _>("own_account")
            .zip(r.get("own_address"))
            .map(|(account_id, address)| crate::groups::GroupAddress { account_id, address }),
        muted: r.try_get("muted").unwrap_or(false),
        snoozed_until: r.try_get("snoozed_until").ok().flatten(),
        category: r.try_get("category").unwrap_or_else(|_| "primary".into()),
        labels: r.try_get("labels").unwrap_or_default(),
        note: r.try_get("note").ok().flatten(),
        trust: r.try_get("trust").unwrap_or_else(|_| "normal".into()),
        code: r.try_get("code").ok().flatten(),
        files,
        file_count,
        opens: r.try_get("opens").ok().flatten(),
        to,
    }
}

/// Snooze threads until `until`, or (`None`) bring them back now, in their
/// place. Returns the threads changed.
pub async fn snooze_threads(
    tx: &mut Tx,
    user: UserId,
    threads: &[ThreadId],
    until: Option<DateTime<Utc>>,
) -> Result<Vec<ThreadId>> {
    let ids: Vec<Uuid> = threads.iter().map(|t| t.0).collect();
    let changed: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE threads SET snoozed_until = $2 WHERE id = ANY($1)
           AND snoozed_until IS DISTINCT FROM $2 RETURNING id",
    )
    .bind(&ids)
    .bind(until)
    .fetch_all(&mut **tx)
    .await?;
    for id in &changed {
        record_change(tx, user, "thread", *id, "update").await?;
    }
    Ok(changed.into_iter().map(ThreadId).collect())
}

/// Mute or unmute threads. Muting ends a snooze, or the thread would come
/// back to the top. Returns the threads changed.
pub async fn mute_threads(tx: &mut Tx, user: UserId, threads: &[Uuid], muted: bool) -> Result<Vec<Uuid>> {
    let changed: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE threads SET muted = $2, snoozed_until = CASE WHEN $2 THEN NULL ELSE snoozed_until END
         WHERE id = ANY($1) AND muted <> $2 RETURNING id",
    )
    .bind(threads)
    .bind(muted)
    .fetch_all(&mut **tx)
    .await?;
    for id in &changed {
        record_change(tx, user, "thread", *id, "update").await?;
    }
    Ok(changed)
}

pub async fn thread_muted(tx: &mut Tx, thread: ThreadId) -> Result<bool> {
    let m: Option<bool> = sqlx::query_scalar("SELECT muted FROM threads WHERE id = $1").bind(thread.0).fetch_optional(&mut **tx).await?;
    Ok(m.unwrap_or(false))
}

/// Whether every one of `threads` is muted, and whether every one is snoozed.
pub async fn all_muted_snoozed(tx: &mut Tx, threads: &[Uuid]) -> Result<(bool, bool)> {
    Ok(sqlx::query_as(
        "SELECT coalesce(bool_and(muted), false), coalesce(bool_and(coalesce(snoozed_until > now(), false)), false) FROM threads WHERE id = ANY($1)",
    )
    .bind(threads)
    .fetch_one(&mut **tx)
    .await?)
}

/// A conversation merged by hand hides nothing that was in sight: it stays
/// muted or snoozed only if all its parts were.
pub async fn settle_merged(tx: &mut Tx, thread: ThreadId, muted: bool, snoozed: bool) -> Result<()> {
    sqlx::query("UPDATE threads SET muted = $2, snoozed_until = CASE WHEN $3 THEN snoozed_until END WHERE id = $1")
        .bind(thread.0)
        .bind(muted)
        .bind(snoozed)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub async fn threads_of(tx: &mut Tx, messages: &[Uuid]) -> Result<Vec<ThreadId>> {
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT DISTINCT thread_id FROM messages WHERE id = ANY($1) AND thread_id IS NOT NULL")
        .bind(messages)
        .fetch_all(&mut **tx)
        .await?;
    Ok(ids.into_iter().map(ThreadId).collect())
}

/// Which of `threads` have a message in an inbox.
pub async fn threads_in_inbox(tx: &mut Tx, threads: &[Uuid]) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT m.thread_id FROM messages m JOIN message_mailboxes mm ON mm.message_id = m.id
           JOIN mailboxes mb ON mb.id = mm.mailbox_id
         WHERE m.thread_id = ANY($1) AND mb.role = 'inbox'",
    )
    .bind(threads)
    .fetch_all(&mut **tx)
    .await?)
}

/// Which of these messages are in the inbox but belong to a muted thread.
pub async fn muted_in_inbox(tx: &mut Tx, ids: &[Uuid]) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT m.id FROM messages m JOIN threads t ON t.id = m.thread_id AND t.muted
         WHERE m.id = ANY($1)
           AND EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                       WHERE mm.message_id = m.id AND mb.role = 'inbox')",
    )
    .bind(ids)
    .fetch_all(&mut **tx)
    .await?)
}

/// Wake every thread whose snooze has ended, for all users (system
/// transaction): it comes back at the top of the inbox.
pub async fn wake_due(tx: &mut Tx) -> Result<Vec<(UserId, ThreadId)>> {
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "UPDATE threads SET snoozed_until = NULL, woke_at = now(),
                last_date = greatest(last_date, now())
         WHERE id IN (SELECT id FROM threads WHERE snoozed_until <= now() LIMIT 1000)
         RETURNING user_id, id",
    )
    .fetch_all(&mut **tx)
    .await?;
    let out: Vec<(UserId, ThreadId)> = rows.into_iter().map(|(u, t)| (UserId(u), ThreadId(t))).collect();
    for (user, thread) in &out {
        record_change(tx, *user, "thread", thread.0, "update").await?;
    }
    Ok(out)
}

/// Search messages with a WHERE fragment from mailmux-search. The fragment's
/// placeholders must start at `$2` (`$1` is the limit).
/// Paging cursor for [`search_threads`].
#[derive(Debug, Clone, Copy, Default)]
pub struct SearchPage {
    pub before: Option<DateTime<Utc>>,
    pub before_id: Option<ThreadId>,
    /// First placeholder number not used by the filter (`$1` is the limit).
    pub next_placeholder: usize,
}

pub async fn search_threads(
    tx: &mut Tx,
    where_sql: &str,
    bind: impl FnOnce(
        sqlx::query::Query<'_, sqlx::Postgres, sqlx::postgres::PgArguments>,
    ) -> sqlx::query::Query<'_, sqlx::Postgres, sqlx::postgres::PgArguments>,
    limit: i64,
    page: SearchPage,
) -> Result<Vec<ThreadSummary>> {
    // Keyset paging, same order as `list_threads`: the cursor goes in the two
    // placeholders after the filter's own.
    let (b, bid) = (page.next_placeholder, page.next_placeholder + 1);
    let keyset = if page.before.is_some() {
        format!("WHERE (t.last_date, t.id) < (${b}, coalesce(${bid}, 'ffffffff-ffff-ffff-ffff-ffffffffffff'::uuid))")
    } else {
        format!("WHERE ${b}::timestamptz IS NULL AND ${bid}::uuid IS NULL")
    };
    let sql = format!(
        "WITH hits AS (SELECT DISTINCT m.thread_id FROM messages m WHERE ({where_sql}) AND m.thread_id IS NOT NULL),
         page AS MATERIALIZED (
             SELECT t.id FROM hits JOIN threads t ON t.id = hits.thread_id {keyset}
             ORDER BY t.last_date DESC NULLS LAST, t.id DESC LIMIT $1)
         SELECT {SUMMARY}, {AVATAR_ADDR}
         FROM page JOIN threads t ON t.id = page.id JOIN messages m ON m.thread_id = t.id
         GROUP BY t.id ORDER BY t.last_date DESC NULLS LAST, t.id DESC"
    );
    let q = sqlx::query(&sql).bind(limit.clamp(1, 200));
    let rows = bind(q)
        .bind(page.before)
        .bind(page.before_id.map(|t| t.0))
        .fetch_all(&mut **tx)
        .await?;
    Ok(rows.iter().map(row_to_summary).collect())
}

/// The ids of all threads [`search_threads`] would page through, up to `limit`.
pub async fn search_thread_ids(
    tx: &mut Tx,
    where_sql: &str,
    bind: impl FnOnce(
        sqlx::query::Query<'_, sqlx::Postgres, sqlx::postgres::PgArguments>,
    ) -> sqlx::query::Query<'_, sqlx::Postgres, sqlx::postgres::PgArguments>,
    limit: i64,
) -> Result<Vec<Uuid>> {
    let sql = format!(
        "WITH hits AS (SELECT DISTINCT m.thread_id FROM messages m WHERE ({where_sql}) AND m.thread_id IS NOT NULL)
         SELECT t.id FROM hits JOIN threads t ON t.id = hits.thread_id
         ORDER BY t.last_date DESC NULLS LAST, t.id DESC LIMIT $1"
    );
    let rows = bind(sqlx::query(&sql).bind(limit)).fetch_all(&mut **tx).await?;
    Ok(rows.iter().map(|r| r.get("id")).collect())
}

#[derive(Debug, Clone, Serialize)]
pub struct MessageRow {
    pub id: MessageId,
    pub account_id: AccountId,
    pub thread_id: Option<ThreadId>,
    #[serde(skip)]
    pub blob_hash: BlobHash,
    pub message_id_hdr: Option<String>,
    pub subject: String,
    pub from_addr: String,
    pub from_name: String,
    pub to_addrs: Vec<String>,
    pub cc_addrs: Vec<String>,
    pub date: Option<DateTime<Utc>>,
    pub snippet: String,
    pub has_attachments: bool,
    pub attachment_names: Vec<String>,
    pub is_seen: bool,
    pub is_flagged: bool,
    pub is_answered: bool,
    pub is_draft: bool,
    pub mailboxes: Vec<String>,
}

pub(crate) const MESSAGE_COLS: &str = "m.id, m.account_id, m.thread_id, m.blob_hash, m.message_id_hdr, m.subject, m.from_addr,
    m.from_name, m.to_addrs, m.cc_addrs, m.date, m.snippet, m.has_attachments, m.attachment_names, m.is_seen,
    m.is_flagged, m.is_answered, m.is_draft,
    coalesce((SELECT array_agg(mb.role || ':' || mb.name) FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
              WHERE mm.message_id = m.id), '{}') AS mailboxes";

pub(crate) fn row_to_message(r: &sqlx::postgres::PgRow) -> MessageRow {
    MessageRow {
        id: MessageId(r.get("id")),
        account_id: AccountId(r.get("account_id")),
        thread_id: r.get::<Option<Uuid>, _>("thread_id").map(ThreadId),
        blob_hash: BlobHash(r.get("blob_hash")),
        message_id_hdr: r.get("message_id_hdr"),
        subject: r.get("subject"),
        from_addr: r.get("from_addr"),
        from_name: r.get("from_name"),
        to_addrs: r.get("to_addrs"),
        cc_addrs: r.get("cc_addrs"),
        date: r.get("date"),
        snippet: r.get("snippet"),
        has_attachments: r.get("has_attachments"),
        attachment_names: r.get("attachment_names"),
        is_seen: r.get("is_seen"),
        is_flagged: r.get("is_flagged"),
        is_answered: r.get("is_answered"),
        is_draft: r.get("is_draft"),
        mailboxes: r.get("mailboxes"),
    }
}

pub async fn thread_messages(tx: &mut Tx, thread: ThreadId) -> Result<Vec<MessageRow>> {
    let rows = sqlx::query(&format!(
        "SELECT {MESSAGE_COLS} FROM messages m WHERE m.thread_id = $1 ORDER BY m.date NULLS FIRST"
    ))
    .bind(thread.0)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.iter().map(row_to_message).collect())
}

/// The Message-ID of a message and the ones it refers to, for an answer.
pub async fn headers_to_answer(tx: &mut Tx, id: MessageId) -> Result<Option<(String, Vec<String>)>> {
    let row: Option<(Option<String>, Vec<String>)> = sqlx::query_as("SELECT message_id_hdr, references_hdr FROM messages WHERE id = $1")
        .bind(id.0)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(row.and_then(|(id, refs)| Some((id?, refs))))
}

pub async fn get_message(tx: &mut Tx, id: MessageId) -> Result<MessageRow> {
    let row = sqlx::query(&format!("SELECT {MESSAGE_COLS} FROM messages m WHERE m.id = $1"))
        .bind(id.0)
        .fetch_optional(&mut **tx)
        .await?;
    row.as_ref().map(row_to_message).ok_or(StoreError::NotFound)
}

/// The newest messages one of the user's addresses `own` sent to `person`,
/// not in the conversation `but`; without those kept from a model `outside`.
/// All addresses in lowercase.
pub async fn sent_to(tx: &mut Tx, own: &[String], person: &str, but: Option<Uuid>, outside: bool, limit: i64) -> Result<Vec<MessageId>> {
    let open = if outside { crate::ai_private::OPEN } else { "true" };
    let ids: Vec<Uuid> = sqlx::query_scalar(&format!(
        "SELECT m.id FROM messages m WHERE m.from_addr = ANY($1) AND $2 = ANY(m.to_addrs) AND NOT m.is_draft
           AND m.thread_id IS DISTINCT FROM $3 AND {open}
         ORDER BY m.date DESC NULLS LAST LIMIT $4"
    ))
    .bind(own)
    .bind(person)
    .bind(but)
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    Ok(ids.into_iter().map(MessageId).collect())
}

/// The messages of an account, or of one of its folders, oldest first, with
/// the names of the folders they are in.
pub async fn to_export(tx: &mut Tx, account: AccountId, mailbox: Option<MailboxId>) -> Result<Vec<(MessageId, Vec<String>)>> {
    let rows = sqlx::query(
        "SELECT m.id, coalesce(f.names, '{}') AS names FROM messages m
         LEFT JOIN (SELECT mm.message_id, array_agg(mb.name ORDER BY mb.name) AS names FROM message_mailboxes mm
                    JOIN mailboxes mb ON mb.id = mm.mailbox_id WHERE mb.account_id = $1 GROUP BY 1) f ON f.message_id = m.id
         WHERE CASE WHEN $2::uuid IS NULL THEN m.id IN (SELECT message_id FROM message_copies WHERE account_id = $1)
                    ELSE m.id IN (SELECT message_id FROM message_mailboxes WHERE mailbox_id = $2) END
         ORDER BY m.date NULLS FIRST, m.id",
    )
    .bind(account.0)
    .bind(mailbox.map(|m| m.0))
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.iter().map(|r| (MessageId(r.get("id")), r.get("names"))).collect())
}

/// The messages of `threads` stored by `as_of` (all of them without it).
pub async fn stored_by(tx: &mut Tx, threads: &[Uuid], as_of: Option<DateTime<Utc>>) -> Result<Vec<MessageId>> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM messages WHERE thread_id = ANY($1) AND ($2::timestamptz IS NULL OR created_at <= $2)
         ORDER BY array_position($1, thread_id), date NULLS FIRST",
    )
    .bind(threads)
    .bind(as_of)
    .fetch_all(&mut **tx)
    .await?;
    Ok(ids.into_iter().map(MessageId).collect())
}

/// Those of `threads` with a message stored after `as_of`.
pub async fn newer_than(tx: &mut Tx, threads: &[Uuid], as_of: DateTime<Utc>) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar("SELECT DISTINCT thread_id FROM messages WHERE thread_id = ANY($1) AND created_at > $2")
        .bind(threads)
        .bind(as_of)
        .fetch_all(&mut **tx)
        .await?)
}

/// The message's file was fetched again and is not the same byte for byte.
pub async fn set_blob_hash(tx: &mut Tx, id: MessageId, hash: &BlobHash, size: i64) -> Result<()> {
    sqlx::query("INSERT INTO blobs (user_id, hash, size) SELECT user_id, $2, $3 FROM messages WHERE id = $1 ON CONFLICT DO NOTHING")
        .bind(id.0)
        .bind(&hash.0)
        .bind(size)
        .execute(&mut **tx)
        .await?;
    sqlx::query("UPDATE messages SET blob_hash = $2 WHERE id = $1").bind(id.0).bind(&hash.0).execute(&mut **tx).await?;
    Ok(())
}

/// Provider copies of a message, for pushing actions back.
pub async fn message_copies(tx: &mut Tx, id: MessageId) -> Result<Vec<(AccountId, String)>> {
    let rows = sqlx::query("SELECT account_id, remote_id FROM message_copies WHERE message_id = $1")
        .bind(id.0)
        .fetch_all(&mut **tx)
        .await?;
    Ok(rows.iter().map(|r| (AccountId(r.get("account_id")), r.get("remote_id"))).collect())
}

/// [`message_copies`] with the mailboxes each copy was last reported in
/// (remote ids; `None` for copies synced before that was recorded).
pub async fn message_copies_with_mailboxes(
    tx: &mut Tx,
    id: MessageId,
) -> Result<Vec<(AccountId, String, Option<Vec<String>>)>> {
    let rows = sqlx::query("SELECT account_id, remote_id, mailboxes FROM message_copies WHERE message_id = $1")
        .bind(id.0)
        .fetch_all(&mut **tx)
        .await?;
    Ok(rows.iter().map(|r| (AccountId(r.get("account_id")), r.get("remote_id"), r.get("mailboxes"))).collect())
}

pub async fn message_account(tx: &mut Tx, id: MessageId) -> Result<Option<AccountId>> {
    let a: Option<Uuid> =
        sqlx::query_scalar("SELECT account_id FROM messages WHERE id = $1").bind(id.0).fetch_optional(&mut **tx).await?;
    Ok(a.map(AccountId))
}

/// Mailboxes the message is currently a member of (all accounts).
pub async fn message_mailbox_ids(tx: &mut Tx, id: MessageId) -> Result<Vec<MailboxId>> {
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT mailbox_id FROM message_mailboxes WHERE message_id = $1")
        .bind(id.0)
        .fetch_all(&mut **tx)
        .await?;
    Ok(ids.into_iter().map(MailboxId).collect())
}

/// Apply a move locally ahead of the provider: leave `remove`, join `add`.
/// The provider's next sync report is the final word.
pub async fn move_local(tx: &mut Tx, user: UserId, id: MessageId, remove: &[MailboxId], add: Option<MailboxId>) -> Result<()> {
    let remove: Vec<Uuid> = remove.iter().map(|m| m.0).collect();
    sqlx::query("DELETE FROM message_mailboxes WHERE message_id = $1 AND mailbox_id = ANY($2)")
        .bind(id.0)
        .bind(&remove)
        .execute(&mut **tx)
        .await?;
    if let Some(add) = add {
        sqlx::query("INSERT INTO message_mailboxes (user_id, message_id, mailbox_id) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
            .bind(user.0)
            .bind(id.0)
            .bind(add.0)
            .execute(&mut **tx)
            .await?;
    }
    record_change(tx, user, "message", id.0, "upsert").await?;
    Ok(())
}

/// Copies to delete for good in an account whose folders Mailmux keeps
/// itself: in Trash for `days`, or taken out of every folder by the user.
pub async fn local_to_destroy(tx: &mut Tx, account: AccountId, days: i32) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT c.remote_id FROM message_copies c
         WHERE c.account_id = $1 AND (
           EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                   WHERE mm.message_id = c.message_id AND mb.account_id = $1 AND mb.role = 'trash'
                     AND mm.added_at < now() - make_interval(days => $2))
           OR NOT EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                          WHERE mm.message_id = c.message_id AND mb.account_id = $1))",
    )
    .bind(account.0)
    .bind(days)
    .fetch_all(&mut **tx)
    .await?)
}

/// Messages in the Trash or Spam (`role`) of `accounts`, oldest first; with
/// `within`, only those it holds for (see [`ThreadQuery`]).
pub async fn in_role(
    tx: &mut Tx,
    accounts: &[AccountId],
    within: Option<&str>,
    role: &str,
    limit: i64,
) -> Result<Vec<MessageId>> {
    let only = within.unwrap_or("TRUE");
    let accounts: Vec<Uuid> = accounts.iter().map(|a| a.0).collect();
    let ids: Vec<Uuid> = sqlx::query_scalar(&format!(
        "SELECT id FROM messages m WHERE EXISTS (
           SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
           WHERE mm.message_id = m.id AND mb.account_id = ANY($1) AND mb.role = $2) AND {only}
         ORDER BY date NULLS FIRST, id LIMIT $3",
    ))
    .bind(&accounts)
    .bind(role)
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    Ok(ids.into_iter().map(MessageId).collect())
}

pub async fn set_local_flags(tx: &mut Tx, user: UserId, id: MessageId, seen: Option<bool>, flagged: Option<bool>) -> Result<()> {
    sqlx::query("UPDATE messages SET is_seen = coalesce($2, is_seen), is_flagged = coalesce($3, is_flagged) WHERE id = $1")
        .bind(id.0)
        .bind(seen)
        .bind(flagged)
        .execute(&mut **tx)
        .await?;
    record_change(tx, user, "message", id.0, "upsert").await?;
    Ok(())
}

pub async fn by_message_id(tx: &mut Tx, message_id_hdr: &str) -> Result<Option<MessageId>> {
    let id: Option<Uuid> = sqlx::query_scalar("SELECT id FROM messages WHERE message_id_hdr = $1 LIMIT 1").bind(message_id_hdr).fetch_optional(&mut **tx).await?;
    Ok(id.map(MessageId))
}

/// The user answered `id`.
pub async fn set_answered(tx: &mut Tx, id: MessageId) -> Result<()> {
    sqlx::query("UPDATE messages SET is_answered = true WHERE id = $1").bind(id.0).execute(&mut **tx).await?;
    Ok(())
}

/// Thread-level flag change. `seen` applies to every message; starring flags
/// the newest message (as Gmail does) and unstarring clears all. Returns the
/// affected message ids so the caller can push the change to providers.
/// Messages stored after `as_of` are left alone.
pub async fn set_thread_flags(
    tx: &mut Tx,
    user: UserId,
    thread: ThreadId,
    seen: Option<bool>,
    flagged: Option<bool>,
    as_of: Option<DateTime<Utc>>,
) -> Result<Vec<MessageId>> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM messages WHERE thread_id = $1 AND ($2::timestamptz IS NULL OR created_at <= $2)
         ORDER BY date NULLS FIRST, id",
    )
        .bind(thread.0)
        .bind(as_of)
        .fetch_all(&mut **tx)
        .await?;
    if ids.is_empty() {
        return Err(StoreError::NotFound);
    }
    let mut touched = std::collections::BTreeSet::new();
    match seen {
        Some(true) => {
            let changed: Vec<Uuid> = sqlx::query_scalar("UPDATE messages SET is_seen = true WHERE id = ANY($1) AND NOT is_seen RETURNING id")
                .bind(&ids)
                .fetch_all(&mut **tx)
                .await?;
            touched.extend(changed);
        }
        // Like Gmail: marking a conversation unread marks its newest message.
        Some(false) => {
            let last = *ids.last().unwrap();
            let r = sqlx::query("UPDATE messages SET is_seen = false WHERE id = $1 AND is_seen").bind(last).execute(&mut **tx).await?;
            if r.rows_affected() > 0 {
                touched.insert(last);
            }
        }
        None => {}
    }
    match flagged {
        Some(true) => {
            let last = *ids.last().unwrap();
            let r = sqlx::query("UPDATE messages SET is_flagged = true WHERE id = $1 AND NOT is_flagged")
                .bind(last)
                .execute(&mut **tx)
                .await?;
            if r.rows_affected() > 0 {
                touched.insert(last);
            }
        }
        Some(false) => {
            let changed: Vec<Uuid> = sqlx::query_scalar("UPDATE messages SET is_flagged = false WHERE id = ANY($1) AND is_flagged RETURNING id")
                .bind(&ids)
                .fetch_all(&mut **tx)
                .await?;
            touched.extend(changed);
        }
        None => {}
    }
    for id in &touched {
        record_change(tx, user, "message", *id, "upsert").await?;
    }
    Ok(touched.into_iter().map(MessageId).collect())
}

#[derive(Debug, Clone, Serialize)]
pub struct Change {
    pub seq: i64,
    pub entity: String,
    pub entity_id: Uuid,
    pub op: String,
}

/// Client catch-up: changes after `since`, oldest first.
pub async fn changes_since(tx: &mut Tx, since: i64, limit: i64) -> Result<Vec<Change>> {
    let rows = sqlx::query("SELECT seq, entity, entity_id, op FROM changes WHERE seq > $1 ORDER BY seq LIMIT $2")
        .bind(since)
        .bind(limit.clamp(1, 5000))
        .fetch_all(&mut **tx)
        .await?;
    Ok(rows
        .iter()
        .map(|r| Change { seq: r.get("seq"), entity: r.get("entity"), entity_id: r.get("entity_id"), op: r.get("op") })
        .collect())
}

/// Unread inbox conversations per account, per account group and overall,
/// for the account switcher.
/// Gmail's tabs, kept as keywords: messages that have one need no
/// header classification.
const GMAIL_TABS: &str =
    "ARRAY['CATEGORY_SOCIAL','CATEGORY_PROMOTIONS','CATEGORY_UPDATES','CATEGORY_FORUMS','CATEGORY_PERSONAL']";

/// Messages stored before categories existed, oldest first, for all users
/// (system transaction): `(user, message, blob hash)`.
pub async fn unclassified(tx: &mut Tx, limit: i64) -> Result<Vec<(UserId, MessageId, String)>> {
    let rows: Vec<(Uuid, Uuid, String)> = sqlx::query_as(&format!(
        "SELECT user_id, id, blob_hash FROM messages
         WHERE category IS NULL AND NOT keywords && {GMAIL_TABS}
         ORDER BY created_at LIMIT $1"
    ))
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.into_iter().map(|(u, m, h)| (UserId(u), MessageId(m), h)).collect())
}

/// Messages whose files are not in the search index yet, newest first,
/// across users (system transaction).
pub async fn files_to_index(tx: &mut Tx, limit: i64) -> Result<Vec<(UserId, MessageId, String)>> {
    let rows: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT user_id, id, blob_hash FROM messages
         WHERE NOT files_indexed AND (has_attachments OR attachment_names <> '{}')
         ORDER BY created_at DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.into_iter().map(|(u, m, h)| (UserId(u), MessageId(m), h)).collect())
}

/// Adds the text found in a message's files to its search index, at the
/// weight of body text, and marks the message done.
pub async fn add_file_text(tx: &mut Tx, id: MessageId, text: &str) -> Result<()> {
    let text: String = text.chars().take(MAX_INDEXED).map(|c| if c == '\0' { ' ' } else { c }).collect();
    sqlx::query(
        "UPDATE messages SET files_indexed = true,
             search_tsv = CASE WHEN $2 = '' THEN search_tsv ELSE mm_index_add(search_tsv, $2, $3) END
         WHERE id = $1 AND NOT files_indexed",
    )
    .bind(id.0)
    .bind(&text)
    .bind(words::parts(&text))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Adds the parts of their words to the search index of up to `limit` older
/// messages, the newest first. Returns how many there were.
pub async fn index_parts(tx: &mut Tx, limit: i64) -> Result<usize> {
    let todo: Vec<(Uuid, Option<String>)> = sqlx::query_as(
        "SELECT id, array_to_string(tsvector_to_array(search_tsv), ' ') FROM messages WHERE NOT parts_indexed
         ORDER BY id DESC LIMIT $1 FOR UPDATE SKIP LOCKED",
    )
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    let (ids, parts): (Vec<Uuid>, Vec<String>) = todo.into_iter().map(|(id, l)| (id, words::parts(&l.unwrap_or_default()))).unzip();
    sqlx::query(
        "UPDATE messages m SET parts_indexed = true,
             search_tsv = CASE WHEN p.parts = '' THEN m.search_tsv ELSE mm_index_add(m.search_tsv, '', p.parts) END
         FROM unnest($1::uuid[], $2::text[]) p(id, parts) WHERE m.id = p.id",
    )
    .bind(&ids)
    .bind(&parts)
    .execute(&mut **tx)
    .await?;
    Ok(ids.len())
}

/// Which of the new messages `ids` to notify about: unread ones in an inbox
/// but not `silent`, in a quiet tab nor only for quiet addresses, and `loud` ones anywhere but in Spam
/// and Trash.
pub async fn to_notify(tx: &mut Tx, ids: &[Uuid], loud: &[Uuid], silent: &[Uuid]) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(concat!(
        "SELECT m.id FROM messages m WHERE m.id = ANY($1) AND NOT m.is_seen
           AND NOT EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                           WHERE mm.message_id = m.id AND mb.role IN ('spam', 'trash'))
           AND (m.id = ANY($2) OR (NOT m.id = ANY($3)
                AND NOT EXISTS (SELECT 1 FROM quiet_tabs q WHERE q.tab = coalesce(",
        msg_category!(),
        ", 'primary'))
                AND NOT EXISTS (SELECT 1 FROM quiet_accounts q WHERE q.account_id = m.account_id AND q.address = '')
                AND NOT (SELECT mm_own(array_prepend(lower(a.email), a.aliases), m.from_addr, m.to_addrs || m.cc_addrs || m.bcc_addrs)
                                <@ ARRAY(SELECT q.address FROM quiet_accounts q WHERE q.account_id = m.account_id)
                         FROM accounts a WHERE a.id = m.account_id)
                AND EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id
                            WHERE mm.message_id = m.id AND mb.role = 'inbox')))"
    ))
    .bind(ids)
    .bind(loud)
    .bind(silent)
    .fetch_all(&mut **tx)
    .await?)
}

/// Messages that may have scanned attachments, newest first, after their
/// other text went in (system transaction).
pub async fn scans_to_index(tx: &mut Tx, limit: i64) -> Result<Vec<(UserId, MessageId, String)>> {
    let rows: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT user_id, id, blob_hash FROM messages
         WHERE NOT scans_indexed AND files_indexed AND attachment_names <> '{}'
         ORDER BY created_at DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.into_iter().map(|(u, m, h)| (UserId(u), MessageId(m), h)).collect())
}

/// Like [`add_file_text`], for what was recognised in scans.
pub async fn add_scan_text(tx: &mut Tx, id: MessageId, text: &str) -> Result<()> {
    let text: String = text.chars().take(MAX_INDEXED).map(|c| if c == '\0' { ' ' } else { c }).collect();
    sqlx::query(
        "UPDATE messages SET scans_indexed = true,
             search_tsv = CASE WHEN $2 = '' THEN search_tsv ELSE mm_index_add(search_tsv, $2, $3) END
         WHERE id = $1 AND NOT scans_indexed",
    )
    .bind(id.0)
    .bind(&text)
    .bind(words::parts(&text))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Messages with a Gmail tab are classified by it: mark them so the
/// background job skips them. Returns how many were marked.
pub async fn mark_gmail_tabbed(tx: &mut Tx) -> Result<u64> {
    Ok(sqlx::query(&format!(
        "UPDATE messages SET category = mm_category(keywords, NULL)
         WHERE category IS NULL AND keywords && {GMAIL_TABS}"
    ))
    .execute(&mut **tx)
    .await?
    .rows_affected())
}

/// Messages whose trust badge is not worked out yet, oldest first, across
/// users (system transaction).
pub async fn untrusted(tx: &mut Tx, limit: i64) -> Result<Vec<Untrusted>> {
    let rows: Vec<(Uuid, Uuid, Uuid, String, Option<String>)> = sqlx::query_as(
        "SELECT user_id, account_id, id, blob_hash, dkim_domain FROM messages WHERE trust IS NULL ORDER BY created_at LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(u, a, m, h, d)| Untrusted {
            user: UserId(u),
            account: AccountId(a),
            id: MessageId(m),
            blob_hash: h,
            dkim_domain: d,
        })
        .collect())
}

/// A message whose trust badge is still to be worked out.
#[derive(Debug, Clone)]
pub struct Untrusted {
    pub user: UserId,
    pub account: AccountId,
    pub id: MessageId,
    pub blob_hash: String,
    /// What Mailmux's own DKIM check found when it arrived, if it ran.
    pub dkim_domain: Option<String>,
}

/// Stores a message's trust badge, whether its sender is verified (brand
/// logos), and the domain Mailmux's own DKIM check verified, if any. True if
/// that shows (no badge yet looks like a normal one).
pub async fn set_auth(
    tx: &mut Tx,
    id: MessageId,
    trust: &str,
    sender_verified: bool,
    dkim_domain: Option<&str>,
) -> Result<bool> {
    let shows: Option<bool> = sqlx::query_scalar(
        "UPDATE messages m SET trust = $2, sender_verified = $3, dkim_domain = $4
         FROM (SELECT id, trust, sender_verified FROM messages WHERE id = $1 FOR UPDATE) o
         WHERE m.id = o.id RETURNING coalesce(o.trust, 'normal') <> $2 OR o.sender_verified <> $3",
    )
    .bind(id.0)
    .bind(trust)
    .bind(sender_verified)
    .bind(dkim_domain)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(shows.unwrap_or(false))
}

/// The domain Mailmux's own DKIM check verified when the message arrived.
pub async fn dkim_domain(tx: &mut Tx, id: MessageId) -> Result<Option<String>> {
    Ok(sqlx::query_scalar("SELECT dkim_domain FROM messages WHERE id = $1")
        .bind(id.0)
        .fetch_optional(&mut **tx)
        .await?
        .flatten())
}

/// What the user answered to the invitation in a message.
pub async fn invite_answer(tx: &mut Tx, id: MessageId) -> Result<Option<String>> {
    Ok(sqlx::query_scalar("SELECT invite_answer FROM messages WHERE id = $1")
        .bind(id.0)
        .fetch_optional(&mut **tx)
        .await?
        .flatten())
}

pub async fn set_invite_answer(tx: &mut Tx, id: MessageId, answer: &str) -> Result<()> {
    sqlx::query("UPDATE messages SET invite_answer = $2 WHERE id = $1").bind(id.0).bind(answer).execute(&mut **tx).await?;
    Ok(())
}

/// Stores a message's header category (system transaction).
pub async fn set_category(tx: &mut Tx, id: MessageId, category: &str) -> Result<()> {
    sqlx::query("UPDATE messages SET category = $2 WHERE id = $1")
        .bind(id.0)
        .bind(category)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[derive(Debug, Default, Clone, serde::Serialize, PartialEq)]
pub struct UnreadCounts {
    pub total: i64,
    pub accounts: std::collections::BTreeMap<Uuid, i64>,
    pub groups: std::collections::BTreeMap<Uuid, i64>,
    /// Per address, for accounts with several.
    pub addresses: std::collections::BTreeMap<Uuid, std::collections::BTreeMap<String, i64>>,
    /// Unread conversations in the whole inbox per category (`primary`, ...).
    /// A conversation counts under the category of its unread messages.
    pub categories: std::collections::BTreeMap<String, i64>,
    /// Unread conversations per Mailmux label.
    pub labels: std::collections::BTreeMap<Uuid, i64>,
}

pub async fn unread_counts(tx: &mut Tx) -> Result<UnreadCounts> {
    let rows: Vec<(String, Option<Uuid>, Option<String>, i64)> = sqlx::query_as(
        "WITH u AS (
             SELECT DISTINCT m.id, m.account_id, m.thread_id, coalesce(m.category_set, mm_category(m.keywords, m.category)) AS category
             FROM messages m
             JOIN message_mailboxes mm ON mm.message_id = m.id
             JOIN mailboxes mb ON mb.id = mm.mailbox_id
             WHERE mb.role = 'inbox' AND NOT m.is_seen AND m.thread_id IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM threads t
                               WHERE t.id = m.thread_id AND t.snoozed_until > now()))
         SELECT 'a', account_id, NULL, count(DISTINCT thread_id) FROM u GROUP BY account_id
         UNION ALL
         SELECT 'g', g.id, NULL, count(DISTINCT s.thread_id)
           FROM (SELECT g.id, u.thread_id FROM account_groups g JOIN u ON u.account_id = ANY(g.account_ids)
                 UNION ALL
                 SELECT ga.group_id, u.thread_id FROM group_addresses ga JOIN u ON u.account_id = ga.account_id
                   JOIN messages m ON m.id = u.id
                   WHERE mm_names(ga.picked, ga.others, ga.main, m.from_addr, m.to_addrs || m.cc_addrs || m.bcc_addrs)) AS s(id, thread_id)
             JOIN account_groups g ON g.id = s.id GROUP BY g.id
         UNION ALL
         SELECT 'o', u.account_id, x.address, count(DISTINCT u.thread_id)
           FROM u JOIN accounts a ON a.id = u.account_id AND cardinality(a.aliases) > 0
             JOIN messages m ON m.id = u.id
             CROSS JOIN LATERAL unnest(mm_own(array_prepend(lower(a.email), a.aliases), m.from_addr, m.to_addrs || m.cc_addrs || m.bcc_addrs)) AS x(address)
           GROUP BY u.account_id, x.address
         UNION ALL
         SELECT 'c', NULL, category, count(DISTINCT thread_id) FROM u GROUP BY category
         UNION ALL
         SELECT 't', NULL, NULL, count(DISTINCT thread_id) FROM u",
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut out = UnreadCounts::default();
    for (kind, id, cat, n) in rows {
        match (kind.as_str(), id) {
            ("c", _) => {
                out.categories.insert(cat.unwrap_or_default(), n);
            }
            ("a", Some(id)) => {
                out.accounts.insert(id, n);
            }
            ("o", Some(id)) => {
                out.addresses.entry(id).or_default().insert(cat.unwrap_or_default(), n);
            }
            ("g", Some(id)) => {
                out.groups.insert(id, n);
            }
            _ => out.total = n,
        }
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{accounts, testutil, users::{NewUser, Role}};
    use mailmux_core::{MailboxRole, ProviderKind, RemoteMailbox};

    #[test]
    fn the_same_id_is_a_copy_a_later_draft_or_another_mail() {
        let at = |m: i64| DateTime::from_timestamp(1_800_000_000 + m * 60, 0);
        let (mail, draft) = (false, true);
        assert_eq!(known(("a", mail, at(0)), ("a", mail, at(999))), Known::Copy, "same bytes");
        assert_eq!(known(("a", mail, at(0)), ("b", mail, at(0))), Known::Copy, "another account or a list");
        assert_eq!(known(("a", mail, at(0)), ("b", mail, None)), Known::Copy);
        assert_eq!(known(("a", mail, at(0)), ("b", mail, at(60))), Known::Other);
        assert_eq!(known(("a", mail, at(60)), ("b", mail, at(0))), Known::Other, "read from the newest on");
        assert_eq!(known(("a", draft, at(0)), ("b", draft, at(0))), Known::Later);
        assert_eq!(known(("a", draft, at(5)), ("b", draft, at(0))), Known::Copy, "an older state");
        assert_eq!(known(("a", draft, at(0)), ("b", mail, at(60))), Known::Later, "sent");
        assert_eq!(known(("a", mail, at(0)), ("b", draft, at(60))), Known::Copy);
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn a_draft_is_kept_as_it_was_last_and_a_reused_id_hides_nothing() {
        let store = testutil::store().await;
        let email = format!("k{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "K", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "me@x.example", "", b"c").await.unwrap();
        let folder = |n: &str, role| RemoteMailbox { remote_id: n.into(), name: n.into(), role, delimiter: None, selectable: true };
        let folders = [folder("INBOX", MailboxRole::Inbox), folder("Drafts", MailboxRole::Drafts), folder("Sent", MailboxRole::Sent)];
        accounts::sync_mailboxes(&mut tx, u.id, acc.id, &folders).await.unwrap();
        async fn put(tx: &mut Tx, (u, acc): (UserId, AccountId), remote: &str, hash: &str, subject: &str, minutes: i64) -> (IngestOutcome, (String, bool), i32) {
            let mut m = sample("k1@x", hash);
            m.subject = subject.into();
            m.from_addr = "me@x.example".into();
            m.to_addrs = vec!["nia@x.example".into()];
            m.date = DateTime::from_timestamp(1_800_000_000 + minutes * 60, 0);
            let place = remote.split('/').next().unwrap().to_string();
            let flags = Flags { draft: place == "Drafts", ..Default::default() };
            let o = ingest(tx, u, acc, remote, &[place], &flags, &m).await.unwrap();
            let row = sqlx::query_as("SELECT subject, is_draft FROM messages WHERE id = $1").bind(o.message_id.0).fetch_one(&mut **tx).await.unwrap();
            let written = sqlx::query_scalar("SELECT coalesce(max(sent_count), 0) FROM contacts WHERE email = 'nia@x.example'").fetch_one(&mut **tx).await.unwrap();
            (o, row, written)
        }
        let who = (u.id, acc.id);
        let (first, _, written) = put(&mut tx, who, "Drafts/1", "k1", "Hi", 0).await;
        assert!(first.created && written == 0);
        let (o, row, written) = put(&mut tx, who, "Drafts/2", "k2", "Hike on Sat", 1).await;
        assert!(!o.created && o.replaced && o.message_id == first.message_id && written == 0);
        assert_eq!(row, ("Hike on Sat".into(), true));
        let (o, row, written) = put(&mut tx, who, "Sent/1", "k3", "Hike on Saturday", 60).await;
        assert!(o.replaced && o.message_id == first.message_id && written == 1);
        assert_eq!(row, ("Hike on Saturday".into(), false));
        for r in ["Drafts/1", "Drafts/2"] {
            remove_copy(&mut tx, u.id, acc.id, r, false).await.unwrap();
        }
        let (o, row, _) = put(&mut tx, who, "Drafts/3", "k2", "Hike on Sat", 1).await;
        assert!(!o.created && !o.replaced);
        assert_eq!(row, ("Hike on Saturday".into(), false), "a draft left behind");
        remove_copy(&mut tx, u.id, acc.id, "Drafts/3", false).await.unwrap();

        let (o, _, _) = put(&mut tx, who, "INBOX/1", "k4", "Hike on Saturday", 60).await;
        assert!(!o.created && !o.replaced, "the copy a list sends back");
        let (other, _, _) = put(&mut tx, who, "INBOX/2", "k5", "Scan", 5000).await;
        assert!(other.created && other.id_taken);
        let (again, _, _) = put(&mut tx, who, "INBOX/3", "k5", "Scan", 5000).await;
        assert!(!again.created && again.message_id == other.message_id, "moved or read anew");
        tx.rollback().await.unwrap();
        store.delete_user(u.id).await.unwrap();
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn parts_of_words_are_found_in_new_and_older_mail() {
        let store = testutil::store().await;
        let email = format!("p{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "P", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "me@x.example", "", b"c").await.unwrap();
        let mut m = sample("p1@x", "p1");
        m.body_text = "See www.shop.example/offers 会议记录 and no plain word".into();
        m.attachment_names = vec!["report_final_v2.pdf".into()];
        let id = ingest(&mut tx, u.id, acc.id, "1", &[], &Flags::default(), &m).await.unwrap().message_id;
        add_file_text(&mut tx, id, "code AB-77/2026").await.unwrap();
        async fn finds(tx: &mut Tx) -> Vec<&'static str> {
            let mut out = Vec::new();
            for w in ["report", "offers", "shop", "会议", "77", "plain", "other"] {
                let n: i64 = sqlx::query_scalar("SELECT count(*) FROM messages WHERE search_tsv @@ plainto_tsquery('simple', $1)").bind(w).fetch_one(&mut **tx).await.unwrap();
                out.extend((n > 0).then_some(w));
            }
            out
        }
        let all = ["report", "offers", "shop", "会议", "77", "plain"];
        assert_eq!(finds(&mut tx).await, all);
        sqlx::query("UPDATE messages SET parts_indexed = false, search_tsv = to_tsvector('simple', $2) WHERE id = $1")
            .bind(id.0)
            .bind("See www.shop.example/offers 会议记录 and no plain word report_final_v2.pdf code AB-77/2026")
            .execute(&mut *tx)
            .await
            .unwrap();
        assert_eq!(finds(&mut tx).await, ["plain"]);
        assert_eq!(index_parts(&mut tx, 10).await.unwrap(), 1);
        assert_eq!(index_parts(&mut tx, 10).await.unwrap(), 0);
        assert_eq!(finds(&mut tx).await, all);
        tx.rollback().await.unwrap();
        store.delete_user(u.id).await.unwrap();
    }

    /// An index entry has room for 1 MB of different words.
    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn mail_with_too_many_words_is_stored_all_the_same() {
        let store = testutil::store().await;
        let email = format!("w{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "W", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "me@x.example", "", b"c").await.unwrap();
        // Different words of `len` letters, `of` them from `first` on.
        let words = |first: u32, of: usize, len: usize, sep: &str| {
            let word = |mut n: usize| {
                (0..len).map(|_| { let c = char::from_u32(first + (n % of) as u32).unwrap(); n /= of; c }).collect::<String>()
            };
            (0..MAX_INDEXED / (len + 1)).map(word).collect::<Vec<_>>().chunks(2).map(|w| w.join(sep)).collect::<Vec<_>>().join(" ")
        };
        for (i, body) in [
            words(0x430, 32, 8, "-"),
            words(0x430, 32, 4, "/"),
            words(0x10428, 40, 9, "-"),
            words(0x10428, 40, 5, "."),
            words(0x20000, 40_000, 2, " "),
            words(0x20000, 40_000, 7, "-"),
        ]
        .into_iter()
        .enumerate()
        {
            let first: String = body.chars().take_while(|c| c.is_alphanumeric()).collect();
            let m = NewMessage { subject: "zucchina".into(), body_text: body.clone(), ..sample(&format!("w{i}@x"), &format!("w{i}")) };
            let id = ingest(&mut tx, u.id, acc.id, &i.to_string(), &[], &Flags::default(), &m).await.unwrap().message_id;
            add_file_text(&mut tx, id, &words(0x10428, 39, 9, "-")).await.unwrap();
            add_scan_text(&mut tx, id, &words(0x10428, 38, 9, "-")).await.unwrap();
            sqlx::query("UPDATE messages SET parts_indexed = false WHERE id = $1").bind(id.0).execute(&mut *tx).await.unwrap();
            for w in ["zucchina", &first] {
                let found: bool = sqlx::query_scalar("SELECT search_tsv @@ plainto_tsquery('simple', $2) FROM messages WHERE id = $1")
                    .bind(id.0)
                    .bind(w)
                    .fetch_one(&mut *tx)
                    .await
                    .unwrap();
                assert!(found, "{i}: {w}");
            }
        }
        assert_eq!(index_parts(&mut tx, 10).await.unwrap(), 6);
        tx.rollback().await.unwrap();
        store.delete_user(u.id).await.unwrap();
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn an_answer_can_outlive_its_message() {
        let store = testutil::store().await;
        let email = format!("o{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "O", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "me@x.example", "", b"c").await.unwrap();
        let m = NewMessage { references: vec!["first@x".into()], ..sample("second@x", "o1") };
        let id = ingest(&mut tx, u.id, acc.id, "1", &[], &Flags::default(), &m).await.unwrap().message_id;
        let known = headers_to_answer(&mut tx, id).await.unwrap();
        assert_eq!(known, Some(("second@x".into(), vec!["first@x".into()])));
        assert_eq!(headers_to_answer(&mut tx, MessageId(Uuid::new_v4())).await.unwrap(), None);
        tx.rollback().await.unwrap();
        store.delete_user(u.id).await.unwrap();
    }

    #[test]
    fn a_row_names_two_files_and_counts_each_once() {
        use serde_json::json;
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let f = |part: i64, name: &str| json!({"part": part, "name": name, "type": "application/pdf", "size": 9, "kind": "pdf"});
        let (shown, n) = thread_files(&[
            json!({"m": a, "f": [f(1, "offer.pdf")]}),
            json!({"m": b, "f": [f(1, "offer.pdf"), f(2, "plan.pdf"), f(3, "terms.pdf")]}),
        ]);
        assert_eq!(n, 3);
        assert_eq!(
            shown.iter().map(|f| (f.message_id, f.filename.as_deref().unwrap())).collect::<Vec<_>>(),
            [(a, "offer.pdf"), (b, "plan.pdf")]
        );
        assert_eq!(thread_files(&[]), (vec![], 0));
        assert_eq!(thread_files(&[json!({"m": a, "f": []})]), (vec![], 0));
    }

    pub(crate) fn sample(mid: &str, hash: &str) -> NewMessage {
        NewMessage {
            blob_hash: hash.into(),
            size: 10,
            message_id_hdr: Some(mid.into()),
            subject: "Fattura di prova".into(),
            normalized_subject: "fattura di prova".into(),
            from_addr: "Mario@Example.com".into(),
            from_name: "Mario Rossi".into(),
            to_addrs: vec!["me@example.com".into()],
            snippet: "ciao".into(),
            body_text: "città perché".into(),
            date: Some(Utc::now()),
            ..Default::default()
        }
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn a_row_of_own_mail_names_who_it_went_to() {
        let store = testutil::store().await;
        let email = format!("w{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "W", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "me@x.example", "", b"c").await.unwrap();
        let sent = RemoteMailbox { remote_id: "Sent".into(), name: "Sent".into(), role: MailboxRole::Sent, delimiter: None, selectable: true };
        accounts::sync_mailboxes(&mut tx, u.id, acc.id, &[sent]).await.unwrap();
        let t = ThreadId::new();
        let mut put = async |n: u8, from: &str, to: &[&str]| {
            let mut m = sample(&format!("{n}@w"), &format!("w{n}{n}"));
            m.from_addr = from.into();
            m.sender_verified = true;
            m.to_addrs = to.iter().map(|a| a.to_string()).collect();
            m.date = Some(Utc::now() + chrono::TimeDelta::seconds(n.into()));
            let r = ingest(&mut tx, u.id, acc.id, &format!("Sent/{n}"), &["Sent".into()], &Flags::default(), &m).await.unwrap();
            assign_thread(&mut tx, u.id, r.message_id, t).await.unwrap();
            refresh_thread(&mut tx, u.id, t).await.unwrap();
            let row = list_threads(&mut tx, &ThreadQuery { limit: 10, ..Default::default() }).await.unwrap().remove(0);
            (row.to, row.avatar_addr, row.avatar_verified)
        };
        // A note to oneself is from oneself.
        assert_eq!(put(1, "me@x.example", &["me@x.example"]).await, (vec![], "me@x.example".into(), true));
        let (to, addr, verified) = put(2, "me@x.example", &["me@x.example", "bea@x.example", "carl@x.example"]).await;
        assert_eq!((to, addr, verified), (vec!["bea@x.example".into(), "carl@x.example".into()], "bea@x.example".into(), false));
        assert_eq!(put(3, "carl@x.example", &["me@x.example"]).await, (vec![], "carl@x.example".into(), true));
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn unread_counts_per_account_and_group() {
        let store = testutil::store().await;
        let email = format!("c{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "C", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let mb = |id: &str, role| RemoteMailbox { remote_id: id.into(), name: id.into(), role, delimiter: None, selectable: true };
        let a = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "a@x.example", "", b"c").await.unwrap();
        let b = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "b@x.example", "", b"c").await.unwrap();
        for acc in [a.id, b.id] {
            accounts::sync_mailboxes(&mut tx, u.id, acc, &[mb("INBOX", MailboxRole::Inbox), mb("Archive", MailboxRole::Archive)]).await.unwrap();
        }
        let unseen = Flags::default();
        let seen = Flags { seen: true, ..Default::default() };
        let mut put = async |acc: AccountId, rid: &str, folder: &str, f: &Flags, mid: &str| {
            let r = ingest(&mut tx, u.id, acc, rid, &[folder.into()], f, &sample(mid, &format!("h{mid}"))).await.unwrap();
            let t = ThreadId::new();
            assign_thread(&mut tx, u.id, r.message_id, t).await.unwrap();
        };
        put(a.id, "1", "INBOX", &unseen, "a1").await;
        put(a.id, "2", "INBOX", &unseen, "a2").await;
        put(a.id, "3", "INBOX", &seen, "a3").await;
        put(a.id, "4", "Archive", &unseen, "a4").await; // not in the inbox
        put(b.id, "1", "INBOX", &unseen, "b1").await;
        let g = crate::groups::create(&mut tx, u.id, "Both", &[a.id.0, b.id.0], &[]).await.unwrap();
        let only_b = crate::groups::create(&mut tx, u.id, "B", &[b.id.0], &[]).await.unwrap();

        let c = unread_counts(&mut tx).await.unwrap();
        assert_eq!(c.total, 3);
        assert_eq!(c.accounts.get(&a.id.0), Some(&2));
        assert_eq!(c.accounts.get(&b.id.0), Some(&1));
        assert_eq!(c.groups.get(&g.id), Some(&3));
        assert_eq!(c.groups.get(&only_b.id), Some(&1));
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn categories_filter_count_and_prefer_gmail_tabs() {
        let store = testutil::store().await;
        let email = format!("k{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "K", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "k@x.example", "", b"c").await.unwrap();
        accounts::sync_mailboxes(&mut tx, u.id, acc.id, &[RemoteMailbox { remote_id: "INBOX".into(), name: "INBOX".into(), role: MailboxRole::Inbox, delimiter: None, selectable: true }]).await.unwrap();
        let unseen = Flags::default();
        let social_tab = Flags { keywords: vec!["CATEGORY_SOCIAL".into()], ..Default::default() };
        let seen = Flags { seen: true, ..Default::default() };
        let mut put = async |mid: &str, cat: Option<&str>, f: &Flags| {
            let mut m = sample(mid, &format!("hk{mid}"));
            m.category = cat.map(str::to_string);
            let r = ingest(&mut tx, u.id, acc.id, mid, &["INBOX".into()], f, &m).await.unwrap();
            let t = ThreadId::new();
            assign_thread(&mut tx, u.id, r.message_id, t).await.unwrap();
            (r.message_id, t)
        };
        let (_, primary) = put("p1", Some("primary"), &unseen).await;
        let (_, promo) = put("pr1", Some("promotions"), &unseen).await;
        // Gmail's tab wins over the header category.
        let (tabbed, social) = put("g1", Some("updates"), &social_tab).await;
        // Stored before categories: no category yet.
        let (old, old_t) = put("n1", None, &seen).await;

        let list = |cat: &'static str| ThreadQuery { role: Some("inbox"), limit: 50, category: Some(cat), ..Default::default() };
        let ids = |v: Vec<ThreadSummary>| v.into_iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(ids(list_threads(&mut tx, &list("promotions")).await.unwrap()), vec![promo]);
        assert_eq!(ids(list_threads(&mut tx, &list("social")).await.unwrap()), vec![social]);
        let prim = list_threads(&mut tx, &list("primary")).await.unwrap();
        assert!(prim.iter().all(|t| t.category == "primary"));
        assert_eq!(prim.len(), 2, "unclassified mail shows as primary");
        assert!(ids(prim).contains(&primary));

        // Page by page, the oldest first is the newest first turned round;
        // these all have the same date.
        sqlx::query("UPDATE threads SET last_date = now()").execute(&mut *tx).await.unwrap();
        let mut pages: [Vec<ThreadId>; 2] = Default::default();
        for (oldest, seen) in [false, true].into_iter().zip(&mut pages) {
            let mut q = ThreadQuery { role: Some("inbox"), oldest, limit: 1, ..Default::default() };
            while let Some(t) = list_threads(&mut tx, &q).await.unwrap().pop() {
                (q.before, q.before_id) = (t.last_date, Some(t.id));
                seen.push(t.id);
            }
        }
        pages[1].reverse();
        assert_eq!(pages[0].len(), 4);
        assert_eq!(pages[0], pages[1]);

        let c = unread_counts(&mut tx).await.unwrap();
        assert_eq!(c.categories.get("primary"), Some(&1));
        assert_eq!(c.categories.get("promotions"), Some(&1));
        assert_eq!(c.categories.get("social"), Some(&1));

        let todo: Vec<MessageId> = unclassified(&mut tx, 1000).await.unwrap().into_iter().map(|r| r.1).collect();
        assert!(todo.contains(&old));
        assert!(!todo.contains(&tabbed));
        set_category(&mut tx, old, "updates").await.unwrap();
        assert_eq!(ids(list_threads(&mut tx, &list("updates")).await.unwrap()), vec![old_t]);
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn only_old_trash_is_emptied() {
        let store = testutil::store().await;
        let email = format!("t{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "T", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Pop3, "t@x.example", "", b"c").await.unwrap();
        let mb = |id: &str, role| RemoteMailbox { remote_id: id.into(), name: id.into(), role, delimiter: None, selectable: true };
        accounts::sync_mailboxes(&mut tx, u.id, acc.id, &[mb("INBOX", MailboxRole::Inbox), mb("Trash", MailboxRole::Trash)]).await.unwrap();
        for (mid, folder, days) in [("old", "Trash", 31), ("new", "Trash", 29), ("kept", "INBOX", 300)] {
            let r = ingest(&mut tx, u.id, acc.id, mid, &[folder.into()], &Flags::default(), &sample(&format!("<{mid}@x>"), mid)).await.unwrap();
            sqlx::query("UPDATE message_mailboxes SET added_at = now() - make_interval(days => $2) WHERE message_id = $1")
                .bind(r.message_id.0)
                .bind(days)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        assert_eq!(local_to_destroy(&mut tx, acc.id, 30).await.unwrap(), vec!["old".to_string()]);
        // Deleted for good by the user: out of every folder.
        let binned = in_role(&mut tx, &[acc.id], None, "trash", 10).await.unwrap();
        assert_eq!(binned.len(), 2);
        assert!(in_role(&mut tx, &[acc.id], None, "spam", 10).await.unwrap().is_empty());
        let boxes = message_mailbox_ids(&mut tx, binned[0]).await.unwrap();
        move_local(&mut tx, u.id, binned[1], &boxes, None).await.unwrap();
        let mut gone = local_to_destroy(&mut tx, acc.id, 30).await.unwrap();
        gone.sort();
        assert_eq!(gone, vec!["new".to_string(), "old".to_string()]);
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn labels_follow_the_message_id_across_a_resync() {
        use crate::labels;
        let store = testutil::store().await;
        let email = format!("l{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "L", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Pop3, "l@x.example", "", b"c").await.unwrap();
        accounts::sync_mailboxes(&mut tx, u.id, acc.id, &[RemoteMailbox { remote_id: "INBOX".into(), name: "INBOX".into(), role: MailboxRole::Inbox, delimiter: None, selectable: true }]).await.unwrap();
        let mut put = async |mid: &str, hash: &str| {
            let r = ingest(&mut tx, u.id, acc.id, mid, &["INBOX".into()], &Flags::default(), &sample(mid, hash)).await.unwrap();
            let t = ThreadId::new();
            assign_thread(&mut tx, u.id, r.message_id, t).await.unwrap();
            (r.message_id, t)
        };
        let (m1, t1) = put("<a@x>", "la").await;
        let (_, t2) = put("<b@x>", "lb").await;
        drop(put);

        let work = labels::create(&mut tx, u.id, "Work", Some("teal")).await.unwrap();
        assert!(matches!(labels::create(&mut tx, u.id, "work", None).await, Err(StoreError::Conflict(_))));
        assert_eq!(labels::set_on_threads(&mut tx, u.id, work.id, &[t1], true).await.unwrap(), vec![t1]);
        assert!(labels::set_on_threads(&mut tx, u.id, work.id, &[t1], true).await.unwrap().is_empty(), "already on");

        let by_label = ThreadQuery { label: Some(work.id), limit: 50, ..Default::default() };
        let got = list_threads(&mut tx, &by_label).await.unwrap();
        assert_eq!(got.iter().map(|t| t.id).collect::<Vec<_>>(), vec![t1]);
        assert_eq!(got[0].labels, vec![work.id]);
        let inbox = list_threads(&mut tx, &ThreadQuery { role: Some("inbox"), limit: 50, ..Default::default() }).await.unwrap();
        assert!(inbox.iter().find(|t| t.id == t2).unwrap().labels.is_empty());
        // Trust badges: not worked out yet reads normal; the worst one wins.
        assert_eq!(inbox.iter().find(|t| t.id == t1).unwrap().trust, "normal");
        assert_eq!(untrusted(&mut tx, 10).await.unwrap().len(), 2);
        set_auth(&mut tx, m1, "suspicious", false, Some("x.example")).await.unwrap();
        assert_eq!(dkim_domain(&mut tx, m1).await.unwrap().as_deref(), Some("x.example"));
        assert_eq!(untrusted(&mut tx, 10).await.unwrap().len(), 1);
        let inbox = list_threads(&mut tx, &ThreadQuery { role: Some("inbox"), limit: 50, ..Default::default() }).await.unwrap();
        assert_eq!(inbox.iter().find(|t| t.id == t1).unwrap().trust, "suspicious");
        assert_eq!(labels::unread_counts(&mut tx).await.unwrap(), vec![(work.id, 1)]);

        // A re-sync stores the message again under a new row and thread.
        sqlx::query("DELETE FROM messages WHERE id = $1").bind(m1.0).execute(&mut *tx).await.unwrap();
        let r = ingest(&mut tx, u.id, acc.id, "<a@x>", &["INBOX".into()], &Flags::default(), &sample("<a@x>", "la")).await.unwrap();
        let t3 = ThreadId::new();
        assign_thread(&mut tx, u.id, r.message_id, t3).await.unwrap();
        let got = list_threads(&mut tx, &by_label).await.unwrap();
        assert_eq!(got.iter().map(|t| t.id).collect::<Vec<_>>(), vec![t3]);

        // A rule's action, then taking it off and deleting the label.
        assert_eq!(labels::add_to_messages(&mut tx, u.id, work.id, &[r.message_id.0]).await.unwrap(), 0);
        assert_eq!(labels::set_on_threads(&mut tx, u.id, work.id, &[t3], false).await.unwrap(), vec![t3]);
        assert!(list_threads(&mut tx, &by_label).await.unwrap().is_empty());
        let renamed = labels::update(&mut tx, work.id, Some("Job"), Some(None)).await.unwrap();
        assert_eq!((renamed.name.as_str(), renamed.color), ("Job", None));
        labels::delete(&mut tx, work.id).await.unwrap();
        assert!(matches!(labels::set_on_threads(&mut tx, u.id, work.id, &[t2], true).await, Err(StoreError::NotFound)));
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn marking_a_thread_unread_marks_its_newest_message() {
        let store = testutil::store().await;
        let email = format!("r{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "R", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "r@x.example", "", b"c").await.unwrap();
        accounts::sync_mailboxes(&mut tx, u.id, acc.id, &[RemoteMailbox { remote_id: "INBOX".into(), name: "INBOX".into(), role: MailboxRole::Inbox, delimiter: None, selectable: true }]).await.unwrap();
        let seen = Flags { seen: true, ..Default::default() };
        let t = ThreadId::new();
        let mut ids = vec![];
        for (i, mid) in ["old@x", "new@x"].iter().enumerate() {
            let mut m = sample(mid, &format!("hh{i}"));
            m.date = Some(Utc::now() + chrono::Duration::minutes(i as i64));
            let r = ingest(&mut tx, u.id, acc.id, &format!("INBOX\u{1F}1\u{1F}{i}"), &["INBOX".into()], &seen, &m).await.unwrap();
            assign_thread(&mut tx, u.id, r.message_id, t).await.unwrap();
            ids.push(r.message_id);
        }
        let touched = set_thread_flags(&mut tx, u.id, t, Some(false), None, None).await.unwrap();
        assert_eq!(touched, vec![ids[1]]);
        assert!(get_message(&mut tx, ids[0]).await.unwrap().is_seen);
        assert!(!get_message(&mut tx, ids[1]).await.unwrap().is_seen);
        // Marking read again touches only that one.
        assert_eq!(set_thread_flags(&mut tx, u.id, t, Some(true), None, None).await.unwrap(), vec![ids[1]]);

        // Chosen offline before the newer one arrived: only the older counts.
        let then = Utc::now() - chrono::Duration::hours(1);
        sqlx::query("UPDATE messages SET created_at = $2, is_seen = false WHERE id = $1")
            .bind(ids[0].0).bind(then - chrono::Duration::hours(1)).execute(&mut *tx).await.unwrap();
        sqlx::query("UPDATE messages SET is_seen = false WHERE id = $1").bind(ids[1].0).execute(&mut *tx).await.unwrap();
        assert_eq!(set_thread_flags(&mut tx, u.id, t, Some(true), Some(true), Some(then)).await.unwrap(), vec![ids[0]]);
        assert_eq!(stored_by(&mut tx, &[t.0], Some(then)).await.unwrap(), vec![ids[0]]);
        assert_eq!(stored_by(&mut tx, &[t.0], None).await.unwrap(), ids);
        assert_eq!(newer_than(&mut tx, &[t.0], then).await.unwrap(), vec![t.0]);
        assert!(newer_than(&mut tx, &[t.0], Utc::now() + chrono::Duration::hours(1)).await.unwrap().is_empty());

        // Its file was fetched again and is written differently.
        set_blob_hash(&mut tx, ids[0], &BlobHash("other".into()), 5).await.unwrap();
        assert_eq!(get_message(&mut tx, ids[0]).await.unwrap().blob_hash, BlobHash("other".into()));
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn two_copies_of_one_message_keep_both_folders() {
        // Outlook keeps mail sent to yourself as two items, Sent Items and
        // Inbox, with one Message-ID: one message, in both folders.
        let store = testutil::store().await;
        let email = format!("c{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "C", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let mb = |id: &str, role| RemoteMailbox { remote_id: id.into(), name: id.into(), role, delimiter: None, selectable: true };
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Graph, "me@outlook.example", "", b"c").await.unwrap();
        accounts::sync_mailboxes(&mut tx, u.id, acc.id, &[mb("in", MailboxRole::Inbox), mb("sent", MailboxRole::Sent), mb("arch", MailboxRole::Archive)])
            .await
            .unwrap();
        async fn boxes(tx: &mut Tx, id: MessageId) -> Vec<String> {
            let mut v: Vec<String> = sqlx::query_scalar(
                "SELECT mb.remote_id FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id WHERE mm.message_id = $1",
            )
            .bind(id.0)
            .fetch_all(&mut **tx)
            .await
            .unwrap();
            v.sort();
            v
        }
        let m = sample("self@x", "hself");
        let f = Flags::default();
        let a = ingest(&mut tx, u.id, acc.id, "item-sent", &["sent".into()], &f, &m).await.unwrap();
        let b = ingest(&mut tx, u.id, acc.id, "item-in", &["in".into()], &f, &m).await.unwrap();
        assert_eq!(a.message_id, b.message_id);
        let id = a.message_id;
        assert_eq!(boxes(&mut tx, id).await, ["in", "sent"]);
        // A later report of one copy (a flag change) keeps the other's folder.
        update_copy(&mut tx, u.id, acc.id, "item-sent", &["sent".into()], &f, true).await.unwrap();
        assert_eq!(boxes(&mut tx, id).await, ["in", "sent"]);
        // Moving the Inbox copy to Archive moves only that one.
        update_copy(&mut tx, u.id, acc.id, "item-in", &["arch".into()], &f, true).await.unwrap();
        assert_eq!(boxes(&mut tx, id).await, ["arch", "sent"]);
        // Deleting it leaves the Sent Items copy where it is.
        remove_copy(&mut tx, u.id, acc.id, "item-in", false).await.unwrap();
        assert_eq!(boxes(&mut tx, id).await, ["sent"]);
        tx.rollback().await.unwrap();
    }

    /// A sync that reports an archived message as read before the provider
    /// has been told of the move must not put it back.
    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn a_sync_leaves_alone_what_still_waits() {
        let store = testutil::store().await;
        let email = format!("w{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "W", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let mb = |id: &str, role| RemoteMailbox { remote_id: id.into(), name: id.into(), role, delimiter: None, selectable: true };
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "me@imap.example", "", b"c").await.unwrap();
        accounts::sync_mailboxes(&mut tx, u.id, acc.id, &[mb("INBOX", MailboxRole::Inbox), mb("Archive", MailboxRole::Archive)]).await.unwrap();
        let boxes = accounts::list_mailboxes(&mut tx, None).await.unwrap();
        let at = |role: &str| boxes.iter().find(|b| b.role == role).unwrap().id;
        let (rid, inbox, f) = ("INBOX\u{1F}1\u{1F}3", ["INBOX".to_string()], Flags::default());
        let id = ingest(&mut tx, u.id, acc.id, rid, &inbox, &f, &sample("wait@x", "ww")).await.unwrap().message_id;

        set_local_flags(&mut tx, u.id, id, None, Some(true)).await.unwrap();
        let star = mailmux_core::RemoteAction::SetFlags { remote_id: rid.into(), flags: Flags { flagged: true, ..f.clone() } };
        let star = crate::actions::enqueue(&mut tx, u.id, acc.id, &star).await.unwrap();
        move_local(&mut tx, u.id, id, &[at("inbox")], Some(at("archive"))).await.unwrap();
        let go = mailmux_core::RemoteAction::Move { remote_id: rid.into(), to_mailbox: "Archive".into() };
        let go = crate::actions::enqueue(&mut tx, u.id, acc.id, &go).await.unwrap();

        let seen = Flags { seen: true, ..f };
        update_copy(&mut tx, u.id, acc.id, rid, &inbox, &seen, false).await.unwrap();
        let m = get_message(&mut tx, id).await.unwrap();
        assert!(m.is_flagged);
        assert_eq!(m.mailboxes, ["archive:Archive"]);

        // The star is set, so what the server says about flags counts again.
        crate::actions::done(&mut tx, star).await.unwrap();
        update_copy(&mut tx, u.id, acc.id, rid, &inbox, &seen, false).await.unwrap();
        let m = get_message(&mut tx, id).await.unwrap();
        assert!(m.is_seen && !m.is_flagged);
        assert_eq!(m.mailboxes, ["archive:Archive"]);

        // The server refused the move.
        crate::actions::done(&mut tx, go).await.unwrap();
        as_reported(&mut tx, u.id, acc.id, rid).await.unwrap();
        assert_eq!(get_message(&mut tx, id).await.unwrap().mailboxes, ["inbox:INBOX"]);

        // Selecting all finds it, in the list and in a search.
        let q = ThreadQuery { role: Some("inbox"), limit: 10, ..Default::default() };
        sqlx::query("INSERT INTO threads (id, user_id) VALUES ($1, $2)").bind(id.0).bind(u.id.0).execute(&mut *tx).await.unwrap();
        sqlx::query("UPDATE messages SET thread_id = $1 WHERE id = $1").bind(id.0).execute(&mut *tx).await.unwrap();
        assert_eq!(list_thread_ids(&mut tx, &q).await.unwrap(), [id.0]);
        assert_eq!(search_thread_ids(&mut tx, "m.is_seen", |q| q, 10).await.unwrap(), [id.0]);
        assert!(search_thread_ids(&mut tx, "m.is_flagged", |q| q, 10).await.unwrap().is_empty());
        assert_eq!(thread_accounts(&mut tx, &[id.0]).await.unwrap(), [acc.id.0]);
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn authoritative_moves_and_cross_account_removal() {
        let store = testutil::store().await;
        let email = format!("g{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "G", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let mb = |id: &str, role| RemoteMailbox { remote_id: id.into(), name: id.into(), role, delimiter: None, selectable: true };
        let graph = accounts::create_account(&mut tx, u.id, ProviderKind::Graph, "me@outlook.example", "", b"c").await.unwrap();
        accounts::sync_mailboxes(&mut tx, u.id, graph.id, &[mb("Inbox", MailboxRole::Inbox), mb("Archive", MailboxRole::Archive)]).await.unwrap();
        let imap = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "me@imap.example", "", b"c").await.unwrap();
        accounts::sync_mailboxes(&mut tx, u.id, imap.id, &[mb("INBOX", MailboxRole::Inbox)]).await.unwrap();

        let f = Flags::default();
        let a = ingest(&mut tx, u.id, graph.id, "AAMkImmutable", &["Inbox".into()], &f, &sample("both@x", "bb22")).await.unwrap();
        // Graph move: same immutable id, new folder; the list is authoritative.
        update_copy(&mut tx, u.id, graph.id, "AAMkImmutable", &["Archive".into()], &f, true).await.unwrap();
        assert_eq!(get_message(&mut tx, a.message_id).await.unwrap().mailboxes, vec!["archive:Archive".to_string()]);

        // Mark-and-sweep: only copies reported again survive a re-list.
        let c = ingest(&mut tx, u.id, graph.id, "AAMkOther", &["Inbox".into()], &f, &sample("other@x", "cc33")).await.unwrap();
        assert_eq!(begin_rescan(&mut tx, graph.id).await.unwrap(), 2);
        update_copy(&mut tx, u.id, graph.id, "AAMkImmutable", &["Archive".into()], &f, true).await.unwrap();
        assert_eq!(unseen_after_rescan(&mut tx, graph.id).await.unwrap(), vec!["AAMkOther".to_string()]);
        remove_copy(&mut tx, u.id, graph.id, "AAMkOther", false).await.unwrap();
        assert!(get_message(&mut tx, c.message_id).await.is_err());

        // The same message also arrives through IMAP; then Graph deletes its copy.
        ingest(&mut tx, u.id, imap.id, "INBOX\u{1F}1\u{1F}3", &["INBOX".into()], &f, &sample("both@x", "bb22")).await.unwrap();
        let out = remove_copy(&mut tx, u.id, graph.id, "AAMkImmutable", false).await.unwrap();
        assert!(out.deleted.is_none());
        // Only the IMAP folder membership is left, not Graph's stale Archive.
        assert_eq!(get_message(&mut tx, a.message_id).await.unwrap().mailboxes, vec!["inbox:INBOX".to_string()]);
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn ingest_dedupe_rls_and_reset() {
        let store = testutil::store().await;
        let email = format!("t{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "T", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let other = store
            .create_user(NewUser {
                id: UserId::new(),
                email: &format!("o{}@example.com", Uuid::new_v4()),
                display_name: "O",
                password_hash: None,
                role: Role::User,
                wrapped_dek: b"k",
            })
            .await
            .unwrap();

        let mut tx = store.user_tx(u.id).await.unwrap();
        let acc = accounts::create_account(&mut tx, u.id, ProviderKind::Imap, "me@example.com", "Me", b"cfg").await.unwrap();
        let mbs = vec![
            RemoteMailbox { remote_id: "INBOX".into(), name: "INBOX".into(), role: MailboxRole::Inbox, delimiter: Some("/".into()), selectable: true },
            RemoteMailbox { remote_id: "Work".into(), name: "Work".into(), role: MailboxRole::Custom, delimiter: Some("/".into()), selectable: true },
        ];
        accounts::sync_mailboxes(&mut tx, u.id, acc.id, &mbs).await.unwrap();

        let flags = Flags::default();
        let a = ingest(&mut tx, u.id, acc.id, "INBOX\u{1F}1\u{1F}5", &["INBOX".into()], &flags, &sample("x@y", "aa11")).await.unwrap();
        assert!(a.created);
        // Same message in another folder: one row, two memberships.
        let b = ingest(&mut tx, u.id, acc.id, "Work\u{1F}1\u{1F}9", &["Work".into()], &flags, &sample("x@y", "aa11")).await.unwrap();
        assert!(!b.created);
        assert_eq!(a.message_id, b.message_id);
        let m = get_message(&mut tx, a.message_id).await.unwrap();
        assert_eq!(m.mailboxes.len(), 2);
        assert_eq!(m.from_addr, "mario@example.com");

        // Accent-folded full-text search works.
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM messages WHERE search_tsv @@ websearch_to_tsquery('simple', unaccent('citta'))")
            .fetch_one(&mut *tx).await.unwrap();
        assert_eq!(n, 1);

        // Text found in its files is searchable next to the body, once.
        const FIND: &str = "SELECT count(*) FROM messages WHERE search_tsv @@ websearch_to_tsquery('simple', $1)";
        add_file_text(&mut tx, a.message_id, "Contratto\0d'affitto perché 4711").await.unwrap();
        add_file_text(&mut tx, a.message_id, "ignored").await.unwrap();
        add_scan_text(&mut tx, a.message_id, "Ricevuta").await.unwrap();
        add_scan_text(&mut tx, a.message_id, "ignored").await.unwrap();
        for (q, want) in [("contratto perche 4711 citta ricevuta", 1i64), ("ignored", 0)] {
            let n: i64 = sqlx::query_scalar(FIND).bind(q).fetch_one(&mut *tx).await.unwrap();
            assert_eq!(n, want, "{q}");
        }

        set_invite_answer(&mut tx, a.message_id, "declined").await.unwrap();
        assert_eq!(invite_answer(&mut tx, a.message_id).await.unwrap().as_deref(), Some("declined"));

        // UIDVALIDITY reset on INBOX keeps the message (Work copy remains).
        reset_mailbox(&mut tx, acc.id, "INBOX").await.unwrap();
        assert!(gc_orphans(&mut tx, u.id, acc.id).await.unwrap().is_empty());
        assert_eq!(get_message(&mut tx, a.message_id).await.unwrap().mailboxes, vec!["custom:Work".to_string()]);

        let t = ThreadId::new();
        assign_thread(&mut tx, u.id, a.message_id, t).await.unwrap();
        refresh_thread(&mut tx, u.id, t).await.unwrap();
        let threads = list_threads(&mut tx, &ThreadQuery { limit: 10, ..Default::default() }).await.unwrap();
        // Thread-level flags touch the message and paging past the only thread is empty.
        assert_eq!(set_thread_flags(&mut tx, u.id, t, Some(true), Some(true), None).await.unwrap().len(), 1);
        let starred = ThreadQuery { limit: 10, starred: true, ..Default::default() };
        assert_eq!(list_threads(&mut tx, &starred).await.unwrap().len(), 1);
        let page2 = list_threads(&mut tx, &ThreadQuery { limit: 10, before: threads[0].last_date, before_id: Some(threads[0].id), ..Default::default() }).await.unwrap();
        assert!(page2.is_empty());
        let unread = ThreadQuery { limit: 10, unread: true, ..Default::default() };
        assert!(list_thread_ids(&mut tx, &unread).await.unwrap().is_empty());
        set_thread_flags(&mut tx, u.id, t, Some(false), None, None).await.unwrap();
        assert_eq!(list_thread_ids(&mut tx, &unread).await.unwrap(), vec![t.0]);
        set_thread_flags(&mut tx, u.id, t, Some(true), None, None).await.unwrap();
        set_thread_flags(&mut tx, u.id, t, None, Some(false), None).await.unwrap();
        assert!(list_threads(&mut tx, &starred).await.unwrap().is_empty());
        set_thread_flags(&mut tx, u.id, t, None, Some(true), None).await.unwrap();
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0].avatar_addr, "mario@example.com");
        assert_eq!(threads[0].avatar_name, sample("x@y", "aa11").from_name);
        // A later reply from the user's own account keeps the other person's picture.
        let mut mine = sample("reply@y", "cc33");
        mine.from_addr = "ME@example.com".into();
        mine.sender_verified = true;
        mine.date = Some(chrono::Utc::now());
        let r = ingest(&mut tx, u.id, acc.id, "Work\u{1F}1\u{1F}10", &["Work".into()], &flags, &mine).await.unwrap();
        assign_thread(&mut tx, u.id, r.message_id, t).await.unwrap();
        refresh_thread(&mut tx, u.id, t).await.unwrap();
        let threads = list_threads(&mut tx, &ThreadQuery { limit: 10, ..Default::default() }).await.unwrap();
        assert_eq!(threads[0].avatar_addr, "mario@example.com");
        // Verification follows the pictured message, not the user's own reply.
        assert!(!threads[0].avatar_verified);

        // Folder filter: the message now lives only in Work.
        let boxes = accounts::list_mailboxes(&mut tx, Some(acc.id)).await.unwrap();
        let id_of = |name: &str| boxes.iter().find(|b| b.name == name).unwrap().id;
        let in_work = list_threads(&mut tx, &ThreadQuery { limit: 10, mailbox: Some(id_of("Work")), ..Default::default() }).await.unwrap();
        assert_eq!(in_work.len(), 1);
        let in_inbox = list_threads(&mut tx, &ThreadQuery { limit: 10, mailbox: Some(id_of("INBOX")), ..Default::default() }).await.unwrap();
        assert!(in_inbox.is_empty());

        // Account-set filter (groups): only the listed accounts' messages count.
        let mine = [acc.id.0];
        assert_eq!(list_threads(&mut tx, &ThreadQuery { limit: 10, within: Some(&crate::groups::AccountGroup { account_ids: mine.to_vec(), ..Default::default() }.filter()), ..Default::default() }).await.unwrap().len(), 1);
        assert!(list_threads(&mut tx, &ThreadQuery { limit: 10, within: Some(&crate::groups::AccountGroup::default().filter()), ..Default::default() }).await.unwrap().is_empty());

        // Mute: listed as such, and what is in the inbox is found; it stays
        // muted when it is joined to another thread.
        assert_eq!(mute_threads(&mut tx, u.id, &[t.0], true).await.unwrap(), vec![t.0]);
        assert!(mute_threads(&mut tx, u.id, &[t.0], true).await.unwrap().is_empty());
        assert!(list_threads(&mut tx, &ThreadQuery { limit: 10, ..Default::default() }).await.unwrap()[0].muted);
        assert!(thread_muted(&mut tx, t).await.unwrap());
        assert!(muted_in_inbox(&mut tx, &[r.message_id.0]).await.unwrap().is_empty());
        move_local(&mut tx, u.id, r.message_id, &[], Some(id_of("INBOX"))).await.unwrap();
        assert_eq!(muted_in_inbox(&mut tx, &[r.message_id.0]).await.unwrap(), vec![r.message_id.0]);
        assert_eq!(threads_in_inbox(&mut tx, &[t.0]).await.unwrap(), vec![t.0]);
        move_local(&mut tx, u.id, r.message_id, &[id_of("INBOX")], None).await.unwrap();
        let joined = ThreadId(Uuid::new_v4());
        merge_threads(&mut tx, u.id, t, joined).await.unwrap();
        assert!(thread_muted(&mut tx, joined).await.unwrap());
        assert_eq!(mute_threads(&mut tx, u.id, &[joined.0], false).await.unwrap(), vec![joined.0]);
        merge_threads(&mut tx, u.id, joined, t).await.unwrap();
        assert!(!thread_muted(&mut tx, t).await.unwrap());
        refresh_thread(&mut tx, u.id, t).await.unwrap();

        // Snooze: the Snoozed view lists it; waking brings it to the top.
        let later = chrono::Utc::now() + chrono::Duration::hours(2);
        assert_eq!(snooze_threads(&mut tx, u.id, &[t], Some(later)).await.unwrap(), vec![t]);
        assert!(snooze_threads(&mut tx, u.id, &[t], Some(later)).await.unwrap().is_empty());
        let snoozed = list_threads(&mut tx, &ThreadQuery { limit: 10, snoozed: true, ..Default::default() }).await.unwrap();
        assert_eq!(snoozed.len(), 1);
        assert!(snoozed[0].snoozed_until.is_some());
        assert!(wake_due(&mut tx).await.unwrap().is_empty());
        // (Dated a day ago: now() is this transaction's start.)
        let before: chrono::DateTime<chrono::Utc> = sqlx::query_scalar(
            "UPDATE threads SET snoozed_until = now() - interval '1 minute', last_date = now() - interval '1 day' RETURNING last_date",
        )
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        assert_eq!(wake_due(&mut tx).await.unwrap(), vec![(u.id, t)]);
        assert!(list_threads(&mut tx, &ThreadQuery { limit: 10, snoozed: true, ..Default::default() }).await.unwrap().is_empty());
        let woke = list_threads(&mut tx, &ThreadQuery { limit: 10, ..Default::default() }).await.unwrap();
        assert!(woke[0].last_date.unwrap() > before && woke[0].snoozed_until.is_none());
        // A later refresh never moves it back below the wake time.
        sqlx::query("UPDATE messages SET date = now() - interval '2 days' WHERE thread_id = $1").bind(t.0).execute(&mut *tx).await.unwrap();
        refresh_thread(&mut tx, u.id, t).await.unwrap();
        assert_eq!(list_threads(&mut tx, &ThreadQuery { limit: 10, ..Default::default() }).await.unwrap()[0].last_date, woke[0].last_date);

        // Search: filter placeholders first, then the keyset cursor.
        let first = SearchPage { next_placeholder: 3, ..Default::default() };
        let hits = search_threads(&mut tx, "m.from_addr = $2", |q| q.bind("mario@example.com"), 10, first).await.unwrap();
        assert_eq!(hits.len(), 1);
        let next = SearchPage { before: hits[0].last_date, before_id: Some(hits[0].id), next_placeholder: 3 };
        assert!(search_threads(&mut tx, "m.from_addr = $2", |q| q.bind("mario@example.com"), 10, next).await.unwrap().is_empty());
        tx.commit().await.unwrap();

        // RLS: another user sees nothing.
        let mut tx = store.user_tx(other.id).await.unwrap();
        assert!(accounts::list_accounts(&mut tx).await.unwrap().is_empty());
        assert!(get_message(&mut tx, a.message_id).await.is_err());
        tx.rollback().await.unwrap();

        // RLS: no user context at all sees nothing.
        let mut tx = store.tx().await.unwrap();
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM messages").fetch_one(&mut *tx).await.unwrap();
        assert_eq!(n, 0);
        tx.rollback().await.unwrap();

        // Removing the last copy deletes the message.
        let mut tx = store.user_tx(u.id).await.unwrap();
        remove_copy(&mut tx, u.id, acc.id, "Work\u{1F}1\u{1F}9", false).await.unwrap();
        assert!(get_message(&mut tx, a.message_id).await.is_err());
        tx.commit().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn what_to_notify_about() {
        let store = crate::testutil::store().await;
        let email = format!("n{}@example.com", Uuid::new_v4());
        let new = crate::users::NewUser {
            id: UserId::new(),
            email: &email,
            display_name: "N",
            password_hash: None,
            role: crate::users::Role::User,
            wrapped_dek: b"k",
        };
        let u = store.create_user(new).await.unwrap().id;
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = crate::accounts::create_account(&mut tx, u, ProviderKind::Imap, "n@x.example", "", b"c").await.unwrap();
        let mb = |r: &str, role| mailmux_core::RemoteMailbox { remote_id: r.into(), name: r.into(), role, delimiter: None, selectable: true };
        use mailmux_core::MailboxRole::*;
        let boxes = [mb("INBOX", Inbox), mb("Junk", Spam), mb("Lists", Custom)];
        crate::accounts::sync_mailboxes(&mut tx, u, acc.id, &boxes).await.unwrap();
        let mut ids = Vec::new();
        for (n, (at, seen)) in [("INBOX", false), ("INBOX", true), ("Junk", false), ("Lists", false)].into_iter().enumerate() {
            let m = NewMessage { blob_hash: format!("n{n}"), message_id_hdr: Some(format!("<n{n}@x>")), ..Default::default() };
            let flags = Flags { seen, ..Default::default() };
            ids.push(ingest(&mut tx, u, acc.id, &format!("{at}\u{1F}1\u{1F}{n}"), &[at.into()], &flags, &m).await.unwrap().message_id.0);
        }
        let (inbox, junk, list) = (ids[0], ids[2], ids[3]);
        for (loud, silent, want) in [
            (vec![], vec![], 1),
            (vec![], vec![inbox], 0),
            (vec![inbox], vec![inbox], 1),
            (vec![list, junk], vec![], 2),
        ] {
            assert_eq!(to_notify(&mut tx, &ids, &loud, &silent).await.unwrap().len(), want, "{loud:?} {silent:?}");
        }

        // Accounts and addresses that do not notify; a rule still can.
        use crate::{groups::GroupAddress, quiet};
        sqlx::query("UPDATE accounts SET aliases = '{shop@x.example}' WHERE id = $1").bind(acc.id.0).execute(&mut *tx).await.unwrap();
        sqlx::query("UPDATE messages SET to_addrs = '{shop@x.example}' WHERE id = $1").bind(inbox).execute(&mut *tx).await.unwrap();
        let one = |a: &str| GroupAddress { account_id: acc.id.0, address: a.into() };
        for (whole, some, want) in [
            (vec![], vec![one("n@x.example")], 1),
            (vec![], vec![one("Shop@x.example"), one("not@mine.example")], 0),
            (vec![acc.id.0, Uuid::new_v4()], vec![], 0),
            (vec![], vec![], 1),
        ] {
            quiet::set_accounts(&mut tx, u, &whole, &some).await.unwrap();
            assert_eq!(to_notify(&mut tx, &ids, &[], &[]).await.unwrap().len(), want, "{whole:?} {some:?}");
            assert_eq!(to_notify(&mut tx, &ids, &[inbox], &[]).await.unwrap().len(), 1);
        }

        // Kept for the apps; in quiet hours only the loud one goes out.
        use crate::notices;
        sqlx::query("UPDATE messages SET files = '[{\"part\":1,\"kind\":\"pdf\"},{\"part\":3,\"kind\":\"image\"}]' WHERE id = $1")
            .bind(list)
            .execute(&mut *tx)
            .await
            .unwrap();
        for id in [inbox, list] {
            assign_thread(&mut tx, u, MessageId(id), ThreadId::new()).await.unwrap();
        }
        notices::add(&mut tx, u, &[inbox, list], &[list]).await.unwrap();
        assert!(notices::list(&mut tx, 20).await.unwrap().is_empty());
        notices::show(&mut tx, true).await.unwrap();
        let shown = notices::list(&mut tx, 20).await.unwrap();
        assert_eq!((shown.len(), shown[0].message_id, shown[0].picture), (1, list, Some(3)));
        notices::show(&mut tx, false).await.unwrap();
        assert_eq!(notices::list(&mut tx, 20).await.unwrap().len(), 2);
        // Read, or gone from the inbox: nothing to show any more.
        sqlx::query("UPDATE messages SET is_seen = true WHERE id = $1").bind(list).execute(&mut *tx).await.unwrap();
        assert_eq!(notices::list(&mut tx, 20).await.unwrap().iter().map(|n| n.message_id).collect::<Vec<_>>(), [inbox]);
        sqlx::query("DELETE FROM message_mailboxes WHERE message_id = $1").bind(inbox).execute(&mut *tx).await.unwrap();
        assert!(notices::list(&mut tx, 20).await.unwrap().is_empty());
    }
}
