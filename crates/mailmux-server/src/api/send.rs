//! Sending: build the MIME message server-side and submit it through the
//! account that owns the identity, so the provider keeps its Sent copy.

use axum::extract::State;
use axum::Json;
use mail_builder::headers::address::Address;
use mail_builder::MessageBuilder;
use mailmux_core::{AccountId, Envelope, MessageId};
use mailmux_store::{accounts, messages};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

#[derive(Deserialize)]
pub struct SendRequest {
    pub(crate) account_id: Uuid,
    #[serde(default)]
    pub(crate) to: Vec<String>,
    #[serde(default)]
    pub(crate) cc: Vec<String>,
    #[serde(default)]
    pub(crate) bcc: Vec<String>,
    #[serde(default)]
    pub(crate) subject: String,
    #[serde(default)]
    pub(crate) text: String,
    pub(crate) html: Option<String>,
    pub(crate) in_reply_to_message: Option<Uuid>,
}

fn valid_addr(a: &str) -> bool {
    let a = a.trim();
    let Some((local, domain)) = a.rsplit_once('@') else { return false };
    !local.is_empty() && domain.contains('.') && !a.contains(['\r', '\n', '<', '>', ',', ' ', '"'])
}

/// `a@b.c` or `Name <a@b.c>` (name optionally quoted) as `(name, address)`.
pub(crate) fn parse_recipient(s: &str) -> Option<(Option<String>, String)> {
    let s = s.trim();
    let (name, addr) = match s.strip_suffix('>').and_then(|t| t.rsplit_once('<')) {
        Some((name, addr)) => {
            let name = name.trim().trim_matches('"').trim();
            (name, addr.trim())
        }
        None => ("", s),
    };
    if !valid_addr(addr) || name.contains(['\r', '\n', '<', '>', '"']) {
        return None;
    }
    Some(((!name.is_empty()).then(|| name.to_string()), addr.to_string()))
}

fn header_list(list: &[String]) -> Vec<Address<'static>> {
    list.iter()
        .filter_map(|a| parse_recipient(a))
        .map(|(name, addr)| Address::new_address(name, addr))
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_message(
    from_name: &str,
    from_addr: &str,
    req_to: &[String],
    req_cc: &[String],
    subject: &str,
    text: &str,
    html: Option<&str>,
    reply: Option<(String, Vec<String>)>,
) -> Vec<u8> {
    let domain = from_addr.rsplit_once('@').map(|(_, d)| d).unwrap_or("mailmux.local");
    let mid = format!("{}@{}", Uuid::now_v7().simple(), domain);
    let to = header_list(req_to);
    let cc = header_list(req_cc);
    let from = if from_name.is_empty() {
        Address::new_address(None::<String>, from_addr.to_string())
    } else {
        Address::new_address(Some(from_name.to_string()), from_addr.to_string())
    };
    let mut b = MessageBuilder::new()
        .from(from)
        .to(Address::new_list(to))
        .subject(subject)
        .message_id(mid)
        .header("User-Agent", mail_builder::headers::raw::Raw::new("Mailmux"))
        .text_body(text);
    if !cc.is_empty() {
        b = b.cc(Address::new_list(cc));
    }
    if let Some(h) = html {
        b = b.html_body(h);
    }
    if let Some((parent, mut refs)) = reply {
        refs.push(parent.clone());
        b = b.in_reply_to(parent).references(refs);
    }
    // Bcc is deliberately not written into the headers; it only goes in the envelope.
    b.write_to_vec().unwrap_or_default()
}

pub async fn send(State(st): State<AppState>, user: AuthUser, Json(req): Json<SendRequest>) -> ApiResult<Json<serde_json::Value>> {
    send_mail(&st, user.id, &req).await?;
    Ok(Json(json!({ "ok": true })))
}

