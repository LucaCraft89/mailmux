//! JMAP provider for Mailmux (Fastmail, Stalwart, Cyrus and others).
//!
//! [`JmapProvider`] implements [`mailmux_core::MailProvider`] on RFC 8620 and
//! RFC 8621:
//! - signs in with a password (HTTP Basic) or an API token (Bearer), only
//!   over TLS or to this machine;
//! - a message keeps its id when it moves, so that id is the `remote_id`; it
//!   can be in several mailboxes at once;
//! - see [`sync`] for how changes are followed. The event source says when
//!   there are any; without one the account is polled;
//! - sending files the message in Drafts and submits it; the server moves it
//!   to Sent once it took it.

mod api;
pub mod config;
pub mod error;
mod mailboxes;
pub mod sync;

use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use futures::StreamExt;
use mailmux_core::{
    Capabilities, Envelope, FolderChange, MailProvider, MailboxRole, ProviderError, ProviderKind, Quota, RemoteAction, RemoteMailbox, SyncCursor, SyncSink, FOLDER_EXISTS,
    FOLDER_NOT_EMPTY,
};
use serde_json::{json, Value};

pub use config::{JmapAuth, JmapConfig};
pub use error::JmapError;
pub use sync::{ImportState, JmapCursor};

use api::Api;

pub struct JmapProvider {
    api: Api,
    /// The mailboxes as last read.
    boxes: Mutex<Option<Vec<RemoteMailbox>>>,
    /// The list last given to the sink, which gets it when it changes.
    emitted: Mutex<Option<Vec<RemoteMailbox>>>,
    live_interval: Duration,
}

impl JmapProvider {
    /// No network traffic happens until the first call.
    pub fn new(cfg: JmapConfig) -> Result<Self, ProviderError> {
        cfg.session_url()?;
        Ok(JmapProvider { api: Api::new(cfg)?, boxes: Mutex::new(None), emitted: Mutex::new(None), live_interval: mailmux_core::LIVE_INTERVAL })
    }

    /// How often an import looks for new mail (tests).
    pub fn with_live_interval(mut self, every: Duration) -> Self {
        self.live_interval = every;
        self
    }

    async fn role(&self, role: MailboxRole) -> Result<Option<String>, JmapError> {
        let find = |l: &[RemoteMailbox]| l.iter().find(|m| m.role == role).map(|m| m.remote_id.clone());
        if let Some(l) = self.boxes.lock().unwrap().as_deref() {
            if let Some(id) = find(l) {
                return Ok(Some(id));
            }
        }
        Ok(find(&self.fetch_mailboxes().await?))
    }

    /// Changes one message; one that is gone needs no change.
    async fn patch(&self, id: &str, patch: Value) -> Result<(), JmapError> {
        let s = self.api.session().await?;
        let r = self.api.call(vec![("Email/set", json!({ "accountId": s.account, "update": { id: patch } }))]).await?;
        match r[0]["notUpdated"].get(id).filter(|e| !e.is_null()).map(error::method) {
            None | Some(JmapError::NotFound(_)) => Ok(()),
            Some(e) => Err(e),
        }
    }

    async fn destroy(&self, id: &str) -> Result<(), JmapError> {
        let s = self.api.session().await?;
        let r = self.api.call(vec![("Email/set", json!({ "accountId": s.account, "destroy": [id] }))]).await?;
        match r[0]["notDestroyed"].get(id).filter(|e| !e.is_null()).map(error::method) {
            None | Some(JmapError::NotFound(_)) => Ok(()),
            Some(e) => Err(e),
        }
    }

    /// Into one mailbox and out of all others. The spam keywords teach the
    /// server's filter.
    async fn move_to(&self, id: &str, to: &str) -> Result<(), JmapError> {
        let mut patch = json!({ "mailboxIds": { to: true } });
        let spam = self.role(MailboxRole::Spam).await?;
        if spam.as_deref() == Some(to) {
            patch["keywords/$junk"] = true.into();
            patch["keywords/$notjunk"] = Value::Null;
        } else if spam.is_some() {
            let old = self.get(&[id.to_string()]).await?;
            if old.iter().any(|e| spam.as_ref().is_some_and(|s| e.mailbox_ids.contains_key(s))) {
                patch["keywords/$junk"] = Value::Null;
                patch["keywords/$notjunk"] = true.into();
            }
        }
        self.patch(id, patch).await
    }

