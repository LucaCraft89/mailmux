//! Encrypted backups of the data that cannot be rebuilt from the providers:
//! users, settings, account sign-ins, labels, contacts, rules, app settings,
//! drafts, pending sends and the attachments those still need.
//!
//! File layout: `MMBAK1\n`, a 4-byte big-endian length, the backup's data key
//! wrapped with the master key, then the gzipped JSON payload encrypted with
//! that data key (the header is the associated data). Without the master key
//! a backup cannot be opened, so the key is kept apart from the backups.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;
use base64::Engine;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use mailmux_core::{BlobHash, UserId};
use mailmux_crypto::DataKey;
use mailmux_store::backup::{RestoreReport, TableDump};
use mailmux_store::{BlobStore, Store};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::keys::Keys;
use crate::state::AppState;

const MAGIC: &[u8] = b"MMBAK1\n";
const EXT: &str = ".mmbak";
const FORMAT: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Payload {
    format: u32,
    created_at: DateTime<Utc>,
    /// Newest migration of the database the backup was taken from.
    schema: i64,
    tables: BTreeMap<String, serde_json::Value>,
    /// Attachment blobs still needed by drafts and pending sends, as stored
    /// (already encrypted with their owner's data key).
    blobs: Vec<BlobEntry>,
}

#[derive(Serialize, Deserialize)]
struct BlobEntry {
    user: uuid::Uuid,
    hash: String,
    data: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupInfo {
    pub name: String,
    pub size: u64,
    pub created_at: DateTime<Utc>,
}

/// Takes a backup and writes it to `dir`. `tag` marks why it was taken
/// (`pre-migrate`, `manual`), empty for scheduled ones.
pub async fn create(store: &Store, blobs: &dyn BlobStore, keys: &Keys, dir: &Path, tag: &str) -> anyhow::Result<BackupInfo> {
    let created_at = Utc::now();
    let dump = store.dump().await.context("reading the database")?;
    let mut blob_entries = Vec::new();
    if let Some(uploads) = dump.iter().find(|d| d.table == "uploads").and_then(|d| d.rows.as_array()) {
        for row in uploads {
            let (Some(user), Some(hash)) = (row["user_id"].as_str(), row["blob_hash"].as_str()) else { continue };
            let Ok(user) = user.parse::<uuid::Uuid>() else { continue };
            match blobs.get(UserId(user), &BlobHash(hash.to_string())).await {
                Ok(ct) => blob_entries.push(BlobEntry {
                    user,
                    hash: hash.to_string(),
                    data: base64::engine::general_purpose::STANDARD.encode(&ct),
                }),
                Err(e) => tracing::warn!(error = %e, "attachment missing from blob store; left out of the backup"),
            }
        }
    }
    let payload = Payload {
        format: FORMAT,
        created_at,
        schema: store.schema_version().await?,
        tables: dump.into_iter().map(|d| (d.table, d.rows)).collect(),
        blobs: blob_entries,
    };
    let sealed = seal(keys, &payload)?;

    tokio::fs::create_dir_all(dir).await.with_context(|| format!("creating {}", dir.display()))?;
    let mut name = format!("mailmux-{}", created_at.format("%Y%m%dT%H%M%SZ"));
    if !tag.is_empty() {
        name.push('-');
        name.push_str(tag);
    }
    name.push_str(EXT);
    let path = dir.join(&name);
    let tmp = dir.join(format!(".{name}.tmp"));
    write_private(&tmp, &sealed).await.with_context(|| format!("writing {}", tmp.display()))?;
    tokio::fs::rename(&tmp, &path).await?;
    Ok(BackupInfo { name, size: sealed.len() as u64, created_at })
}

async fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut opts = tokio::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    opts.mode(0o600);
    let mut f = opts.open(path).await?;
    tokio::io::AsyncWriteExt::write_all(&mut f, data).await?;
    f.sync_all().await
}

