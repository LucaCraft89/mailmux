//! Read receipts (RFC 8098): who asks for one, and what one says.

use mail_parser::{MessageParser, MimeHeaders};

use crate::{raw_header, raw_headers, ParsedMessage};

/// A receipt for a message of the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadReceipt {
    /// Message-ID of the message it is about, without angle brackets.
    pub message_id: String,
    /// The address that read it, when it says so.
    pub reader: Option<String>,
}

/// The address that wants to know when `raw` is read. None for mail of
/// machines, and when it names several: only spam does.
pub fn receipt_to(p: &ParsedMessage, raw: &[u8]) -> Option<String> {
    let msg = MessageParser::default().parse_headers(raw)?;
    let to = raw_headers(&msg, "Disposition-Notification-To");
    let [to] = to.as_slice() else { return None };
    let to = address(to)?;
    (!crate::is_automatic(p, raw)).then_some(to)
}

/// `a@b.example` or `Name <a@b.example>`, and nothing next to it.
pub(crate) fn address(s: &str) -> Option<String> {
    let s = s.trim();
    let a = match s.strip_suffix('>') {
        Some(t) => t.rsplit_once('<')?.1.trim(),
        None => s,
    };
    let (local, domain) = a.rsplit_once('@')?;
    let odd = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';' | '"' | ':' | '(' | ')' | '@');
    (!local.is_empty() && domain.contains('.') && !local.contains(odd) && !domain.contains(odd)).then(|| a.to_lowercase())
}

/// What `raw` reports as read. None for other mail, and for receipts that
/// say it was deleted unread or that the reader won't tell.
pub fn read_receipt(raw: &[u8]) -> Option<ReadReceipt> {
    let msg = MessageParser::default().parse(raw)?;
    if !raw_header(&msg, "Content-Type")?.to_ascii_lowercase().starts_with("multipart/report") {
        return None;
    }
    let report = msg.parts.iter().find(|p| {
        p.content_type().is_some_and(|c| {
            c.ctype().eq_ignore_ascii_case("message") && c.subtype().is_some_and(|s| s.eq_ignore_ascii_case("disposition-notification"))
        })
    })?;
    let text = String::from_utf8_lossy(report.contents()).replace("\r\n", "\n").replace("\n ", " ").replace("\n\t", " ");
    let field = |name: &str| {
        text.lines().filter_map(|l| l.split_once(':')).find(|(n, _)| n.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string())
    };
    let kind = field("Disposition")?.to_ascii_lowercase();
    if kind.rsplit(';').next()?.split('/').next()?.trim() != "displayed" {
        return None;
    }
    let message_id = field("Original-Message-ID")?.trim_matches(['<', '>', ' ']).to_string();
    // "rfc822; anna@x.example"
    let reader = field("Final-Recipient").and_then(|v| address(v.rsplit(';').next()?));
    (!message_id.is_empty()).then_some(ReadReceipt { message_id, reader })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_wants_a_receipt() {
        let to = |head: &str| {
            let raw = format!("From: anna@y.example\r\nTo: me@x.example\r\n{head}Subject: Hi\r\n\r\nHello");
            receipt_to(&crate::parse(raw.as_bytes()), raw.as_bytes())
        };
        assert_eq!(to("Disposition-Notification-To: Anna <Anna@y.example>\r\n").as_deref(), Some("anna@y.example"));
        assert_eq!(to("disposition-notification-to: anna@y.example\r\n").as_deref(), Some("anna@y.example"));
        for not in [
            "",
            "Disposition-Notification-To: a@y.example, b@y.example\r\n",
            "Disposition-Notification-To: a@y.example\r\nDisposition-Notification-To: b@y.example\r\n",
            "Disposition-Notification-To: a@y.example, B <b@y.example>\r\nAuto-Submitted: auto-generated\r\n",
            "Disposition-Notification-To: nobody\r\n",
            "Disposition-Notification-To: a@y.example\r\nAuto-Submitted: auto-replied\r\n",
        ] {
            assert_eq!(to(not), None, "{not}");
        }
    }

    fn report(disposition: &str) -> Vec<u8> {
        format!(
            "From: anna@y.example\r\nTo: me@x.example\r\nSubject: Read: Hi\r\n\
             Content-Type: multipart/report; report-type=disposition-notification; boundary=b\r\n\r\n\
             --b\r\nContent-Type: text/plain\r\n\r\nRead.\r\n\
             --b\r\nContent-Type: message/disposition-notification\r\n\r\n\
             Reporting-UA: y.example; Mail\r\nFinal-Recipient: rfc822;Anna@y.example\r\n\
             Original-Message-ID:\r\n <1@x.example>\r\nDisposition: {disposition}\r\n\r\n--b--\r\n"
        )
        .into_bytes()
    }

    #[test]
    fn reads_a_receipt() {
        let got = read_receipt(&report("manual-action/MDN-sent-manually; displayed")).unwrap();
        assert!(crate::parse(&report("x; displayed")).attachments.is_empty(), "no paperclip");
        assert_eq!(got, ReadReceipt { message_id: "1@x.example".into(), reader: Some("anna@y.example".into()) });
        assert!(read_receipt(&report("automatic-action/MDN-sent-automatically; displayed/error")).is_some());
        assert!(read_receipt(&report("manual-action/MDN-sent-manually; deleted")).is_none());
        assert!(read_receipt(b"From: a@y.example\r\nSubject: x\r\n\r\nOriginal-Message-ID: <1@x>\r\nDisposition: a; displayed").is_none());
    }
}
