//! Adds events from new mail to the calendars without being asked, when the
//! user turned that on. Anyone can send an invitation, so only senders the
//! user knows get this far; the rest wait for the button.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use chrono::{TimeDelta, Utc};
use mailmux_core::{MessageId, UserId};
use mailmux_mime::{ParsedMessage, TrustLevel};
use mailmux_store::calendar::{self as store, Target};
use mailmux_store::{messages, senders, Tx};
use tokio::sync::watch;
use uuid::Uuid;

use crate::api::calendar::{apply, keep_place, name, pick, sign_in, Session};
use crate::api::mail::answering;
use crate::caldav::Outcome;
use crate::error::ApiError;
use crate::state::{AppState, Event};

const TICK: Duration = Duration::from_secs(15);
const BATCH: i64 = 50;
/// Older mail that only now came into view is not news.
const MAX_AGE: TimeDelta = TimeDelta::days(7);

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            r = batch(&st) => if let Err(e) = r {
                tracing::warn!(error = ?e, "adding events from new mail failed");
            },
            _ = shutdown.changed() => return,
        }
        tokio::select! {
            _ = tokio::time::sleep(TICK) => {}
            _ = shutdown.changed() => return,
        }
    }
}

async fn batch(st: &AppState) -> anyhow::Result<()> {
    let mut tx = st.store.system_tx().await?;
    let due = store::due(&mut tx, BATCH).await?;
    tx.commit().await?;
    let mut clients: HashMap<Uuid, Session> = HashMap::new();
    // A calendar that just failed is not asked again for the next message.
    let mut failed = BTreeSet::new();
    for (user, id) in due {
        let mut tx = st.store.user_tx(user).await?;
        let targets = store::list(&mut tx, user).await?;
        tx.commit().await?;
        let done = match targets.iter().any(|t| t.auto) {
            true => one(st, user, id, &targets, &mut clients, &failed).await,
            false => Ok(Done::Nothing),
        };
        let mut tx = st.store.user_tx(user).await?;
        match &done {
            Ok(Done::Nothing) => store::dequeue(&mut tx, id, None).await?,
            Ok(Done::Changed(to, calendar)) => {
                store::dequeue(&mut tx, id, Some(calendar)).await?;
                store::set_error(&mut tx, *to, None).await?;
            }
            Ok(Done::Later) => {}
            Err(Failed::At(to, code)) => {
                failed.insert(*to);
                store::set_error(&mut tx, *to, Some(code)).await?;
            }
            Err(Failed::Other(e)) => {
                tracing::warn!(message = %id.0, error = ?e, "events of a new message not added; trying again later");
            }
        }
        tx.commit().await?;
        if !matches!(done, Ok(Done::Nothing | Done::Later)) {
            st.notify(user, Event::Changed { seq_hint: None });
        }
    }
    Ok(())
}

enum Done {
    Nothing,
    /// The account and the name of the calendar that changed last.
    Changed(Uuid, String),
    /// Its calendar failed for an earlier message.
    Later,
}

enum Failed {
    /// This calendar account, with an API error code.
    At(Uuid, String),
    Other(ApiError),
}

impl<E: Into<ApiError>> From<E> for Failed {
    fn from(e: E) -> Self {
        Failed::Other(e.into())
    }
}

fn at(t: &Target) -> impl Fn(ApiError) -> Failed + '_ {
    |e| match e {
        ApiError::BadRequest(code) => Failed::At(t.id, code),
        e => Failed::Other(e),
    }
}

