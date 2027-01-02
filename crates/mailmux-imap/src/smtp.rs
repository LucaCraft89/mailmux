//! SMTP submission through `lettre`'s connection API. TLS (including STARTTLS)
//! is negotiated by us so the same pinning/TOFU logic applies as for IMAP.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{AsyncSmtpConnection, AsyncTokioStream};
use lettre::transport::smtp::commands::{Data, Mail, Rcpt};
use lettre::transport::smtp::extension::{ClientId, Extension, MailBodyParameter, MailParameter};
use lettre::Address;
use mailmux_core::Envelope;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::config::{ImapAuth, ImapConfig, Security, SmtpConfig};
use crate::error::ImapError;
use crate::tls::{connect_tcp, is_loopback, or_old_tls, tls_wrap, MaybeTls, Offer};

/// Read one (possibly multi-line) SMTP reply byte by byte, so nothing beyond the
/// reply is consumed before a TLS upgrade.
async fn read_reply(tcp: &mut TcpStream, io: Duration) -> Result<(u16, String), ImapError> {
    let mut all = String::new();
    loop {
        let mut line = Vec::new();
        loop {
            let b = timeout(io, tcp.read_u8())
                .await
                .map_err(|_| ImapError::Timeout("SMTP reply".into()))??;
            line.push(b);
            if b == b'\n' || line.len() > 4096 {
                break;
            }
        }
        let text = String::from_utf8_lossy(&line).to_string();
        all.push_str(&text);
        if all.len() > 65536 {
            return Err(ImapError::Protocol("SMTP reply too long".into()));
        }
        if text.len() < 4 || text.as_bytes()[3] != b'-' {
            let code = text.get(..3).and_then(|c| c.parse().ok()).unwrap_or(0);
            return Ok((code, all));
        }
    }
}

async fn manual_starttls(tcp: &mut TcpStream, io: Duration) -> Result<(), ImapError> {
    let (code, text) = read_reply(tcp, io).await?;
    if code != 220 {
        return Err(ImapError::Smtp(format!(
            "unexpected greeting: {}",
            text.trim()
        )));
    }
    tcp.write_all(b"EHLO localhost\r\n").await?;
    let (code, text) = read_reply(tcp, io).await?;
    if code != 250 || !text.to_ascii_uppercase().contains("STARTTLS") {
        return Err(ImapError::SmtpPermanent(format!(
            "server does not offer STARTTLS: {}",
            text.trim()
        )));
    }
    tcp.write_all(b"STARTTLS\r\n").await?;
    let (code, text) = read_reply(tcp, io).await?;
    if code != 220 {
        return Err(ImapError::Smtp(format!(
            "STARTTLS refused: {}",
            text.trim()
        )));
    }
    Ok(())
}

/// `lettre` starts every connection by reading a greeting, but a server greets
/// once, before STARTTLS. This says it again, ahead of the real stream.
#[derive(Debug)]
struct Greeted {
    left: &'static [u8],
    stream: MaybeTls,
}

impl Greeted {
    fn new(stream: MaybeTls) -> Self {
        Greeted { left: b"220 ready\r\n", stream }
    }
}

