//! Calls that rules make to other servers, waiting to be sent.

use mailmux_core::UserId;
use uuid::Uuid;

use crate::rules::Rule;
use crate::{Result, Tx};

/// Most calls that wait for one user; more are not kept.
const MAX_WAITING: i64 = 1000;
/// Minutes until the next try, after each failed one. Then it is given up.
const RETRY: [i32; 5] = [1, 5, 30, 120, 720];

#[derive(Debug, sqlx::FromRow)]
pub struct Call {
    pub id: Uuid,
    pub user_id: Uuid,
    pub rule_id: Uuid,
    pub url: String,
    pub payload: serde_json::Value,
    pub attempts: i32,
}

/// One call per message, with what the message list shows of it.
pub async fn enqueue(tx: &mut Tx, user: UserId, rule: &Rule, url: &str, messages: &[Uuid]) -> Result<()> {
    let waiting: i64 = sqlx::query_scalar("SELECT count(*) FROM webhook_queue WHERE user_id = $1").bind(user.0).fetch_one(&mut **tx).await?;
    let room = MAX_WAITING - waiting;
    let n = sqlx::query(
        "INSERT INTO webhook_queue (user_id, rule_id, url, payload)
         SELECT $1::uuid, $2::uuid, $3::text, jsonb_build_object(
             'event', 'mail',
             'rule', jsonb_build_object('id', $2::uuid, 'name', $4::text),
             'message', jsonb_build_object(
                 'id', m.id, 'thread_id', m.thread_id, 'account_id', m.account_id,
                 'subject', m.subject, 'from_name', m.from_name, 'from_addr', m.from_addr,
                 'to', m.to_addrs, 'cc', m.cc_addrs, 'date', m.date,
                 'snippet', m.snippet, 'has_attachments', m.has_attachments))
         FROM messages m WHERE m.id = ANY($5) ORDER BY m.date NULLS LAST LIMIT $6",
    )
    .bind(user.0)
    .bind(rule.id)
    .bind(url)
    .bind(&rule.name)
    .bind(messages)
    .bind(room.max(0))
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if (n as usize) < messages.len() {
        set_error(tx, rule.id, Some("full")).await?;
    }
    Ok(())
}

/// Calls to make now. Each counts as failed until `done`, so one that
/// takes the server down with it does not come back at once.
pub async fn due(tx: &mut Tx, limit: i64) -> Result<Vec<Call>> {
    Ok(sqlx::query_as(
        "UPDATE webhook_queue q SET attempts = attempts + 1,
             next_at = now() + make_interval(mins => coalesce(($2::int[])[q.attempts + 1], 720))
         WHERE id IN (SELECT id FROM webhook_queue WHERE next_at <= now() ORDER BY next_at LIMIT $1 FOR UPDATE SKIP LOCKED)
         RETURNING id, user_id, rule_id, url, payload, attempts",
    )
    .bind(limit)
    .bind(&RETRY[..])
    .fetch_all(&mut **tx)
    .await?)
}

/// What came of a call. One that failed stays, unless that was the last try.
pub async fn done(tx: &mut Tx, call: &Call, error: Option<&str>) -> Result<()> {
    if error.is_none() || call.attempts as usize > RETRY.len() {
        sqlx::query("DELETE FROM webhook_queue WHERE id = $1").bind(call.id).execute(&mut **tx).await?;
    }
    set_error(tx, call.rule_id, error).await
}

async fn set_error(tx: &mut Tx, rule: Uuid, error: Option<&str>) -> Result<()> {
    sqlx::query("UPDATE rules SET webhook_error = $2 WHERE id = $1 AND webhook_error IS DISTINCT FROM $2")
        .bind(rule)
        .bind(error)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{self, RuleAction, RuleInput};
    use crate::testutil;
    use crate::users::{NewUser, Role};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn waits_retries_and_gives_up() {
        let store = testutil::store().await;
        let email = format!("w{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "W", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.system_tx().await.unwrap();
        let input = |url: &str| RuleInput {
            name: "R".into(),
            enabled: true,
            query: "a".into(),
            account_id: None,
            address: None,
            actions: vec![RuleAction::Webhook { url: url.into() }],
        };
        let rule = rules::create(&mut tx, u.id, &input("https://h.example/1")).await.unwrap();
        let acc = crate::accounts::create_account(&mut tx, u.id, mailmux_core::ProviderKind::Pop3, "w@x.example", "", b"c").await.unwrap();
        let new = crate::messages::NewMessage {
            blob_hash: "wh".into(),
            subject: "Hi".into(),
            from_addr: "a@x.example".into(),
            to_addrs: vec!["b@x.example".into()],
            ..Default::default()
        };
        let m = crate::messages::ingest(&mut tx, u.id, acc.id, "1", &[], &mailmux_core::Flags::default(), &new).await.unwrap().message_id.0;
        enqueue(&mut tx, u.id, &rule, "https://h.example/1", &[m]).await.unwrap();

        async fn mine(tx: &mut Tx, user: UserId) -> Vec<Call> {
            due(tx, 1000).await.unwrap().into_iter().filter(|c| c.user_id == user.0).collect()
        }
        for i in 1..=6 {
            let mut got = mine(&mut tx, u.id).await;
            assert_eq!(got.len(), 1, "try {i}");
            assert!(mine(&mut tx, u.id).await.is_empty(), "only once");
            let c = got.remove(0);
            assert_eq!((c.attempts, &c.payload["message"]["subject"], &c.payload["message"]["to"][0]), (i, &"Hi".into(), &"b@x.example".into()));
            assert_eq!(c.payload["rule"]["name"], "R");
            done(&mut tx, &c, Some("503")).await.unwrap();
            assert_eq!(rules::get(&mut tx, rule.id).await.unwrap().unwrap().webhook_error.as_deref(), Some("503"));
            sqlx::query("UPDATE webhook_queue SET next_at = now() WHERE user_id = $1").bind(u.id.0).execute(&mut *tx).await.unwrap();
        }
        assert!(mine(&mut tx, u.id).await.is_empty(), "given up");

        // Another address clears the error, the same one does not.
        assert!(rules::update(&mut tx, rule.id, &input("https://h.example/1")).await.unwrap().unwrap().webhook_error.is_some());
        assert!(rules::update(&mut tx, rule.id, &input("https://h.example/2")).await.unwrap().unwrap().webhook_error.is_none());
        enqueue(&mut tx, u.id, &rule, "https://h.example/2", &[m]).await.unwrap();
        let c = mine(&mut tx, u.id).await.remove(0);
        done(&mut tx, &c, None).await.unwrap();
        let left: i64 = sqlx::query_scalar("SELECT count(*) FROM webhook_queue WHERE user_id = $1").bind(u.id.0).fetch_one(&mut *tx).await.unwrap();
        assert_eq!(left, 0);
        tx.rollback().await.unwrap();
    }
}