fn seal(keys: &Keys, payload: &Payload) -> anyhow::Result<Vec<u8>> {
    let json = serde_json::to_vec(payload)?;
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&json)?;
    let compressed = gz.finish()?;

    let dek = DataKey::generate();
    let wrapped = keys.wrap_backup_key(&dek)?;
    let mut out = Vec::with_capacity(MAGIC.len() + 4 + wrapped.len() + compressed.len() + 64);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(wrapped.len() as u32).to_be_bytes());
    out.extend_from_slice(&wrapped);
    let ct = dek.encrypt(&compressed, &out)?;
    out.extend_from_slice(&ct);
    Ok(out)
}

fn open(keys: &Keys, data: &[u8]) -> anyhow::Result<Payload> {
    anyhow::ensure!(data.starts_with(MAGIC), "not a Mailmux backup");
    let rest = &data[MAGIC.len()..];
    anyhow::ensure!(rest.len() >= 4, "backup is truncated");
    let len = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
    anyhow::ensure!(rest.len() >= 4 + len, "backup is truncated");
    let header_len = MAGIC.len() + 4 + len;
    let dek = keys
        .unwrap_backup_key(&data[MAGIC.len() + 4..header_len])
        .context("this backup was made with another master key")?;
    let compressed = dek.decrypt(&data[header_len..], &data[..header_len]).context("backup is damaged")?;
    let mut json = Vec::new();
    flate2::read::GzDecoder::new(compressed.as_slice()).read_to_end(&mut json)?;
    let payload: Payload = serde_json::from_slice(&json).context("backup content is unreadable")?;
    anyhow::ensure!(payload.format <= FORMAT, "backup format {} is newer than this server reads", payload.format);
    Ok(payload)
}

/// Restores a backup file into an empty database (already migrated).
pub async fn restore(store: &Store, blobs: &dyn BlobStore, keys: &Keys, file: &Path) -> anyhow::Result<(DateTime<Utc>, RestoreReport, usize)> {
    let data = tokio::fs::read(file).await.with_context(|| format!("reading {}", file.display()))?;
    let payload = open(keys, &data)?;
    let latest = Store::latest_migration();
    anyhow::ensure!(
        payload.schema <= latest,
        "this backup comes from a newer Mailmux (schema {} > {latest}); upgrade first",
        payload.schema
    );
    let dump: Vec<TableDump> = payload.tables.into_iter().map(|(table, rows)| TableDump { table, rows }).collect();
    // Blobs first: an attachment file without its row is harmless and the
    // upload sweep removes it; a row without its file would break a draft.
    let mut written = 0;
    for b in &payload.blobs {
        let ct = base64::engine::general_purpose::STANDARD.decode(&b.data).context("attachment in backup is damaged")?;
        blobs.put(UserId(b.user), &BlobHash(b.hash.clone()), Bytes::from(ct)).await?;
        written += 1;
    }
    let report = store.restore(&dump).await?;
    Ok((payload.created_at, report, written))
}

/// Backups in `dir`, newest first.
pub async fn list(dir: &Path) -> anyhow::Result<Vec<BackupInfo>> {
    let mut out = Vec::new();
    let mut rd = match tokio::fs::read_dir(dir).await {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
    };
    while let Some(e) = rd.next_entry().await? {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(created_at) = parse_name(&name) else { continue };
        let meta = e.metadata().await?;
        if meta.is_file() {
            out.push(BackupInfo { name, size: meta.len(), created_at });
        }
    }
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.name.cmp(&a.name)));
    Ok(out)
}

/// The time in a backup's file name; None for any other file.
pub fn parse_name(name: &str) -> Option<DateTime<Utc>> {
    let stem = name.strip_prefix("mailmux-")?.strip_suffix(EXT)?;
    let (stamp, tag) = stem.split_at_checked(16)?;
    if !(tag.is_empty() || (tag.starts_with('-') && tag[1..].chars().all(|c| c.is_ascii_lowercase() || c == '-'))) {
        return None;
    }
    chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%dT%H%M%SZ").ok().map(|t| t.and_utc())
}

