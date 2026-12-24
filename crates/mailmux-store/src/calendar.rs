//! The CalDAV calendar that events from mail are added to.

use mailmux_core::UserId;
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::Row;

use crate::{Result, Tx};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Calendar {
    pub url: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Target {
    /// `caldav` or `google`.
    pub kind: String,
    pub url: String,
    pub username: String,
    #[serde(skip)]
    /// Google: the refresh token.
    pub password_enc: Vec<u8>,
    pub calendars: Vec<Calendar>,
    /// The chosen one's `url`.
    pub calendar: String,
}

pub async fn get(tx: &mut Tx, user: UserId) -> Result<Option<Target>> {
    let r = sqlx::query("SELECT * FROM calendar_targets WHERE user_id = $1").bind(user.0).fetch_optional(&mut **tx).await?;
    Ok(r.map(|r| Target {
        kind: r.get("kind"),
        url: r.get("url"),
        username: r.get("username"),
        password_enc: r.get("password_enc"),
        calendars: r.get::<Json<Vec<Calendar>>, _>("calendars").0,
        calendar: r.get("calendar"),
    }))
}

pub async fn put(tx: &mut Tx, user: UserId, t: &Target) -> Result<()> {
    sqlx::query(
        "INSERT INTO calendar_targets (user_id, url, username, password_enc, calendars, calendar, kind)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (user_id) DO UPDATE SET url = excluded.url, username = excluded.username,
             password_enc = excluded.password_enc, calendars = excluded.calendars, calendar = excluded.calendar,
             kind = excluded.kind",
    )
    .bind(user.0)
    .bind(&t.url)
    .bind(&t.username)
    .bind(&t.password_enc)
    .bind(Json(&t.calendars))
    .bind(&t.calendar)
    .bind(&t.kind)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn delete(tx: &mut Tx, user: UserId) -> Result<()> {
    sqlx::query("DELETE FROM calendar_targets WHERE user_id = $1").bind(user.0).execute(&mut **tx).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::{NewUser, Role};

    #[tokio::test]
    #[ignore = "needs postgres"]
    async fn one_calendar_per_user() {
        let store = crate::testutil::store().await;
        let mut users = Vec::new();
        for _ in 0..2 {
            let email = format!("cal{}@example.com", uuid::Uuid::new_v4());
            let new = NewUser { id: UserId::new(), email: &email, display_name: "", password_hash: None, role: Role::User, wrapped_dek: b"k" };
            users.push(store.create_user(new).await.unwrap().id);
        }
        let cal = |n: &str| Calendar { url: format!("https://x.example/{n}/"), name: n.into() };
        let mut t = Target {
            kind: "caldav".into(),
            url: "https://x.example/".into(),
            username: "u".into(),
            password_enc: vec![1],
            calendars: vec![cal("home"), cal("work")],
            calendar: cal("home").url,
        };
        let mut tx = store.user_tx(users[0]).await.unwrap();
        put(&mut tx, users[0], &t).await.unwrap();
        t.calendar = cal("work").url;
        t.kind = "google".into();
        put(&mut tx, users[0], &t).await.unwrap();
        tx.commit().await.unwrap();
        // Nobody else's, whatever they ask for.
        let mut tx = store.user_tx(users[1]).await.unwrap();
        assert!(get(&mut tx, users[0]).await.unwrap().is_none());
        delete(&mut tx, users[0]).await.unwrap();
        tx.commit().await.unwrap();
        let mut tx = store.user_tx(users[0]).await.unwrap();
        let got = get(&mut tx, users[0]).await.unwrap().unwrap();
        assert_eq!((got.calendar, got.calendars, got.kind), (t.calendar, t.calendars, t.kind));
        delete(&mut tx, users[0]).await.unwrap();
        assert!(get(&mut tx, users[0]).await.unwrap().is_none());
    }
}
