//! Thin IMAP session wrapper. This is the only module that touches `async-imap`
//! (and its `imap-proto` parser), so the library can be swapped without
//! changing the sync engine.
//!
//! Most commands go through [`ImapSession::exec`], which reads every untagged
//! response until the tagged completion and converts it into our own
//! [`Untagged`] values. That gives us CONDSTORE/QRESYNC (MODSEQ, VANISHED,
//! HIGHESTMODSEQ) without relying on `async-imap`'s typed helpers, whose
//! unsolicited-response channel is bounded and drops data.

use std::collections::HashSet;
use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

use async_imap::extensions::idle::IdleResponse;
use async_imap::imap_proto::{
    rfc2087::QuotaResourceName, AttributeValue, MailboxDatum, NameAttribute, Response, ResponseCode, Status, StatusAttribute,
};
use async_imap::{Authenticator, Client};
use bytes::Bytes;
use mailmux_core::Quota;
use tokio::time::timeout;

use crate::config::{ImapAuth, ImapConfig, Security};
use crate::error::ImapError;
use crate::tls::{connect_tcp, is_loopback, or_old_tls, tls_wrap, MaybeTls, Offer};

type Session = async_imap::Session<MaybeTls>;

/// Server capabilities (upper-cased), minus any the config disables.
#[derive(Debug, Clone, Default)]
pub struct Caps(HashSet<String>);

impl Caps {
    fn new(list: impl IntoIterator<Item = String>, disabled: &[String]) -> Self {
        let disabled: HashSet<String> = disabled.iter().map(|d| d.to_ascii_uppercase()).collect();
        let mut set: HashSet<String> = list.into_iter().map(|c| c.to_ascii_uppercase()).collect();
        set.retain(|c| !disabled.contains(c));
        // QRESYNC implies CONDSTORE; disabling CONDSTORE disables both.
        if disabled.contains("CONDSTORE") {
            set.remove("QRESYNC");
        }
        Caps(set)
    }
    pub fn has(&self, cap: &str) -> bool {
        self.0.contains(&cap.to_ascii_uppercase())
    }
    pub fn idle(&self) -> bool {
        self.has("IDLE")
    }
    pub fn condstore(&self) -> bool {
        self.has("CONDSTORE") || self.has("QRESYNC")
    }
    pub fn qresync(&self) -> bool {
        self.has("QRESYNC") && self.has("ENABLE")
    }
    pub fn move_ext(&self) -> bool {
        self.has("MOVE")
    }
    pub fn uidplus(&self) -> bool {
        self.has("UIDPLUS")
    }
}

/// One fetched message.
#[derive(Debug, Clone, Default)]
pub(crate) struct FetchItem {
    pub uid: u32,
    pub flags: Vec<String>,
    pub modseq: Option<u64>,
    pub body: Option<Bytes>,
}

/// An entry from LIST.
#[derive(Debug, Clone)]
pub(crate) struct ListItem {
    pub name: String,
    pub delimiter: Option<String>,
    /// Lower-cased attributes with leading backslash, e.g. `\noselect`, `\sent`.
    pub attrs: Vec<String>,
}

