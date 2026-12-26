use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

use ipnet::IpNet;
use serde::Deserialize;

/// Server configuration. Loaded from an optional TOML file
/// (`MAILMUX_CONFIG`, default `/etc/mailmux/mailmux.toml`) and overridden by
/// `MAILMUX_*` environment variables. Everything provider- or OAuth-related is
/// set in the web UI, not here: this file only holds what the server needs to start.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub listen: SocketAddr,
    pub database_url: String,
    /// Database password, if not in `database_url`. Set via
    /// `MAILMUX_DATABASE_PASSWORD_FILE` (Docker secret); never logged.
    #[serde(skip)]
    pub database_password: Option<String>,
    pub data_dir: PathBuf,
    /// Public URL as seen by clients (for OAuth redirects and links).
    pub public_url: Option<String>,
    /// Reverse proxies whose X-Forwarded-For header is trusted: addresses,
    /// networks (`10.0.0.0/8`) or `private` for every private network.
    /// Empty = trust none.
    pub trusted_proxies: Vec<String>,
    pub session_days: i64,
    /// Seconds between polls for providers without push.
    pub poll_interval_secs: u64,
    pub db_max_connections: u32,
    /// Built Flutter web app served at `/` (SPA fallback to index.html).
    pub web_dir: PathBuf,
    /// Extra origins allowed by CORS (development only; production is same-origin).
    pub cors_origins: Vec<String>,
    /// Fetch sender pictures (BIMI logos, Gravatar, site icons). Off: every
    /// sender gets a letter circle and the server contacts none of these hosts.
    pub avatars: bool,
    /// Languages of the text recognised in scanned attachments, as Tesseract
    /// names them (`eng+ita`). Unset: scans are not read.
    pub ocr: Option<String>,
    /// Ollama, or another server with OpenAI's embeddings API, for search by
    /// meaning. It reads the text of all mail. Unset: no such search.
    pub ai_url: Option<String>,
    /// The model that turns text into vectors; Ollama downloads it.
    pub embed_model: String,
    /// Where backups go; default `<data_dir>/backups`. Put it on another
    /// disk or a mounted share: a backup beside the data dies with it.
    pub backup_dir: Option<PathBuf>,
    /// Hours between scheduled backups; 0 turns backups off.
    pub backup_interval_hours: u64,
    /// Backups kept; older ones are deleted.
    pub backup_keep: usize,
    /// Free disk space to leave: below it no new mail is fetched. 0: fetch
    /// until the disk is full.
    pub disk_reserve_mb: u64,
    /// Where to ask for the time, to notice a wrong clock; None: nowhere.
    pub time_server: Option<String>,
    /// Look for a newer version once a day, at GitHub.
    pub update_check: bool,
    /// Hosts (`host` or `host:port`) in the own network that rules may
    /// call. Any user can make one call them. Other calls go to public
    /// https addresses only.
    pub webhook_hosts: Vec<String>,
    /// Certificates (PEM) of authorities that may also vouch for S/MIME
    /// signatures, a company's own for instance.
    pub smime_ca_file: Option<PathBuf>,
    /// A ClamAV daemon (`host` or `host:port`) that checks attachments for
    /// viruses. Unset: they are not checked.
    pub clamav: Option<String>,
}

const PRIVATE: [&str; 7] = ["127.0.0.0/8", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "169.254.0.0/16", "::1/128", "fc00::/7"];

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: "0.0.0.0:8080".parse().unwrap(),
            database_url: "postgres://mailmux:mailmux@localhost/mailmux".into(),
            database_password: None,
            data_dir: PathBuf::from("/var/lib/mailmux"),
            public_url: None,
            trusted_proxies: Vec::new(),
            session_days: 90,
            poll_interval_secs: 60,
            db_max_connections: 20,
            web_dir: PathBuf::from("/usr/share/mailmux/web"),
            cors_origins: Vec::new(),
            avatars: true,
            ocr: None,
            ai_url: None,
            embed_model: "embeddinggemma".into(),
            backup_dir: None,
            backup_interval_hours: 24,
            backup_keep: 14,
            disk_reserve_mb: 1024,
            time_server: Some("time.cloudflare.com".into()),
            update_check: true,
            webhook_hosts: Vec::new(),
            smime_ca_file: None,
            clamav: None,
        }
    }
}

impl Config {
    /// The networks of `trusted_proxies`; what is neither an address nor a
    /// network is returned as an error text and trusts nobody.
    pub fn trusted_networks(&self) -> (Vec<IpNet>, Vec<String>) {
        let (mut nets, mut wrong) = (Vec::new(), Vec::new());
        for p in &self.trusted_proxies {
            if p == "private" {
                nets.extend(PRIVATE.iter().map(|n| n.parse::<IpNet>().expect("a constant")));
            } else if let Ok(net) = p.parse::<IpNet>() {
                nets.push(net);
            } else if let Ok(ip) = p.parse::<IpAddr>() {
                nets.push(ip.into());
            } else {
                wrong.push(p.clone());
            }
        }
        (nets, wrong)
    }

