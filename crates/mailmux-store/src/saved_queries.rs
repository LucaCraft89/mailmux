//! Rules and saved searches name labels, folders and groups by their name:
//! when one is renamed, they follow.

use mailmux_core::UserId;
use mailmux_search::{rename_values, Renamed};
use serde_json::Value;
use sqlx::Row;
use uuid::Uuid;

use crate::{Result, Tx};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    Label,
    Folder,
    Group,
}

impl Named {
    /// The search operators that take such a name.
    fn fields(self) -> &'static [&'static str] {
        match self {
            Named::Label => &["label"],
            Named::Folder => &["label", "in"],
            Named::Group => &["group"],
        }
    }
}

/// Whether the query of a rule names it. Without it such a rule finds nothing,
/// or, with `-label:name`, everything.
pub async fn in_a_rule(tx: &mut Tx, user: UserId, what: Named, name: &str) -> Result<bool> {
    let it = [Renamed { old: name.into(), new: "x".into(), keep_old: false }];
    let queries: Vec<String> = sqlx::query_scalar("SELECT query FROM rules WHERE user_id = $1").bind(user.0).fetch_all(&mut **tx).await?;
    Ok(queries.iter().any(|q| rename_values(q, what.fields(), &it).is_some()))
}

/// To be called once the new names are stored. Gives the new revision of the
/// preferences when a saved search changed.
pub async fn renamed(tx: &mut Tx, user: UserId, what: Named, names: &[(String, String)]) -> Result<Option<i64>> {
    let mut list = Vec::new();
    for (old, new) in names {
        if old.to_lowercase() == new.to_lowercase() {
            continue;
        }
        // Two accounts can each have a folder of that name, or a label too.
        let keep_old = what != Named::Group
            && sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM mailboxes WHERE user_id = $1 AND (lower(name) = lower($2) OR role = lower($2)))
                     OR EXISTS (SELECT 1 FROM labels WHERE user_id = $1 AND lower(name) = lower($2))",
            )
            .bind(user.0)
            .bind(old)
            .fetch_one(&mut **tx)
            .await?;
        list.push(Renamed { old: old.clone(), new: new.clone(), keep_old });
    }
    if list.is_empty() {
        return Ok(None);
    }
    let fields = what.fields();
    for r in sqlx::query("SELECT id, query FROM rules WHERE user_id = $1 FOR UPDATE").bind(user.0).fetch_all(&mut **tx).await? {
        if let Some(q) = rename_values(r.get("query"), fields, &list) {
            sqlx::query("UPDATE rules SET query = $2 WHERE id = $1").bind(r.get::<Uuid, _>("id")).bind(q).execute(&mut **tx).await?;
        }
    }
    let Some(r) = sqlx::query("SELECT doc FROM ui_prefs WHERE user_id = $1 FOR UPDATE").bind(user.0).fetch_optional(&mut **tx).await? else {
        return Ok(None);
    };
    let mut doc: Value = r.get("doc");
    let mut changed = false;
    for s in doc.get_mut("searches").and_then(Value::as_object_mut).into_iter().flat_map(|m| m.values_mut()) {
        let Some(q) = s.get("query").and_then(Value::as_str).and_then(|q| rename_values(q, fields, &list)) else { continue };
        s["query"] = q.into();
        changed = true;
    }
    if !changed {
        return Ok(None);
    }
    let r = sqlx::query("UPDATE ui_prefs SET doc = $2, revision = revision + 1, updated_at = now() WHERE user_id = $1 RETURNING revision")
        .bind(user.0)
        .bind(&doc)
        .fetch_one(&mut **tx)
        .await?;
    Ok(Some(r.get("revision")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{self, RuleAction, RuleInput};
    use crate::users::{NewUser, Role};
    use crate::{accounts, groups, labels, ui_prefs};
    use mailmux_core::{MailboxRole, ProviderKind, RemoteMailbox};
    use serde_json::json;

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
    async fn rules_and_saved_searches_follow_a_new_name() {
        let store = crate::testutil::store().await;
        let mut ids = Vec::new();
        for _ in 0..2 {
            ids.push(user(&store).await);
        }
        let rule = |query: &str| RuleInput {
            name: "r".into(),
            enabled: true,
            query: query.into(),
            account_id: None,
            address: None,
            actions: vec![RuleAction::Star],
        };
        let mb = |id: &str, name: &str| RemoteMailbox { remote_id: id.into(), name: name.into(), role: MailboxRole::Custom, delimiter: None, selectable: true };
        // Somebody else's, with the same names.
        let mut tx = store.user_tx(ids[1]).await.unwrap();
        let theirs = rules::create(&mut tx, ids[1], &rule("label:work")).await.unwrap();
        tx.commit().await.unwrap();

        let u = ids[0];
        let mut tx = store.user_tx(u).await.unwrap();
        let acc = accounts::create_account(&mut tx, u, ProviderKind::Imap, "me@example.com", "", b"c").await.unwrap();
        let two = accounts::create_account(&mut tx, u, ProviderKind::Imap, "z@example.com", "", b"c").await.unwrap();
        let label = labels::create(&mut tx, u, "Work", None).await.unwrap();
        let group = groups::create(&mut tx, u, "Team", &[], &[]).await.unwrap();
        let r = rules::create(&mut tx, u, &rule("from:a label:work in:Bills group:team")).await.unwrap();
        ui_prefs::patch(&mut tx, u, &json!({"searches": {"a": {"name": "A", "query": "label:Work is:unread"}, "b": {"name": "B", "query": "x"}}, "k": 1}))
            .await
            .unwrap();
        for a in [acc.id, two.id] {
            assert_eq!(accounts::sync_mailboxes(&mut tx, u, a, &[mb("7", "Bills")]).await.unwrap(), None);
        }

        labels::update(&mut tx, label.id, None, Some(Some("red"))).await.unwrap();
        assert_eq!(ui_prefs::get(&mut tx).await.unwrap().revision, 1);
        labels::update(&mut tx, label.id, Some("My job"), None).await.unwrap();
        let p = ui_prefs::get(&mut tx).await.unwrap();
        assert_eq!(p.revision, 2);
        assert_eq!(p.doc["searches"]["a"], json!({"name": "A", "query": "label:\"My job\" is:unread"}));
        assert_eq!(p.doc["k"], 1);
        groups::update(&mut tx, group.id, "Crew", &[], None).await.unwrap();
        // The other account still has one named Bills.
        accounts::sync_mailboxes(&mut tx, u, acc.id, &[mb("7", "Invoices")]).await.unwrap();
        let q = rules::get(&mut tx, r.id).await.unwrap().unwrap().query;
        assert_eq!(q, "from:a label:\"My job\" {in:Bills in:Invoices} group:Crew");
        for (what, name, used) in [
            (Named::Label, "my JOB", true),
            (Named::Label, "Work", false),
            (Named::Folder, "invoices", true),
            (Named::Group, "crew", true),
            (Named::Group, "my job", false),
        ] {
            assert_eq!(in_a_rule(&mut tx, u, what, name).await.unwrap(), used, "{name}");
        }
        tx.commit().await.unwrap();

        let mut tx = store.user_tx(ids[1]).await.unwrap();
        assert_eq!(rules::get(&mut tx, theirs.id).await.unwrap().unwrap().query, "label:work");
        tx.commit().await.unwrap();
        for u in ids {
            store.delete_user(u).await.unwrap();
        }
    }
}
