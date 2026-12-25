//! CardDAV sources: address books on a server, read into the contacts.
//! What the user changes here wins over the server: a name they chose
//! stays, an address they removed stays removed. The server only learns of
//! new contacts, names and further addresses when the user asked for it
//! (`write_back`); nothing is ever deleted there.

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
    /// Changes made here are written to the server.
    pub write_back: bool,
}

/// Something the user changed that a source does not know yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// An address on the card to change; none for a new card.
    pub card: Option<String>,
    /// The name to give it.
    pub name: Option<String>,
    /// Addresses to add.
    pub add: Vec<String>,
}

const COLS: &str = "id, user_id, url, username, password_enc, fingerprint, error, synced_at,
    coalesce(write_back, false) AS write_back,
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
        write_back: r.get("write_back"),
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

/// Turns writing to the server on or off. Turned on, it syncs next.
pub async fn set_write_back(tx: &mut Tx, id: Uuid, on: bool) -> Result<()> {
    let r = sqlx::query("UPDATE carddav_sources SET write_back = $2 WHERE id = $1").bind(id).bind(on).execute(&mut **tx).await?;
    if r.rows_affected() == 0 { Err(StoreError::NotFound) } else { Ok(()) }
}

/// The user's sources that take changes are due at once. Returns whether
/// there are any. User transaction.
pub async fn hurry(tx: &mut Tx) -> Result<bool> {
    let r = sqlx::query("UPDATE carddav_sources SET checked_at = NULL WHERE write_back").execute(&mut **tx).await?;
    Ok(r.rows_affected() > 0)
}