/// Result of SELECT/EXAMINE.
#[derive(Debug, Clone, Default)]
pub(crate) struct SelectInfo {
    pub uidvalidity: u32,
    pub uidnext: Option<u32>,
    pub exists: u32,
    pub highestmodseq: Option<u64>,
    /// QRESYNC: `VANISHED (EARLIER)` ranges.
    pub vanished: Vec<RangeInclusive<u32>>,
    /// QRESYNC: messages changed since the given modseq.
    pub changed: Vec<FetchItem>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct StatusInfo {
    pub messages: Option<u32>,
    pub uidnext: Option<u32>,
    pub uidvalidity: Option<u32>,
}

#[derive(Debug)]
pub(crate) enum Untagged {
    Fetch(FetchItem),
    Vanished { uids: Vec<RangeInclusive<u32>> },
    Search(Vec<u32>),
    Exists(u32),
    Expunge,
    List(ListItem),
    Status(StatusInfo),
    UidValidity(u32),
    UidNext(u32),
    HighestModSeq(u64),
    NoModSeq,
    /// Storage used and allowed, in units of 1024 bytes.
    Quota { used: u64, limit: u64 },
    Other,
}

/// A limit of zero is how some servers say that there is none.
fn fullest(all: impl Iterator<Item = Quota>) -> Option<Quota> {
    all.filter(|q| q.limit > 0).max_by(|a, b| (a.used as f64 / a.limit as f64).total_cmp(&(b.used as f64 / b.limit as f64)))
}

fn convert(resp: &Response<'_>) -> Untagged {
    match resp {
        Response::Fetch(_, attrs) => {
            let mut item = FetchItem::default();
            for a in attrs {
                match a {
                    AttributeValue::Uid(u) => item.uid = *u,
                    AttributeValue::Flags(f) => item.flags = f.iter().map(|s| s.to_string()).collect(),
                    AttributeValue::ModSeq(m) => item.modseq = Some(*m),
                    AttributeValue::BodySection { section: None, data: Some(d), .. } | AttributeValue::Rfc822(Some(d)) => {
                        item.body = Some(Bytes::copy_from_slice(d))
                    }
                    _ => {}
                }
            }
            Untagged::Fetch(item)
        }
        Response::Vanished { uids, .. } => Untagged::Vanished { uids: uids.clone() },
        Response::Expunge(_) => Untagged::Expunge,
        Response::Quota(q) => match q.resources.iter().find(|r| r.name == QuotaResourceName::Storage) {
            Some(r) => Untagged::Quota { used: r.usage, limit: r.limit },
            None => Untagged::Other,
        },
        Response::MailboxData(MailboxDatum::Search(v)) => Untagged::Search(v.clone()),
        Response::MailboxData(MailboxDatum::Exists(n)) => Untagged::Exists(*n),
        Response::MailboxData(MailboxDatum::List(l)) => {
            let attrs = l
                .name_attributes
                .iter()
                .map(|a| match a {
                    NameAttribute::NoInferiors => "\\noinferiors".to_string(),
                    NameAttribute::NoSelect => "\\noselect".to_string(),
                    NameAttribute::Marked => "\\marked".to_string(),
                    NameAttribute::Unmarked => "\\unmarked".to_string(),
                    NameAttribute::All => "\\all".to_string(),
                    NameAttribute::Archive => "\\archive".to_string(),
                    NameAttribute::Drafts => "\\drafts".to_string(),
                    NameAttribute::Flagged => "\\flagged".to_string(),
                    NameAttribute::Junk => "\\junk".to_string(),
                    NameAttribute::Sent => "\\sent".to_string(),
                    NameAttribute::Trash => "\\trash".to_string(),
                    NameAttribute::Extension(s) => s.to_lowercase(),
                    _ => String::new(),
                })
                .collect();
            let mut name = unquoted(&l.name);
            if name.eq_ignore_ascii_case("INBOX") {
                name = "INBOX".into();
            }
            Untagged::List(ListItem { name, delimiter: l.delimiter.as_ref().map(|d| unquoted(d)), attrs })
        }
        Response::MailboxData(MailboxDatum::Status { status, .. }) => {
            let mut info = StatusInfo::default();
            for s in status {
                match s {
                    StatusAttribute::Messages(n) => info.messages = Some(*n),
                    StatusAttribute::UidNext(n) => info.uidnext = Some(*n),
                    StatusAttribute::UidValidity(n) => info.uidvalidity = Some(*n),
                    _ => {}
                }
            }
            Untagged::Status(info)
        }
        Response::Data { outcome, .. } => match &outcome.code {
            Some(ResponseCode::UidValidity(v)) => Untagged::UidValidity(*v),
            Some(ResponseCode::UidNext(v)) => Untagged::UidNext(*v),
            Some(ResponseCode::HighestModSeq(v)) => Untagged::HighestModSeq(*v),
            None if outcome
                .information
                .as_deref()
                .is_some_and(|i| i.to_ascii_uppercase().starts_with("[NOMODSEQ]")) =>
            {
                Untagged::NoModSeq
            }
            _ => Untagged::Other,
        },
        _ => Untagged::Other,
    }
}

fn cap_string(c: &async_imap::imap_proto::Capability<'_>) -> String {
    use async_imap::imap_proto::Capability as C;
    match c {
        C::Imap4rev1 => "IMAP4REV1".into(),
        C::Auth(a) => format!("AUTH={a}"),
        C::Atom(a) => a.to_string(),
    }
}

/// A name as it is: the parser leaves the backslashes in that a quoted string
/// has before `"` and `\`.
fn unquoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match it.peek() {
            Some(&n @ ('"' | '\\')) if c == '\\' => {
                out.push(n);
                it.next();
            }
            _ => out.push(c),
        }
    }
    out
}

