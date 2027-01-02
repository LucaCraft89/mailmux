//! UI preferences (`ui_prefs`): one JSON document per user, shared by all of
//! their clients and changed by JSON merge patches (RFC 7396), so two devices
//! changing different settings at once both keep their change.

use mailmux_core::UserId;
use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::Row;

use crate::{Result, StoreError, Tx};

/// Largest document kept, in bytes of JSON.
pub const MAX_DOC_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct UiPrefs {
    /// 0 until the first change; bumped by every patch.
    pub revision: i64,
    pub doc: Value,
}

pub async fn get(tx: &mut Tx) -> Result<UiPrefs> {
    let r = sqlx::query("SELECT revision, doc FROM ui_prefs").fetch_optional(&mut **tx).await?;
    Ok(match r {
        Some(r) => UiPrefs { revision: r.get("revision"), doc: r.get("doc") },
        None => UiPrefs { revision: 0, doc: Value::Object(Map::new()) },
    })
}

/// Where the user is, as their apps said last: the name of a time zone, or an
/// offset (`+02:00`).
pub async fn time_zone(tx: &mut Tx, user: UserId) -> Result<Option<String>> {
    let zone: Option<Option<String>> =
        sqlx::query_scalar("SELECT doc->>'time_zone' FROM ui_prefs WHERE user_id = $1").bind(user.0).fetch_optional(&mut **tx).await?;
    Ok(zone.flatten())
}

/// Merges `patch` (a JSON object; `null` removes a key) into the user's
/// document and bumps the revision. Concurrent patches are serialized.
pub async fn patch(tx: &mut Tx, user: UserId, patch: &Value) -> Result<UiPrefs> {
    if !patch.is_object() {
        return Err(StoreError::Conflict("prefs patch must be an object".into()));
    }
    sqlx::query("INSERT INTO ui_prefs (user_id) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(user.0)
        .execute(&mut **tx)
        .await?;
    let r = sqlx::query("SELECT doc FROM ui_prefs WHERE user_id = $1 FOR UPDATE").bind(user.0).fetch_one(&mut **tx).await?;
    let mut doc: Value = r.get("doc");
    merge_patch(&mut doc, patch);
    if serde_json::to_vec(&doc).map_or(usize::MAX, |v| v.len()) > MAX_DOC_BYTES {
        return Err(StoreError::Conflict("prefs document too large".into()));
    }
    let r = sqlx::query(
        "UPDATE ui_prefs SET doc = $2, revision = revision + 1, updated_at = now()
         WHERE user_id = $1 RETURNING revision",
    )
    .bind(user.0)
    .bind(&doc)
    .fetch_one(&mut **tx)
    .await?;
    Ok(UiPrefs { revision: r.get("revision"), doc })
}

/// RFC 7396 JSON merge patch.
pub fn merge_patch(target: &mut Value, patch: &Value) {
    let Value::Object(p) = patch else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    let t = target.as_object_mut().expect("object");
    for (k, v) in p {
        if v.is_null() {
            t.remove(k);
        } else {
            merge_patch(t.entry(k.clone()).or_insert(Value::Null), v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::{NewUser, Role};
    use serde_json::json;

    #[test]
    fn merge_patch_follows_rfc_7396() {
        let mut d = json!({"a": {"b": 1, "c": 2}, "x": [1, 2]});
        merge_patch(&mut d, &json!({"a": {"b": null, "d": 3}, "x": [3], "n": {"m": null}}));
        assert_eq!(d, json!({"a": {"c": 2, "d": 3}, "x": [3], "n": {}}));
    }

    #[tokio::test]
    #[ignore = "needs Postgres"]
    async fn patches_merge_and_bump_the_revision() {
        let store = crate::testutil::store().await;
        let email = format!("p{}@example.com", uuid::Uuid::new_v4());
        let u = store
            .create_user(NewUser { id: UserId::new(), email: &email, display_name: "P", password_hash: None, role: Role::User, wrapped_dek: b"k" })
            .await
            .unwrap()
            .id;
        let mut tx = store.user_tx(u).await.unwrap();
        assert_eq!(get(&mut tx).await.unwrap(), UiPrefs { revision: 0, doc: json!({}) });
        patch(&mut tx, u, &json!({"theme": {"mode": "dark"}})).await.unwrap();
        let p = patch(&mut tx, u, &json!({"sending": {"undo_secs": 5}})).await.unwrap();
        assert_eq!(p, UiPrefs { revision: 2, doc: json!({"theme": {"mode": "dark"}, "sending": {"undo_secs": 5}}) });
        assert!(patch(&mut tx, u, &json!([1])).await.is_err());
        let big = "x".repeat(MAX_DOC_BYTES);
        assert!(patch(&mut tx, u, &json!({"big": big})).await.is_err());
        assert_eq!(get(&mut tx).await.unwrap().revision, 2);
        tx.commit().await.unwrap();
    }
}
