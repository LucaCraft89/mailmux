use std::collections::BTreeMap;

use axum::extract::{Path, State};
use axum::Json;
use mailmux_core::{AccountId, ProviderKind};
use mailmux_store::accounts::{self, Account, AccountStatus};
use mailmux_store::spam;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::keys::account_aad;
use crate::state::{AppState, Event};

#[derive(Deserialize)]
pub struct NewAccount {
    provider: ProviderKind,
    email: String,
    #[serde(default)]
    display_name: String,
    /// Provider-specific settings including credentials (e.g. `ImapConfig`).
    config: serde_json::Value,
}

/// Add an account. Credentials are verified against the provider first, so a
/// typo fails here instead of surfacing later as a sync error.
pub async fn create(State(st): State<AppState>, user: AuthUser, Json(req): Json<NewAccount>) -> ApiResult<Json<Account>> {
    if !crate::providers::supported().contains(&req.provider) {
        return Err(ApiError::BadRequest(format!("provider {:?} is not available yet", req.provider)));
    }
    let provider = crate::providers::build(req.provider, &req.config).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    provider.check().await.map_err(check_error)?;
    let dek = st.keys.dek(&st.store, user.id).await?;
    let enc = dek
        .encrypt(&serde_json::to_vec(&req.config).map_err(anyhow::Error::from)?, &account_aad(user.id))
        .map_err(anyhow::Error::from)?;
    let mut tx = st.store.user_tx(user.id).await?;
    let acc = accounts::create_account(&mut tx, user.id, req.provider, &req.email, &req.display_name, &enc).await?;
    tx.commit().await?;
    st.store
        .audit(Some(user.id), "user", "account.created", json!({ "account": acc.id, "provider": req.provider }), None)
        .await?;
    st.sync.reload();
    Ok(Json(acc))
}

pub async fn list(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<Account>>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let list = accounts::list_accounts(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(list))
}

