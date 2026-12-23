//! Mailmux's own check of who sent a message, for the trust score and brand
//! logos.
//!
//! The receiving server's verdict is in the topmost Authentication-Results
//! header, but only when that server writes one: many IMAP and POP3 servers
//! do not, and then the topmost header is whatever the sender put there. So
//! the header is believed only where we know who wrote it, and otherwise
//! Mailmux verifies the DKIM signatures itself when the message arrives (keys
//! are rotated, so a check months later would fail for no fault of the mail).
//! A signature counts when its domain shares the From address's
//! organisational domain, as DMARC's relaxed alignment asks.

use std::time::Duration;

use mail_auth::{AuthenticatedMessage, DkimOutput, DkimResult, DnsCache, MessageAuthenticator, NoCache, Parameters};
use mailmux_core::ProviderKind;

/// Longest a check may take (DNS lookups for the keys).
const TIMEOUT: Duration = Duration::from_secs(5);

/// Verifies DKIM signatures; does nothing when no resolver could be set up.
#[derive(Clone)]
pub struct DkimChecker(Option<MessageAuthenticator>);

impl DkimChecker {
    /// Uses the system's DNS configuration.
    pub fn system() -> Self {
        match MessageAuthenticator::new_system_conf() {
            Ok(a) => Self(Some(a)),
            Err(e) => {
                tracing::warn!(error = %e, "no DNS resolver for DKIM checks; trust badges rely on the provider's verdict");
                Self(None)
            }
        }
    }

    /// The domain of a valid DKIM signature aligned with the From address
    /// (`from`, an address or a bare domain), if there is one.
    pub async fn aligned_pass(&self, raw: &[u8], from: &str) -> Option<String> {
        self.aligned_pass_with::<NoCache>(raw, from, None).await
    }

    async fn aligned_pass_with<C: DnsCache>(&self, raw: &[u8], from: &str, cache: Option<&C>) -> Option<String> {
        let auth = self.0.as_ref()?;
        let from_domain = from.rsplit('@').next()?.trim().to_ascii_lowercase();
        if from_domain.is_empty() {
            return None;
        }
        let msg = AuthenticatedMessage::parse(raw)?;
        if msg.dkim_signatures().is_empty() {
            return None;
        }
        // A second From above the signed one would show another name on a
        // signature that still verifies. (Signatures with `l=`, which let
        // text be appended, are already refused by `parse`.)
        if msg.headers().iter().filter(|(n, _)| n.trim_ascii().eq_ignore_ascii_case(b"from")).count() != 1 {
            return None;
        }
        let out = match cache {
            Some(c) => tokio::time::timeout(TIMEOUT, auth.verify_dkim(Parameters::new(&msg).with_cache(c))).await,
            None => tokio::time::timeout(TIMEOUT, auth.verify_dkim(&msg)).await,
        };
        let out = match out {
            Ok(o) => o,
            Err(_) => {
                tracing::debug!(domain = %from_domain, "DKIM check timed out");
                return None;
            }
        };
        aligned(&out, &from_domain)
    }
}

fn org(domain: &str) -> String {
    let d = domain.trim_end_matches('.').to_ascii_lowercase();
    psl::domain_str(&d).unwrap_or(&d).to_string()
}

