//! CardDAV sources: address books on a server, read into the contacts.
//! One way only. What the user changes here wins over the server: a name
//! they chose stays, an address they removed stays removed.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Utc};
use mailmux_core::UserId;
use serde::Serialize;
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, StoreError, Tx};

#[derive(Debug, Clone, Serialize)]
pub struct Source {
    pub id: Uuid,
    #[serde(skip)]
    pub user: UserId,
    pub url: String,
    pub username: String,
    #[serde(skip)]
    pub password_enc: Vec<u8>,
    #[serde(skip)]
    pub fingerprint: Option<String>,
    pub error: Option<String>,
    /// Last successful sync.
    pub synced_at: Option<DateTime<Utc>>,
    /// Addresses the source held then.
    pub contacts: i64,
}

const COLS: &str = "id, user_id, url, username, password_enc, fingerprint, error, synced_at,
    (SELECT count(*) FROM carddav_entries e WHERE e.source_id = carddav_sources.id) AS contacts";

fn row(r: &sqlx::postgres::PgRow) -> Source {
    Source {
        id: r.get("id"),
        user: UserId(r.get("user_id")),
        url: r.get("url"),
        username: r.get("username"),
        password_enc: r.get("password_enc"),
        fingerprint: r.get("fingerprint"),
        error: r.get("error"),
        synced_at: r.get("synced_at"),
        contacts: r.get("contacts"),
    }
}

pub async fn list(tx: &mut Tx) -> Result<Vec<Source>> {
    let rows = sqlx::query(&format!("SELECT {COLS} FROM carddav_sources ORDER BY created_at, id")).fetch_all(&mut **tx).await?;
    Ok(rows.iter().map(row).collect())
}

pub async fn get(tx: &mut Tx, id: Uuid) -> Result<Source> {
    let r = sqlx::query(&format!("SELECT {COLS} FROM carddav_sources WHERE id = $1")).bind(id).fetch_optional(&mut **tx).await?;
    r.as_ref().map(row).ok_or(StoreError::NotFound)
}

/// Adds a source, or replaces the password of the one with this address
/// and user name (and clears its error, so it syncs again).
pub async fn put(tx: &mut Tx, user: UserId, url: &str, username: &str, password_enc: &[u8]) -> Result<Uuid> {
    Ok(sqlx::query_scalar(
        "INSERT INTO carddav_sources (id, user_id, url, username, password_enc) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (user_id, url, username) DO UPDATE SET
             password_enc = excluded.password_enc, error = NULL, fingerprint = NULL
         RETURNING id",
    )
    .bind(Uuid::now_v7())
    .bind(user.0)
    .bind(url)
    .bind(username)
    .bind(password_enc)
    .fetch_one(&mut **tx)
    .await?)
}

/// Sources to sync now (system transaction): every six hours, or hourly
/// after a failure. A refused sign-in waits for the user, so a changed
/// password does not lock their account.
pub async fn due(tx: &mut Tx) -> Result<Vec<Source>> {
    let rows = sqlx::query(&format!(
        "SELECT {COLS} FROM carddav_sources
         WHERE error IS DISTINCT FROM 'carddav_auth'
           AND (checked_at IS NULL
                OR checked_at < now() - CASE WHEN error IS NULL THEN interval '6 hours' ELSE interval '1 hour' END)
         ORDER BY checked_at NULLS FIRST LIMIT 50"
    ))
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.iter().map(row).collect())
}