impl AsyncRead for Greeted {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        if self.left.is_empty() {
            return Pin::new(&mut self.stream).poll_read(cx, buf);
        }
        let n = self.left.len().min(buf.remaining());
        buf.put_slice(&self.left[..n]);
        self.left = &self.left[n..];
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for Greeted {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

impl AsyncTokioStream for Greeted {
    fn peer_addr(&self) -> io::Result<std::net::SocketAddr> {
        self.stream.peer_addr()
    }
}

fn map_err(e: lettre::transport::smtp::Error, during_auth: bool) -> ImapError {
    let text = e.to_string();
    let lower = text.to_lowercase();
    if during_auth && (e.is_permanent() || lower.contains("authentication mechanism")) {
        return ImapError::Auth(text);
    }
    // An address the server cannot take, now or later.
    if e.is_permanent() || lower.contains("non-ascii") {
        return ImapError::SmtpPermanent(text);
    }
    if lower.contains("rate") || lower.contains("too many") || lower.contains("try again later") {
        return ImapError::RateLimited(text);
    }
    if e.is_timeout() {
        return ImapError::Timeout(format!("smtp: {text}"));
    }
    ImapError::Smtp(text)
}

/// What SMTP submission needs from an account (IMAP or POP3).
pub(crate) struct SmtpParams<'a> {
    pub smtp: &'a SmtpConfig,
    pub username: &'a str,
    pub auth: &'a ImapAuth,
    pub io: Duration,
    pub connect: Duration,
    pub allow_insecure_plaintext: bool,
}

impl<'a> From<&'a ImapConfig> for SmtpParams<'a> {
    fn from(cfg: &'a ImapConfig) -> Self {
        SmtpParams {
            smtp: &cfg.smtp,
            username: cfg.smtp_username(),
            auth: &cfg.auth,
            io: cfg.io_timeout(),
            connect: cfg.connect_timeout(),
            allow_insecure_plaintext: cfg.allow_insecure_plaintext,
        }
    }
}

/// Connect, secure and authenticate. Returns a connection ready for MAIL FROM.
async fn connect(cfg: &SmtpParams<'_>) -> Result<AsyncSmtpConnection, ImapError> {
    or_old_tls(|offer| connect_with(cfg, offer)).await
}

async fn connect_with(cfg: &SmtpParams<'_>, offer: Offer) -> Result<AsyncSmtpConnection, ImapError> {
    let s = cfg.smtp;
    let io = cfg.io;
    let ct = cfg.connect;
    let mut tcp = connect_tcp(&s.host, s.port, ct).await?;
    let pin = s.pinned_fingerprint.as_deref();
    let stream: Box<dyn AsyncTokioStream> = match s.security {
        Security::Tls => Box::new(tls_wrap(tcp, &s.host, pin, ct, "smtp", offer).await?),
        Security::Starttls => {
            manual_starttls(&mut tcp, io).await?;
            Box::new(Greeted::new(tls_wrap(tcp, &s.host, pin, ct, "smtp", offer).await?))
        }
        Security::Plain => {
            if !is_loopback(&s.host) && !cfg.allow_insecure_plaintext {
                return Err(ImapError::Invalid(format!(
                    "refusing plaintext SMTP to non-loopback host {}",
                    s.host
                )));
            }
            Box::new(MaybeTls::Plain(tcp))
        }
    };
    let hello = ClientId::default();
    let mut conn = timeout(
        io,
        AsyncSmtpConnection::connect_with_transport(stream, &hello),
    )
    .await
    .map_err(|_| ImapError::Timeout("SMTP greeting".into()))?
    .map_err(|e| map_err(e, false))?;
    let (mechs, secret): (&[Mechanism], &str) = match &cfg.auth {
        ImapAuth::Password { password } => (&[Mechanism::Plain, Mechanism::Login], password),
        ImapAuth::Xoauth2 { token } => (&[Mechanism::Xoauth2], token),
    };
    let info = conn.server_info();
    let offers_any = [Mechanism::Plain, Mechanism::Login, Mechanism::Xoauth2]
        .into_iter()
        .any(|m| info.supports_auth_mechanism(m));
    if offers_any {
        let creds = Credentials::new(cfg.username.to_string(), secret.to_string());
        timeout(io, conn.auth(mechs, &creds))
            .await
            .map_err(|_| ImapError::Timeout("SMTP AUTH".into()))?
            .map_err(|e| map_err(e, true))?;
    } else {
        tracing::debug!(host = %s.host, "SMTP server offers no AUTH; submitting unauthenticated");
    }
    Ok(conn)
}

