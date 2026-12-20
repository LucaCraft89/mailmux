//! Contact groups (distribution lists): a name for a set of addresses,
//! expanded into recipients when the user writes to it.

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::Serialize;
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, StoreError, Tx};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ContactGroup {
    pub id: Uuid,
    pub name: String,
    /// Lowercase addresses, each once, in the order the user gave them.
    pub members: Vec<String>,
    pub updated_at: DateTime<Utc>,
}

fn row(r: &sqlx::postgres::PgRow) -> ContactGroup {
    ContactGroup { id: r.get("id"), name: r.get("name"), members: r.get("members"), updated_at: r.get("updated_at") }
}

/// Lowercases, trims and drops repeats and empties, keeping order.
pub fn normalize_members(members: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(members.len());
    for m in members {
        let m = m.trim().to_lowercase();
        if !m.is_empty() && !out.contains(&m) {
            out.push(m);
        }
    }
    out
}

pub async fn list(tx: &mut Tx) -> Result<Vec<ContactGroup>> {
    let rows = sqlx::query("SELECT id, name, members, updated_at FROM contact_groups ORDER BY lower(name), id")
        .fetch_all(&mut **tx)
        .await?;
    Ok(rows.iter().map(row).collect())
}

async fn name_taken(tx: &mut Tx, name: &str, except: Option<Uuid>) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM contact_groups WHERE lower(name) = lower($1) AND id IS DISTINCT FROM $2)",
    )
    .bind(name)
    .bind(except)
    .fetch_one(&mut **tx)
    .await?)
}

pub async fn create(tx: &mut Tx, user: UserId, name: &str, members: &[String]) -> Result<ContactGroup> {
    let name = name.trim();
    // Checked first: a failed insert would abort the caller's transaction.
    if name_taken(tx, name, None).await? {
        return Err(StoreError::Conflict("a group with this name exists".into()));
    }
    let r = sqlx::query(
        "INSERT INTO contact_groups (id, user_id, name, members) VALUES ($1, $2, $3, $4)
         RETURNING id, name, members, updated_at",
    )
    .bind(Uuid::now_v7())
    .bind(user.0)
    .bind(name)
    .bind(normalize_members(members))
    .fetch_one(&mut **tx)
    .await?;
    Ok(row(&r))
}

/// Renames a group or replaces its members; `None` leaves that part.
pub async fn update(tx: &mut Tx, id: Uuid, name: Option<&str>, members: Option<&[String]>) -> Result<ContactGroup> {
    let name = name.map(str::trim);
    if let Some(n) = name {
        if name_taken(tx, n, Some(id)).await? {
            return Err(StoreError::Conflict("a group with this name exists".into()));
        }
    }
    let r = sqlx::query(
        "UPDATE contact_groups SET name = coalesce($2, name), members = coalesce($3, members), updated_at = now()
         WHERE id = $1 RETURNING id, name, members, updated_at",
    )
    .bind(id)
    .bind(name)
    .bind(members.map(normalize_members))
    .fetch_optional(&mut **tx)
    .await?;
    r.as_ref().map(row).ok_or(StoreError::NotFound)
}

pub async fn delete(tx: &mut Tx, id: Uuid) -> Result<()> {
    let n = sqlx::query("DELETE FROM contact_groups WHERE id = $1").bind(id).execute(&mut **tx).await?.rows_affected();
    if n == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::{NewUser, Role};

    #[test]
    fn members_are_normalized() {
        let m = ["  A@x.example".to_string(), "b@x.example".into(), "a@X.example".into(), " ".into()];
        assert_eq!(normalize_members(&m), ["a@x.example", "b@x.example"]);
    }

    #[tokio::test]
    #[ignore = "needs MAILMUX_TEST_DATABASE_URL"]
    async fn groups_round_trip_and_stay_private() {
        let store = crate::testutil::store().await;
        let mk = |tag: &'static str| {
            let store = store.clone();
            async move {
                let email = format!("{tag}{}@example.com", uuid::Uuid::new_v4());
                store
                    .create_user(NewUser { id: UserId::new(), email: &email, display_name: "U", password_hash: None, role: Role::User, wrapped_dek: b"k" })
                    .await
                    .unwrap()
            }
        };
        let (u, other) = (mk("g").await, mk("h").await);
        let mut tx = store.user_tx(u.id).await.unwrap();
        let g = create(&mut tx, u.id, " Team ", &["B@x.example".into(), "a@x.example".into(), "b@x.example".into()]).await.unwrap();
        assert_eq!((g.name.as_str(), g.members.clone()), ("Team", vec!["b@x.example".to_string(), "a@x.example".into()]));
        assert!(matches!(create(&mut tx, u.id, "team", &[]).await, Err(StoreError::Conflict(_))));
        let g2 = create(&mut tx, u.id, "Family", &[]).await.unwrap();
        assert!(matches!(update(&mut tx, g2.id, Some("TEAM"), None).await, Err(StoreError::Conflict(_))));
        let g = update(&mut tx, g.id, Some("Team"), Some(&["c@x.example".into()])).await.unwrap();
        assert_eq!(g.members, ["c@x.example"]);
        let names: Vec<String> = list(&mut tx).await.unwrap().into_iter().map(|g| g.name).collect();
        assert_eq!(names, ["Family", "Team"]);
        tx.commit().await.unwrap();

        let mut tx = store.user_tx(other.id).await.unwrap();
        assert!(list(&mut tx).await.unwrap().is_empty());
        assert!(matches!(delete(&mut tx, g.id).await, Err(StoreError::NotFound)));
        tx.commit().await.unwrap();

        let mut tx = store.user_tx(u.id).await.unwrap();
        delete(&mut tx, g.id).await.unwrap();
        assert_eq!(list(&mut tx).await.unwrap().len(), 1);
    }
}
