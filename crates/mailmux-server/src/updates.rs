//! Newer versions of Mailmux: looks for them once a day, tells the admins, and
//! asks `mailmux-update.service` (deploy/install.sh) to install one or to go
//! back.
//!
//! The server cannot replace itself and must not be able to: all it can do is
//! leave one word in a folder. What is installed, and where from, the root side
//! decides alone.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;
use chrono::{DateTime, Utc};
use semver::Version;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::state::AppState;

const RELEASES: &str = "https://api.github.com/repos/LucaCraft89/mailmux/releases?per_page=30";
const MAX_ANSWER: usize = 4 << 20;
const MAX_NOTES: usize = 20_000;
const FIRST: Duration = Duration::from_secs(120);
const EVERY: Duration = Duration::from_secs(24 * 3600);
/// An update says it is running, but it can no longer be.
const STUCK: i64 = 3 * 3600;
/// How long the version from before an update is kept.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub notes: String,
    pub published_at: Option<DateTime<Utc>>,
}

/// The newest apps, for everybody whose app is older.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Apps {
    pub version: String,
    /// The page of the release.
    pub url: String,
    pub files: Vec<AppFile>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AppFile {
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, Default)]
pub struct Found {
    /// None: this is the newest.
    pub latest: Option<Release>,
    pub apps: Option<Apps>,
    pub checked_at: Option<DateTime<Utc>>,
    pub failed: bool,
}

pub struct Updates {
    found: watch::Sender<Found>,
    asked: PathBuf,
    state: PathBuf,
}

impl Default for Updates {
    fn default() -> Self {
        Self::at("/run/mailmux-update".into(), "/var/lib/mailmux-update".into())
    }
}

/// How this server is updated.
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Install {
    /// By itself, when asked.
    Button,
    /// With `mailmux-update` on the machine.
    Native,
    Docker,
    /// Built or packed by somebody else.
    Other,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Update,
    Rollback,
}

/// The last update, as `install.sh` wrote it down.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Progress {
    /// running, done, failed or rolled_back
    pub status: String,
    /// What it is doing, or why it failed.
    pub step: String,
    pub from: String,
    pub to: String,
    /// Seconds since 1970.
    pub at: i64,
}

#[derive(Deserialize)]
struct Listed {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    body: Option<String>,
    published_at: Option<DateTime<Utc>>,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    #[serde(default)]
    browser_download_url: String,
}

/// The newest release that has apps, whatever this server is itself: it may be
/// newer than the apps that connect to it.
fn newest_apps(list: &[Listed], current: &str) -> Option<Apps> {
    let beta = !Version::parse(current).ok()?.pre.is_empty();
    list.iter()
        .filter(|r| !r.draft)
        .filter_map(|r| Some((Version::parse(r.tag_name.strip_prefix('v')?).ok()?, r)))
        .filter(|(v, _)| beta || v.pre.is_empty())
        .filter_map(|(v, r)| {
            let files: Vec<_> = r
                .assets
                .iter()
                .filter(|a| {
                    let rest = a.name.strip_prefix(&format!("mailmux-{v}-")).unwrap_or_default();
                    ["android-", "linux-", "windows-"].iter().any(|s| rest.starts_with(s))
                })
                .map(|a| AppFile { name: a.name.clone(), url: a.browser_download_url.clone() })
                .collect();
            (!files.is_empty()).then_some((v, r, files))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(v, r, files)| Apps { version: v.to_string(), url: r.html_url.clone(), files })
}

/// The newest release that is newer than `current`, with its files in place. A
/// beta only for those who run one.
fn newest(list: Vec<Listed>, current: &str, arch: &str) -> Option<Release> {
    let current = Version::parse(current).ok()?;
    list.into_iter()
        .filter(|r| !r.draft)
        .filter_map(|r| Some((Version::parse(r.tag_name.strip_prefix('v')?).ok()?, r)))
        .filter(|(v, _)| *v > current && (v.pre.is_empty() || !current.pre.is_empty()))
        .filter(|(v, r)| {
            let has = |n: &str| r.assets.iter().any(|a| a.name == n);
            has("SHA256SUMS") && has(&format!("mailmux-{v}-server-linux-{arch}.tar.gz"))
        })
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(v, r)| Release {
            version: v.to_string(),
            url: r.html_url,
            notes: r.body.unwrap_or_default().chars().take(MAX_NOTES).collect(),
            published_at: r.published_at,
        })
}

