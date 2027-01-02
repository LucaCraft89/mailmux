//! SOAP requests and their answers.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use bytes::Bytes;
use reqwest::StatusCode;
use roxmltree::{Document, Node};

use crate::config::EwsConfig;
use crate::error::{self, EwsError};
use crate::http::{Http, Stream};

pub(crate) fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(' '),
            // No other control character can stand in XML.
            c if c < ' ' || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {}
            c => out.push(c),
        }
    }
    out
}

/// The first child with this name, whatever its prefix.
pub(crate) fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.is_element() && c.tag_name().name() == name)
}

pub(crate) fn text<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    child(n, name).and_then(|c| c.text()).map(str::trim)
}

pub(crate) fn id<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    child(n, name).and_then(|c| c.attribute("Id"))
}

pub(crate) fn parse(xml: &str) -> Result<Document<'_>, EwsError> {
    Document::parse(xml).map_err(|e| EwsError::Permanent(format!("the server's answer is not valid XML: {e}")))
}

/// The answers to the parts of a request, in its order, each with its error.
pub(crate) fn answers<'a, 'i>(d: &'a Document<'i>) -> Result<Vec<Result<Node<'a, 'i>, EwsError>>, EwsError> {
    let all = d.descendants().find(|n| n.tag_name().name() == "ResponseMessages");
    let all = all.ok_or_else(|| EwsError::Permanent("the server's answer is not one of Exchange".into()))?;
    Ok(all.children().filter(Node::is_element).map(|n| if n.attribute("ResponseClass") == Some("Error") { Err(refusal(n)) } else { Ok(n) }).collect())
}

fn refusal(n: Node<'_, '_>) -> EwsError {
    let find = |name: &str| n.descendants().find(|c| c.tag_name().name() == name).and_then(|c| c.text()).unwrap_or_default().trim();
    let wait = n.descendants().find(|c| c.attribute("Name") == Some("BackOffMilliseconds")).and_then(|c| c.text()?.trim().parse().ok());
    let said = match find("MessageText") {
        "" => find("faultstring"),
        t => t,
    };
    error::code(find("ResponseCode"), said, wait.map(Duration::from_millis))
}

pub(crate) struct Api {
    http: Http,
    /// Exchange 2010, which knows less.
    old: AtomicBool,
}

impl Api {
    pub fn new(cfg: EwsConfig) -> Result<Self, EwsError> {
        Ok(Api { http: Http::new(cfg)?, old: AtomicBool::new(false) })
    }

    pub fn old(&self) -> bool {
        self.old.load(Ordering::Relaxed)
    }

    fn envelope(&self, body: &str) -> Bytes {
        let version = if self.old() { "Exchange2010_SP1" } else { "Exchange2013_SP1" };
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
             <soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\" \
             xmlns:t=\"http://schemas.microsoft.com/exchange/services/2006/types\" \
             xmlns:m=\"http://schemas.microsoft.com/exchange/services/2006/messages\">\
             <soap:Header><t:RequestServerVersion Version=\"{version}\"/></soap:Header>\
             <soap:Body>{body}</soap:Body></soap:Envelope>"
        )
        .into()
    }

    /// Does one request; `body` writes it, again if the server turns out to
    /// be an old one.
    pub async fn call(&self, body: impl Fn(bool) -> String) -> Result<String, EwsError> {
        loop {
            let old = self.old();
            match self.once(&body(old)).await {
                Err(EwsError::OldServer(e)) if !old => {
                    tracing::debug!(error = %e, "asking as Exchange 2010 would understand");
                    self.old.store(true, Ordering::Relaxed);
                }
                r => return r,
            }
        }
    }

    /// A request that an old server may refuse without being asked otherwise.
    pub async fn once(&self, body: &str) -> Result<String, EwsError> {
        let (status, headers, raw) = self.http.post(self.envelope(body)).await?;
        let xml = String::from_utf8(raw).map_err(|_| EwsError::Permanent("the server's answer is not text".into()))?;
        // Exchange writes control characters in names as they are.
        let xml = match mailmux_core::xml::readable_xml(&xml) {
            std::borrow::Cow::Owned(x) => x,
            std::borrow::Cow::Borrowed(_) => xml,
        };
        match (status, fault(&xml)) {
            (StatusCode::OK, None) => Ok(xml),
            (_, Some(e)) => Err(e),
            (s, None) => Err(error::http(s, &headers)),
        }
    }

    pub async fn stream(&self, body: &str, limit: Duration) -> Result<Stream, EwsError> {
        let s = self.http.stream(self.envelope(body), limit).await?;
        match s.response.status() {
            StatusCode::OK => Ok(s),
            status => Err(error::http(status, s.response.headers())),
        }
    }
}

/// The error a whole request ended with.
fn fault(xml: &str) -> Option<EwsError> {
    // The answers that matter are big, and faults are not.
    if xml.len() > 100_000 {
        return None;
    }
    let d = Document::parse(xml).ok()?;
    let f = d.descendants().find(|n| n.tag_name().name() == "Fault")?;
    Some(refusal(f))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_in_xml() {
        assert_eq!(esc("a<b> & \"c\"\u{1}\n"), "a&lt;b&gt; &amp; &quot;c&quot; ");
    }

    #[test]
    fn faults() {
        let f = |detail: &str| fault(&format!("<s:Envelope xmlns:s=\"s\"><s:Body><s:Fault><faultcode>x</faultcode><faultstring>Too busy.</faultstring><detail>{detail}</detail></s:Fault></s:Body></s:Envelope>")).unwrap();
        let busy = f("<ResponseCode xmlns=\"e\">ErrorServerBusy</ResponseCode><MessageXml xmlns=\"t\"><Value Name=\"BackOffMilliseconds\">1500</Value></MessageXml>");
        assert!(matches!(busy, EwsError::RateLimited(Some(d)) if d == Duration::from_millis(1500)));
        assert!(matches!(f("<ResponseCode>ErrorInvalidServerVersion</ResponseCode>"), EwsError::OldServer(_)));
        assert!(matches!(f("<ResponseCode>ErrorNonExistentMailbox</ResponseCode>"), EwsError::Permanent(m) if m.ends_with("Too busy.")));
        assert!(fault("<html>").is_none() && fault("<a/>").is_none());
    }
}