/// What a source has yet to be told: names the user chose, addresses they
/// joined to a contact it holds, and saved contacts no source holds (told
/// to the oldest source that takes changes). User transaction.
pub async fn changes(tx: &mut Tx, id: Uuid) -> Result<Vec<Change>> {
    let first: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM carddav_sources WHERE write_back ORDER BY created_at, id LIMIT 1").fetch_optional(&mut **tx).await?;
    let rows = sqlx::query(
        "SELECT c.email, coalesce(c.main, c.email) AS person, c.name, c.saved, c.name_locked, e.name AS there,
                EXISTS (SELECT 1 FROM carddav_entries o WHERE o.email = c.email AND o.source_id <> $1) AS elsewhere
         FROM contacts c LEFT JOIN carddav_entries e ON e.source_id = $1 AND e.email = c.email
         WHERE NOT c.hidden AND (c.saved OR c.main IS NOT NULL OR e.email IS NOT NULL
               OR EXISTS (SELECT 1 FROM contacts o WHERE o.main = c.email AND NOT o.hidden))
         ORDER BY person, c.main IS NOT NULL, c.email",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    let mut out = Vec::new();
    for person in rows.chunk_by(|a, b| a.get::<&str, _>("person") == b.get::<&str, _>("person")) {
        let main = &person[0];
        // Listed under someone who is hidden: a contact of its own.
        if main.get::<&str, _>("email") != main.get::<&str, _>("person") {
            continue;
        }
        let name = main.get::<&str, _>("name").split_whitespace().collect::<Vec<_>>().join(" ");
        let email = |r: &sqlx::postgres::PgRow| r.get::<String, _>("email");
        let there = |r: &sqlx::postgres::PgRow| r.get::<Option<String>, _>("there");
        let elsewhere = |r: &sqlx::postgres::PgRow| r.get::<bool, _>("elsewhere");
        let add: Vec<String> = person.iter().filter(|r| there(r).is_none() && !elsewhere(r)).map(email).collect();
        match person.iter().find(|r| there(r).is_some()) {
            Some(held) => {
                let renamed = main.get::<bool, _>("name_locked") && !name.is_empty() && there(main).is_some_and(|t| t != name);
                if renamed || !add.is_empty() {
                    out.push(Change { card: Some(email(held)), name: renamed.then_some(name), add });
                }
            }
            None => {
                let new = first == Some(id) && main.get::<bool, _>("saved") && !name.is_empty() && !person.iter().any(elsewhere);
                if new {
                    out.push(Change { card: None, name: Some(name), add });
                }
            }
        }
    }
    Ok(out)
}

/// A change was written to the source's server.
pub async fn written(tx: &mut Tx, user: UserId, id: Uuid, change: &Change) -> Result<()> {
    if let (Some(card), Some(name)) = (&change.card, &change.name) {
        // The name is the user's own: it stays should the source go.
        sqlx::query("UPDATE carddav_entries SET name = $3, owned = false WHERE source_id = $1 AND email = $2")
            .bind(id)
            .bind(card)
            .bind(name)
            .execute(&mut **tx)
            .await?;
    }
    sqlx::query(
        "INSERT INTO carddav_entries (source_id, user_id, email, name, owned)
         SELECT $1, $2, a, coalesce($4, (SELECT name FROM carddav_entries WHERE source_id = $1 AND email = $5), ''), false
         FROM unnest($3::text[]) a
         ON CONFLICT (source_id, email) DO UPDATE SET name = excluded.name",
    )
    .bind(id)
    .bind(user.0)
    .bind(&change.add)
    .bind(&change.name)
    .bind(&change.card)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Syncs the source again at the next chance.
pub async fn again(tx: &mut Tx, id: Uuid) -> Result<()> {
    sqlx::query("UPDATE carddav_sources SET checked_at = NULL WHERE id = $1").bind(id).execute(&mut **tx).await?;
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
    let two_way: Option<bool> = sqlx::query_scalar("SELECT coalesce(write_back, false) FROM carddav_sources WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;
    let two_way = two_way.ok_or(StoreError::NotFound)?;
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
            if two_way {
                // Deleted there is deleted here, or it would be added again.
                release(tx, id, email, &Entry { name: old.name.clone(), owned: true }).await?;
                sqlx::query("UPDATE contacts SET main = NULL WHERE email = $1 AND main IS NOT NULL").bind(email).execute(&mut **tx).await?;
            } else {
                release(tx, id, email, old).await?;
            }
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

    async fn two_ways(tx: &mut Tx, u: UserId) {
        let id = put(tx, u, "https://two.example/", "u", b"p").await.unwrap();
        let other = put(tx, u, "https://three.example/", "u", b"p").await.unwrap();
        let there = [("ann@y.example", "Ann"), ("ben@y.example", "Ben"), ("cat@y.example", "Cat")];
        apply(tx, u, id, &cards(&there), None).await.unwrap();
        assert!(!hurry(tx).await.unwrap());
        set_write_back(tx, id, true).await.unwrap();
        set_write_back(tx, other, true).await.unwrap();
        assert!(hurry(tx).await.unwrap());
        // From the first half of the test.
        contacts::hide(tx, u, "mine@x.example").await.unwrap();
        contacts::hide(tx, u, "bob@x.example").await.unwrap();
        contacts::hide(tx, u, "two@x.example").await.unwrap();
        assert_eq!(changes(tx, id).await.unwrap(), []);

        contacts::save(tx, u, "ann@y.example", "Ann  Lee").await.unwrap();
        contacts::set_others(tx, u, "ben@y.example", &["ben@home.example".into()]).await.unwrap();
        contacts::save(tx, u, "new@y.example", "New").await.unwrap();
        contacts::set_others(tx, u, "new@y.example", &["new@home.example".into()]).await.unwrap();
        contacts::save(tx, u, "nameless@y.example", "").await.unwrap();
        contacts::hide(tx, u, "cat@y.example").await.unwrap();
        let list = changes(tx, id).await.unwrap();
        let s = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            list,
            [
                Change { card: Some("ann@y.example".into()), name: Some("Ann Lee".into()), add: vec![] },
                Change { card: Some("ben@y.example".into()), name: None, add: s(&["ben@home.example"]) },
                Change { card: None, name: Some("New".into()), add: s(&["new@y.example", "new@home.example"]) },
            ]
        );
        // New contacts go to one server only.
        assert_eq!(changes(tx, other).await.unwrap(), []);
        for c in &list {
            written(tx, u, id, c).await.unwrap();
        }
        assert_eq!(changes(tx, id).await.unwrap(), []);

        // Deleted on the server: gone here too, not written again.
        let left = [("ann@y.example", "Ann Lee"), ("ben@y.example", "Ben"), ("cat@y.example", "Cat")];
        apply(tx, u, id, &cards(&left), None).await.unwrap();
        assert_eq!(changes(tx, id).await.unwrap(), []);
        assert!(contacts::others(tx, "ben@y.example").await.unwrap().is_empty());
        let saved = contacts::book(tx, "y.example", contacts::Book::Saved, 100, 0).await.unwrap();
        assert_eq!(saved.iter().map(|c| c.email.as_str()).collect::<Vec<_>>(), ["ann@y.example", "ben@y.example", "nameless@y.example"]);

        // The name the user chose outlives the source.
        delete(tx, id).await.unwrap();
        delete(tx, other).await.unwrap();
        let saved = contacts::book(tx, "y.example", contacts::Book::Saved, 100, 0).await.unwrap();
        assert_eq!(saved.iter().map(|c| c.email.as_str()).collect::<Vec<_>>(), ["ann@y.example", "nameless@y.example"]);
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

        two_ways(&mut tx, u.id).await;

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