    async fn apply_inner(&self, action: &RemoteAction) -> Result<(), JmapError> {
        let pointer = |mailbox: &str| format!("mailboxIds/{}", mailbox.replace('~', "~0").replace('/', "~1"));
        match action {
            RemoteAction::SetFlags { remote_id, flags } => {
                let on = |b: bool| if b { json!(true) } else { Value::Null };
                let mut patch = json!({ "keywords/$seen": on(flags.seen), "keywords/$flagged": on(flags.flagged) });
                // Only ever added: nobody takes an answer back.
                if flags.answered {
                    patch["keywords/$answered"] = true.into();
                }
                for k in &flags.keywords {
                    patch[format!("keywords/{}", k.to_lowercase())] = true.into();
                }
                self.patch(remote_id, patch).await
            }
            RemoteAction::Move { remote_id, to_mailbox } => self.move_to(remote_id, to_mailbox).await,
            RemoteAction::AddLabel { remote_id, mailbox } => self.patch(remote_id, json!({ pointer(mailbox): true })).await,
            RemoteAction::RemoveLabel { remote_id, mailbox } => self.patch(remote_id, json!({ pointer(mailbox): null })).await,
            RemoteAction::Delete { remote_id } => {
                let trash = self.role(MailboxRole::Trash).await?;
                let trash = trash.ok_or_else(|| JmapError::Permanent("the account has no Trash".into()))?;
                self.patch(remote_id, json!({ "mailboxIds": { trash: true } })).await
            }
            RemoteAction::Destroy { remote_id } => {
                let bins = [self.role(MailboxRole::Trash).await?, self.role(MailboxRole::Spam).await?];
                let Some(e) = self.get(std::slice::from_ref(remote_id)).await?.pop() else { return Ok(()) };
                if !e.mailbox_ids.keys().all(|m| bins.iter().flatten().any(|b| b == m)) {
                    return Err(JmapError::Permanent("the message is no longer in Trash or Spam only".into()));
                }
                self.destroy(remote_id).await
            }
        }
    }

    async fn identities(&self, submission: &str) -> Result<Vec<Value>, JmapError> {
        let r = self.api.call(vec![("Identity/get", json!({ "accountId": submission, "ids": null }))]).await?;
        Ok(r[0]["list"].as_array().cloned().unwrap_or_default())
    }

    /// The identity mail from `me` is sent as.
    async fn identity(&self, submission: &str, me: &str) -> Result<String, JmapError> {
        let list = self.identities(submission).await?;
        let me = me.trim().to_ascii_lowercase();
        let any = me.rsplit_once('@').map(|(_, d)| format!("*@{d}")).unwrap_or_default();
        let is = |want: &str| {
            let of = |i: &&Value| i["email"].as_str().is_some_and(|e| e.eq_ignore_ascii_case(want));
            list.iter().find(of).and_then(|i| i["id"].as_str()).map(str::to_string)
        };
        is(&me).or_else(|| is(&any)).ok_or_else(|| JmapError::Permanent(format!("this sign-in may not send mail from {me}")))
    }

    async fn submission(&self) -> Result<String, JmapError> {
        let s = self.api.session().await?;
        s.submission
            .clone()
            .ok_or_else(|| JmapError::Permanent("this sign-in may not send mail (an API token needs the Email submission scope)".into()))
    }

    async fn check_inner(&self) -> Result<(), JmapError> {
        if self.api.session().await?.read_only {
            return Err(JmapError::Permanent("this sign-in may only read mail".into()));
        }
        self.fetch_mailboxes().await?;
        self.identity(&self.submission().await?, &self.api.config().email).await?;
        Ok(())
    }

    async fn send_inner(&self, envelope: &Envelope, raw: &[u8]) -> Result<(), JmapError> {
        let submission = self.submission().await?;
        let identity = self.identity(&submission, &envelope.from).await?;
        let s = self.api.session().await?;
        let sent = self.role(MailboxRole::Sent).await?;
        let first = self.role(MailboxRole::Drafts).await?.or(sent.clone());
        let first = first.ok_or_else(|| JmapError::Permanent("the account has no Drafts or Sent folder".into()))?;
        let blob = self.api.upload(raw).await?;
        let import = json!({
            "accountId": s.account,
            "emails": { "m": { "blobId": blob, "mailboxIds": { first: true }, "keywords": { "$seen": true, "$draft": true } } },
        });
        let r = self.api.call(vec![("Email/import", import)]).await?.remove(0);
        let ours = r["created"]["m"].is_object();
        let id = match (r["created"]["m"]["id"].as_str(), &r["notCreated"]["m"]) {
            (Some(id), _) => id.to_string(),
            // The same message is there already: from a try that broke off.
            (None, e) if e["type"] == "alreadyExists" && e["existingId"].is_string() => e["existingId"].as_str().unwrap_or_default().to_string(),
            (None, e) => return Err(error::method(e)),
        };
        let mut done = json!({ "keywords/$draft": null });
        if let Some(sent) = sent {
            done["mailboxIds"] = json!({ sent: true });
        }
        let rcpt: Vec<Value> = envelope.to.iter().map(|a| json!({ "email": a })).collect();
        let submit = json!({
            "accountId": submission,
            "create": { "s": { "emailId": id, "identityId": identity, "envelope": { "mailFrom": { "email": envelope.from }, "rcptTo": rcpt } } },
            "onSuccessUpdateEmail": { "#s": done },
        });
        let refused = match self.api.call(vec![("EmailSubmission/set", submit)]).await {
            Ok(r) if r[0]["created"]["s"].is_object() => return Ok(()),
            Ok(r) => error::method(&r[0]["notCreated"]["s"]),
            Err(e @ (JmapError::Permanent(_) | JmapError::RateLimited(_))) => e,
            // It may be on its way: the message stays where it is.
            Err(e) => return Err(JmapError::Sink(e.of_sending())),
        };
        if ours {
            if let Err(e) = self.destroy(&id).await {
                tracing::warn!(error = %e, "could not remove a message that was not sent");
            }
        }
        Err(refused)
    }

