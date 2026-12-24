//! Checks attachments for viruses with a ClamAV daemon (`MAILMUX_CLAMAV`),
//! when a message is opened and again when a file is taken out of it: a
//! virus that is new when the mail arrives is often known by then.
//!
//! What cannot be checked is not held back, only said to be unchecked: a
//! scanner that is down must not lock users out of their mail.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use mailmux_store::blob::hash_raw;
use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Semaphore;

const CONNECT: Duration = Duration::from_secs(5);
/// Large archives take long to unpack.
const SCAN: Duration = Duration::from_secs(60);
/// How long an answer counts: opening a message and then its files is one check.
const KEEP: Duration = Duration::from_secs(10 * 60);
const MAX_KEPT: usize = 1000;
const CHUNK: usize = 64 << 10;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Verdict {
    /// Nothing known was found.
    Clean,
    Infected { virus: String },
    /// The scanner is not reachable, or refuses the file (too large).
    Unchecked,
}

pub struct Scanner {
    /// `host:port`.
    addr: String,
    turns: Semaphore,
    kept: Mutex<HashMap<String, (Instant, Verdict)>>,
}

impl Scanner {
    pub fn new(addr: &str) -> Self {
        let addr = if addr.contains(':') { addr.to_string() } else { format!("{addr}:3310") };
        Self { addr, turns: Semaphore::new(2), kept: Default::default() }
    }

    pub async fn scan(&self, file: &[u8]) -> Verdict {
        let hash = hash_raw(file).0;
        if let Some((at, v)) = self.kept.lock().unwrap().get(&hash) {
            if at.elapsed() < KEEP {
                return v.clone();
            }
        }
        let _turn = self.turns.acquire().await;
        let answer = match tokio::time::timeout(SCAN, self.ask(file)).await {
            Ok(Ok(a)) => a,
            Ok(Err(e)) => {
                tracing::warn!(error = ?e, "virus scanner not reachable");
                return Verdict::Unchecked;
            }
            Err(_) => {
                tracing::warn!("virus scanner took too long");
                return Verdict::Unchecked;
            }
        };
        let verdict = read(&answer);
        if verdict == Verdict::Unchecked {
            tracing::warn!(%answer, "virus scanner did not check a file");
            return verdict;
        }
        let mut kept = self.kept.lock().unwrap();
        if kept.len() >= MAX_KEPT {
            kept.clear();
        }
        kept.insert(hash, (Instant::now(), verdict.clone()));
        verdict
    }

    /// clamd's INSTREAM: chunks with their length before them, an empty one
    /// at the end.
    async fn ask(&self, file: &[u8]) -> anyhow::Result<String> {
        let mut s = tokio::time::timeout(CONNECT, TcpStream::connect(&self.addr)).await??;
        let (mut from, mut to) = s.split();
        let send = async {
            to.write_all(b"zINSTREAM\0").await?;
            for c in file.chunks(CHUNK) {
                to.write_all(&(c.len() as u32).to_be_bytes()).await?;
                to.write_all(c).await?;
            }
            to.write_all(&[0; 4]).await
        };
        let mut answer = Vec::new();
        let mut limited = (&mut from).take(4096);
        // Both at once: it answers and hangs up early when a file is too large.
        let (sent, got) = tokio::join!(send, limited.read_to_end(&mut answer));
        if answer.is_empty() {
            sent?;
            got?;
            anyhow::bail!("no answer");
        }
        Ok(String::from_utf8_lossy(&answer).trim_end_matches(['\0', '\n']).to_string())
    }
}

/// `stream: OK`, `stream: Name FOUND` or a line that ends in `ERROR`.
fn read(answer: &str) -> Verdict {
    let a = answer.strip_prefix("stream: ").unwrap_or(answer);
    if a == "OK" {
        Verdict::Clean
    } else if let Some(name) = a.strip_suffix(" FOUND") {
        Verdict::Infected { virus: name.to_string() }
    } else {
        Verdict::Unchecked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    /// Finds "virus", takes at most 200 kB; ends after `calls` files.
    async fn clamd(calls: usize) -> (String, tokio::task::JoinHandle<()>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let task = tokio::spawn(async move {
            for _ in 0..calls {
                let (mut s, _) = l.accept().await.unwrap();
                let mut cmd = [0; 10];
                s.read_exact(&mut cmd).await.unwrap();
                assert_eq!(&cmd, b"zINSTREAM\0");
                let mut file = Vec::new();
                let answer = loop {
                    let n = s.read_u32().await.unwrap() as usize;
                    if n == 0 {
                        break if file.windows(5).any(|w| w == b"virus") { "stream: Eicar-Test FOUND\0" } else { "stream: OK\0" };
                    }
                    let mut c = vec![0; n];
                    s.read_exact(&mut c).await.unwrap();
                    file.extend(c);
                    if file.len() > 200_000 {
                        break "INSTREAM size limit exceeded. ERROR\0";
                    }
                };
                s.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        (addr, task)
    }

    #[tokio::test]
    async fn asks_once_per_file() {
        let (addr, task) = clamd(3).await;
        let s = Scanner::new(&addr);
        let mut long = vec![b'x'; 150_000];
        assert_eq!(s.scan(&long).await, Verdict::Clean);
        long.extend(b"virus");
        for _ in 0..2 {
            assert_eq!(s.scan(&long).await, Verdict::Infected { virus: "Eicar-Test".into() });
        }
        assert_eq!(s.scan(&vec![b'x'; 210_000]).await, Verdict::Unchecked);
        task.await.unwrap();
        // It is gone now: known files keep their answer, others get none.
        assert_eq!(s.scan(b"new").await, Verdict::Unchecked);
        assert!(matches!(s.scan(&long).await, Verdict::Infected { .. }));
    }

    #[test]
    fn answers() {
        assert_eq!(read("stream: OK"), Verdict::Clean);
        assert_eq!(read("stream: Win.Test.EICAR_HDB-1 FOUND"), Verdict::Infected { virus: "Win.Test.EICAR_HDB-1".into() });
        assert_eq!(read("INSTREAM size limit exceeded. ERROR"), Verdict::Unchecked);
        assert_eq!(serde_json::to_value(Verdict::Infected { virus: "X".into() }).unwrap(), serde_json::json!({"status":"infected","virus":"X"}));
        assert_eq!(Scanner::new("clamav").addr, "clamav:3310");
    }
}