/// Brings the calendars in line with the message.
async fn one(
    st: &AppState,
    user: UserId,
    id: MessageId,
    targets: &[Target],
    clients: &mut HashMap<Uuid, Session>,
    failed: &BTreeSet<Uuid>,
) -> Result<Done, Failed> {
    let mut tx = st.store.user_tx(user).await?;
    let row = messages::get_message(&mut tx, id).await?;
    let again = store::auto_calendar(&mut tx, id).await?;
    let dkim = messages::dkim_domain(&mut tx, id).await?;
    // Back here because the user answered it.
    let own = mailmux_store::groups::address_of(&mut tx, id).await?;
    let answer = messages::invite_answer(&mut tx, id).await?;
    let again = answer.filter(|_| again.is_some());
    tx.commit().await?;
    let old = row.date.is_some_and(|d| d < Utc::now() - MAX_AGE);
    if again.is_none() && (old || !in_reach(&row.mailboxes)) {
        return Ok(Done::Nothing);
    }
    let raw = crate::trust::read(st, user, &row.blob_hash).await?;
    let (parsed, invite, files) = tokio::task::spawn_blocking(move || {
        let parsed = mailmux_mime::parse(&raw);
        let files = events(&raw, &parsed);
        let invite = mailmux_mime::invite(&raw);
        (parsed, invite, files)
    })
    .await
    .map_err(anyhow::Error::from)?;
    if files.is_empty() {
        return Ok(Done::Nothing);
    }
    let mut tx = st.store.user_tx(user).await?;
    let auth = crate::trust::AuthFacts::load(&mut tx, row.account_id, &parsed, dkim).await?;
    let known = again.is_some() || known_sender(&mut tx, &parsed, &auth).await?;
    let me = match (&again, invite) {
        (Some(answer), Some(i)) => answering(&mut tx, row.account_id, &i).await?.map(|(a, _)| (a.email, answer.clone())),
        _ => None,
    };
    tx.commit().await?;
    if !known {
        return Ok(Done::Nothing);
    }
    let mut done = Done::Nothing;
    let declined = again.as_deref() == Some("declined");
    for (ics, from) in files {
        let ics = if declined { mailmux_mime::as_cancelled(&ics).unwrap_or(ics) } else { ics };
        let Some(uid) = mailmux_mime::invite_uid(&ics) else { continue };
        let mut tx = st.store.user_tx(user).await?;
        let place = store::place(&mut tx, user, &uid).await?;
        tx.commit().await?;
        let Some(t) = pick(targets, &own, place).filter(|t| t.auto) else { continue };
        if failed.contains(&t.id) {
            return Ok(Done::Later);
        }
        if let std::collections::hash_map::Entry::Vacant(e) = clients.entry(t.id) {
            e.insert(sign_in(st, user, &t).await.map_err(at(&t))?);
        }
        let me = me.as_ref().map(|(a, b)| (a.as_str(), b.as_str()));
        let outcome = apply(&clients[&t.id], &t, &ics, me, from.as_deref()).await.map_err(at(&t))?;
        keep_place(st, user, &uid, &t, outcome).await?;
        if matches!(outcome, Outcome::Added | Outcome::Updated | Outcome::Removed) {
            done = Done::Changed(t.id, name(&t).unwrap_or_default().to_owned());
        }
    }
    Ok(done)
}

/// Not in Spam or Trash, nor only among the user's own.
pub fn in_reach(mailboxes: &[String]) -> bool {
    let role = |r: &str| mailboxes.iter().any(|m| m.split(':').next() == Some(r));
    !role("spam") && !role("trash") && (role("inbox") || !(role("sent") || role("drafts")))
}

/// The sender is who they say, and someone the user wrote to or always
/// allows.
async fn known_sender(tx: &mut Tx, parsed: &ParsedMessage, auth: &crate::trust::AuthFacts) -> anyhow::Result<bool> {
    let level = crate::trust::assess(tx, parsed, auth).await?.level;
    let from = parsed.from.as_ref().map(|f| f.address.as_str()).unwrap_or_default();
    let verdict = senders::verdict(tx, from).await?;
    Ok(match verdict.as_deref() {
        Some("block") => false,
        Some("allow") => auth.sender_verified(parsed) && matches!(level, TrustLevel::Normal | TrustLevel::Trusted),
        _ => level == TrustLevel::Trusted,
    })
}

/// The message's events as calendar files. For an invitation, with whose
/// events it may change: its organizer's, who must have sent it.
fn events(raw: &[u8], parsed: &ParsedMessage) -> Vec<(String, Option<String>)> {
    if let Some(invite) = parsed.has_calendar.then(|| mailmux_mime::invite(raw)).flatten() {
        let from = parsed.from.as_ref().map(|f| f.address.trim().to_lowercase()).unwrap_or_default();
        let theirs = invite.organizer.is_some_and(|o| o.address.trim().eq_ignore_ascii_case(&from));
        return match mailmux_mime::calendar_file(raw) {
            Some(ics) if theirs && matches!(invite.method, "request" | "cancel") => vec![(ics, Some(from))],
            _ => Vec::new(),
        };
    }
    let sent = parsed.date.unwrap_or_default();
    let html = parsed.html_body.as_deref().unwrap_or_default();
    mailmux_mime::bookings(html).iter().map(|b| (b.ics(sent), None)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_events_only_from_who_organizes_them() {
        let mail = |from: &str, method: &str| {
            let raw = format!("From: {from}\r\nContent-Type: text/calendar\r\n\r\nBEGIN:VCALENDAR\r\nMETHOD:{method}\r\nBEGIN:VEVENT\r\nUID:u-1\r\nDTSTART:20260701T090000Z\r\nORGANIZER:mailto:Anna@x.example\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n");
            events(raw.as_bytes(), &mailmux_mime::parse(raw.as_bytes()))
        };
        assert_eq!(mail("anna@X.example", "REQUEST")[0].1.as_deref(), Some("anna@x.example"));
        assert_eq!(mail("anna@x.example", "CANCEL").len(), 1);
        assert!(mail("eve@x.example", "REQUEST").is_empty() && mail("eve@x.example", "CANCEL").is_empty());
        assert!(mail("anna@x.example", "PUBLISH").is_empty() && mail("anna@x.example", "REPLY").is_empty());
    }

    #[test]
    fn leaves_spam_and_own_copies_alone() {
        let at = |m: &[&str]| in_reach(&m.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert!(at(&["inbox:INBOX"]) && at(&["custom:Work"]) && at(&["inbox:INBOX", "sent:Sent"]));
        assert!(!at(&["spam:Junk"]) && !at(&["trash:Bin", "inbox:INBOX"]) && !at(&["sent:Sent"]));
    }
}