/// Quote a mailbox name or other string as an IMAP quoted string.
pub(crate) fn quote(s: &str) -> Result<String, ImapError> {
    if s.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0 || b >= 0x80) {
        return Err(ImapError::Invalid(format!("cannot send {s:?} as an IMAP quoted string")));
    }
    Ok(format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")))
}

struct PlainAuth {
    user: String,
    pass: String,
}
impl Authenticator for PlainAuth {
    type Response = String;
    fn process(&mut self, _: &[u8]) -> String {
        format!("\0{}\0{}", self.user, self.pass)
    }
}

struct XOAuth2 {
    user: String,
    token: String,
    sent: bool,
}
impl Authenticator for XOAuth2 {
    type Response = String;
    fn process(&mut self, _: &[u8]) -> String {
        if self.sent {
            // Second challenge carries the JSON error; an empty reply ends the exchange.
            String::new()
        } else {
            self.sent = true;
            format!("user={}\x01auth=Bearer {}\x01\x01", self.user, self.token)
        }
    }
}

/// An authenticated IMAP connection. Public so tests and tools can seed mailboxes;
/// the provider itself is the intended interface.
pub struct ImapSession {
    session: Option<Session>,
    caps: Caps,
    io_timeout: Duration,
    selected: Option<(String, bool, u32)>,
    qresync_enabled: bool,
    pub(crate) last_used: Instant,
}

impl std::fmt::Debug for ImapSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImapSession").field("caps", &self.caps).field("selected", &self.selected).finish()
    }
}

async fn read_greeting(client: &mut Client<MaybeTls>, io: Duration) -> Result<Vec<String>, ImapError> {
    let resp = timeout(io, client.read_response())
        .await
        .map_err(|_| ImapError::Timeout("waiting for greeting".into()))??
        .ok_or(ImapError::ConnectionLost)?;
    match resp.parsed() {
        Response::Data { status: Status::Bye, outcome } => {
            Err(ImapError::Connect(format!("server refused connection: {:?}", outcome.information)))
        }
        Response::Data { outcome, .. } => match &outcome.code {
            Some(ResponseCode::Capabilities(c)) => Ok(c.iter().map(cap_string).collect()),
            _ => Ok(Vec::new()),
        },
        other => Err(ImapError::Protocol(format!("unexpected greeting {other:?}"))),
    }
}

fn login_error(e: async_imap::error::Error) -> ImapError {
    match ImapError::from(e) {
        ImapError::No(m) | ImapError::Bad(m) | ImapError::NotFound(m) => ImapError::Auth(m),
        other => other,
    }
}

impl ImapSession {
    /// Connect, secure and authenticate according to `cfg`.
    pub async fn connect(cfg: &ImapConfig) -> Result<Self, ImapError> {
        or_old_tls(|offer| Self::connect_with(cfg, offer)).await
    }

