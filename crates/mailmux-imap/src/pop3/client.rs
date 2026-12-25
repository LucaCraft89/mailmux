//! A small POP3 client (RFC 1939, STLS from RFC 2595, CAPA/UIDL, response
//! codes from RFC 3206) over the crate's TLS plumbing.

use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::time::timeout;

use super::config::Pop3Config;
use crate::config::{ImapAuth, Security};
use crate::error::ImapError;
use crate::tls::{connect_tcp, is_loopback, or_old_tls, tls_wrap, MaybeTls, Offer};

/// Longest line accepted from the server.
const MAX_LINE: usize = 64 * 1024;
/// Largest message accepted by RETR.
pub(crate) const MAX_MESSAGE: usize = 150 * 1024 * 1024;

pub(crate) struct Pop3Session {
    stream: BufReader<MaybeTls>,
    io: Duration,
}

/// One entry of a UIDL listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    /// Message number in this session.
    pub number: u32,
    pub uid: String,
}

/// Map a `-ERR` reply to an error kind. `[AUTH]` and failed logins are
/// credentials problems; `[IN-USE]` (another client holds the maildrop) and
/// `[SYS/TEMP]` are transient; `[LOGIN-DELAY]` means wait.
fn from_err(text: &str, during_auth: bool) -> ImapError {
    let up = text.to_ascii_uppercase();
    if up.contains("[LOGIN-DELAY]") {
        ImapError::RateLimited(text.to_string())
    } else if up.contains("[IN-USE]") || up.contains("[SYS/TEMP]") {
        ImapError::Connect(text.to_string())
    } else if up.contains("[AUTH]") || during_auth {
        ImapError::Auth(text.to_string())
    } else {
        ImapError::No(text.to_string())
    }
}

/// Undo dot-stuffing of one line of a multi-line reply; `None` ends it.
fn unstuff(line: &[u8]) -> Option<&[u8]> {
    let body = line
        .strip_suffix(b"\r\n")
        .or_else(|| line.strip_suffix(b"\n"))
        .unwrap_or(line);
    if body == b"." {
        return None;
    }
    Some(if line.first() == Some(&b'.') {
        &line[1..]
    } else {
        line
    })
}

fn parse_uidl(lines: &[u8]) -> Result<Vec<Listed>, ImapError> {
    let text = String::from_utf8_lossy(lines);
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let mut parts = l.split_whitespace();
            let number = parts.next().and_then(|n| n.parse().ok());
            let uid = parts.next();
            match (number, uid) {
                (Some(number), Some(uid)) if uid.len() <= 70 => Ok(Listed {
                    number,
                    uid: uid.to_string(),
                }),
                _ => Err(ImapError::Protocol(format!("bad UIDL line {l:?}"))),
            }
        })
        .collect()
}

impl Pop3Session {
    /// Connect, secure and log in.
    pub(crate) async fn connect(cfg: &Pop3Config) -> Result<Self, ImapError> {
        or_old_tls(|offer| Self::connect_with(cfg, offer)).await
    }

    async fn connect_with(cfg: &Pop3Config, offer: Offer) -> Result<Self, ImapError> {
        let ct = cfg.connect_timeout();
        let io = cfg.io_timeout();
        let tcp = connect_tcp(&cfg.host, cfg.port, ct).await?;
        let pin = cfg.pinned_fingerprint.as_deref();
        let mut s = match cfg.security {
            Security::Tls => {
                let tls = tls_wrap(tcp, &cfg.host, pin, ct, "pop3", offer).await?;
                let mut s = Pop3Session {
                    stream: BufReader::new(tls),
                    io,
                };
                s.ok("greeting").await?;
                s
            }
            Security::Starttls => {
                let mut plain = Pop3Session {
                    stream: BufReader::new(MaybeTls::Plain(tcp)),
                    io,
                };
                plain.ok("greeting").await?;
                plain.command("STLS").await.map_err(|e| match e {
                    ImapError::No(t) => {
                        ImapError::Invalid(format!("server does not offer STLS: {t}"))
                    }
                    e => e,
                })?;
                // Nothing may be buffered past the +OK before the handshake.
                if !plain.stream.buffer().is_empty() {
                    return Err(ImapError::Protocol("data after STLS reply".into()));
                }
                let MaybeTls::Plain(tcp) = plain.stream.into_inner() else {
                    unreachable!("plain before STLS")
                };
                let tls = tls_wrap(tcp, &cfg.host, pin, ct, "pop3", offer).await?;
                Pop3Session {
                    stream: BufReader::new(tls),
                    io,
                }
            }
            Security::Plain => {
                if !is_loopback(&cfg.host) && !cfg.allow_insecure_plaintext {
                    return Err(ImapError::Invalid(format!(
                        "refusing plaintext POP3 to non-loopback host {}",
                        cfg.host
                    )));
                }
                let mut s = Pop3Session {
                    stream: BufReader::new(MaybeTls::Plain(tcp)),
                    io,
                };
                s.ok("greeting").await?;
                s
            }
        };
        let ImapAuth::Password { password } = &cfg.auth else {
            return Err(ImapError::Unsupported("POP3 with OAuth"));
        };
        s.send_line(&format!("USER {}", cfg.username)).await?;
        s.reply(true).await?;
        s.send_line(&format!("PASS {password}")).await?;
        s.reply(true).await?;
        Ok(s)
    }

