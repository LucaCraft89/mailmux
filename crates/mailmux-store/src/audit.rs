use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::Serialize;
use serde_json::Value;

use crate::{Result, Store};

/// One line of a user's own activity.
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Entry {
    pub id: i64,
    pub at: DateTime<Utc>,
    pub action: String,
    /// The assistant that did it or that it is about.
    pub agent: Option<String>,
    /// The mail account it is about.
    pub account: Option<String>,
    pub detail: Value,
    pub ip: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    All,
    /// Sign-ins, passwords, accounts and settings.
    Security,
    /// What assistants did, and changes to them.
    Assistants,
}

/// How long an entry is kept.
const KEEP_DAYS: i32 = 365;

impl Store {
    /// Append to the audit log. Never pass secrets in `detail`.
    pub async fn audit(
        &self,
        user: Option<UserId>,
        actor: &str,
        action: &str,
        detail: serde_json::Value,
        ip: Option<&str>,
    ) -> Result<()> {
        sqlx::query("INSERT INTO audit_log (user_id, actor, action, detail, ip) VALUES ($1,$2,$3,$4,$5)")
            .bind(user.map(|u| u.0))
            .bind(actor)
            .bind(action)
            .bind(detail)
            .bind(ip)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// The user's own log, newest first, from before the entry `before`.
    /// Failed logins with their address count as theirs.
    pub async fn activity(&self, user: UserId, kind: Kind, before: Option<i64>, limit: i64) -> Result<Vec<Entry>> {
        let which = match kind {
            Kind::All => "",
            Kind::Security => "AND l.actor NOT LIKE 'agent:%' AND l.action NOT LIKE 'mail.%' AND l.action NOT LIKE 'provider.%'",
            Kind::Assistants => "AND (l.actor LIKE 'agent:%' OR l.action LIKE 'agent.%')",
        };
        // The log has no row-level security: the user is named here. Each
        // half can use its own index.
        let half = |mine: &str| {
            format!(
                "(SELECT l.id, l.at, l.actor, l.action, l.detail, l.ip FROM audit_log l
                  WHERE {mine} AND ($2::bigint IS NULL OR l.id < $2) {which} ORDER BY l.id DESC LIMIT $3)"
            )
        };
        let sql = format!(
            "SELECT l.id, l.at, l.action, l.detail, l.ip, g.name AS agent, a.email AS account
             FROM ({} UNION ALL {}) l
             LEFT JOIN agents g ON g.user_id = $1 AND g.id::text = coalesce(substring(l.actor FROM '^agent:(.*)$'), l.detail->>'agent')
             LEFT JOIN accounts a ON a.user_id = $1 AND a.id::text = coalesce(l.detail->>'account', l.detail->>'account_id')
             ORDER BY l.id DESC LIMIT $3",
            half("l.user_id = $1"),
            half("l.user_id IS NULL AND l.detail->>'email' = (SELECT lower(email) FROM users WHERE id = $1)"),
        );
        let mut tx = self.user_tx(user).await?;
        let rows = sqlx::query_as(&sql).bind(user.0).bind(before).bind(limit).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        Ok(rows)
    }

    pub async fn prune_audit(&self) -> Result<u64> {
        let r = sqlx::query("DELETE FROM audit_log WHERE at < now() - make_interval(days => $1)").bind(KEEP_DAYS).execute(self.pool()).await?;
        Ok(r.rows_affected())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::{NewUser, Role};
    use mailmux_core::ProviderKind;
    use serde_json::json;
    use uuid::Uuid;

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn shows_the_users_own_log() {
        let store = crate::testutil::store().await;
        let n = Uuid::new_v4().simple().to_string();
        let mut ids = Vec::new();
        for i in 0..2 {
            let email = format!("log{i}{n}@example.com");
            let new = NewUser { id: UserId::new(), email: &email, display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
            ids.push((store.create_user(new).await.unwrap().id, email));
        }
        let (u, email) = ids[0].clone();
        let (other, their_email) = ids[1].clone();
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = crate::accounts::create_account(&mut tx, u, ProviderKind::Imap, "box@example.com", "", b"c").await.unwrap().id;
        tx.commit().await.unwrap();

        store.audit(Some(u), "user", "login.success", json!({ "device": "Phone" }), Some("192.0.2.1")).await.unwrap();
        store.audit(None, "user", "login.failed", json!({ "email": email }), Some("192.0.2.2")).await.unwrap();
        store.audit(None, "user", "login.failed", json!({ "email": their_email }), None).await.unwrap();
        store.audit(Some(other), "user", "login.success", json!({}), None).await.unwrap();
        store.audit(Some(u), "user", "mail.sent", json!({ "account": acc, "recipients": 2 }), None).await.unwrap();
        store.audit(Some(u), "agent:own", "chat.search_mail", json!({}), None).await.unwrap();

        let of = async |kind, before, limit| store.activity(u, kind, before, limit).await.unwrap();
        let names = |l: &[Entry]| l.iter().map(|e| e.action.clone()).collect::<Vec<_>>();
        let all = of(Kind::All, None, 10).await;
        assert_eq!(names(&all), ["chat.search_mail", "mail.sent", "login.failed", "login.success"]);
        assert_eq!(all[1].account.as_deref(), Some("box@example.com"));
        assert_eq!(all[2].ip.as_deref(), Some("192.0.2.2"));
        assert_eq!(names(&of(Kind::Security, None, 10).await), ["login.failed", "login.success"]);
        assert_eq!(names(&of(Kind::Assistants, None, 10).await), ["chat.search_mail"]);
        assert_eq!(names(&of(Kind::All, Some(all[1].id), 1).await), ["login.failed"]);

        sqlx::query("UPDATE audit_log SET at = now() - interval '366 days' WHERE id = $1").bind(all[3].id).execute(store.pool()).await.unwrap();
        assert!(store.prune_audit().await.unwrap() >= 1);
        assert_eq!(of(Kind::All, None, 10).await.len(), 3);
    }
}