    async fn connect_with(cfg: &ImapConfig, offer: Offer) -> Result<Self, ImapError> {
        let io = cfg.io_timeout();
        let ct = cfg.connect_timeout();
        let tcp = connect_tcp(&cfg.host, cfg.port, ct).await?;
        let pin = cfg.pinned_fingerprint.as_deref();
        let (client, greeting_caps) = match cfg.security {
            Security::Tls => {
                let mut c = Client::new(tls_wrap(tcp, &cfg.host, pin, ct, "imap", offer).await?);
                let caps = read_greeting(&mut c, io).await?;
                (c, caps)
            }
            Security::Starttls => {
                let mut c = Client::new(MaybeTls::Plain(tcp));
                let caps = read_greeting(&mut c, io).await?;
                timeout(io, c.run_command_and_check_ok("STARTTLS", None))
                    .await
                    .map_err(|_| ImapError::Timeout("STARTTLS".into()))??;
                let MaybeTls::Plain(tcp) = c.into_inner() else {
                    return Err(ImapError::Protocol("unexpected stream state".into()));
                };
                (Client::new(tls_wrap(tcp, &cfg.host, pin, ct, "imap", offer).await?), caps)
            }
            Security::Plain => {
                if !is_loopback(&cfg.host) && !cfg.allow_insecure_plaintext {
                    return Err(ImapError::Invalid(format!(
                        "refusing plaintext IMAP to non-loopback host {}",
                        cfg.host
                    )));
                }
                let mut c = Client::new(MaybeTls::Plain(tcp));
                let caps = read_greeting(&mut c, io).await?;
                (c, caps)
            }
        };
        let user = cfg.username.clone();
        let login = async {
            match &cfg.auth {
                ImapAuth::Password { password } => {
                    if greeting_caps.iter().any(|c| c.eq_ignore_ascii_case("AUTH=PLAIN")) {
                        client
                            .authenticate("PLAIN", PlainAuth { user, pass: password.clone() })
                            .await
                    } else {
                        client.login(user, password).await
                    }
                }
                ImapAuth::Xoauth2 { token } => {
                    client
                        .authenticate("XOAUTH2", XOAuth2 { user, token: token.clone(), sent: false })
                        .await
                }
            }
        };
        let mut session = timeout(io, login)
            .await
            .map_err(|_| ImapError::Timeout("login".into()))?
            .map_err(|(e, _)| login_error(e))?;
        let caps = timeout(io, session.capabilities())
            .await
            .map_err(|_| ImapError::Timeout("CAPABILITY".into()))??;
        let list: Vec<String> = caps
            .iter()
            .map(|c| match c {
                async_imap::types::Capability::Imap4rev1 => "IMAP4REV1".to_string(),
                async_imap::types::Capability::Auth(a) => format!("AUTH={a}"),
                async_imap::types::Capability::Atom(a) => a.clone(),
            })
            .collect();
        let mut me = ImapSession {
            session: Some(session),
            caps: Caps::new(list, &cfg.disable_extensions),
            io_timeout: io,
            selected: None,
            qresync_enabled: false,
            last_used: Instant::now(),
        };
        if me.caps.qresync() {
            me.exec("ENABLE QRESYNC").await?;
            me.qresync_enabled = true;
        }
        Ok(me)
    }

    pub fn capabilities(&self) -> &Caps {
        &self.caps
    }

    pub(crate) fn is_open(&self) -> bool {
        self.session.is_some()
    }

    /// After an error that leaves the connection unusable.
    pub(crate) fn drop_session(&mut self) {
        self.session = None;
    }

    pub(crate) fn qresync_enabled(&self) -> bool {
        self.qresync_enabled
    }

    /// Run one tagged command and collect its untagged responses.
    pub(crate) async fn exec(&mut self, cmd: &str) -> Result<Vec<Untagged>, ImapError> {
        let io = self.io_timeout;
        self.last_used = Instant::now();
        let s = self.session.as_mut().ok_or(ImapError::ConnectionLost)?;
        let id = timeout(io, s.run_command(cmd))
            .await
            .map_err(|_| ImapError::Timeout(format!("sending {}", verb(cmd))))??;
        let mut out = Vec::new();
        loop {
            let resp = timeout(io, s.read_response())
                .await
                .map_err(|_| ImapError::Timeout(format!("response to {}", verb(cmd))))??;
            let Some(resp) = resp else {
                self.session = None;
                return Err(ImapError::ConnectionLost);
            };
            let parsed = resp.parsed();
            match parsed {
                Response::Done { tag, status, outcome } if *tag == id => {
                    let text = format!(
                        "{}{}",
                        outcome.code.as_ref().map(|c| format!("[{c:?}] ")).unwrap_or_default(),
                        outcome.information.as_deref().unwrap_or("")
                    );
                    return match status {
                        Status::Ok => Ok(out),
                        Status::No => Err(ImapError::from_no(format!("{}: {text}", verb(cmd)))),
                        Status::Bad => Err(ImapError::Bad(format!("{}: {text}", verb(cmd)))),
                        _ => Err(ImapError::Protocol(format!("{}: {status:?} {text}", verb(cmd)))),
                    };
                }
                Response::Data { status: Status::Bye, .. } if !cmd.eq_ignore_ascii_case("LOGOUT") => {
                    self.session = None;
                    return Err(ImapError::ConnectionLost);
                }
                other => out.push(convert(other)),
            }
        }
    }

