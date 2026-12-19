//! Account groups (`account_groups`): named sets of accounts with their own
//! inbox view and a `group:` search operator.

use mailmux_core::UserId;
use serde::Serialize;
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, StoreError, Tx};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AccountGroup {
    pub id: Uuid,
    pub name: String,
    /// Members, in the order the user chose; accounts deleted since are left out.
    pub account_ids: Vec<Uuid>,
}

const SELECT: &str = "SELECT g.id, g.name,
        ARRAY(SELECT u.a FROM unnest(g.account_ids) WITH ORDINALITY AS u(a, o)
              WHERE EXISTS (SELECT 1 FROM accounts x WHERE x.id = u.a) ORDER BY u.o) AS account_ids
     FROM account_groups g";

fn row(r: &sqlx::postgres::PgRow) -> AccountGroup {
    AccountGroup { id: r.get("id"), name: r.get("name"), account_ids: r.get("account_ids") }
}

pub async fn list(tx: &mut Tx) -> Result<Vec<AccountGroup>> {
    let rows = sqlx::query(&format!("{SELECT} ORDER BY g.position, g.created_at")).fetch_all(&mut **tx).await?;
    Ok(rows.iter().map(row).collect())
}

pub async fn get(tx: &mut Tx, id: Uuid) -> Result<Option<AccountGroup>> {
    let r = sqlx::query(&format!("{SELECT} WHERE g.id = $1")).bind(id).fetch_optional(&mut **tx).await?;
    Ok(r.as_ref().map(row))
}

/// `ids` without duplicates and without ids that are not the user's accounts.
async fn own_accounts(tx: &mut Tx, ids: &[Uuid]) -> Result<Vec<Uuid>> {
    let existing: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM accounts WHERE id = ANY($1)").bind(ids).fetch_all(&mut **tx).await?;
    let mut out = Vec::new();
    for id in ids {
        if existing.contains(id) && !out.contains(id) {
            out.push(*id);
        }
    }
    Ok(out)
}

fn name_taken(e: sqlx::Error) -> StoreError {
    match &e {
        sqlx::Error::Database(d) if d.code().as_deref() == Some("23505") => StoreError::Conflict("group_name_taken".into()),
        _ => e.into(),
    }
}

pub async fn create(tx: &mut Tx, user: UserId, name: &str, account_ids: &[Uuid]) -> Result<AccountGroup> {
    let ids = own_accounts(tx, account_ids).await?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO account_groups (id, user_id, name, account_ids, position)
         VALUES ($1, $2, $3, $4, (SELECT coalesce(max(position) + 1, 0) FROM account_groups))",
    )
    .bind(id)
    .bind(user.0)
    .bind(name)
    .bind(&ids)
    .execute(&mut **tx)
    .await
    .map_err(name_taken)?;
    Ok(AccountGroup { id, name: name.to_string(), account_ids: ids })
}

pub async fn update(tx: &mut Tx, id: Uuid, name: &str, account_ids: &[Uuid]) -> Result<Option<AccountGroup>> {
    let ids = own_accounts(tx, account_ids).await?;
    let n = sqlx::query("UPDATE account_groups SET name = $2, account_ids = $3 WHERE id = $1")
        .bind(id)
        .bind(name)
        .bind(&ids)
        .execute(&mut **tx)
        .await
        .map_err(name_taken)?
        .rows_affected();
    Ok((n > 0).then(|| AccountGroup { id, name: name.to_string(), account_ids: ids }))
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
        let g = create(&mut tx, a, "Work", &[y.id.0, foreign.id.0, x.id.0, y.id.0]).await.unwrap();
        assert_eq!(g.account_ids, vec![y.id.0, x.id.0]);
        tx.commit().await.unwrap();

        let mut tx = store.user_tx(a).await.unwrap();
        assert!(matches!(create(&mut tx, a, "work", &[]).await, Err(StoreError::Conflict(_))));
        drop(tx);

        let mut tx = store.user_tx(a).await.unwrap();
        let home = create(&mut tx, a, "Home", &[x.id.0]).await.unwrap();
        assert_eq!(list(&mut tx).await.unwrap().iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Work", "Home"]);
        reorder(&mut tx, &[home.id, g.id]).await.unwrap();
        assert_eq!(list(&mut tx).await.unwrap()[0].id, home.id);
        sqlx::query("DELETE FROM accounts WHERE id = $1").bind(y.id.0).execute(&mut *tx).await.unwrap();
        assert_eq!(get(&mut tx, g.id).await.unwrap().unwrap().account_ids, vec![x.id.0]);
        let renamed = update(&mut tx, g.id, "Office", &[x.id.0]).await.unwrap().unwrap();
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
}