/// The path of a backup named `name` in `dir`, if it is one.
pub fn path_of(dir: &Path, name: &str) -> Option<PathBuf> {
    parse_name(name)?;
    Some(dir.join(name))
}

/// Deletes all but the newest `keep` backups.
pub async fn prune(dir: &Path, keep: usize) -> anyhow::Result<usize> {
    let all = list(dir).await?;
    let mut removed = 0;
    for b in all.iter().skip(keep.max(1)) {
        match tokio::fs::remove_file(dir.join(&b.name)).await {
            Ok(()) => removed += 1,
            Err(e) => tracing::warn!(error = %e, name = %b.name, "could not delete an old backup"),
        }
    }
    Ok(removed)
}

/// Takes a scheduled backup whenever the newest one is older than the interval.
pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    let hours = st.config.backup_interval_hours;
    if hours == 0 {
        tracing::info!("scheduled backups are off");
        return;
    }
    let every = chrono::Duration::hours(hours as i64);
    let dir = st.config.backup_dir();
    loop {
        let newest = match list(&dir).await {
            Ok(l) => l.first().map(|b| b.created_at),
            Err(e) => {
                tracing::warn!(error = ?e, "listing backups failed");
                None
            }
        };
        let due = newest.map(|t| t + every).unwrap_or_else(Utc::now);
        let wait = if Utc::now() >= due {
            match create(&st.store, st.blobs.as_ref(), &st.keys, &dir, "").await {
                Ok(b) => {
                    tracing::info!(name = %b.name, bytes = b.size, "backup written");
                    st.backups.backup(true);
                    if let Err(e) = prune(&dir, st.config.backup_keep).await {
                        tracing::warn!(error = ?e, "deleting old backups failed");
                    }
                    every.to_std().unwrap_or(Duration::from_secs(3600))
                }
                Err(e) => {
                    tracing::error!(error = ?e, dir = %dir.display(), "backup failed; trying again in an hour");
                    st.backups.backup(false);
                    Duration::from_secs(3600)
                }
            }
        } else {
            (due - Utc::now()).to_std().unwrap_or_default()
        };
        // Wake at least hourly so a clock change or a manual backup is noticed.
        tokio::select! {
            _ = tokio::time::sleep(wait.min(Duration::from_secs(3600))) => {}
            _ = shutdown.changed() => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailmux_crypto::{Keyring, MasterKey};

    fn payload() -> Payload {
        Payload {
            format: FORMAT,
            created_at: Utc::now(),
            schema: 19,
            tables: BTreeMap::from([("rules".to_string(), serde_json::json!([{"name": "x"}]))]),
            blobs: vec![],
        }
    }

    #[test]
    fn sealed_backup_opens_only_with_its_master_key() {
        let keys = Keys::new(Keyring::new(MasterKey::generate()));
        let sealed = seal(&keys, &payload()).unwrap();
        assert!(sealed.starts_with(MAGIC));
        assert!(!sealed.windows(4).any(|w| w == b"rule"), "payload must not be readable");
        let back = open(&keys, &sealed).unwrap();
        assert_eq!(back.schema, 19);
        assert_eq!(back.tables["rules"][0]["name"], "x");

        let other = Keys::new(Keyring::new(MasterKey::generate()));
        assert!(open(&other, &sealed).is_err());

        let mut tampered = sealed.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert!(open(&keys, &tampered).is_err());
        assert!(open(&keys, b"hello").is_err());
    }

    #[test]
    fn names() {
        let t = parse_name("mailmux-20261220T020304Z.mmbak").unwrap();
        assert_eq!(t.to_rfc3339(), "2026-12-20T02:03:04+00:00");
        assert!(parse_name("mailmux-20261220T020304Z-pre-migrate.mmbak").is_some());
        assert!(parse_name("mailmux-20261220T020304Z-../x.mmbak").is_none());
        assert!(parse_name(".mailmux-20261220T020304Z.mmbak.tmp").is_none());
        assert!(parse_name("notes.txt").is_none());
        assert!(path_of(Path::new("/b"), "../etc/passwd").is_none());
    }
}
