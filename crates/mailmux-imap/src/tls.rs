//! TCP + rustls plumbing shared by IMAP and SMTP, with trust-on-first-use pinning.
//!
//! Some servers (universities, old appliances) know nothing that rustls
//! accepts: ciphers without forward secrecy or with CBC, or TLS before 1.2.
//! After a failed handshake [`or_old_tls`] connects once more through OpenSSL,
//! with the same check of the certificate. Somebody on the line can provoke
//! this, but gains little: OpenSSL offers TLS 1.2 and the good ciphers too,
//! the server picks the best it knows, and the end of the handshake proves
//! that nobody changed the offer.

use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use openssl::ssl::{SslConnector, SslMethod, SslOptions, SslVerifyMode, SslVersion};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, RootCertStore, SignatureScheme};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_openssl::SslStream;
use tokio_rustls::TlsConnector;

use crate::error::ImapError;

/// Lowercase hex SHA-256 of a DER certificate.
pub fn cert_fingerprint(der: &[u8]) -> String {
    hex::encode(Sha256::digest(der))
}

/// Normalise a user-supplied fingerprint (`AB:CD:...` or `abcd...`) to 32 bytes.
pub(crate) fn parse_fingerprint(s: &str) -> Result<[u8; 32], ImapError> {
    let clean: String = s.chars().filter(|c| !matches!(c, ':' | ' ' | '-')).collect();
    let bytes = hex::decode(clean.to_ascii_lowercase())
        .map_err(|_| ImapError::Invalid(format!("bad certificate fingerprint {s:?}")))?;
    bytes
        .try_into()
        .map_err(|_| ImapError::Invalid(format!("certificate fingerprint {s:?} is not SHA-256")))
}

pub(crate) fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false)
}

/// Either a plain TCP stream or a TLS stream over TCP.
#[derive(Debug)]
pub(crate) enum MaybeTls {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
    Old(Box<SslStream<TcpStream>>),
}