    /// Run an arbitrary command; returns Ok when the server answers OK. For tests and tools.
    pub async fn command(&mut self, cmd: &str) -> Result<(), ImapError> {
        self.exec(cmd).await.map(|_| ())
    }

    /// The storage of the Inbox (RFC 2087); of several limits, the fullest.
    pub(crate) async fn quota(&mut self) -> Result<Option<Quota>, ImapError> {
        if !self.caps.has("QUOTA") {
            return Ok(None);
        }
        let all = match self.exec("GETQUOTAROOT \"INBOX\"").await {
            Ok(all) => all,
            // Not a reason to give up on the connection.
            Err(ImapError::Bad(_)) => return Ok(None),
            Err(e) => return Err(e),
        };
        Ok(fullest(all.iter().filter_map(|u| match u {
            Untagged::Quota { used, limit } => Some(Quota { used: used.saturating_mul(1024), limit: limit.saturating_mul(1024) }),
            _ => None,
        })))
    }

    pub(crate) async fn list(&mut self) -> Result<Vec<ListItem>, ImapError> {
        let resps = self.exec("LIST \"\" \"*\"").await?;
        Ok(resps
            .into_iter()
            .filter_map(|r| match r {
                Untagged::List(l) => Some(l),
                _ => None,
            })
            .collect())
    }

    pub(crate) async fn status(&mut self, mailbox: &str) -> Result<StatusInfo, ImapError> {
        let resps = self.exec(&format!("STATUS {} (MESSAGES UIDNEXT UIDVALIDITY)", quote(mailbox)?)).await?;
        Ok(resps
            .into_iter()
            .find_map(|r| match r {
                Untagged::Status(s) => Some(s),
                _ => None,
            })
            .unwrap_or_default())
    }

    /// SELECT (or EXAMINE when `read_only`). With `qresync`, asks for changes since
    /// `(uidvalidity, modseq)`.
    pub(crate) async fn select(
        &mut self,
        mailbox: &str,
        read_only: bool,
        qresync: Option<(u32, u64)>,
    ) -> Result<SelectInfo, ImapError> {
        self.selected = None;
        let verb = if read_only { "EXAMINE" } else { "SELECT" };
        let params = match qresync {
            Some((v, m)) if self.qresync_enabled && m > 0 => format!(" (QRESYNC ({v} {m}))"),
            _ if self.caps.condstore() => " (CONDSTORE)".to_string(),
            _ => String::new(),
        };
        let resps = self.exec(&format!("{verb} {}{params}", quote(mailbox)?)).await?;
        let mut info = SelectInfo::default();
        let mut got_validity = false;
        for r in resps {
            match r {
                Untagged::UidValidity(v) => {
                    info.uidvalidity = v;
                    got_validity = true;
                }
                Untagged::UidNext(n) => info.uidnext = Some(n),
                Untagged::HighestModSeq(m) => info.highestmodseq = Some(m),
                Untagged::NoModSeq => info.highestmodseq = None,
                Untagged::Exists(n) => info.exists = n,
                Untagged::Vanished { uids, .. } => info.vanished.extend(uids),
                Untagged::Fetch(f) if f.uid > 0 => info.changed.push(f),
                _ => {}
            }
        }
        if !got_validity {
            return Err(ImapError::Protocol(format!("{verb} {mailbox}: no UIDVALIDITY")));
        }
        if !self.caps.condstore() {
            info.highestmodseq = None;
        }
        self.selected = Some((mailbox.to_string(), read_only, info.uidvalidity));
        Ok(info)
    }

    /// Select `mailbox` unless it already is (read-write satisfies read-only).
    /// Returns its UIDVALIDITY.
    pub(crate) async fn ensure_selected(&mut self, mailbox: &str, read_only: bool) -> Result<u32, ImapError> {
        if let Some((m, ro, v)) = &self.selected {
            if m == mailbox && (read_only || !ro) {
                return Ok(*v);
            }
        }
        Ok(self.select(mailbox, read_only, None).await?.uidvalidity)
    }