/// Verify SMTP connectivity and credentials.
pub(crate) async fn check(cfg: &SmtpParams<'_>) -> Result<(), ImapError> {
    let mut conn = connect(cfg).await?;
    let _ = timeout(cfg.io, conn.quit()).await;
    Ok(())
}

/// How long a server may take over a message it has got.
const FINAL_ANSWER: Duration = Duration::from_secs(10 * 60);

/// One command, with an answer that is not a refusal.
async fn say<C: std::fmt::Display>(cfg: &SmtpParams<'_>, conn: &mut AsyncSmtpConnection, what: &str, c: C) -> Result<(), ImapError> {
    match timeout(cfg.io, conn.command(c)).await {
        Ok(r) => r.map(|_| ()).map_err(|e| map_err(e, false)),
        Err(_) => Err(ImapError::Timeout(format!("SMTP {what}"))),
    }
}

/// The server's own words, without lettre's "permanent error (550): ".
fn plain(e: &str) -> &str {
    e.split_once("): ").map_or(e, |(_, words)| words)
}

pub(crate) async fn send(
    cfg: &SmtpParams<'_>,
    envelope: &Envelope,
    raw: &[u8],
) -> Result<(), ImapError> {
    let parse = |a: &str| -> Result<Address, ImapError> {
        a.parse::<Address>()
            .map_err(|e| ImapError::Invalid(format!("bad address {a:?}: {e}")))
    };
    let to = envelope
        .to
        .iter()
        .map(|a| parse(a))
        .collect::<Result<Vec<_>, _>>()?;
    let from = parse(&envelope.from)?;
    if to.is_empty() {
        return Err(ImapError::Invalid("no recipient".into()));
    }
    let mut conn = connect(cfg).await?;
    let has = |x| conn.server_info().supports_feature(x);
    let mut options = Vec::new();
    if to.iter().chain([&from]).any(|a| !a.to_string().is_ascii()) {
        if !has(Extension::SmtpUtfEight) {
            return Err(ImapError::SmtpPermanent("the server does not take addresses with special letters".into()));
        }
        options.push(MailParameter::SmtpUtfEight);
    }
    if !raw.is_ascii() {
        if !has(Extension::EightBitMime) {
            return Err(ImapError::SmtpPermanent("the server takes only plain ASCII text".into()));
        }
        options.push(MailParameter::Body(MailBodyParameter::EightBitMime));
    }
    say(cfg, &mut conn, "MAIL", Mail::new(Some(from), options)).await?;
    // All are asked for, so that the user hears of every wrong one at once.
    let (mut refused, mut later) = (Vec::new(), None);
    for a in to {
        match say(cfg, &mut conn, "RCPT", Rcpt::new(a.clone(), vec![])).await {
            Ok(()) => {}
            Err(ImapError::SmtpPermanent(e)) => refused.push(format!("{a}: {}", plain(&e))),
            Err(ImapError::Smtp(e)) if !conn.has_broken() => later = Some(ImapError::Smtp(format!("{a}: {}", plain(&e)))),
            Err(e) => return Err(e),
        }
    }
    let refused = (!refused.is_empty()).then(|| ImapError::SmtpPermanent(refused.join("; ")));
    if let Some(e) = refused.or(later) {
        let _ = timeout(cfg.io, conn.quit()).await;
        return Err(e);
    }
    say(cfg, &mut conn, "DATA", Data).await?;
    // Scanning it may take the server minutes. Giving up and sending it again
    // would make it arrive twice (RFC 5321, 4.5.3.2.6).
    let budget = cfg.io.max(FINAL_ANSWER) + Duration::from_secs((raw.len() / 50_000) as u64);
    match timeout(budget, conn.message(raw)).await {
        Ok(Ok(_)) => {}
        Ok(Err(e)) if e.status().is_some() => return Err(map_err(e, false)),
        Ok(Err(e)) => return Err(ImapError::SmtpUnsure(e.to_string())),
        Err(_) => return Err(ImapError::SmtpUnsure("timed out".into())),
    }
    let _ = timeout(cfg.io, conn.quit()).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, BufReader};

    /// After STARTTLS a server says nothing until it is spoken to.
    #[tokio::test]
    async fn no_second_greeting_after_starttls() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut s = BufReader::new(l.accept().await.unwrap().0);
            let mut line = String::new();
            s.read_line(&mut line).await.unwrap();
            s.write_all(b"250-mail\r\n250 AUTH PLAIN\r\n").await.unwrap();
            line
        });
        let tcp = MaybeTls::Plain(TcpStream::connect(addr).await.unwrap());
        let hello = ClientId::default();
        let conn = timeout(
            Duration::from_secs(5),
            AsyncSmtpConnection::connect_with_transport(Box::new(Greeted::new(tcp)), &hello),
        )
        .await
        .expect("waited for a greeting")
        .unwrap();
        assert!(conn.server_info().supports_auth_mechanism(Mechanism::Plain));
        assert!(server.await.unwrap().starts_with("EHLO"));
    }

    /// Sends to `to` at a server that hangs up after the text if `hangs_up`;
    /// also gives the texts it got.
    async fn sent(to: &[&str], hangs_up: bool) -> (Result<(), ImapError>, usize) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let mut s = BufReader::new(l.accept().await.unwrap().0);
            s.write_all(b"220 x\r\n").await.unwrap();
            let (mut texts, mut line) = (0, String::new());
            loop {
                line.clear();
                if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                    return texts;
                }
                let answer = match line.split(' ').next().unwrap().trim() {
                    "EHLO" => "250 x",
                    "RCPT" if line.contains("no") => "550 5.1.1 No such user",
                    "RCPT" if line.contains("later") => "450 Greylisted",
                    "DATA" => {
                        s.write_all(b"354 go\r\n").await.unwrap();
                        while line != ".\r\n" {
                            line.clear();
                            s.read_line(&mut line).await.unwrap();
                        }
                        texts += 1;
                        if hangs_up {
                            return texts;
                        }
                        "250 queued"
                    }
                    _ => "250 ok",
                };
                s.write_all(format!("{answer}\r\n").as_bytes()).await.unwrap();
            }
        });
        let smtp = SmtpConfig { host: "127.0.0.1".into(), port, security: Security::Plain, username: None, pinned_fingerprint: None };
        let (auth, t) = (ImapAuth::Password { password: "p".into() }, Duration::from_secs(5));
        let cfg = SmtpParams { smtp: &smtp, username: "u", auth: &auth, io: t, connect: t, allow_insecure_plaintext: false };
        let e = Envelope { from: "me@x.example".into(), to: to.iter().map(|a| a.to_string()).collect(), sent_copy: None };
        let r = send(&cfg, &e, b"Subject: a\r\n\r\nb\r\n").await;
        (r, server.await.unwrap())
    }

    #[tokio::test]
    async fn refused_recipients_and_lost_answers() {
        assert!(matches!(sent(&["a@x.example", "b@x.example"], false).await, (Ok(()), 1)));
        // Nobody gets it, and every wrong address is named.
        let (r, texts) = sent(&["no1@x.example", "a@x.example", "no2@x.example", "later@x.example"], false).await;
        let Err(ImapError::SmtpPermanent(m)) = r else { panic!("{r:?}") };
        assert_eq!((m.as_str(), texts), ("no1@x.example: 5.1.1 No such user; no2@x.example: 5.1.1 No such user", 0));
        let (r, texts) = sent(&["a@x.example", "later@x.example"], false).await;
        assert!(matches!(&r, Err(ImapError::Smtp(m)) if m == "later@x.example: Greylisted") && texts == 0, "{r:?}");
        // It may have gone out: not to be sent again by itself.
        assert!(matches!(sent(&["a@x.example"], true).await, (Err(ImapError::SmtpUnsure(_)), 1)));
    }
}