    pub fn backup_dir(&self) -> PathBuf {
        self.backup_dir.clone().unwrap_or_else(|| self.data_dir.join("backups"))
    }

    pub fn load() -> anyhow::Result<Self> {
        let path = std::env::var("MAILMUX_CONFIG").unwrap_or_else(|_| "/etc/mailmux/mailmux.toml".into());
        let mut cfg: Config = match std::fs::read_to_string(&path) {
            Ok(s) => toml::from_str(&s)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(e) => return Err(e.into()),
        };
        if let Ok(v) = std::env::var("MAILMUX_LISTEN") {
            cfg.listen = v.parse()?;
        }
        if let Ok(v) = std::env::var("MAILMUX_DATABASE_URL") {
            cfg.database_url = v;
        }
        if let Ok(path) = std::env::var("MAILMUX_DATABASE_PASSWORD_FILE") {
            let pw = std::fs::read_to_string(&path).map_err(|e| anyhow::anyhow!("reading {path}: {e}"))?;
            let pw = pw.trim_end_matches(['\r', '\n']);
            anyhow::ensure!(!pw.is_empty(), "{path} is empty");
            cfg.database_password = Some(pw.to_string());
        }
        if let Ok(v) = std::env::var("MAILMUX_DATA_DIR") {
            cfg.data_dir = v.into();
        }
        if let Ok(v) = std::env::var("MAILMUX_PUBLIC_URL") {
            cfg.public_url = Some(v);
        }
        if let Ok(v) = std::env::var("MAILMUX_TRUSTED_PROXIES") {
            cfg.trusted_proxies = v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        }
        if let Ok(v) = std::env::var("MAILMUX_WEB_DIR") {
            cfg.web_dir = v.into();
        }
        if let Ok(v) = std::env::var("MAILMUX_CORS_ORIGINS") {
            cfg.cors_origins = v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        }
        if let Ok(v) = std::env::var("MAILMUX_AVATARS") {
            cfg.avatars = !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no");
        }
        if let Ok(v) = std::env::var("MAILMUX_UPDATE_CHECK") {
            cfg.update_check = !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no");
        }
        if let Ok(v) = std::env::var("MAILMUX_OCR") {
            cfg.ocr = Some(v.trim().to_string()).filter(|v| !matches!(v.to_ascii_lowercase().as_str(), "" | "0" | "false" | "off" | "no"));
        }
        if let Ok(v) = std::env::var("MAILMUX_AI_URL") {
            cfg.ai_url = Some(v.trim().trim_end_matches('/').to_string()).filter(|v| !v.is_empty());
        }
        if let Ok(v) = std::env::var("MAILMUX_EMBED_MODEL") {
            if !v.trim().is_empty() {
                cfg.embed_model = v.trim().to_string();
            }
        }
        if let Ok(v) = std::env::var("MAILMUX_BACKUP_DIR") {
            cfg.backup_dir = Some(v.into());
        }
        if let Ok(v) = std::env::var("MAILMUX_BACKUP_INTERVAL_HOURS") {
            cfg.backup_interval_hours = v.parse()?;
        }
        if let Ok(v) = std::env::var("MAILMUX_BACKUP_KEEP") {
            cfg.backup_keep = v.parse()?;
        }
        if let Ok(v) = std::env::var("MAILMUX_DISK_RESERVE_MB") {
            if !v.trim().is_empty() {
                cfg.disk_reserve_mb = v.trim().parse()?;
            }
        }
        if let Ok(v) = std::env::var("MAILMUX_TIME_SERVER") {
            match v.trim() {
                "" => {}
                "off" => cfg.time_server = None,
                v => cfg.time_server = Some(v.into()),
            }
        }
        if let Ok(v) = std::env::var("MAILMUX_WEBHOOK_HOSTS") {
            cfg.webhook_hosts = v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        }
        if let Ok(v) = std::env::var("MAILMUX_SMIME_CA_FILE") {
            cfg.smime_ca_file = Some(v.trim()).filter(|v| !v.is_empty()).map(PathBuf::from);
        }
        if let Ok(v) = std::env::var("MAILMUX_CLAMAV") {
            cfg.clamav = Some(v.trim().to_string()).filter(|v| !v.is_empty());
        }
        if let Ok(v) = std::env::var("MAILMUX_POLL_INTERVAL_SECS") {
            cfg.poll_interval_secs = v.parse()?;
        }
        Ok(cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trusted_proxies_are_addresses_networks_or_private() {
        let cfg = Config {
            trusted_proxies: ["203.0.113.7", "2001:db8::/32", "private", "npm"].map(String::from).to_vec(),
            ..Config::default()
        };
        let (nets, wrong) = cfg.trusted_networks();
        let trusts = |ip: &str| nets.iter().any(|n| n.contains(&ip.parse::<IpAddr>().unwrap()));
        assert!(trusts("203.0.113.7") && trusts("2001:db8::9") && trusts("172.18.0.1") && trusts("::1"));
        assert!(!trusts("203.0.113.8") && !trusts("172.32.0.1") && !trusts("2001:db9::1"));
        assert_eq!(wrong, ["npm"]);
    }
}
