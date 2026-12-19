//! Cached sender pictures (`avatar_cache`). Not per user: the pictures are
//! public and keyed by address or domain.

use chrono::{DateTime, Utc};
use sqlx::Row;

use crate::{Result, Store};

#[derive(Debug, Clone, PartialEq)]
pub struct CachedAvatar {
    /// None: looked up, nothing found.
    pub png: Option<Vec<u8>>,
    pub source: Option<String>,
    pub fetched_at: DateTime<Utc>,
}

impl Store {
    pub async fn avatar_cached(&self, key: &str) -> Result<Option<CachedAvatar>> {
        let r = sqlx::query("SELECT png, source, fetched_at FROM avatar_cache WHERE key = $1")
            .bind(key)
            .fetch_optional(self.pool())
            .await?;
        Ok(r.map(|r| CachedAvatar { png: r.get("png"), source: r.get("source"), fetched_at: r.get("fetched_at") }))
    }

    pub async fn put_avatar(&self, key: &str, png: Option<&[u8]>, source: Option<&str>) -> Result<()> {
        sqlx::query(
            "INSERT INTO avatar_cache (key, png, source) VALUES ($1, $2, $3)
             ON CONFLICT (key) DO UPDATE SET png = EXCLUDED.png, source = EXCLUDED.source, fetched_at = now()",
        )
        .bind(key)
        .bind(png)
        .bind(source)
        .execute(self.pool())
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    #[ignore = "needs Postgres"]
    async fn cache_keeps_hits_and_misses() {
        let store = crate::testutil::store().await;
        let k = format!("t:{}", uuid::Uuid::new_v4());
        assert!(store.avatar_cached(&k).await.unwrap().is_none());
        store.put_avatar(&k, None, None).await.unwrap();
        assert_eq!(store.avatar_cached(&k).await.unwrap().unwrap().png, None);
        store.put_avatar(&k, Some(b"png"), Some("gravatar")).await.unwrap();
        let c = store.avatar_cached(&k).await.unwrap().unwrap();
        assert_eq!((c.png.as_deref(), c.source.as_deref()), (Some(&b"png"[..]), Some("gravatar")));
    }
}
