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
}

fn ctx(user: UserId) -> Vec<u8> {
    format!("mailmux:user-dek:{}", user.0).into_bytes()
}

impl Keys {
    pub fn new(ring: Keyring) -> Self {
        Self { ring: Arc::new(ring), cache: Default::default() }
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

pub fn blob_aad(user: UserId, hash: &BlobHash) -> Vec<u8> {
    format!("mailmux:blob:{}:{}", user.0, hash.0).into_bytes()
}

pub fn account_aad(user: UserId) -> Vec<u8> {
    format!("mailmux:account-config:{}", user.0).into_bytes()
}

pub fn totp_aad(user: UserId) -> Vec<u8> {
    format!("mailmux:totp:{}", user.0).into_bytes()
}
