//! Account groups (`account_groups`): named sets of accounts, or of single
//! addresses of them, with their own inbox view and a `group:` search operator.

use mailmux_core::{MessageId, UserId};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, StoreError, Tx};

/// One address of an account, in a group without the rest of the account.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GroupAddress {
    pub account_id: Uuid,
    pub address: String,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct AccountGroup {
    pub id: Uuid,
    pub name: String,
    /// Whole accounts, in the order the user chose; ones deleted since are left out.
    pub account_ids: Vec<Uuid>,
    /// Addresses of further accounts; ones no longer theirs are left out.
    pub addresses: Vec<GroupAddress>,
}

impl AccountGroup {
    /// SQL condition on `messages m`: the message is in the group. It holds
    /// uuids only, so it needs no parameters.
    pub fn filter(&self) -> String {
        let list = self.account_ids.iter().map(|id| format!("'{id}'")).collect::<Vec<_>>().join(",");
        let whole = format!("m.account_id = ANY(ARRAY[{list}]::uuid[])");
        let accounts: std::collections::BTreeSet<_> = self.addresses.iter().map(|a| a.account_id).collect();
        let mut any = vec![whole];
        for account in accounts {
            // Each a query of its own, which runs once and not per message.
            let of = |col: &str| {
                format!("(SELECT ga.{col} FROM group_addresses ga WHERE ga.group_id = '{}' AND ga.account_id = '{account}')", self.id)
            };
            any.push(format!(
                "(m.account_id = '{account}' AND mm_names({}, {}, {}, m.from_addr, m.to_addrs || m.cc_addrs || m.bcc_addrs))",
                of("picked"),
                of("others"),
                of("main")
            ));
        }
        format!("({})", any.join(" OR "))
    }

    /// Whether any mail of the account can be in the group.
    pub fn touches(&self, account: Uuid) -> bool {
        self.account_ids.contains(&account) || self.addresses.iter().any(|a| a.account_id == account)
    }
}

const SELECT: &str = "SELECT g.id, g.name,
        ARRAY(SELECT u.a FROM unnest(g.account_ids) WITH ORDINALITY AS u(a, o)
              WHERE EXISTS (SELECT 1 FROM accounts x WHERE x.id = u.a) ORDER BY u.o) AS account_ids,
        (SELECT coalesce(jsonb_agg(p.v ORDER BY p.o), '[]') FROM jsonb_array_elements(g.addresses) WITH ORDINALITY AS p(v, o)
              WHERE EXISTS (SELECT 1 FROM group_addresses ga WHERE ga.group_id = g.id
                            AND ga.account_id = (p.v->>'account_id')::uuid AND p.v->>'address' = ANY(ga.picked))) AS addresses
     FROM account_groups g";

fn row(r: &sqlx::postgres::PgRow) -> AccountGroup {
    let addresses = serde_json::from_value(r.get("addresses")).unwrap_or_default();
    AccountGroup { id: r.get("id"), name: r.get("name"), account_ids: r.get("account_ids"), addresses }
}

pub async fn list(tx: &mut Tx) -> Result<Vec<AccountGroup>> {
    let rows = sqlx::query(&format!("{SELECT} ORDER BY g.position, g.created_at")).fetch_all(&mut **tx).await?;
    Ok(rows.iter().map(row).collect())
}

pub async fn get(tx: &mut Tx, id: Uuid) -> Result<Option<AccountGroup>> {
    let r = sqlx::query(&format!("{SELECT} WHERE g.id = $1")).bind(id).fetch_optional(&mut **tx).await?;
    Ok(r.as_ref().map(row))
}

/// SQL condition on `messages m`: the message is from or to `address` of the
/// account, as with an address in a group.
pub fn address_filter(account: Uuid, address: &str) -> String {
    // As hex, so that nothing in it can end the string.
    let hex: String = address.trim().to_lowercase().bytes().map(|b| format!("{b:02x}")).collect();
    let a = format!("convert_from(decode('{hex}', 'hex'), 'UTF8')");
    format!(
        "(m.account_id = '{account}' AND mm_names(ARRAY[{a}],
             ARRAY(SELECT o.email FROM own_addresses o WHERE o.account_id = '{account}' AND o.email <> {a}),
             (SELECT lower(x.email) = {a} FROM accounts x WHERE x.id = '{account}'),
             m.from_addr, m.to_addrs || m.cc_addrs || m.bcc_addrs))"
    )
}