    /// Returns when the server says that mail changed after `cursor`.
    async fn listen(&self, cursor: &SyncCursor) -> Result<(), JmapError> {
        let Some(r) = self.api.events().await? else { return Err(JmapError::Permanent("no event source".into())) };
        let s = self.api.session().await?;
        let seen = JmapCursor::from_sync(cursor).map(|c| c.state).unwrap_or_default();
        // What changed before the connection stood is not announced.
        let now = self.api.call(vec![("Email/get", json!({ "accountId": s.account, "ids": [] }))]).await?;
        if now[0]["state"].as_str() != Some(&seen) {
            return Ok(());
        }
        let mut stream = r.bytes_stream();
        let mut buf = Vec::new();
        while let Some(part) = stream.next().await {
            buf.extend_from_slice(&part?);
            while let Some(end) = buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buf.drain(..=end).collect();
                if changed(&line, &s.account, &seen) {
                    return Ok(());
                }
            }
            if buf.len() > 1_000_000 {
                break;
            }
        }
        Err(JmapError::Transient("the event source closed".into()))
    }
}

/// Is this line of the event stream news about the account's mail?
fn changed(line: &[u8], account: &str, seen: &str) -> bool {
    let Some(data) = line.strip_prefix(b"data:") else { return false };
    let v: Value = serde_json::from_slice(data).unwrap_or_default();
    let of = &v["changed"][account];
    // Our own changes are announced too, after we have seen them.
    of.is_object() && of["Email"].as_str() != Some(seen)
}

