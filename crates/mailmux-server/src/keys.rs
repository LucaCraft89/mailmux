//! Per-user data keys: unwrapped on demand with the master key and cached.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use mailmux_core::{BlobHash, UserId};
use mailmux_crypto::{DataKey, Keyring, WrappedDataKey};
use mailmux_store::Store;

#[derive(Clone)]
pub struct Keys {
    ring: Arc<Keyring>,
    cache: Arc<RwLock<HashMap<UserId, Arc<DataKey>>>>,
    system: Arc<tokio::sync::OnceCell<Arc<DataKey>>>,
}

const SYSTEM_DEK_CTX: &[u8] = b"mailmux:system-dek";

fn ctx(user: UserId) -> Vec<u8> {
    format!("mailmux:user-dek:{}", user.0).into_bytes()
}

impl Keys {
    pub fn new(ring: Keyring) -> Self {
        Self { ring: Arc::new(ring), cache: Default::default(), system: Default::default() }
    }

    /// Fresh wrapped DEK for a new user.
    pub fn new_user_dek(&self, user: UserId) -> anyhow::Result<Vec<u8>> {
        let dek = DataKey::generate();
        Ok(dek.wrap_with_keyring(&self.ring, &ctx(user))?.into_bytes())
    }

    pub async fn dek(&self, store: &Store, user: UserId) -> anyhow::Result<Arc<DataKey>> {
        if let Some(k) = self.cache.read().unwrap().get(&user) {
            return Ok(k.clone());
        }
        let u = store.user_by_id(user).await?;
        let wrapped = WrappedDataKey::from_bytes(&u.wrapped_dek)?;
        let dek = Arc::new(wrapped.unwrap_with_keyring(&self.ring, &ctx(user))?);
        self.cache.write().unwrap().insert(user, dek.clone());
        Ok(dek)
    }
}

impl Keys {
    /// Server-wide data key for admin secrets (OAuth client secrets). Created on first use.
    pub async fn system_dek(&self, store: &Store) -> anyhow::Result<Arc<DataKey>> {
        let k = self
            .system
            .get_or_try_init(|| async {
                let fresh = DataKey::generate().wrap_with_keyring(&self.ring, SYSTEM_DEK_CTX)?.into_bytes();
                let stored = store.put_setting_if_absent("system_dek", &fresh).await?;
                let dek = WrappedDataKey::from_bytes(&stored)?.unwrap_with_keyring(&self.ring, SYSTEM_DEK_CTX)?;
                Ok::<_, anyhow::Error>(Arc::new(dek))
            })
            .await?;
        Ok(k.clone())
    }
}

pub fn setting_aad(key: &str) -> Vec<u8> {
    format!("mailmux:setting:{key}").into_bytes()
}

pub fn blob_aad(user: UserId, hash: &BlobHash) -> Vec<u8> {
    format!("mailmux:blob:{}:{}", user.0, hash.0).into_bytes()
}

pub fn theme_file_aad(user: UserId, kind: &str, hash: &BlobHash) -> Vec<u8> {
    format!("mailmux:theme-file:{}:{kind}:{}", user.0, hash.0).into_bytes()
}

/// Draft content is bound to its owner and its id.
pub fn draft_aad(user: UserId, draft: uuid::Uuid) -> Vec<u8> {
    format!("mailmux:draft:{}:{}", user.0, draft).into_bytes()
}

pub fn outbox_aad(user: UserId, id: uuid::Uuid) -> Vec<u8> {
    format!("mailmux:outbox:{}:{}", user.0, id).into_bytes()
}

pub fn digest_aad(user: UserId) -> Vec<u8> {
    format!("mailmux:digest:{}", user.0).into_bytes()
}

pub fn account_aad(user: UserId) -> Vec<u8> {
    format!("mailmux:account-config:{}", user.0).into_bytes()
}

pub fn carddav_aad(user: UserId) -> Vec<u8> {
    format!("mailmux:carddav:{}", user.0).into_bytes()
}

pub fn caldav_aad(user: UserId) -> Vec<u8> {
    format!("mailmux:caldav:{}", user.0).into_bytes()
}

pub fn totp_aad(user: UserId) -> Vec<u8> {
    format!("mailmux:totp:{}", user.0).into_bytes()
}

const BACKUP_CTX: &[u8] = b"mailmux:backup";

impl Keys {
    /// A backup's own data key, wrapped with the master key: a backup opens
    /// only where that key is loaded.
    pub fn wrap_backup_key(&self, dek: &DataKey) -> anyhow::Result<Vec<u8>> {
        Ok(dek.wrap_with_keyring(&self.ring, BACKUP_CTX)?.into_bytes())
    }

    pub fn unwrap_backup_key(&self, wrapped: &[u8]) -> anyhow::Result<DataKey> {
        Ok(WrappedDataKey::from_bytes(wrapped)?.unwrap_with_keyring(&self.ring, BACKUP_CTX)?)
    }
}