    pub(crate) async fn uid_search(&mut self, criteria: &str) -> Result<Vec<u32>, ImapError> {
        let resps = self.exec(&format!("UID SEARCH {criteria}")).await?;
        let mut out: Vec<u32> = Vec::new();
        for r in resps {
            if let Untagged::Search(v) = r {
                out.extend(v);
            }
        }
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }

    /// `UID FETCH set items [(modifiers)]`; returns fetched items and any VANISHED ranges.
    pub(crate) async fn uid_fetch(
        &mut self,
        set: &str,
        items: &str,
        modifiers: Option<&str>,
    ) -> Result<(Vec<FetchItem>, Vec<RangeInclusive<u32>>), ImapError> {
        let cmd = match modifiers {
            Some(m) => format!("UID FETCH {set} {items} ({m})"),
            None => format!("UID FETCH {set} {items}"),
        };
        let resps = self.exec(&cmd).await?;
        let mut items_out = Vec::new();
        let mut vanished = Vec::new();
        for r in resps {
            match r {
                // Unsolicited FETCHes without UID (flag pushes) are ignored.
                Untagged::Fetch(f) if f.uid > 0 => items_out.push(f),
                Untagged::Vanished { uids, .. } => vanished.extend(uids),
                _ => {}
            }
        }
        Ok((items_out, vanished))
    }

    pub(crate) async fn uid_store(&mut self, set: &str, op: &str) -> Result<(), ImapError> {
        self.exec(&format!("UID STORE {set} {op}")).await.map(|_| ())
    }

    pub(crate) async fn uid_copy(&mut self, set: &str, to: &str) -> Result<(), ImapError> {
        self.exec(&format!("UID COPY {set} {}", quote(to)?)).await.map(|_| ())
    }

    pub(crate) async fn uid_move(&mut self, set: &str, to: &str) -> Result<(), ImapError> {
        self.exec(&format!("UID MOVE {set} {}", quote(to)?)).await.map(|_| ())
    }

    /// Expunge exactly `set` when UIDPLUS is available, else a plain EXPUNGE.
    pub(crate) async fn expunge_uids(&mut self, set: &str) -> Result<(), ImapError> {
        if self.caps.uidplus() {
            self.exec(&format!("UID EXPUNGE {set}")).await.map(|_| ())
        } else {
            self.exec("EXPUNGE").await.map(|_| ())
        }
    }

    /// APPEND a raw message. `flags` like `(\Seen)`.
    pub async fn append(&mut self, mailbox: &str, flags: Option<&str>, raw: &[u8]) -> Result<(), ImapError> {
        self.append_at(mailbox, flags, None, raw).await
    }

    /// With the time it was received (`"24-Dec-2026 21:00:00 +0000"`, quoted).
    pub(crate) async fn append_at(&mut self, mailbox: &str, flags: Option<&str>, date: Option<&str>, raw: &[u8]) -> Result<(), ImapError> {
        quote(mailbox)?;
        self.last_used = Instant::now();
        let budget = self.io_timeout + Duration::from_secs((raw.len() / 50_000) as u64);
        let s = self.session.as_mut().ok_or(ImapError::ConnectionLost)?;
        match timeout(budget, s.append(mailbox, flags, date, raw)).await {
            Ok(r) => r.map_err(ImapError::from),
            Err(_) => {
                self.session = None;
                Err(ImapError::Timeout("APPEND".into()))
            }
        }
    }

    /// Makes sure that `mailbox` is not the selected one.
    pub(crate) async fn leave(&mut self, mailbox: &str) {
        if self.selected.as_ref().is_some_and(|(m, _, _)| m == mailbox || m.starts_with(mailbox)) {
            self.selected = None;
            let _ = self.exec("CLOSE").await;
        }
    }

    pub async fn create_mailbox(&mut self, mailbox: &str) -> Result<(), ImapError> {
        self.exec(&format!("CREATE {}", quote(mailbox)?)).await.map(|_| ())
    }

    pub async fn delete_mailbox(&mut self, mailbox: &str) -> Result<(), ImapError> {
        if self.selected.as_ref().is_some_and(|(m, _, _)| m == mailbox) {
            self.selected = None;
            let _ = self.exec("CLOSE").await;
        }
        self.exec(&format!("DELETE {}", quote(mailbox)?)).await.map(|_| ())
    }