/// `ids` without duplicates and without ids that are not the user's accounts.
pub(crate) async fn own_accounts(tx: &mut Tx, ids: &[Uuid]) -> Result<Vec<Uuid>> {
    let existing: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM accounts WHERE id = ANY($1)").bind(ids).fetch_all(&mut **tx).await?;
    let mut out = Vec::new();
    for id in ids {
        if existing.contains(id) && !out.contains(id) {
            out.push(*id);
        }
    }
    Ok(out)
}

/// `list` in lower case, without repeats, addresses that are not the
/// account's, and accounts that are there as a `whole`.
pub async fn own_addresses(tx: &mut Tx, whole: &[Uuid], list: &[GroupAddress]) -> Result<Vec<GroupAddress>> {
    let own: Vec<(Uuid, String)> = sqlx::query_as("SELECT account_id, email FROM own_addresses").fetch_all(&mut **tx).await?;
    let mut out: Vec<GroupAddress> = Vec::new();
    for a in list {
        let a = GroupAddress { account_id: a.account_id, address: a.address.trim().to_lowercase() };
        let known = own.iter().any(|(id, e)| *id == a.account_id && *e == a.address);
        if known && !whole.contains(&a.account_id) && !out.contains(&a) {
            out.push(a);
        }
    }
    Ok(out)
}

/// The user's address that a message is for or from; the main one of its
/// account when it names none.
pub async fn address_of(tx: &mut Tx, id: MessageId) -> Result<GroupAddress> {
    let row: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT m.account_id, (mm_own(array_prepend(lower(a.email), a.aliases), m.from_addr, m.to_addrs || m.cc_addrs || m.bcc_addrs))[1]
         FROM messages m JOIN accounts a ON a.id = m.account_id WHERE m.id = $1",
    )
    .bind(id.0)
    .fetch_optional(&mut **tx)
    .await?;
    row.map(|(account_id, address)| GroupAddress { account_id, address }).ok_or(StoreError::NotFound)
}

fn name_taken(e: sqlx::Error) -> StoreError {
    match &e {
        sqlx::Error::Database(d) if d.code().as_deref() == Some("23505") => StoreError::Conflict("group_name_taken".into()),
        _ => e.into(),
    }
}

pub async fn create(tx: &mut Tx, user: UserId, name: &str, account_ids: &[Uuid], addresses: &[GroupAddress]) -> Result<AccountGroup> {
    let ids = own_accounts(tx, account_ids).await?;
    let addresses = own_addresses(tx, &ids, addresses).await?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO account_groups (id, user_id, name, account_ids, addresses, position)
         VALUES ($1, $2, $3, $4, $5, (SELECT coalesce(max(position) + 1, 0) FROM account_groups))",
    )
    .bind(id)
    .bind(user.0)
    .bind(name)
    .bind(&ids)
    .bind(sqlx::types::Json(&addresses))
    .execute(&mut **tx)
    .await
    .map_err(name_taken)?;
    Ok(AccountGroup { id, name: name.to_string(), account_ids: ids, addresses })
}

/// `addresses` None: as they are.
pub async fn update(
    tx: &mut Tx,
    id: Uuid,
    name: &str,
    account_ids: &[Uuid],
    addresses: Option<&[GroupAddress]>,
) -> Result<Option<AccountGroup>> {
    let Some(old) = get(tx, id).await? else { return Ok(None) };
    let ids = own_accounts(tx, account_ids).await?;
    let addresses = own_addresses(tx, &ids, addresses.unwrap_or(&old.addresses)).await?;
    let n = sqlx::query("UPDATE account_groups SET name = $2, account_ids = $3, addresses = $4 WHERE id = $1")
        .bind(id)
        .bind(name)
        .bind(&ids)
        .bind(sqlx::types::Json(&addresses))
        .execute(&mut **tx)
        .await
        .map_err(name_taken)?
        .rows_affected();
    let user = sqlx::query_scalar("SELECT user_id FROM account_groups WHERE id = $1").bind(id).fetch_one(&mut **tx).await?;
    crate::saved_queries::renamed(tx, UserId(user), crate::saved_queries::Named::Group, &[(old.name, name.to_string())]).await?;
    Ok((n > 0).then(|| AccountGroup { id, name: name.to_string(), account_ids: ids, addresses }))
}