impl AsyncRead for MaybeTls {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            MaybeTls::Plain(s) => Pin::new(s).poll_read(cx, buf),
            MaybeTls::Tls(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
            MaybeTls::Old(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for MaybeTls {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            MaybeTls::Plain(s) => Pin::new(s).poll_write(cx, buf),
            MaybeTls::Tls(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
            MaybeTls::Old(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
        }
    }
    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            MaybeTls::Plain(s) => Pin::new(s).poll_flush(cx),
            MaybeTls::Tls(s) => Pin::new(s.as_mut()).poll_flush(cx),
            MaybeTls::Old(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            MaybeTls::Plain(s) => Pin::new(s).poll_shutdown(cx),
            MaybeTls::Tls(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
            MaybeTls::Old(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }
}

impl lettre::transport::smtp::client::AsyncTokioStream for MaybeTls {
    fn peer_addr(&self) -> io::Result<std::net::SocketAddr> {
        match self {
            MaybeTls::Plain(s) => s.peer_addr(),
            MaybeTls::Tls(s) => s.get_ref().0.peer_addr(),
            MaybeTls::Old(s) => s.get_ref().peer_addr(),
        }
    }
}

/// WebPKI validation, except that a certificate whose SHA-256 matches the pin is
/// accepted regardless of chain/hostname. Records rejected certificates.
#[derive(Debug)]
struct TofuVerifier {
    inner: Arc<WebPkiServerVerifier>,
    pin: Option<[u8; 32]>,
    provider: Arc<CryptoProvider>,
    rejected: Arc<Mutex<Option<(String, String)>>>,
}

impl ServerCertVerifier for TofuVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let digest: [u8; 32] = Sha256::digest(end_entity.as_ref()).into();
        if self.pin == Some(digest) {
            return Ok(ServerCertVerified::assertion());
        }
        match self.inner.verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now) {
            Ok(v) => Ok(v),
            Err(e) => {
                if let Ok(mut slot) = self.rejected.lock() {
                    *slot = Some((hex::encode(digest), e.to_string()));
                }
                Err(e)
            }
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

pub(crate) async fn connect_tcp(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, ImapError> {
    let tcp = tokio::time::timeout(timeout, TcpStream::connect((host, port)))
        .await
        .map_err(|_| ImapError::Timeout(format!("connecting to {host}:{port}")))?
        .map_err(|e| ImapError::Connect(format!("{host}:{port}: {e}")))?;
    let _ = tcp.set_nodelay(true);
    Ok(tcp)
}

/// What to offer in the handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Offer {
    Modern,
    Old,
}

/// Connects with [`Offer::Modern`], and with [`Offer::Old`] if that gets no
/// handshake done.
pub(crate) async fn or_old_tls<T, F, Fut>(connect: F) -> Result<T, ImapError>
where
    F: Fn(Offer) -> Fut,
    Fut: std::future::Future<Output = Result<T, ImapError>>,
{
    match connect(Offer::Modern).await {
        Err(ImapError::Handshake(why)) => {
            tracing::debug!(%why, "trying older TLS");
            connect(Offer::Old).await
        }
        r => r,
    }
}

/// Run the TLS handshake over an established TCP stream.
pub(crate) async fn tls_wrap(
    tcp: TcpStream,
    host: &str,
    pin: Option<&str>,
    timeout: Duration,
    service: &'static str,
    offer: Offer,
) -> Result<MaybeTls, ImapError> {
    let pin = pin.map(parse_fingerprint).transpose()?;
    // ring avoids the aws-lc C/cmake build; the classical suites are fine for mail servers.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let inner = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .build()
        .map_err(|e| ImapError::Protocol(format!("tls setup: {e}")))?;
    let rejected = Arc::new(Mutex::new(None));
    let verifier = TofuVerifier { inner, pin, provider: provider.clone(), rejected: rejected.clone() };
    let name = ServerName::try_from(host.to_string())
        .map_err(|_| ImapError::Invalid(format!("invalid server name {host:?}")))?;
    let untrusted = || {
        let (fingerprint, reason) = rejected.lock().ok().and_then(|mut s| s.take())?;
        Some(ImapError::UntrustedCertificate { service, host: host.to_string(), fingerprint, reason })
    };
    if offer == Offer::Old {
        let s = tokio::time::timeout(timeout, old_handshake(tcp, host))
            .await
            .map_err(|_| ImapError::Timeout(format!("TLS handshake with {host}")))?
            .map_err(|e| ImapError::Connect(format!("TLS handshake with {host}: {e}")))?;
        // Nothing was sent yet: the same check as in the other handshake.
        let der = |c: &openssl::x509::X509Ref| c.to_der().map(CertificateDer::from);
        let chain: Vec<_> = s.ssl().peer_cert_chain().into_iter().flatten().filter_map(|c| der(c).ok()).collect();
        let Some((leaf, others)) = chain.split_first() else {
            return Err(ImapError::Connect(format!("TLS handshake with {host}: no certificate")));
        };
        verifier.verify_server_cert(leaf, others, &name, &[], UnixTime::now()).map_err(|e| {
            untrusted().unwrap_or_else(|| ImapError::Connect(format!("TLS handshake with {host}: {e}")))
        })?;
        return Ok(MaybeTls::Old(Box::new(s)));
    }
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| ImapError::Protocol(format!("tls setup: {e}")))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(config));
    let res = tokio::time::timeout(timeout, connector.connect(name, tcp))
        .await
        .map_err(|_| ImapError::Timeout(format!("TLS handshake with {host}")))?;
    match res {
        Ok(s) => Ok(MaybeTls::Tls(Box::new(s))),
        Err(e) => Err(untrusted().unwrap_or_else(|| ImapError::Handshake(format!("TLS handshake with {host}: {e}")))),
    }
}

/// The best cipher that the server knows comes first.
const OLD_CIPHERS: &str =
    "ECDHE+AESGCM:ECDHE+CHACHA20:DHE+AESGCM:ECDHE+AES:DHE+AES:RSA+AESGCM:RSA+AES:!aNULL:!eNULL:!PSK:!SRP:@SECLEVEL=0";

/// A handshake through OpenSSL. The caller checks the certificate.
async fn old_handshake(tcp: TcpStream, host: &str) -> Result<SslStream<TcpStream>, Box<dyn std::error::Error + Send + Sync>> {
    let mut b = SslConnector::builder(SslMethod::tls_client())?;
    b.set_min_proto_version(Some(SslVersion::TLS1))?;
    // Some stumble over the mere offer of 1.3.
    b.set_max_proto_version(Some(SslVersion::TLS1_2))?;
    b.set_cipher_list(OLD_CIPHERS)?;
    // Servers this old may not know RFC 5746; without renegotiation there is
    // nothing it would protect (SSL_OP_LEGACY_SERVER_CONNECT, not in the crate).
    b.set_options(SslOptions::from_bits_retain(0x4) | SslOptions::NO_RENEGOTIATION);
    b.set_verify(SslVerifyMode::NONE);
    let ssl = b.build().configure()?.verify_hostname(false).into_ssl(host)?;
    let mut s = SslStream::new(ssl, tcp)?;
    Pin::new(&mut s).connect().await?;
    // Level 0 is needed for TLS before 1.2, but would take keys that can be
    // broken in an afternoon.
    if s.ssl().peer_tmp_key().is_ok_and(|k| k.dh().is_ok() && k.bits() < 1024) {
        return Err("the server's key is too short".into());
    }
    tracing::info!(%host, version = s.ssl().version_str(), cipher = s.ssl().current_cipher().map(|c| c.name()), "server only knows old TLS");
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints() {
        let fp = cert_fingerprint(b"hello");
        assert_eq!(fp.len(), 64);
        let colon: String = fp
            .as_bytes()
            .chunks(2)
            .map(|c| std::str::from_utf8(c).unwrap().to_ascii_uppercase())
            .collect::<Vec<_>>()
            .join(":");
        assert_eq!(parse_fingerprint(&colon).unwrap(), parse_fingerprint(&fp).unwrap());
        assert!(parse_fingerprint("abcd").is_err());
        assert!(is_loopback("127.0.0.1") && is_loopback("localhost") && !is_loopback("example.com"));
    }

    /// A server with a certificate of its own that knows only `ciphers`.
    /// Answers one handshake after the other; returns port and fingerprint.
    async fn server(version: SslVersion, ciphers: &str) -> (u16, String) {
        use openssl::ssl::{Ssl, SslContext};
        use openssl::x509::{X509NameBuilder, X509};
        use openssl::{asn1::Asn1Time, bn::BigNum, hash::MessageDigest, pkey::PKey, rsa::Rsa};
        let key = PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap();
        let mut name = X509NameBuilder::new().unwrap();
        name.append_entry_by_text("CN", "localhost").unwrap();
        let name = name.build();
        let mut c = X509::builder().unwrap();
        c.set_version(2).unwrap();
        c.set_serial_number(&BigNum::from_u32(1).unwrap().to_asn1_integer().unwrap()).unwrap();
        c.set_subject_name(&name).unwrap();
        c.set_issuer_name(&name).unwrap();
        c.set_pubkey(&key).unwrap();
        c.set_not_before(&Asn1Time::days_from_now(0).unwrap()).unwrap();
        c.set_not_after(&Asn1Time::days_from_now(2).unwrap()).unwrap();
        c.sign(&key, MessageDigest::sha256()).unwrap();
        let cert = c.build();
        let fingerprint = cert_fingerprint(&cert.to_der().unwrap());
        let mut b = SslContext::builder(SslMethod::tls_server()).unwrap();
        b.set_min_proto_version(Some(version)).unwrap();
        b.set_max_proto_version(Some(version)).unwrap();
        b.set_cipher_list(ciphers).unwrap();
        b.set_private_key(&key).unwrap();
        b.set_certificate(&cert).unwrap();
        let cx = b.build();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = l.accept().await {
                let mut s = SslStream::new(Ssl::new(&cx).unwrap(), tcp).unwrap();
                if Pin::new(&mut s).accept().await.is_ok() {
                    let _ = tokio::io::AsyncWriteExt::write_all(&mut s, b"* OK").await;
                }
            }
        });
        (port, fingerprint)
    }

    async fn open(port: u16, pin: Option<&str>) -> Result<MaybeTls, ImapError> {
        let t = Duration::from_secs(10);
        or_old_tls(|offer| async move { tls_wrap(connect_tcp("localhost", port, t).await?, "localhost", pin, t, "imap", offer).await }).await
    }

    #[tokio::test]
    async fn servers_that_only_know_old_tls() {
        // Without forward secrecy; with CBC; old versions.
        for (version, ciphers) in [
            (SslVersion::TLS1_2, "AES256-GCM-SHA384"),
            (SslVersion::TLS1_2, "AES128-SHA256"),
            (SslVersion::TLS1_2, "ECDHE-RSA-AES256-SHA384"),
            (SslVersion::TLS1_1, "AES128-SHA:@SECLEVEL=0"),
            (SslVersion::TLS1, "ECDHE-RSA-AES128-SHA:@SECLEVEL=0"),
        ] {
            let (port, fp) = server(version, ciphers).await;
            let mut s = open(port, Some(&fp)).await.unwrap();
            assert!(matches!(s, MaybeTls::Old(_)), "{ciphers}");
            let mut hello = [0; 4];
            tokio::io::AsyncReadExt::read_exact(&mut s, &mut hello).await.unwrap();
            assert_eq!(&hello, b"* OK");
            // An unknown certificate is not trusted here either.
            match open(port, None).await {
                Err(ImapError::UntrustedCertificate { fingerprint, .. }) => assert_eq!(fingerprint, fp),
                other => panic!("{other:?}"),
            }
        }
        let (port, fp) = server(SslVersion::TLS1_2, "ECDHE-RSA-AES128-GCM-SHA256").await;
        assert!(matches!(open(port, Some(&fp)).await, Ok(MaybeTls::Tls(_))));
    }
}
