//! Built-in provider registry: turns a stored (decrypted) account config into
//! a live `MailProvider`. New providers are added here behind the same trait.

use std::sync::Arc;

use mailmux_core::{MailProvider, ProviderKind};

/// Providers this build can run. Admins toggle them at runtime (Phase 2).
pub fn supported() -> &'static [ProviderKind] {
    &[ProviderKind::Imap]
}

pub fn build(kind: ProviderKind, config: &serde_json::Value) -> anyhow::Result<Arc<dyn MailProvider>> {
    match kind {
        ProviderKind::Imap | ProviderKind::ProtonBridge => {
            let cfg: mailmux_imap::ImapConfig = serde_json::from_value(config.clone())?;
            Ok(Arc::new(mailmux_imap::ImapProvider::new(cfg)))
        }
        other => anyhow::bail!("provider {other:?} is not available in this build yet"),
    }
}