    /// Select `mailbox` read-write (for tools/tests issuing raw UID commands).
    pub async fn select_mailbox(&mut self, mailbox: &str) -> Result<(), ImapError> {
        self.select(mailbox, false, None).await.map(|_| ())
    }

    /// IDLE on the selected mailbox for up to `dur`. Returns true when the server
    /// reported a change (new, expunged or changed messages).
    pub(crate) async fn idle(&mut self, dur: Duration) -> Result<bool, ImapError> {
        let io = self.io_timeout;
        let session = self.session.take().ok_or(ImapError::ConnectionLost)?;
        let mut handle = session.idle();
        timeout(io, handle.init()).await.map_err(|_| ImapError::Timeout("IDLE".into()))??;
        let deadline = Instant::now() + dur;
        let mut changed = false;
        loop {
            let remain = deadline.saturating_duration_since(Instant::now());
            if remain.is_zero() {
                break;
            }
            let (fut, _stop) = handle.wait_with_timeout(remain);
            match timeout(remain + Duration::from_secs(5), fut).await {
                Err(_) | Ok(Ok(IdleResponse::Timeout)) => break,
                Ok(Ok(IdleResponse::ManualInterrupt)) => return Err(ImapError::ConnectionLost),
                Ok(Ok(IdleResponse::NewData(d))) => {
                    if matches!(
                        convert(d.parsed()),
                        Untagged::Exists(_) | Untagged::Expunge | Untagged::Vanished { .. } | Untagged::Fetch(_)
                    ) {
                        changed = true;
                        break;
                    }
                }
                Ok(Err(e)) => return Err(e.into()),
            }
        }
        let session = timeout(io, handle.done()).await.map_err(|_| ImapError::Timeout("IDLE DONE".into()))??;
        self.session = Some(session);
        self.last_used = Instant::now();
        Ok(changed)
    }

    pub async fn logout(mut self) {
        let _ = self.exec("LOGOUT").await;
    }
}

fn verb(cmd: &str) -> String {
    let mut it = cmd.split_whitespace();
    match (it.next(), it.next()) {
        (Some(a), Some(b)) if a.eq_ignore_ascii_case("UID") => format!("UID {b}"),
        (Some(a), _) => a.to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        for name in ["a\"b\\c", "INBOX\\Sub", "\\\\", "x\\"] {
            let q = quote(name).unwrap();
            assert_eq!(unquoted(&q[1..q.len() - 1]), name);
        }
        // Sent without quotes.
        assert_eq!(unquoted("INBOX\\Sub"), "INBOX\\Sub");
        assert_eq!(quote("a\"b\\c").unwrap(), r#""a\"b\\c""#);
        assert!(quote("caf\u{e9}").is_err());
        assert!(quote("a\r\nb").is_err());
    }

    #[test]
    fn caps_disable() {
        let c = Caps::new(["IMAP4rev1".into(), "QRESYNC".into(), "CONDSTORE".into(), "ENABLE".into()], &["condstore".into()]);
        assert!(!c.condstore() && !c.qresync());
        let c = Caps::new(["QRESYNC".into(), "ENABLE".into()], &[]);
        assert!(c.condstore() && c.qresync());
    }

    #[test]
    fn quotas() {
        let of = |lines: &[&str]| {
            fullest(lines.iter().filter_map(|l| {
                let line = format!("{l}\r\n");
                match convert(&Response::parse(line.as_bytes()).unwrap().1) {
                    Untagged::Quota { used, limit } => Some(Quota { used, limit }),
                    _ => None,
                }
            }))
        };
        let q = |used, limit| Some(Quota { used, limit });
        assert_eq!(of(&["* QUOTAROOT INBOX \"User quota\"", "* QUOTA \"User quota\" (MESSAGE 3 100 STORAGE 512 2048)"]), q(512, 2048));
        assert_eq!(of(&["* QUOTA a (STORAGE 10 1000)", "* QUOTA b (STORAGE 9 10)", "* QUOTA c (STORAGE 5 0)"]), q(9, 10));
        assert_eq!(of(&["* QUOTA \"\" (STORAGE 5 0)"]), None, "no limit");
        assert_eq!(of(&["* QUOTA \"\" ()", "* QUOTA x (MESSAGE 1 2)"]), None);
    }
}