async fn ask(url: &str) -> anyhow::Result<Vec<Listed>> {
    let client = reqwest::Client::builder().user_agent("Mailmux").timeout(Duration::from_secs(20)).build()?;
    let mut res = client.get(url).header("Accept", "application/vnd.github+json").send().await?.error_for_status()?;
    let mut body = Vec::new();
    while let Some(chunk) = res.chunk().await? {
        anyhow::ensure!(body.len() + chunk.len() <= MAX_ANSWER, "too long an answer");
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).context("reading the list of releases")
}

impl Updates {
    pub fn at(asked: PathBuf, state: PathBuf) -> Self {
        Self { found: watch::Sender::new(Found::default()), asked, state }
    }

    pub fn subscribe(&self) -> watch::Receiver<Found> {
        self.found.subscribe()
    }

    pub fn found(&self) -> Found {
        self.found.borrow().clone()
    }

    pub async fn check(&self) {
        let got = ask(RELEASES).await;
        self.found.send_modify(|f| match got {
            Ok(list) => {
                f.apps = newest_apps(&list, env!("CARGO_PKG_VERSION"));
                f.latest = newest(list, env!("CARGO_PKG_VERSION"), std::env::consts::ARCH);
                f.checked_at = Some(Utc::now());
                f.failed = false;
            }
            Err(e) => {
                tracing::info!(error = %e, "could not look for a new version");
                f.failed = true;
            }
        });
    }

    pub fn install(&self) -> Install {
        if rustix::fs::access(&self.asked, rustix::fs::Access::WRITE_OK).is_ok() {
            Install::Button
        } else if Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists() {
            Install::Docker
        } else if Path::new("/usr/local/bin/mailmux-update").exists() {
            Install::Native
        } else {
            Install::Other
        }
    }

    fn request(&self) -> PathBuf {
        self.asked.join("request")
    }

    pub fn progress(&self) -> Option<Progress> {
        let last = std::fs::read(self.state.join("status.json")).ok().and_then(|b| serde_json::from_slice::<Progress>(&b).ok());
        if self.request().exists() {
            return Some(Progress {
                status: "running".into(),
                step: "asked".into(),
                from: env!("CARGO_PKG_VERSION").into(),
                to: String::new(),
                at: Utc::now().timestamp(),
            });
        }
        last.map(|mut p| {
            if p.status == "running" && Utc::now().timestamp() - p.at > STUCK {
                p.status = "failed".into();
                p.step = "stopped".into();
            }
            p
        })
    }

    /// The version to go back to.
    pub fn previous(&self) -> Option<String> {
        let v = std::fs::read_to_string(self.state.join("previous/version")).ok()?;
        Some(Version::parse(v.trim()).ok()?.to_string())
    }

    /// False when one is on its way already.
    pub fn start(&self, action: Action) -> anyhow::Result<bool> {
        if self.progress().is_some_and(|p| p.status == "running") {
            return Ok(false);
        }
        self.leave(match action {
            Action::Update => "update",
            Action::Rollback => "rollback",
        })?;
        Ok(true)
    }

    fn leave(&self, word: &str) -> anyhow::Result<()> {
        // Whole or not at all: its appearing starts the update.
        let new = self.asked.join("new");
        std::fs::write(&new, word)?;
        std::fs::rename(&new, self.request())?;
        Ok(())
    }

