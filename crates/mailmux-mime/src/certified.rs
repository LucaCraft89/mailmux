//! Italian certified mail (PEC, RFC 6109). A provider wraps the sender's
//! message in one of its own, signs that, and sends receipts on the way.
//! Anybody can write these headers: only the signature proves anything.

use mail_parser::{Message, PartType};
use serde::{Deserialize, Serialize};

use crate::raw_header;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CertifiedKind {
    /// A message sent from a certified mailbox.
    Message,
    /// Ordinary mail that arrived in a certified mailbox, or a damaged one.
    Ordinary,
    /// Receipts, for the sender: the provider took the message.
    Accepted,
    NotAccepted,
    /// It is in the recipient's mailbox.
    Delivered,
    NotDelivered,
    /// Not delivered for twelve hours, still trying.
    Late,
    /// From provider to provider.
    TakenOver,
    Virus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Certified {
    pub kind: CertifiedKind,
    /// The part with the message itself (`postacert.eml`). After
    /// [`parse`](crate::parse) the text of a `Message` is the one in there.
    pub part: Option<u32>,
    /// What the provider wrote around it.
    pub note: String,
}

pub(crate) fn certified(msg: &Message<'_>, text: &str) -> Option<Certified> {
    let word = |name| raw_header(msg, name).map(|v| v.trim().to_ascii_lowercase());
    use CertifiedKind::*;
    let kind = match (word("X-Trasporto").as_deref(), word("X-Ricevuta").as_deref()) {
        (Some("posta-certificata"), _) => Message,
        (Some("errore"), _) => Ordinary,
        (_, Some("accettazione")) => Accepted,
        (_, Some("non-accettazione")) => NotAccepted,
        (_, Some("avvenuta-consegna")) => Delivered,
        (_, Some("errore-consegna")) => NotDelivered,
        (_, Some("preavviso-errore-consegna")) => Late,
        (_, Some("presa-in-carico")) => TakenOver,
        (_, Some("rilevazione-virus")) => Virus,
        _ => return None,
    };
    let part = crate::attachments(msg).into_iter().find(|a| a.is_mail()).map(|a| a.part_index);
    let note: String = text.chars().take(4000).collect();
    Some(Certified { kind, part, note: if kind == Message { note } else { String::new() } })
}

/// The message in the envelope.
pub(crate) fn inner(msg: &Message<'_>, part: u32) -> Option<Vec<u8>> {
    match &msg.parts.get(part as usize)?.body {
        PartType::Message(m) => Some(m.raw_message().to_vec()),
        PartType::Text(t) | PartType::Html(t) => Some(t.as_bytes().to_vec()),
        PartType::Binary(b) | PartType::InlineBinary(b) => Some(b.to_vec()),
        PartType::Multipart(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn envelope(headers: &str, label: &str) -> String {
        format!(
            "{headers}X-Riferimento-Message-ID: <orig@studio.example>\r\nMessage-ID: <opec1@pec.example>\r\nFrom: \"Per conto di: anna@studio.example\" <posta-certificata@pec.example>\r\nTo: luca@pec.example\r\nSubject: POSTA CERTIFICATA: Contratto\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=o\r\n\r\n--o\r\nContent-Type: text/plain\r\n\r\nMessaggio di posta certificata\r\n--o\r\nContent-Type: application/xml; name=daticert.xml\r\n\r\n<postacert/>\r\n--o\r\nContent-Type: {label}; name=\"postacert.eml\"\r\nContent-Disposition: attachment; filename=\"postacert.eml\"\r\n\r\nFrom: anna@studio.example\r\nSubject: Contratto\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=i\r\n\r\n--i\r\nContent-Type: text/html\r\n\r\n<p>Ecco il contratto</p>\r\n--i\r\nContent-Type: application/pdf; name=c.pdf\r\n\r\nx\r\n--i--\r\n--o--\r\n"
        )
    }

    #[test]
    fn the_text_is_the_one_in_the_envelope() {
        for label in ["message/rfc822", "application/octet-stream"] {
            let p = parse(envelope("X-Trasporto: posta-certificata\r\n", label).as_bytes());
            let c = p.certified.expect("recognised");
            assert_eq!((c.kind, c.note.as_str()), (CertifiedKind::Message, "Messaggio di posta certificata"));
            assert_eq!((p.text_body.trim(), p.snippet.as_str()), ("Ecco il contratto", "Ecco il contratto"));
            assert!(p.html_body.unwrap().contains("<p>Ecco"));
            // The files stay those of the envelope.
            let names: Vec<_> = p.attachments.iter().filter_map(|a| a.filename.as_deref()).collect();
            assert_eq!(names, ["daticert.xml", "postacert.eml"]);
            assert_eq!((p.references, p.normalized_subject.as_str()), (vec!["orig@studio.example".to_string()], ""));
        }
    }

    /// The provider's name in front of the sender's looks like a forgery,
    /// which it is unless the signature says otherwise.
    #[test]
    fn trust_needs_the_signature() {
        let p = parse(envelope("Reply-To: anna@studio.example\r\nX-Trasporto: posta-certificata\r\n", "message/rfc822").as_bytes());
        let level = |certified| crate::assess_trust(&p, &crate::TrustContext { certified, earlier_received: 1, ..Default::default() }).level;
        assert_eq!((level(false), level(true)), (crate::TrustLevel::Suspicious, crate::TrustLevel::Normal));
    }

    #[test]
    fn receipts() {
        let p = parse(envelope("X-Ricevuta: avvenuta-consegna\r\n", "message/rfc822").as_bytes());
        assert_eq!(p.certified.unwrap().kind, CertifiedKind::Delivered);
        assert_eq!(p.text_body, "Messaggio di posta certificata");
        assert_eq!(p.references, ["orig@studio.example"]);
        let p = parse(envelope("X-Trasporto: altro\r\n", "message/rfc822").as_bytes());
        assert_eq!((p.certified, p.references.len()), (None, 0));
    }
}