#[async_trait]
impl MailProvider for JmapProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Jmap
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { multi_label: true, native_scheduled_send: false, folders: true, saves_sent_copy: true, push: true }
    }

    async fn check(&self) -> Result<(), ProviderError> {
        Ok(self.check_inner().await?)
    }

    async fn list_mailboxes(&self) -> Result<Vec<RemoteMailbox>, ProviderError> {
        Ok(self.fetch_mailboxes().await?)
    }

    async fn sync(&self, cursor: Option<SyncCursor>, sink: &mut dyn SyncSink) -> Result<SyncCursor, ProviderError> {
        Ok(self.sync_inner(cursor, sink).await?)
    }

    async fn wait_for_change(&self, cursor: &SyncCursor, timeout: Duration) -> Result<(), ProviderError> {
        let wait = async {
            if let Err(e) = self.listen(cursor).await {
                tracing::debug!(error = %e, "no JMAP events; waiting for the next poll");
                std::future::pending::<()>().await;
            }
        };
        let _ = tokio::time::timeout(timeout, wait).await;
        Ok(())
    }

    async fn fetch_raw(&self, remote_id: &str) -> Result<Bytes, ProviderError> {
        let e = self.get(&[remote_id.to_string()]).await?.pop();
        let e = e.ok_or_else(|| ProviderError::Permanent("the message is gone".into()))?;
        Ok(self.api.download(&e.blob_id).await?)
    }

    async fn apply(&self, action: &RemoteAction) -> Result<(), ProviderError> {
        Ok(self.apply_inner(action).await?)
    }

    async fn addresses(&self) -> Result<Vec<mailmux_core::SendAddress>, ProviderError> {
        let submission = self.submission().await?;
        let list = self.identities(&submission).await?;
        // `*@domain` stands for a whole domain.
        let of = |i: &Value| {
            let address = i["email"].as_str().filter(|e| !e.starts_with('*'))?.to_string();
            Some(mailmux_core::SendAddress { address, name: i["name"].as_str().unwrap_or_default().trim().to_string() })
        };
        Ok(list.iter().filter_map(of).collect())
    }

    async fn quota(&self) -> Result<Option<Quota>, ProviderError> {
        let s = self.api.session().await?;
        if !s.quota {
            return Ok(None);
        }
        let r = self.api.call(vec![("Quota/get", json!({ "accountId": s.account, "ids": null }))]).await?.remove(0);
        // Of several limits, the fullest.
        let all = r["list"].as_array().into_iter().flatten().filter(|q| {
            q["resourceType"] == "octets" && q["types"].as_array().is_none_or(|t| t.iter().any(|t| t == "Email" || t == "Mail"))
        });
        let all = all.filter_map(|q| Some(Quota { used: q["used"].as_u64()?, limit: q["hardLimit"].as_u64().filter(|l| *l > 0)? }));
        Ok(all.max_by(|a, b| (a.used as f64 / a.limit as f64).total_cmp(&(b.used as f64 / b.limit as f64))))
    }

    async fn change_folder(&self, change: &FolderChange) -> Result<Option<String>, ProviderError> {
        let s = self.api.session().await?;
        let mut args = json!({ "accountId": s.account, "onDestroyRemoveEmails": false });
        match change {
            FolderChange::Create { name, parent } => args["create"] = json!({ "m": { "name": name, "parentId": parent, "isSubscribed": true } }),
            FolderChange::Rename { remote_id, name } => args["update"] = json!({ remote_id: { "name": name } }),
            FolderChange::Delete { remote_id } => args["destroy"] = json!([remote_id]),
        }
        if let FolderChange::Create { name, .. } | FolderChange::Rename { name, .. } = change {
            let all = self.api.call(vec![("Mailbox/get", json!({ "accountId": s.account, "ids": null, "properties": ["id", "name", "parentId"] }))]).await?.remove(0);
            let all = all["list"].as_array().cloned().unwrap_or_default();
            let (me, parent) = match change {
                FolderChange::Create { parent, .. } => (None, parent.clone()),
                FolderChange::Rename { remote_id, .. } | FolderChange::Delete { remote_id } => {
                    let m = all.iter().find(|m| m["id"] == remote_id.as_str());
                    (Some(remote_id.as_str()), m.and_then(|m| m["parentId"].as_str()).map(str::to_string))
                }
            };
            if all.iter().any(|m| m["name"] == name.as_str() && m["parentId"].as_str() == parent.as_deref() && m["id"].as_str() != me) {
                return Err(ProviderError::Permanent(FOLDER_EXISTS.into()));
            }
        }
        let r = self.api.call(vec![("Mailbox/set", args)]).await?.remove(0);
        let refused = ["notCreated", "notUpdated", "notDestroyed"].iter().find_map(|k| r[k].as_object()?.values().next());
        match (refused, change) {
            (Some(e), _) if matches!(e["type"].as_str(), Some("mailboxHasEmail" | "mailboxHasChild")) => Err(ProviderError::Permanent(FOLDER_NOT_EMPTY.into())),
            (Some(e), _) => Err(error::method(e).into()),
            (None, FolderChange::Create { .. }) => Ok(r["created"]["m"]["id"].as_str().map(str::to_string)),
            (None, FolderChange::Rename { remote_id, .. }) => Ok(Some(remote_id.clone())),
            (None, FolderChange::Delete { .. }) => Ok(None),
        }
    }

    async fn import(
        &self,
        mailbox: &str,
        raw: &[u8],
        flags: &mailmux_core::Flags,
        date: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<(), ProviderError> {
        let s = self.api.session().await?;
        let blob = self.api.upload(raw).await?;
        let marks = [(flags.seen, "$seen"), (flags.flagged, "$flagged"), (flags.answered, "$answered")];
        let marks: serde_json::Map<String, Value> = marks.iter().filter(|m| m.0).map(|m| (m.1.to_string(), json!(true))).collect();
        let mut m = json!({ "blobId": blob, "mailboxIds": { mailbox: true }, "keywords": marks });
        if let Some(d) = date {
            m["receivedAt"] = json!(d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
        }
        let r = self.api.call(vec![("Email/import", json!({ "accountId": s.account, "emails": { "m": m } }))]).await?.remove(0);
        if r["created"]["m"].is_object() || r["notCreated"]["m"]["type"] == "alreadyExists" {
            return Ok(());
        }
        Err(error::method(&r["notCreated"]["m"]).into())
    }

    async fn send(&self, envelope: &Envelope, raw: &[u8]) -> Result<(), ProviderError> {
        Ok(self.send_inner(envelope, raw).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_news_about_the_mail_wakes() {
        let l = br#"data: {"@type":"StateChange","changed":{"a":{"Email":"s2","Mailbox":"m1"}}}"#;
        assert!(changed(l, "a", "s1"));
        assert!(!changed(l, "a", "s2"));
        assert!(!changed(l, "b", "s1"));
        assert!(changed(br#"data:{"changed":{"a":{"Mailbox":"m2"}}}"#, "a", "s1"));
        assert!(!changed(b"event: ping", "a", "s1") && !changed(b"data: {}", "a", "s1"));
    }
}