/// Sets the drawer order: `ids` first to last; groups not listed keep theirs after them.
pub async fn reorder(tx: &mut Tx, ids: &[Uuid]) -> Result<()> {
    sqlx::query(
        "UPDATE account_groups g SET position = u.o - 1
         FROM unnest($1::uuid[]) WITH ORDINALITY AS u(id, o) WHERE g.id = u.id",
    )
    .bind(ids)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn delete(tx: &mut Tx, id: Uuid) -> Result<bool> {
    let n = sqlx::query("DELETE FROM account_groups WHERE id = $1").bind(id).execute(&mut **tx).await?.rows_affected();
    Ok(n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts;
    use crate::users::{NewUser, Role};
    use mailmux_core::ProviderKind;

    async fn user(store: &crate::Store) -> UserId {
        let email = format!("grp{}@example.com", Uuid::new_v4());
        store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "U", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap()
            .id
    }

    #[tokio::test]
    #[ignore = "needs Postgres"]
    async fn groups_keep_only_own_live_accounts() {
        let store = crate::testutil::store().await;
        let a = user(&store).await;
        let b = user(&store).await;

        let mut tx = store.user_tx(b).await.unwrap();
        let foreign = accounts::create_account(&mut tx, b, ProviderKind::Imap, "b@example.com", "", b"c").await.unwrap();
        tx.commit().await.unwrap();

        let mut tx = store.user_tx(a).await.unwrap();
        let x = accounts::create_account(&mut tx, a, ProviderKind::Imap, "x@example.com", "", b"c").await.unwrap();
        let y = accounts::create_account(&mut tx, a, ProviderKind::Imap, "y@example.com", "", b"c").await.unwrap();
        let g = create(&mut tx, a, "Work", &[y.id.0, foreign.id.0, x.id.0, y.id.0], &[]).await.unwrap();
        assert_eq!(g.account_ids, vec![y.id.0, x.id.0]);
        tx.commit().await.unwrap();

        let mut tx = store.user_tx(a).await.unwrap();
        assert!(matches!(create(&mut tx, a, "work", &[], &[]).await, Err(StoreError::Conflict(_))));
        drop(tx);

        let mut tx = store.user_tx(a).await.unwrap();
        let home = create(&mut tx, a, "Home", &[x.id.0], &[]).await.unwrap();
        assert_eq!(list(&mut tx).await.unwrap().iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Work", "Home"]);
        reorder(&mut tx, &[home.id, g.id]).await.unwrap();
        assert_eq!(list(&mut tx).await.unwrap()[0].id, home.id);
        sqlx::query("DELETE FROM accounts WHERE id = $1").bind(y.id.0).execute(&mut *tx).await.unwrap();
        assert_eq!(get(&mut tx, g.id).await.unwrap().unwrap().account_ids, vec![x.id.0]);
        let renamed = update(&mut tx, g.id, "Office", &[x.id.0], None).await.unwrap().unwrap();
        assert_eq!(renamed.name, "Office");
        tx.commit().await.unwrap();

        let mut tx = store.user_tx(b).await.unwrap();
        assert!(list(&mut tx).await.unwrap().is_empty());
        assert!(!delete(&mut tx, g.id).await.unwrap());
        tx.commit().await.unwrap();

        let mut tx = store.user_tx(a).await.unwrap();
        assert!(delete(&mut tx, g.id).await.unwrap());
        assert!(get(&mut tx, g.id).await.unwrap().is_none());
    }

    #[tokio::test]
    #[ignore = "needs Postgres"]
    async fn a_group_can_hold_single_addresses() {
        use crate::messages::{self, NewMessage, ThreadQuery};
        use mailmux_core::{MailboxRole, RemoteMailbox};

        let store = crate::testutil::store().await;
        let u = user(&store).await;
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = accounts::create_account(&mut tx, u, ProviderKind::Imap, "Me@example.com", "", b"c").await.unwrap();
        let other = accounts::create_account(&mut tx, u, ProviderKind::Imap, "z@example.com", "", b"c").await.unwrap();
        accounts::set_aliases(&mut tx, acc.id, &["shop@example.com".into(), "club@example.com".into()], &Default::default()).await.unwrap();
        tx.commit().await.unwrap();

        let inbox = || RemoteMailbox { remote_id: "INBOX".into(), name: "INBOX".into(), role: MailboxRole::Inbox, delimiter: None, selectable: true };
        let mut tx = store.user_tx(u).await.unwrap();
        accounts::sync_mailboxes(&mut tx, u, acc.id, &[inbox()]).await.unwrap();
        accounts::sync_mailboxes(&mut tx, u, other.id, &[inbox()]).await.unwrap();
        for (i, (account, subject, from, to)) in [
            (acc.id, "to me", "a@x.example", "me@example.com"),
            (acc.id, "me tag", "a@x.example", "me+news@example.com"),
            (acc.id, "list", "a@x.example", "list@x.example"),
            (acc.id, "to shop", "a@x.example", "Shop@example.com"),
            (acc.id, "shop tag", "a@x.example", "shop+5@example.com"),
            (acc.id, "from shop", "Shop@example.com", "a@x.example"),
            (acc.id, "both", "me@example.com", "shop@example.com"),
            (acc.id, "to club", "a@x.example", "club@example.com"),
            (other.id, "to z", "a@x.example", "z@example.com"),
        ].into_iter().enumerate() {
            let m = NewMessage {
                blob_hash: format!("{u}{i}"),
                subject: subject.into(),
                normalized_subject: subject.into(),
                from_addr: from.into(),
                to_addrs: vec![to.into()],
                date: Some(chrono::Utc::now()),
                ..Default::default()
            };
            let r = messages::ingest(&mut tx, u, account, &format!("INBOX/{i}"), &["INBOX".into()], &Default::default(), &m).await.unwrap();
            let t = mailmux_core::ThreadId::new();
            messages::assign_thread(&mut tx, u, r.message_id, t).await.unwrap();
            messages::refresh_thread(&mut tx, u, t).await.unwrap();
        }
        tx.commit().await.unwrap();

        let one = |a: &str| GroupAddress { account_id: acc.id.0, address: a.into() };
        let mut tx = store.user_tx(u).await.unwrap();
        let g = create(&mut tx, u, "Shop", &[], &[one("Shop@example.com"), one("shop@example.com"), one("no@example.com")]).await.unwrap();
        assert_eq!(g.addresses, [one("shop@example.com")]);
        assert_eq!(get(&mut tx, g.id).await.unwrap().unwrap(), g);
        assert!(g.touches(acc.id.0) && !g.touches(other.id.0));

        async fn subjects(tx: &mut Tx, g: &AccountGroup) -> Vec<String> {
            let q = ThreadQuery { within: Some(&g.filter()), limit: 50, ..Default::default() };
            let mut s: Vec<_> = messages::list_threads(tx, &q).await.unwrap().into_iter().map(|t| t.subject).collect();
            s.sort();
            s
        }
        assert_eq!(subjects(&mut tx, &g).await, ["both", "from shop", "shop tag", "to shop"]);
        let main = create(&mut tx, u, "Main", &[], &[one("me@example.com")]).await.unwrap();
        assert_eq!(subjects(&mut tx, &main).await, ["both", "list", "me tag", "to me"]);
        let mixed = create(&mut tx, u, "Mixed", &[other.id.0], &[one("club@example.com")]).await.unwrap();
        assert_eq!(subjects(&mut tx, &mixed).await, ["to club", "to z"]);

        let unread = messages::unread_counts(&mut tx).await.unwrap().groups;
        assert_eq!([g.id, main.id, mixed.id].map(|i| unread.get(&i).copied().unwrap_or(0)), [4, 4, 2]);
        let by = messages::unread_counts(&mut tx).await.unwrap().addresses;
        assert_eq!(by.keys().collect::<Vec<_>>(), [&acc.id.0], "only accounts with several");
        let n = |a: &str| by[&acc.id.0].get(a).copied();
        assert_eq!([n("me@example.com"), n("shop@example.com"), n("club@example.com")], [Some(4), Some(4), Some(1)]);
        let q = address_filter(acc.id.0, " Club@example.com");
        let list = messages::list_threads(&mut tx, &ThreadQuery { within: Some(&q), limit: 50, ..Default::default() }).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].own, Some(GroupAddress { account_id: acc.id.0, address: "club@example.com".into() }));
        let odd = address_filter(acc.id.0, "o'x\\@x.example");
        assert!(messages::list_threads(&mut tx, &ThreadQuery { within: Some(&odd), limit: 50, ..Default::default() }).await.unwrap().is_empty());
        // Emptying a folder of the group leaves the account's other mail.
        let all = messages::in_role(&mut tx, &[acc.id], None, "inbox", 50).await.unwrap().len();
        let some = messages::in_role(&mut tx, &[acc.id], Some(&g.filter()), "inbox", 50).await.unwrap().len();
        assert_eq!((all, some), (8, 4));

        // The whole account takes in its addresses; an older app that does
        // not know addresses leaves them alone.
        assert_eq!(update(&mut tx, g.id, "Shops", &[], None).await.unwrap().unwrap().addresses, g.addresses);
        assert!(update(&mut tx, main.id, "Main", &[acc.id.0], Some(&main.addresses)).await.unwrap().unwrap().addresses.is_empty());
        // An address the account no longer has.
        accounts::set_aliases(&mut tx, acc.id, &["club@example.com".into()], &Default::default()).await.unwrap();
        let g = get(&mut tx, g.id).await.unwrap().unwrap();
        assert!(g.addresses.is_empty());
        assert!(subjects(&mut tx, &g).await.is_empty());
        tx.commit().await.unwrap();
    }
}
