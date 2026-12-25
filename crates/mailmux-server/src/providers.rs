//! Built-in provider registry: turns a stored (decrypted) account config into
//! a live `MailProvider`. New providers are added here behind the same trait.

use std::sync::Arc;

use mailmux_core::{MailProvider, ProviderKind};

/// Providers that can be added with a manual config through `POST /accounts`.
/// Gmail and Outlook are added only through the OAuth flow.
pub fn supported() -> &'static [ProviderKind] {
    &[ProviderKind::Imap, ProviderKind::Pop3, ProviderKind::Jmap, ProviderKind::Ews]
}

pub fn build(
    kind: ProviderKind,
    config: &serde_json::Value,
) -> anyhow::Result<Arc<dyn MailProvider>> {
    match kind {
        ProviderKind::Imap | ProviderKind::ProtonBridge => {
            let cfg: mailmux_imap::ImapConfig = serde_json::from_value(config.clone())?;
            Ok(Arc::new(mailmux_imap::ImapProvider::new(cfg)))
        }
        ProviderKind::Pop3 => {
            let cfg: mailmux_imap::Pop3Config = serde_json::from_value(config.clone())?;
            Ok(Arc::new(mailmux_imap::Pop3Provider::new(cfg)))
        }
        ProviderKind::Jmap => {
            let cfg: mailmux_jmap::JmapConfig = serde_json::from_value(config.clone())?;
            Ok(Arc::new(mailmux_jmap::JmapProvider::new(cfg)?))
        }
        ProviderKind::Ews => {
            let cfg: mailmux_ews::EwsConfig = serde_json::from_value(config.clone())?;
            Ok(Arc::new(mailmux_ews::EwsProvider::new(cfg)?))
        }
        ProviderKind::Gmail => {
            let cfg: mailmux_gmail::GmailConfig = serde_json::from_value(config.clone())?;
            Ok(Arc::new(mailmux_gmail::GmailProvider::new(cfg)?))
        }
        ProviderKind::Graph => {
            let cfg: mailmux_graph::GraphConfig = serde_json::from_value(config.clone())?;
            Ok(Arc::new(mailmux_graph::GraphProvider::new(cfg)?))
        }
    }
}