fn aligned(out: &[DkimOutput<'_>], from_domain: &str) -> Option<String> {
    let want = org(from_domain);
    out.iter().find_map(|o| {
        let sig = o.signature()?;
        (matches!(o.result(), DkimResult::Pass) && org(&sig.d) == want).then(|| sig.d.to_ascii_lowercase())
    })
}

/// Domains whose mail servers stamp Authentication-Results under another
/// organisation's name (`authserv-id`).
const KNOWN_STAMPS: &[(&str, &str)] = &[("gmail.com", "google.com"), ("googlemail.com", "google.com")];

/// May the topmost Authentication-Results header's passes be believed for
/// mail of this account? Gmail and Microsoft 365 always put their own on
/// top. Over IMAP or POP3 we only know the header is the server's own when
/// it is stamped with the account's own organisation (`mail.pnlug.it` for an
/// address at pnlug.it), or the known stamp of a big provider.
pub fn auth_results_trusted(kind: ProviderKind, account_email: &str, authserv_id: Option<&str>) -> bool {
    match kind {
        ProviderKind::Gmail | ProviderKind::Graph => true,
        _ => {
            let Some(id) = authserv_id else { return false };
            let Some(acc_domain) = account_email.rsplit_once('@').map(|(_, d)| d.to_ascii_lowercase()) else {
                return false;
            };
            let id_org = org(id);
            let acc_org = org(&acc_domain);
            id_org == acc_org || KNOWN_STAMPS.iter().any(|(d, stamp)| org(d) == acc_org && *stamp == id_org)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mail_auth::crypto::Ed25519Key;
    use mail_auth::dkim::{DkimSigner, DomainKey};
    use mail_auth::dns::TxtRecordParser;
    use mail_auth::headers::HeaderWriter;
    use mail_auth::{Mx, Negative, RecordSet, ResolverCache, TxtRecord};
    use std::borrow::Borrow;
    use std::collections::HashMap;
    use std::hash::Hash;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use std::sync::Mutex;
    use std::time::Instant;

    struct Map<K, V>(Mutex<HashMap<K, V>>);
    impl<K: Hash + Eq, V: Clone> ResolverCache<K, V> for Map<K, V> {
        fn get<Q>(&self, name: &Q) -> Option<V>
        where
            K: Borrow<Q>,
            Q: Hash + Eq + ?Sized,
        {
            self.0.lock().unwrap().get(name).cloned()
        }
        fn remove<Q>(&self, name: &Q) -> Option<V>
        where
            K: Borrow<Q>,
            Q: Hash + Eq + ?Sized,
        {
            self.0.lock().unwrap().remove(name)
        }
        fn insert(&self, key: K, value: V, _: Instant) {
            self.0.lock().unwrap().insert(key, value);
        }
    }
    fn map<K, V>() -> Map<K, V> {
        Map(Mutex::new(HashMap::new()))
    }

    type Answer<T> = Result<RecordSet<T>, Negative>;
    /// DNS answers known in advance: no lookups leave the test.
    struct Fixed {
        txt: Map<Box<str>, TxtRecord>,
        mx: Map<Box<str>, Answer<Mx>>,
        v4: Map<Box<str>, Answer<Ipv4Addr>>,
        v6: Map<Box<str>, Answer<Ipv6Addr>>,
        ptr: Map<IpAddr, Answer<Box<str>>>,
    }
    impl DnsCache for Fixed {
        type Txt = Map<Box<str>, TxtRecord>;
        type Mx = Map<Box<str>, Answer<Mx>>;
        type Ipv4 = Map<Box<str>, Answer<Ipv4Addr>>;
        type Ipv6 = Map<Box<str>, Answer<Ipv6Addr>>;
        type Ptr = Map<IpAddr, Answer<Box<str>>>;
        fn txt(&self) -> Option<&Self::Txt> {
            Some(&self.txt)
        }
        fn mx(&self) -> Option<&Self::Mx> {
            Some(&self.mx)
        }
        fn ipv4(&self) -> Option<&Self::Ipv4> {
            Some(&self.v4)
        }
        fn ipv6(&self) -> Option<&Self::Ipv6> {
            Some(&self.v6)
        }
        fn ptr(&self) -> Option<&Self::Ptr> {
            Some(&self.ptr)
        }
    }

    fn signed(domain: &str, message: &str) -> (Vec<u8>, Fixed) {
        let pkcs8 = Ed25519Key::generate_pkcs8().unwrap();
        let key = Ed25519Key::from_pkcs8_der(&pkcs8).unwrap();
        let public = base64_public(&key);
        let sig = DkimSigner::from_key(key)
            .domain(domain)
            .selector("mm")
            .headers(["From", "To", "Subject"])
            .sign(message.as_bytes())
            .unwrap();
        let raw = format!("{}{}", sig.to_header(), message).into_bytes();
        let record = DomainKey::parse(format!("v=DKIM1; k=ed25519; p={public}").as_bytes()).unwrap();
        let fixed = Fixed { txt: map(), mx: map(), v4: map(), v6: map(), ptr: map() };
        fixed.txt.insert(format!("mm._domainkey.{domain}.").into(), TxtRecord::from(record), Instant::now());
        (raw, fixed)
    }

    fn base64_public(key: &Ed25519Key) -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(key.public_key())
    }

    const MSG: &str = "From: Anna <anna@news.shop.example>\r\nTo: me@example.org\r\nSubject: Order\r\n\r\nYour order shipped.\r\n";

    #[tokio::test]
    async fn an_aligned_signature_passes() {
        let checker = DkimChecker::system();
        // Signed by the parent domain: relaxed alignment.
        let (raw, dns) = signed("shop.example", MSG);
        assert_eq!(
            checker.aligned_pass_with(&raw, "anna@news.shop.example", Some(&dns)).await.as_deref(),
            Some("shop.example")
        );
        // Valid, but for another organisation (a newsletter platform).
        let (raw, dns) = signed("mailer.example", MSG);
        assert_eq!(checker.aligned_pass_with(&raw, "anna@news.shop.example", Some(&dns)).await, None);
    }

    #[tokio::test]
    async fn a_changed_message_fails() {
        let checker = DkimChecker::system();
        let (raw, dns) = signed("shop.example", MSG);
        let tampered = String::from_utf8(raw).unwrap().replace("shipped", "is held: pay the customs fee");
        assert_eq!(checker.aligned_pass_with(tampered.as_bytes(), "anna@news.shop.example", Some(&dns)).await, None);
        assert_eq!(checker.aligned_pass_with(MSG.as_bytes(), "anna@news.shop.example", Some(&dns)).await, None);
    }

    #[tokio::test]
    async fn a_second_from_is_refused() {
        let checker = DkimChecker::system();
        let (raw, dns) = signed("shop.example", MSG);
        let two = [b"From: Your bank <anna@news.shop.example>\r\n".as_slice(), &raw].concat();
        assert_eq!(checker.aligned_pass_with(&two, "anna@news.shop.example", Some(&dns)).await, None);
    }

    #[test]
    fn whose_headers_are_believed() {
        use ProviderKind::*;
        assert!(auth_results_trusted(Gmail, "a@gmail.com", None));
        assert!(auth_results_trusted(Graph, "a@outlook.com", None));
        assert!(auth_results_trusted(Imap, "luca@pnlug.it", Some("mail.pnlug.it")));
        assert!(auth_results_trusted(Imap, "x@gmail.com", Some("mx.google.com")));
        assert!(!auth_results_trusted(Imap, "luca@pnlug.it", Some("mx.google.com")));
        assert!(!auth_results_trusted(Pop3, "luca@pnlug.it", None));
        assert!(!auth_results_trusted(Imap, "s1@studenti.polito.it", Some("mx.evil.example")));
        assert!(auth_results_trusted(Imap, "s1@studenti.polito.it", Some("smtp.polito.it")));
    }
}
