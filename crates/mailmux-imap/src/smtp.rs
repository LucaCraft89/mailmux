//! SMTP submission through `lettre`'s connection API. TLS (including STARTTLS)
//! is negotiated by us so the same pinning/TOFU logic applies as for IMAP.

use std::time::Duration;

use lettre::address::Envelope as LettreEnvelope;
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::AsyncSmtpConnection;
use lettre::transport::smtp::extension::ClientId;
use lettre::Address;
use mailmux_core::Envelope;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::config::{ImapAuth, ImapConfig, Security, SmtpConfig};
use crate::error::ImapError;
use crate::tls::{connect_tcp, is_loopback, tls_wrap, MaybeTls};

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

fn map_err(e: lettre::transport::smtp::Error, during_auth: bool) -> ImapError {
    let text = e.to_string();
    let lower = text.to_lowercase();
    if during_auth && (e.is_permanent() || lower.contains("authentication mechanism")) {
        return ImapError::Auth(text);
    }
    if e.is_permanent() {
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
    let s = cfg.smtp;
    let io = cfg.io;
    let ct = cfg.connect;
    let mut tcp = connect_tcp(&s.host, s.port, ct).await?;
    let pin = s.pinned_fingerprint.as_deref();
    let stream = match s.security {
        Security::Tls => tls_wrap(tcp, &s.host, pin, ct, "smtp").await?,
        Security::Starttls => {
            manual_starttls(&mut tcp, io).await?;
            tls_wrap(tcp, &s.host, pin, ct, "smtp").await?
        }
        Security::Plain => {
            if !is_loopback(&s.host) && !cfg.allow_insecure_plaintext {
                return Err(ImapError::Invalid(format!(
                    "refusing plaintext SMTP to non-loopback host {}",
                    s.host
                )));
            }
            MaybeTls::Plain(tcp)
        }
    };
    let hello = ClientId::default();
    let mut conn = timeout(
        io,
        AsyncSmtpConnection::connect_with_transport(Box::new(stream), &hello),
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
    let env = LettreEnvelope::new(Some(parse(&envelope.from)?), to)
        .map_err(|e| ImapError::Invalid(format!("bad envelope: {e}")))?;
    let mut conn = connect(cfg).await?;
    let budget = cfg.io + Duration::from_secs((raw.len() / 50_000) as u64);
    timeout(budget, conn.send(&env, raw))
        .await
        .map_err(|_| ImapError::Timeout("SMTP DATA".into()))?
        .map_err(|e| map_err(e, false))?;
    let _ = timeout(cfg.io, conn.quit()).await;
    Ok(())
}
