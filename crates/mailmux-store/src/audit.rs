use mailmux_core::UserId;

use crate::{Result, Store};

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
}