    async fn send_line(&mut self, line: &str) -> Result<(), ImapError> {
        if line.contains(['\r', '\n']) {
            return Err(ImapError::Invalid("line break in POP3 command".into()));
        }
        let w = self.stream.get_mut();
        timeout(self.io, async {
            w.write_all(line.as_bytes()).await?;
            w.write_all(b"\r\n").await?;
            w.flush().await
        })
        .await
        .map_err(|_| ImapError::Timeout("POP3 write".into()))??;
        Ok(())
    }

    async fn read_line(&mut self, buf: &mut Vec<u8>, max: usize) -> Result<(), ImapError> {
        buf.clear();
        let n = timeout(
            self.io,
            (&mut self.stream)
                .take(max as u64)
                .read_until(b'\n', buf),
        )
        .await
        .map_err(|_| ImapError::Timeout("POP3 reply".into()))??;
        if n == 0 {
            return Err(ImapError::ConnectionLost);
        }
        if !buf.ends_with(b"\n") {
            return Err(ImapError::Protocol("POP3 line too long".into()));
        }
        Ok(())
    }

    /// One status line: `Ok(text)` for `+OK text`, an error for `-ERR`.
    async fn reply(&mut self, during_auth: bool) -> Result<String, ImapError> {
        let mut buf = Vec::new();
        self.read_line(&mut buf, MAX_LINE).await?;
        let line = String::from_utf8_lossy(&buf).trim_end().to_string();
        if let Some(rest) = line.strip_prefix("+OK") {
            Ok(rest.trim().to_string())
        } else if let Some(rest) = line.strip_prefix("-ERR") {
            Err(from_err(rest.trim(), during_auth))
        } else {
            Err(ImapError::Protocol(format!(
                "unexpected POP3 reply {line:?}"
            )))
        }
    }

    async fn ok(&mut self, what: &str) -> Result<String, ImapError> {
        self.reply(false).await.map_err(|e| match e {
            ImapError::No(t) => ImapError::Connect(format!("{what}: {t}")),
            e => e,
        })
    }

    pub(crate) async fn command(&mut self, cmd: &str) -> Result<String, ImapError> {
        self.send_line(cmd).await?;
        self.reply(false).await
    }

    /// The body of a multi-line reply, dot-unstuffed, up to `limit` bytes.
    async fn multiline(&mut self, limit: usize) -> Result<Vec<u8>, ImapError> {
        let mut out = Vec::new();
        let mut line = Vec::new();
        loop {
            // Mail has lines of any length, such as HTML without a break.
            self.read_line(&mut line, limit.saturating_sub(out.len()) + 3).await?;
            let Some(body) = unstuff(&line) else {
                return Ok(out);
            };
            if out.len() + body.len() > limit {
                return Err(ImapError::Protocol(format!(
                    "POP3 reply over {limit} bytes"
                )));
            }
            out.extend_from_slice(body);
        }
    }

    /// Unique ids of the messages in the maildrop, by number.
    pub(crate) async fn uidl(&mut self) -> Result<Vec<Listed>, ImapError> {
        self.command("UIDL").await.map_err(|e| match e {
            ImapError::No(t) => ImapError::Invalid(format!("server does not support UIDL: {t}")),
            e => e,
        })?;
        parse_uidl(&self.multiline(16 * 1024 * 1024).await?)
    }

    pub(crate) async fn retr(&mut self, number: u32) -> Result<Vec<u8>, ImapError> {
        self.command(&format!("RETR {number}")).await?;
        self.multiline(MAX_MESSAGE).await
    }

    pub(crate) async fn dele(&mut self, number: u32) -> Result<(), ImapError> {
        self.command(&format!("DELE {number}")).await.map(|_| ())
    }

    /// End the session; deletions take effect only here.
    pub(crate) async fn quit(mut self) -> Result<(), ImapError> {
        self.command("QUIT").await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_stuffing() {
        assert_eq!(unstuff(b".\r\n"), None);
        assert_eq!(
            unstuff(b"..leading dot\r\n"),
            Some(&b".leading dot\r\n"[..])
        );
        assert_eq!(unstuff(b"plain\r\n"), Some(&b"plain\r\n"[..]));
        assert_eq!(unstuff(b".\n"), None);
    }

    #[test]
    fn uidl_lines() {
        let l = parse_uidl(b"1 whqtswO00WBw418f9t5JxYwZ\r\n2 QhdPYR:00WBw1Ph7x7\r\n").unwrap();
        assert_eq!(
            l,
            vec![
                Listed {
                    number: 1,
                    uid: "whqtswO00WBw418f9t5JxYwZ".into()
                },
                Listed {
                    number: 2,
                    uid: "QhdPYR:00WBw1Ph7x7".into()
                },
            ]
        );
        assert!(parse_uidl(b"x y\r\n").is_err());
        assert!(parse_uidl(b"").unwrap().is_empty());
    }

    #[test]
    fn error_codes() {
        assert!(matches!(
            from_err("[IN-USE] locked", false),
            ImapError::Connect(_)
        ));
        assert!(matches!(
            from_err("[LOGIN-DELAY] wait", true),
            ImapError::RateLimited(_)
        ));
        assert!(matches!(from_err("[AUTH] bad", false), ImapError::Auth(_)));
        assert!(matches!(
            from_err("invalid password", true),
            ImapError::Auth(_)
        ));
        assert!(matches!(
            from_err("no such message", false),
            ImapError::No(_)
        ));
    }
}