    fn clean(&self) {
        let old = std::fs::metadata(self.state.join("previous"))
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|e| e > KEEP));
        if old && self.install() == Install::Button && self.progress().is_none_or(|p| p.status != "running") {
            if let Err(e) = self.leave("clean") {
                tracing::warn!(error = %e, "could not ask to delete the version from before the update");
            }
        }
    }
}

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    let mut wait = FIRST;
    loop {
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = shutdown.changed() => return,
        }
        if st.config.update_check {
            st.updates.check().await;
        }
        st.updates.clean();
        wait = EVERY;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(tag: &str, files: &[&str]) -> Listed {
        serde_json::from_value(serde_json::json!({
            "tag_name": tag, "html_url": format!("https://x/{tag}"), "body": "new", "published_at": "2026-12-25T00:00:00Z",
            "assets": files.iter().map(|n| serde_json::json!({ "name": n })).collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    fn full(tag: &str) -> Listed {
        listed(tag, &["SHA256SUMS", &format!("mailmux-{}-server-linux-x86_64.tar.gz", &tag[1..])])
    }

    #[test]
    fn the_newest_that_suits() {
        let got = |tags: &[&str], current: &str| {
            newest(tags.iter().map(|t| full(t)).collect(), current, "x86_64").map(|r| r.version)
        };
        assert_eq!(got(&["v0.1.0-beta.3", "v0.1.0-beta.10", "v0.1.0-beta.9"], "0.1.0-beta.3").as_deref(), Some("0.1.0-beta.10"));
        assert_eq!(got(&["v0.1.0", "v0.1.0-beta.10"], "0.1.0-beta.3").as_deref(), Some("0.1.0"));
        // No betas for those who run none, and never back.
        assert_eq!(got(&["v0.2.0-beta.1", "v0.1.0"], "0.1.0"), None);
        assert_eq!(got(&["v0.1.0-beta.2", "vnonsense", "1.0.0"], "0.1.0-beta.3"), None);
        // Its files are still being built, or are for others.
        assert!(newest(vec![listed("v9.0.0", &["SHA256SUMS"])], "0.1.0", "x86_64").is_none());
        assert!(newest(vec![full("v9.0.0")], "0.1.0", "aarch64").is_none());
    }

    #[test]
    fn apps_of_the_newest_release_that_has_some() {
        let app = |tag: &str| listed(tag, &["SHA256SUMS", &format!("mailmux-{}-windows-x64.zip", &tag[1..])]);
        // This server is as new as the apps, which may still be older.
        let got = newest_apps(&[app("v0.1.0-beta.2"), app("v0.1.0-beta.3"), full("v0.1.0-beta.4")], "0.1.0-beta.4").unwrap();
        assert_eq!((got.version.as_str(), got.files.len()), ("0.1.0-beta.3", 1));
        assert_eq!(got.files[0].name, "mailmux-0.1.0-beta.3-windows-x64.zip");
        assert!(newest_apps(&[app("v0.2.0-beta.1")], "0.1.0").is_none());
    }

    #[test]
    fn asks_once_and_reads_the_answer() {
        let dir = std::env::temp_dir().join(format!("mailmux-updates-{}", uuid::Uuid::now_v7()));
        let (asked, state) = (dir.join("asked"), dir.join("state"));
        std::fs::create_dir_all(state.join("previous")).unwrap();
        std::fs::create_dir_all(&asked).unwrap();
        let u = Updates::at(asked.clone(), state.clone());
        assert_eq!((u.install(), u.progress(), u.previous()), (Install::Button, None, None));
        std::fs::write(state.join("previous/version"), "0.1.0-beta.2\n").unwrap();
        assert_eq!(u.previous().as_deref(), Some("0.1.0-beta.2"));

        assert!(u.start(Action::Rollback).unwrap());
        assert_eq!(std::fs::read_to_string(asked.join("request")).unwrap(), "rollback");
        assert_eq!(u.progress().unwrap().step, "asked");
        assert!(!u.start(Action::Update).unwrap());

        std::fs::remove_file(asked.join("request")).unwrap();
        let write = |at: i64| {
            let s = format!(r#"{{"status":"running","step":"copy","from":"1","to":"2","at":{at}}}"#);
            std::fs::write(state.join("status.json"), s).unwrap();
        };
        write(Utc::now().timestamp());
        assert!(!u.start(Action::Update).unwrap());
        write(1);
        assert_eq!(u.progress().unwrap().step, "stopped");
        assert!(u.start(Action::Update).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
