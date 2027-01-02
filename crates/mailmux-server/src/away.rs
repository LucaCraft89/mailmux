//! The out-of-office reply: to people who write to the user while it is on,
//! once each, and never to a machine (RFC 3834).

use std::time::Duration;

use chrono::{TimeDelta, Utc};
use mailmux_core::{MessageId, ProviderError, UserId};
use mailmux_mime::{ParsedMessage, TrustLevel};
use mailmux_store::{accounts, away as store, contacts, messages, senders};
use serde_json::json;
use tokio::sync::watch;

use crate::state::AppState;

const TICK: Duration = Duration::from_secs(15);
const BATCH: i64 = 50;
/// Older mail that only now came into view is not news.
const MAX_AGE: TimeDelta = TimeDelta::days(1);
/// Replies in 24 hours: a flood of made-up senders must not use up what the
/// provider lets the user send.
const MOST_A_DAY: i64 = 200;

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            _ = tokio::time::sleep(TICK) => {}
            _ = shutdown.changed() => return,
        }
        if let Err(e) = batch(&st).await {
            tracing::warn!(error = ?e, "sending out-of-office replies failed");
        }
    }
}

async fn batch(st: &AppState) -> anyhow::Result<()> {
    let mut tx = st.store.system_tx().await?;
    let due = store::due(&mut tx, BATCH).await?;
    tx.commit().await?;
    for (user, id) in due {
        match one(st, user, id).await {
            Ok(true) => {
                let mut tx = st.store.user_tx(user).await?;
                store::dequeue(&mut tx, id).await?;
                tx.commit().await?;
            }
            Ok(false) => {}
            Err(e) => tracing::warn!(message = %id.0, error = ?e, "out-of-office reply not sent; trying again later"),
        }
    }
    Ok(())
}

/// Whether the message is dealt with. If not, it comes back.
async fn one(st: &AppState, user: UserId, id: MessageId) -> anyhow::Result<bool> {
    let mut tx = st.store.user_tx(user).await?;
    let now = Utc::now();
    let Some(away) = store::get(&mut tx, user).await?.filter(|a| a.on_at(now)) else { return Ok(true) };
    let row = messages::get_message(&mut tx, id).await?;
    let some = away.accounts.contains(&row.account_id.0) || away.addresses.iter().any(|a| a.account_id == row.account_id.0);
    let old = row.date.is_some_and(|d| d < now - MAX_AGE || d < away.starts);
    if old || !some || !crate::auto_calendar::in_reach(&row.mailboxes) {
        return Ok(true);
    }
    let dkim = messages::dkim_domain(&mut tx, id).await?;
    tx.commit().await?;
    let raw = match crate::trust::read(st, user, &row.blob_hash).await {
        Ok(raw) => raw,
        Err(e) => return Err(anyhow::anyhow!("{e}")),
    };
    let parsed = tokio::task::spawn_blocking(move || {
        let p = mailmux_mime::parse(&raw);
        let answer = p.has_calendar && mailmux_mime::invite(&raw).is_some_and(|i| i.method == "reply");
        (mailmux_mime::may_auto_reply(&p, &raw) && !answer).then_some(p)
    })
    .await?;
    let Some(parsed) = parsed else { return Ok(true) };
    let to = parsed.from.as_ref().map(|f| f.address.trim().to_lowercase()).unwrap_or_default();

    let mut tx = st.store.user_tx(user).await?;
    let acc = accounts::get_account(&mut tx, row.account_id).await?;
    let auth = crate::trust::AuthFacts::load(&mut tx, row.account_id, &parsed, dkim).await?;
    let level = crate::trust::assess(&mut tx, &parsed, &auth).await?.level;
    // Likely not from who it says: the reply would go to someone who never
    // wrote.
    let doubtful = matches!(level, TrustLevel::Suspicious | TrustLevel::Caution);
    let own = accounts::own_addresses(&mut tx).await?.contains(&to);
    let blocked = senders::verdict(&mut tx, &to).await?.as_deref() == Some("block");
    if doubtful || own || blocked || (away.known_only && !contacts::is_known(&mut tx, &to).await?) {
        return Ok(true);
    }
    // From the address they wrote to.
    let mine = |a: &&String| away.covers(acc.id.0, a) && names(&parsed, a);
    let Some(me) = std::iter::once(&acc.email).chain(&acc.aliases).find(mine).cloned() else {
        return Ok(true);
    };
    let acc = acc.writing_as(&me);
    // First, so that a crash can lose a reply but never repeat one.
    if !store::claim(&mut tx, user, &to, MOST_A_DAY).await? {
        return Ok(true);
    }
    tx.commit().await?;

    let reply = parsed.message_id.clone().map(|m| (m, parsed.references.clone()));
    let subject = subject(&away.subject, &row.subject);
    let sent = crate::api::send::send_auto_reply(st, &acc, &to, &subject, &away.text, reply).await;
    let Err(e) = sent else {
        st.store.audit(Some(user), "system", "mail.away_reply", json!({ "account": acc.id }), None).await?;
        return Ok(true);
    };
    tracing::warn!(account = %acc.id, error = %e, "out-of-office reply not sent");
    if matches!(e, ProviderError::Permanent(_) | ProviderError::Unsupported(_) | ProviderError::Unsure(_)) {
        return Ok(true);
    }
    let mut tx = st.store.user_tx(user).await?;
    store::unclaim(&mut tx, user, &to).await?;
    tx.commit().await?;
    Ok(false)
}

/// It was written to this address, not to a list or a hidden crowd.
/// `me+shop@` is `me@` too.
fn names(p: &ParsedMessage, me: &str) -> bool {
    let plain = |a: &str| {
        let a = a.trim().to_lowercase();
        match a.rsplit_once('@') {
            Some((l, d)) => format!("{}@{d}", l.split('+').next().unwrap_or(l)),
            None => a,
        }
    };
    let me = plain(me);
    p.to.iter().chain(&p.cc).any(|a| plain(&a.address) == me)
}

/// "Out of office: Lunch on Friday?"
fn subject(own: &str, theirs: &str) -> String {
    let s = if theirs.trim().is_empty() { own.to_string() } else { format!("{own}: {theirs}") };
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_mail_that_names_the_user() {
        let p = |h: &str| mailmux_mime::parse(format!("From: a@x.example\r\n{h}\r\n\r\nx").as_bytes());
        assert!(names(&p("To: Me <Me@y.example>"), "me@Y.example"));
        assert!(names(&p("To: b@x.example\r\nCc: me+shop@y.example"), "me@y.example"));
        assert!(!names(&p("To: undisclosed-recipients:;"), "me@y.example"));
        assert!(!names(&p("To: team@y.example"), "me@y.example"));
    }

    #[test]
    fn the_subject_says_what_it_answers() {
        assert_eq!(subject("Away", "Lunch?\r\nBcc: x"), "Away: Lunch?  Bcc: x");
        assert_eq!(subject("Away", " "), "Away");
    }
}
