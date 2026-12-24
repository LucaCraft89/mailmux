//! Free disk space. A full disk stops the database, which may then not start
//! again, so Mailmux stops filling it before that: below the reserve
//! (`MAILMUX_DISK_RESERVE_MB`) no new mail is fetched and nothing is indexed,
//! until there is room again. What people do themselves (send, archive, write
//! drafts) is small and still works.
//!
//! Only the disk with `data_dir` is watched. A database on another disk or
//! server has to be watched there.

use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use tokio::sync::watch;

use crate::push::PushEvent;
use crate::state::AppState;

const EVERY: Duration = Duration::from_secs(30);
/// Every message is a file, and a file system can run out of those first.
const RESERVED_FILES: u64 = 20_000;
/// Admins get a warning below this many times the reserve.
const WARN: u64 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    #[default]
    Ok,
    Low,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Status {
    pub level: Level,
    /// Rounded, and 0 while there is plenty, so that it changes rarely.
    pub free_mb: u64,
}

pub struct Disk(watch::Sender<Status>);

impl Disk {
    pub fn new(dir: &Path, reserve_mb: u64) -> Self {
        let status = measure(dir, reserve_mb, Level::Ok);
        if status.level != Level::Ok {
            tracing::warn!(free_mb = status.free_mb, level = ?status.level, "little disk space");
        }
        Self(watch::Sender::new(status))
    }

    pub fn full(&self) -> bool {
        self.0.borrow().level == Level::Full
    }

    pub fn subscribe(&self) -> watch::Receiver<Status> {
        self.0.subscribe()
    }

    /// Returns once there is room.
    pub async fn room(&self) {
        let _ = self.0.subscribe().wait_for(|s| s.level != Level::Full).await;
    }
}

fn measure(dir: &Path, reserve_mb: u64, before: Level) -> Status {
    if reserve_mb == 0 {
        return Status::default();
    }
    match rustix::fs::statvfs(dir) {
        Ok(s) => status(s.f_bavail.saturating_mul(s.f_frsize) / (1024 * 1024), (s.f_files > 0).then_some(s.f_favail), reserve_mb, before),
        Err(e) => {
            tracing::debug!(error = %e, "cannot read the free disk space");
            Status::default()
        }
    }
}

/// `files`: how many more files fit, where the file system has a limit.
fn status(free_mb: u64, files: Option<u64>, reserve_mb: u64, before: Level) -> Status {
    // Leaving a level takes a quarter more, so that it does not flicker.
    let below = |limit: u64, level: Level| free_mb < if before >= level { limit + limit / 4 } else { limit };
    let few_files = |level: Level| files.is_some_and(|n| n < if before >= level { RESERVED_FILES * 2 } else { RESERVED_FILES });
    let level = if below(reserve_mb, Level::Full) || few_files(Level::Full) {
        Level::Full
    } else if below(reserve_mb * WARN, Level::Low) {
        Level::Low
    } else {
        Level::Ok
    };
    Status { level, free_mb: if level == Level::Ok { 0 } else { free_mb / 100 * 100 } }
}

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            _ = tokio::time::sleep(EVERY) => {}
            _ = shutdown.changed() => return,
        }
        let before = *st.disk.0.borrow();
        let dir = st.config.data_dir.clone();
        let reserve = st.config.disk_reserve_mb;
        let Ok(now) = tokio::task::spawn_blocking(move || measure(&dir, reserve, before.level)).await else { continue };
        if now == before {
            continue;
        }
        st.disk.0.send_replace(now);
        if now.level == before.level {
            continue;
        }
        if now.level == Level::Ok {
            tracing::info!("enough disk space again");
            continue;
        }
        tracing::warn!(free_mb = now.free_mb, level = ?now.level, "little disk space");
        if now.level > before.level {
            for u in st.store.list_users().await.unwrap_or_default() {
                if u.role == mailmux_store::users::Role::Admin {
                    st.push.send(u.id, PushEvent::DiskSpace { full: now.level == Level::Full });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_have_a_gap_between_entering_and_leaving() {
        let l = |free, before| status(free, None, 1000, before).level;
        assert_eq!(l(3000, Level::Ok), Level::Ok);
        assert_eq!(l(2999, Level::Ok), Level::Low);
        assert_eq!(l(3700, Level::Low), Level::Low);
        assert_eq!(l(3750, Level::Low), Level::Ok);
        assert_eq!(l(1000, Level::Low), Level::Low);
        assert_eq!(l(999, Level::Low), Level::Full);
        assert_eq!(l(1249, Level::Full), Level::Full);
        assert_eq!(l(1250, Level::Full), Level::Low);
        assert_eq!(l(9000, Level::Full), Level::Ok);
        assert_eq!(status(2345, None, 1000, Level::Ok).free_mb, 2300);
        // Room for data, none for files.
        assert_eq!(status(90_000, Some(500), 1000, Level::Ok).level, Level::Full);
        assert_eq!(status(90_000, Some(500_000), 1000, Level::Ok).level, Level::Ok);
    }
}