pub async fn delete(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let id = AccountId(id);
    st.sync.stop(id);
    let mut tx = st.store.user_tx(user.id).await?;
    if !accounts::delete_account(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    tx.commit().await?;
    st.store.audit(Some(user.id), "user", "account.deleted", json!({ "account": id }), None).await?;
    Ok(Json(json!({ "ok": true })))
}

/// Replace credentials (e.g. after "needs re-authentication") and restart sync.
/// A failed provider check as the API reports it: an untrusted certificate is
/// a 409 the client answers by pinning `fingerprint` for `service`.
fn check_error(e: mailmux_core::ProviderError) -> ApiError {
    match mailmux_imap::untrusted_certificate(&e) {
        Some((service, fp)) => ApiError::Conflict(format!("untrusted_certificate:{service}:{fp}")),
        None => ApiError::Upstream(e.to_string()),
    }
}

/// The stored config of an account that is configured by hand (IMAP), for
/// the reconnect form, with credentials removed.
pub async fn get_config(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let acc = accounts::get_account(&mut tx, AccountId(id)).await?;
    tx.commit().await?;
    if !crate::providers::supported().contains(&acc.provider) {
        return Err(ApiError::BadRequest("this account is configured through its sign-in flow".into()));
    }
    let mut cfg = stored_config(&st, &acc).await?;
    if let Some(auth) = cfg.get_mut("auth").and_then(|a| a.as_object_mut()) {
        auth.retain(|k, _| k == "method");
    }
    Ok(Json(cfg))
}

async fn stored_config(st: &AppState, acc: &accounts::Account) -> ApiResult<serde_json::Value> {
    let dek = st.keys.dek(&st.store, acc.user_id).await?;
    let raw = dek.decrypt(&acc.config_enc, &account_aad(acc.user_id)).map_err(anyhow::Error::from)?;
    Ok(serde_json::from_slice(&raw).map_err(anyhow::Error::from)?)
}

/// An empty password in a reconnect keeps the stored one, so approving a new
/// certificate does not need it typed again. Only while both servers stay the
/// same: the stored password is never sent to a host the user just entered.
fn keep_password(new: &mut serde_json::Value, old: &serde_json::Value) -> ApiResult<()> {
    let wants_old = new["auth"]["method"] == "password"
        && new["auth"].get("password").and_then(|p| p.as_str()).is_none_or(str::is_empty);
    if !wants_old {
        return Ok(());
    }
    let same = |a: &serde_json::Value, b: &serde_json::Value| a.is_string() && a == b;
    let servers_kept = match new.get("url") {
        // JMAP: one server.
        Some(url) => same(url, &old["url"]),
        None => same(&new["host"], &old["host"]) && same(&new["smtp"]["host"], &old["smtp"]["host"]),
    };
    match (&old["auth"]["password"], servers_kept) {
        (serde_json::Value::String(p), true) if old["auth"]["method"] == "password" => {
            new["auth"]["password"] = p.clone().into();
            Ok(())
        }
        _ => Err(ApiError::BadRequest("password_required".into())),
    }
}

pub async fn update_config(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(mut config): Json<serde_json::Value>,
) -> ApiResult<Json<serde_json::Value>> {
    let id = AccountId(id);
    let mut tx = st.store.user_tx(user.id).await?;
    let acc = accounts::get_account(&mut tx, id).await?;
    // OAuth accounts are re-authenticated through their sign-in flow. Letting a
    // user write their config would let them point token_url/api_base at their
    // own server and receive the admin's OAuth client secret on refresh.
    if !crate::providers::supported().contains(&acc.provider) {
        return Err(ApiError::BadRequest("this account is reconnected through its sign-in flow, not by editing its config".into()));
    }
    keep_password(&mut config, &stored_config(&st, &acc).await?)?;
    let provider = crate::providers::build(acc.provider, &config).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    provider.check().await.map_err(check_error)?;
    let dek = st.keys.dek(&st.store, user.id).await?;
    let enc = dek
        .encrypt(&serde_json::to_vec(&config).map_err(anyhow::Error::from)?, &account_aad(user.id))
        .map_err(anyhow::Error::from)?;
    accounts::update_account_config(&mut tx, id, &enc).await?;
    accounts::set_status(&mut tx, id, accounts::AccountStatus::Active, None).await?;
    tx.commit().await?;
    st.sync.stop(id);
    st.sync.reload();
    Ok(Json(json!({ "ok": true })))
}

pub async fn sync_now(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    accounts::get_account(&mut tx, AccountId(id)).await?; // ownership check via RLS
    tx.commit().await?;
    st.sync.sync_now(AccountId(id));
    Ok(Json(json!({ "ok": true })))
}

/// How long somebody waits for the providers to answer.
const LOOK: std::time::Duration = std::time::Duration::from_secs(8);

#[derive(Deserialize)]
pub struct LookReq {
    /// Null: all.
    accounts: Option<Vec<Uuid>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Looked {
    /// What is new is here.
    Done,
    /// The provider did not answer yet; it goes on.
    Busy,
    /// The first import is running. New mail comes in between.
    Importing,
    /// The provider could not be reached, or said no.
    Failed,
    /// Its sign-in has to be renewed.
    NeedsReauth,
    /// Not synced at the moment.
    Off,
}

#[derive(Serialize)]
pub struct LookedAt {
    account_id: AccountId,
    state: Looked,
}

fn looked(answer: Option<Result<bool, ()>>, status: AccountStatus, import_done: bool) -> Looked {
    match (answer, status) {
        (Some(Ok(true)), _) => Looked::Done,
        (_, AccountStatus::NeedsReauth) => Looked::NeedsReauth,
        (_, AccountStatus::Disabled) => Looked::Off,
        (Some(Ok(false)), _) => Looked::Failed,
        (None, _) if !import_done => Looked::Importing,
        (_, AccountStatus::Degraded) => Looked::Failed,
        // Late, or its sync is only starting.
        _ => Looked::Busy,
    }
}

/// Looks for new mail and waits for what comes of it.
pub async fn look_now(State(st): State<AppState>, user: AuthUser, Json(req): Json<LookReq>) -> ApiResult<Json<serde_json::Value>> {
    let mine = |tx| async move {
        let mut tx: mailmux_store::Tx = tx;
        let list = accounts::list_accounts(&mut tx).await?;
        tx.commit().await?;
        ApiResult::Ok(list)
    };
    let mut list = mine(st.store.user_tx(user.id).await?).await?;
    if let Some(only) = &req.accounts {
        list.retain(|a| only.contains(&a.id.0));
    }
    let answers = futures::future::join_all(list.iter().map(|a| {
        let answer = st.sync.look_now(a.id);
        async { tokio::time::timeout(LOOK, answer).await.ok().map(|r| r.map_err(|_| ())) }
    }))
    .await;
    // Looking may have changed them.
    let now = mine(st.store.user_tx(user.id).await?).await?;
    let out: Vec<_> = list
        .iter()
        .zip(answers)
        .filter_map(|(a, answer)| {
            let a = now.iter().find(|n| n.id == a.id)?;
            Some(LookedAt { account_id: a.id, state: looked(answer, a.status, a.import_done) })
        })
        .collect();
    Ok(Json(json!({ "accounts": out })))
}

/// What the spam filter has to learn from.
pub async fn spam_filter(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<spam::Status>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let s = spam::status(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(s))
}

/// Addresses that may be further ones of the account: those its provider
/// names, and those the user already sent mail from.
pub async fn find_aliases(State(st): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let acc = accounts::get_account(&mut tx, AccountId(id)).await?;
    let sent = accounts::sent_from(&mut tx, acc.id).await?;
    let own = accounts::own_addresses(&mut tx).await?;
    tx.commit().await?;
    let ask = async { anyhow::Ok(crate::sync::provider_for(&st, &acc).await?.addresses().await?) };
    let named = match tokio::time::timeout(std::time::Duration::from_secs(10), ask).await {
        Ok(Ok(l)) => l.into_iter().map(|a| a.address).collect(),
        // Only suggestions: the user can type them.
        Ok(Err(e)) => {
            tracing::warn!(account = %acc.id, error = %e, "the provider's list of addresses could not be read");
            Vec::new()
        }
        Err(_) => Vec::new(),
    };
    Ok(Json(json!({ "found": suggested(named, sent, &own) })))
}

fn suggested(named: Vec<String>, sent: Vec<String>, own: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in named.into_iter().chain(sent) {
        let a = a.trim().to_lowercase();
        if super::send::valid_addr(&a) && !own.contains(&a) && !out.contains(&a) {
            out.push(a);
        }
    }
    out.truncate(20);
    out
}

#[derive(Deserialize)]
pub struct SetAliases {
    /// Each `a@b.c` or `Name <a@b.c>`.
    aliases: Vec<String>,
}

/// The account's further addresses: mail from them is the user's own, and
/// they can be written from.
pub async fn set_aliases(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<SetAliases>,
) -> ApiResult<Json<Account>> {
    let id = AccountId(id);
    let mut tx = st.store.user_tx(user.id).await?;
    let others: Vec<Account> = accounts::list_accounts(&mut tx).await?;
    let acc = others.iter().find(|a| a.id == id).ok_or(ApiError::NotFound)?;
    let (mut list, mut names) = (Vec::new(), BTreeMap::new());
    for given in &req.aliases {
        let (name, a) = super::send::parse_recipient(given).ok_or_else(|| ApiError::BadRequest(format!("invalid address: {given}")))?;
        let a = a.trim().to_lowercase();
        if others.iter().any(|o| o.id != id && o.is_me(&a)) {
            return Err(ApiError::BadRequest("alias_taken".into()));
        }
        if !acc.email.eq_ignore_ascii_case(&a) && !list.contains(&a) {
            if let Some(name) = name.filter(|n| !n.is_empty()) {
                names.insert(a.clone(), name.chars().take(200).collect());
            }
            list.push(a);
        }
    }
    if list.len() > accounts::MAX_ALIASES {
        return Err(ApiError::BadRequest("too many addresses".into()));
    }
    accounts::set_aliases(&mut tx, id, &list, &names).await?;
    let acc = accounts::get_account(&mut tx, id).await?;
    tx.commit().await?;
    st.threads.invalidate(user.id).await;
    st.notify(user.id, Event::Changed { seq_hint: None });
    Ok(Json(acc))
}

#[derive(Deserialize)]
pub struct SetSpamFilter {
    enabled: bool,
}

/// Switches the spam filter for an account. Gmail and Outlook have their
/// own, and without a Spam folder there is nowhere to move mail to.
pub async fn set_spam_filter(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<SetSpamFilter>,
) -> ApiResult<Json<spam::Status>> {
    let id = AccountId(id);
    let mut tx = st.store.user_tx(user.id).await?;
    let acc = accounts::get_account(&mut tx, id).await?;
    if req.enabled {
        if !matches!(acc.provider, ProviderKind::Imap | ProviderKind::Pop3) {
            return Err(ApiError::BadRequest("only IMAP and POP3 accounts have this filter".into()));
        }
        if !accounts::list_mailboxes(&mut tx, Some(id)).await?.iter().any(|m| m.role == "spam") {
            return Err(ApiError::BadRequest("no_spam_folder".into()));
        }
    }
    spam::set_enabled(&mut tx, id, req.enabled).await?;
    let status = spam::status(&mut tx).await?;
    tx.commit().await?;
    if req.enabled {
        tokio::spawn(async move {
            if let Err(e) = crate::spam::learn(&st, user.id).await {
                tracing::warn!(error = ?e, "spam filter: learning failed");
            }
        });
    }
    Ok(Json(status))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggested_addresses_are_new_ones() {
        let l = |a: &[&str]| a.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let got = suggested(l(&["Me@x.example", "Shop@x.example", "*@x.example ok"]), l(&["old@x.example", "shop@x.example"]), &l(&["me@x.example"]));
        assert_eq!(got, ["shop@x.example", "old@x.example"]);
    }
    use serde_json::json;

    #[test]
    fn looking_for_mail_says_why_there_is_none() {
        use AccountStatus::*;
        assert_eq!(looked(Some(Ok(true)), Active, true), Looked::Done);
        assert_eq!(looked(Some(Ok(false)), Active, true), Looked::Failed);
        assert_eq!(looked(Some(Ok(false)), NeedsReauth, true), Looked::NeedsReauth);
        // Nobody syncs it.
        assert_eq!(looked(Some(Err(())), NeedsReauth, true), Looked::NeedsReauth);
        assert_eq!(looked(Some(Err(())), Disabled, true), Looked::Off);
        assert_eq!(looked(Some(Err(())), Active, true), Looked::Busy);
        // No answer in time.
        assert_eq!(looked(None, Active, false), Looked::Importing);
        assert_eq!(looked(None, Active, true), Looked::Busy);
        assert_eq!(looked(None, Degraded, true), Looked::Failed);
    }

    fn cfg(host: &str, smtp: &str, pw: Option<&str>) -> serde_json::Value {
        let mut auth = json!({ "method": "password" });
        if let Some(p) = pw {
            auth["password"] = p.into();
        }
        json!({ "host": host, "smtp": { "host": smtp }, "auth": auth })
    }

    #[test]
    fn empty_password_keeps_the_stored_one_only_for_the_same_servers() {
        let old = cfg("imap.example.com", "smtp.example.com", Some("secret"));
        let mut same = cfg("imap.example.com", "smtp.example.com", None);
        keep_password(&mut same, &old).unwrap();
        assert_eq!(same["auth"]["password"], "secret");

        let mut blank = cfg("imap.example.com", "smtp.example.com", Some(""));
        keep_password(&mut blank, &old).unwrap();
        assert_eq!(blank["auth"]["password"], "secret");

        let mut moved = cfg("evil.example.net", "smtp.example.com", None);
        assert!(keep_password(&mut moved, &old).is_err());
        let mut moved_smtp = cfg("imap.example.com", "evil.example.net", Some(""));
        assert!(keep_password(&mut moved_smtp, &old).is_err());

        let jmap = |url: &str, pw: &str| json!({ "url": url, "auth": { "method": "password", "password": pw } });
        let mut same_url = jmap("https://x.example", "");
        keep_password(&mut same_url, &jmap("https://x.example", "secret")).unwrap();
        assert_eq!(same_url["auth"]["password"], "secret");
        assert!(keep_password(&mut jmap("https://evil.example", ""), &jmap("https://x.example", "secret")).is_err());
        assert!(keep_password(&mut jmap("https://x.example", ""), &old).is_err());

        // A new password is used as given.
        let mut fresh = cfg("evil.example.net", "x", Some("new"));
        keep_password(&mut fresh, &old).unwrap();
        assert_eq!(fresh["auth"]["password"], "new");
    }
}
