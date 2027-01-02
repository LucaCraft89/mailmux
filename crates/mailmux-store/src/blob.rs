use std::path::{Path, PathBuf};

use async_trait::async_trait;
use bytes::Bytes;
use mailmux_core::{BlobHash, UserId};

use crate::Result;

/// Storage for encrypted raw messages. Keys are (user, plaintext hash); the
/// bytes are ciphertext produced by the caller.
#[async_trait]
pub trait BlobStore: Send + Sync {
    async fn put(&self, user: UserId, hash: &BlobHash, ciphertext: Bytes) -> Result<()>;
    async fn get(&self, user: UserId, hash: &BlobHash) -> Result<Bytes>;
    async fn exists(&self, user: UserId, hash: &BlobHash) -> Result<bool>;
    async fn delete(&self, user: UserId, hash: &BlobHash) -> Result<()>;
    /// Everything of a user who is gone.
    async fn delete_user(&self, user: UserId) -> Result<()>;
}

/// Hash of a plaintext raw message.
pub fn hash_raw(raw: &[u8]) -> BlobHash {
    use sha2::{Digest, Sha256};
    BlobHash(hex::encode(Sha256::digest(raw)))
}

/// Local-disk blob store: `{root}/{user}/{h[0..2]}/{h[2..4]}/{h}`.
/// Writes go to a temp file then rename, so a crash never leaves a torn blob.
pub struct FsBlobStore {
    root: PathBuf,
}

impl FsBlobStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn path(&self, user: UserId, hash: &BlobHash) -> Result<PathBuf> {
        let h = &hash.0;
        if h.len() < 8 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad blob hash").into());
        }
        Ok(self.root.join(user.0.to_string()).join(&h[0..2]).join(&h[2..4]).join(h))
    }
}

async fn ensure_parent(p: &Path) -> std::io::Result<()> {
    if let Some(parent) = p.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    Ok(())
}

#[async_trait]
impl BlobStore for FsBlobStore {
    async fn put(&self, user: UserId, hash: &BlobHash, ciphertext: Bytes) -> Result<()> {
        let path = self.path(user, hash)?;
        if tokio::fs::try_exists(&path).await? {
            return Ok(());
        }
        ensure_parent(&path).await?;
        let tmp = path.with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
        let written = async {
            tokio::fs::write(&tmp, &ciphertext).await?;
            tokio::fs::File::open(&tmp).await?.sync_all().await?;
            tokio::fs::rename(&tmp, &path).await
        };
        if let Err(e) = written.await {
            // On a full disk every new try would leave another half file.
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e.into());
        }
        Ok(())
    }

    async fn get(&self, user: UserId, hash: &BlobHash) -> Result<Bytes> {
        let path = self.path(user, hash)?;
        match tokio::fs::read(&path).await {
            Ok(b) => Ok(Bytes::from(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(crate::StoreError::NotFound),
            Err(e) => Err(e.into()),
        }
    }

    async fn exists(&self, user: UserId, hash: &BlobHash) -> Result<bool> {
        Ok(tokio::fs::try_exists(self.path(user, hash)?).await?)
    }

    async fn delete_user(&self, user: UserId) -> Result<()> {
        match tokio::fs::remove_dir_all(self.root.join(user.0.to_string())).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    async fn delete(&self, user: UserId, hash: &BlobHash) -> Result<()> {
        match tokio::fs::remove_file(self.path(user, hash)?).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn roundtrip_and_dedupe() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsBlobStore::new(dir.path());
        let user = UserId::new();
        let h = hash_raw(b"hello");
        store.put(user, &h, Bytes::from_static(b"cipher")).await.unwrap();
        store.put(user, &h, Bytes::from_static(b"ignored")).await.unwrap();
        assert_eq!(&store.get(user, &h).await.unwrap()[..], b"cipher");
        assert!(store.exists(user, &h).await.unwrap());
        store.delete(user, &h).await.unwrap();
        assert!(!store.exists(user, &h).await.unwrap());
        assert!(matches!(store.get(user, &h).await, Err(crate::StoreError::NotFound)));
        let other = UserId::new();
        for u in [user, other] {
            store.put(u, &h, Bytes::from_static(b"cipher")).await.unwrap();
        }
        store.delete_user(user).await.unwrap();
        store.delete_user(user).await.unwrap();
        assert!(!store.exists(user, &h).await.unwrap() && store.exists(other, &h).await.unwrap());
    }

    #[tokio::test]
    async fn rejects_path_traversal() {
        let store = FsBlobStore::new("/tmp/x");
        let bad = BlobHash("../../etc/passwd".into());
        assert!(store.get(UserId::new(), &bad).await.is_err());
    }
}