/// Records a sync that failed (`error`) or found nothing new (`None`).
pub async fn checked(tx: &mut Tx, id: Uuid, error: Option<&str>) -> Result<()> {
    sqlx::query(
        "UPDATE carddav_sources SET checked_at = now(), error = $2,
             synced_at = CASE WHEN $2::text IS NULL THEN now() ELSE synced_at END
         WHERE id = $1",
    )
    .bind(id)
    .bind(error)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

struct Entry {
    name: String,
    owned: bool,
}

async fn entries(tx: &mut Tx, id: Uuid) -> Result<HashMap<String, Entry>> {
    let rows = sqlx::query("SELECT email, name, owned FROM carddav_entries WHERE source_id = $1").bind(id).fetch_all(&mut **tx).await?;
    Ok(rows.iter().map(|r| (r.get("email"), Entry { name: r.get("name"), owned: r.get("owned") })).collect())
}

/// Brings the contacts in line with what the source holds now: lowercase
/// address to name ("" when the card has none). User transaction.
pub async fn apply(tx: &mut Tx, user: UserId, id: Uuid, now: &BTreeMap<String, String>, fingerprint: Option<&str>) -> Result<()> {
    // One sync of a source at a time, and none after it is removed.
    let there = sqlx::query("SELECT 1 FROM carddav_sources WHERE id = $1 FOR UPDATE").bind(id).fetch_optional(&mut **tx).await?;
    if there.is_none() {
        return Err(StoreError::NotFound);
    }
    let before = entries(tx, id).await?;
    for (email, name) in now {
        let old = before.get(email);
        if old.is_some_and(|o| o.name == *name) {
            continue;
        }
        let owned = add(tx, user, email, name, old).await?;
        sqlx::query(
            "INSERT INTO carddav_entries (source_id, user_id, email, name, owned) VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (source_id, email) DO UPDATE SET name = excluded.name, owned = excluded.owned",
        )
        .bind(id)
        .bind(user.0)
        .bind(email)
        .bind(name)
        .bind(owned)
        .execute(&mut **tx)
        .await?;
    }
    for (email, old) in &before {
        if !now.contains_key(email) {
            release(tx, id, email, old).await?;
        }
    }
    sqlx::query("UPDATE carddav_sources SET fingerprint = $2, error = NULL, checked_at = now(), synced_at = now() WHERE id = $1")
        .bind(id)
        .bind(fingerprint)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Saves one address under the server's name; returns whether the source
/// is why it is saved.
async fn add(tx: &mut Tx, user: UserId, email: &str, name: &str, old: Option<&Entry>) -> Result<bool> {
    let cur = sqlx::query("SELECT name, saved, hidden, name_locked FROM contacts WHERE email = $1 FOR UPDATE")
        .bind(email)
        .fetch_optional(&mut **tx)
        .await?;
    let Some(cur) = cur else {
        sqlx::query("INSERT INTO contacts (user_id, email, name, saved, name_locked) VALUES ($1, $2, $3, true, $3 <> '')")
            .bind(user.0)
            .bind(email)
            .bind(name)
            .execute(&mut **tx)
            .await?;
        return Ok(true);
    };
    let (cur_name, saved, hidden): (String, bool, bool) = (cur.get("name"), cur.get("saved"), cur.get("hidden"));
    let user_named = cur.get::<bool, _>("name_locked") && old.is_none_or(|o| o.name != cur_name);
    let save = old.is_none() && !saved && !hidden;
    sqlx::query(
        "UPDATE contacts SET saved = saved OR $2,
             name = CASE WHEN $3 AND $4 <> '' THEN $4 ELSE name END,
             name_locked = CASE WHEN $3 THEN $4 <> '' ELSE name_locked END
         WHERE email = $1",
    )
    .bind(email)
    .bind(save)
    .bind(!user_named && !hidden)
    .bind(name)
    .execute(&mut **tx)
    .await?;
    Ok(save || old.is_some_and(|o| o.owned))
}

/// The source no longer holds an address: its contact goes back to what
/// mail knows of it, unless the user had saved or renamed it, or another
/// source has it too.
async fn release(tx: &mut Tx, id: Uuid, email: &str, old: &Entry) -> Result<()> {
    sqlx::query("DELETE FROM carddav_entries WHERE source_id = $1 AND email = $2").bind(id).bind(email).execute(&mut **tx).await?;
    if !old.owned {
        return Ok(());
    }
    let heir = sqlx::query(
        "UPDATE carddav_entries SET owned = true WHERE email = $1
           AND source_id = (SELECT source_id FROM carddav_entries WHERE email = $1 ORDER BY source_id LIMIT 1)",
    )
    .bind(email)
    .execute(&mut **tx)
    .await?;
    if heir.rows_affected() > 0 {
        return Ok(());
    }
    const OURS: &str = "email = $1 AND saved AND NOT hidden AND NOT (name_locked AND name <> $2)";
    sqlx::query(&format!("DELETE FROM contacts WHERE {OURS} AND sent_count = 0 AND recv_count = 0"))
        .bind(email)
        .bind(&old.name)
        .execute(&mut **tx)
        .await?;
    sqlx::query(&format!("UPDATE contacts SET saved = false, name_locked = false WHERE {OURS}"))
        .bind(email)
        .bind(&old.name)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Forgets a source and the contacts that were only saved because of it.
pub async fn delete(tx: &mut Tx, id: Uuid) -> Result<()> {
    let there = sqlx::query("SELECT 1 FROM carddav_sources WHERE id = $1 FOR UPDATE").bind(id).fetch_optional(&mut **tx).await?;
    if there.is_none() {
        return Err(StoreError::NotFound);
    }
    for (email, old) in &entries(tx, id).await? {
        release(tx, id, email, old).await?;
    }
    sqlx::query("DELETE FROM carddav_sources WHERE id = $1").bind(id).execute(&mut **tx).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contacts;
    use crate::users::{NewUser, Role};

    fn cards(list: &[(&str, &str)]) -> BTreeMap<String, String> {
        list.iter().map(|(e, n)| (e.to_string(), n.to_string())).collect()
    }

    #[tokio::test]
    #[ignore]
    async fn the_users_own_changes_win() {
        let store = crate::testutil::store().await;
        let email = format!("d{}@example.com", Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "U", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap();
        let mut tx = store.user_tx(u.id).await.unwrap();
        let book = |l: Vec<contacts::Contact>| l.into_iter().map(|c| format!("{}={}", c.email, c.name)).collect::<Vec<_>>().join(" ");
        contacts::save(&mut tx, u.id, "mine@x.example", "Mine").await.unwrap();
        contacts::hide(&mut tx, u.id, "gone@x.example").await.unwrap();

        let a = put(&mut tx, u.id, "https://dav.example/", "u", b"p1").await.unwrap();
        assert_eq!(put(&mut tx, u.id, "https://dav.example/", "u", b"p2").await.unwrap(), a);
        let b = put(&mut tx, u.id, "https://other.example/", "u", b"p").await.unwrap();
        let first = cards(&[("anna@x.example", "Anna"), ("bob@x.example", "Bob"), ("gone@x.example", "G"), ("mine@x.example", "Theirs"), ("two@x.example", "Two")]);
        apply(&mut tx, u.id, a, &first, Some("1")).await.unwrap();
        apply(&mut tx, u.id, b, &cards(&[("two@x.example", "Two")]), None).await.unwrap();
        assert_eq!(
            book(contacts::book(&mut tx, "", contacts::Book::Saved, 100, 0).await.unwrap()),
            "anna@x.example=Anna bob@x.example=Bob mine@x.example=Mine two@x.example=Two"
        );
        let s = get(&mut tx, a).await.unwrap();
        assert_eq!((s.contacts, s.fingerprint.as_deref(), s.error), (5, Some("1"), None));

        // The user renames Bob; the server renames both.
        contacts::save(&mut tx, u.id, "bob@x.example", "Bobby").await.unwrap();
        let mut second = first.clone();
        second.insert("anna@x.example".into(), "Anna Rossi".into());
        second.insert("bob@x.example".into(), "Robert".into());
        apply(&mut tx, u.id, a, &second, Some("2")).await.unwrap();
        assert_eq!(
            book(contacts::book(&mut tx, "", contacts::Book::Saved, 100, 0).await.unwrap()),
            "anna@x.example=Anna Rossi bob@x.example=Bobby mine@x.example=Mine two@x.example=Two"
        );

        // The server drops Anna; then the source goes. What the user saved
        // or named stays, and so does what the other source holds.
        second.remove("anna@x.example");
        apply(&mut tx, u.id, a, &second, Some("3")).await.unwrap();
        assert!(contacts::book(&mut tx, "anna", contacts::Book::Everyone, 100, 0).await.unwrap().is_empty());
        delete(&mut tx, a).await.unwrap();
        assert_eq!(book(contacts::book(&mut tx, "", contacts::Book::Everyone, 100, 0).await.unwrap()), "bob@x.example=Bobby mine@x.example=Mine two@x.example=Two");
        delete(&mut tx, b).await.unwrap();
        assert_eq!(book(contacts::book(&mut tx, "", contacts::Book::Everyone, 100, 0).await.unwrap()), "bob@x.example=Bobby mine@x.example=Mine");
        assert!(matches!(apply(&mut tx, u.id, a, &first, None).await, Err(StoreError::NotFound)));

        // A refused sign-in waits for the user; other failures do not.
        let c = put(&mut tx, u.id, "https://dav.example/", "u", b"p").await.unwrap();
        checked(&mut tx, c, Some("carddav_auth")).await.unwrap();
        tx.commit().await.unwrap();
        let mut sys = store.system_tx().await.unwrap();
        sqlx::query("UPDATE carddav_sources SET checked_at = now() - interval '2 hours' WHERE id = $1").bind(c).execute(&mut *sys).await.unwrap();
        assert!(!due(&mut sys).await.unwrap().iter().any(|s| s.id == c));
        checked(&mut sys, c, Some("carddav_unreachable")).await.unwrap();
        sqlx::query("UPDATE carddav_sources SET checked_at = now() - interval '2 hours' WHERE id = $1").bind(c).execute(&mut *sys).await.unwrap();
        assert!(due(&mut sys).await.unwrap().iter().any(|s| s.id == c));
        delete(&mut sys, c).await.unwrap();
        sys.commit().await.unwrap();
    }
}