/// Validate, build and send a message through the account's provider.
pub(crate) async fn send_mail(st: &AppState, user_id: mailmux_core::UserId, req: &SendRequest) -> ApiResult<()> {
    let all: Vec<&String> = req.to.iter().chain(&req.cc).chain(&req.bcc).collect();
    if all.is_empty() {
        return Err(ApiError::BadRequest("no recipients".into()));
    }
    if let Some(bad) = all.iter().find(|a| parse_recipient(a).is_none()) {
        return Err(ApiError::BadRequest(format!("invalid address: {bad}")));
    }
    // The envelope carries bare addresses; names only go in the headers.
    let mut rcpts: Vec<String> = Vec::new();
    for (_, addr) in all.iter().filter_map(|a| parse_recipient(a)) {
        if !rcpts.iter().any(|r| r.eq_ignore_ascii_case(&addr)) {
            rcpts.push(addr);
        }
    }
    if rcpts.len() > 500 {
        return Err(ApiError::BadRequest("too many recipients".into()));
    }

    let mut tx = st.store.user_tx(user_id).await?;
    let acc = accounts::get_account(&mut tx, AccountId(req.account_id)).await?;
    let reply = match req.in_reply_to_message {
        Some(id) => {
            let m = messages::get_message(&mut tx, MessageId(id)).await?;
            let refs: Vec<String> = sqlx::query_scalar("SELECT references_hdr FROM messages WHERE id = $1")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
            m.message_id_hdr.map(|p| (p, refs))
        }
        None => None,
    };
    tx.commit().await?;

    let raw = build_message(&acc.display_name, &acc.email, &req.to, &req.cc, &req.subject, &req.text, req.html.as_deref(), reply);
    let provider = crate::sync::provider_for(st, &acc).await?;
    provider
        .send(&Envelope { from: acc.email.clone(), to: rcpts.clone() }, &raw)
        .await
        .map_err(|e| ApiError::Upstream(e.to_string()))?;
    st.store
        .audit(Some(user_id), "user", "mail.sent", json!({ "account": acc.id, "recipients": rcpts.len() }), None)
        .await?;
    st.sync.sync_now(acc.id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_reply_with_threading_headers_and_no_bcc() {
        let raw = build_message(
            "Luca",
            "luca@example.com",
            &["mario@vendor.it".into()],
            &[],
            "Re: Fattura",
            "Grazie",
            None,
            Some(("a1@vendor.it".into(), vec!["a0@vendor.it".into()])),
        );
        let p = mailmux_mime::parse(&raw);
        assert_eq!(p.in_reply_to, vec!["a1@vendor.it"]);
        assert_eq!(p.references, vec!["a0@vendor.it", "a1@vendor.it"]);
        assert_eq!(p.subject.as_deref(), Some("Re: Fattura"));
        assert!(p.message_id.unwrap().ends_with("@example.com"));
        assert!(!String::from_utf8_lossy(&raw).to_lowercase().contains("bcc"));
    }

    #[test]
    fn address_validation() {
        assert!(valid_addr("a@b.it"));
        assert!(!valid_addr("a@b"));
        assert!(!valid_addr("x\r\nBcc: evil@x.com"));
        assert!(!valid_addr("a b@c.it"));
    }

    #[test]
    fn named_recipients() {
        assert_eq!(parse_recipient(" a@b.it "), Some((None, "a@b.it".into())));
        assert_eq!(parse_recipient("Maria Bianchi <maria@b.it>"), Some((Some("Maria Bianchi".into()), "maria@b.it".into())));
        assert_eq!(parse_recipient("\"Rossi, Mario\" <m@b.it>"), Some((Some("Rossi, Mario".into()), "m@b.it".into())));
        assert_eq!(parse_recipient("<m@b.it>"), Some((None, "m@b.it".into())));
        assert_eq!(parse_recipient("Evil\r\nBcc: x <m@b.it>"), None);
        assert_eq!(parse_recipient("Name <m@b>"), None);

        let raw = build_message("", "me@example.com", &["Rossi, Mario <m@b.it>".into()], &[], "s", "t", None, None);
        let p = mailmux_mime::parse(&raw);
        assert_eq!(p.to[0].address, "m@b.it");
        assert_eq!(p.to[0].name.as_deref(), Some("Rossi, Mario"));
    }
}
