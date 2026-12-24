//! Creating, renaming and deleting folders.

use mailmux_core::{FolderChange, FOLDER_BAD_NAME, FOLDER_EXISTS, FOLDER_NOT_EMPTY};

use crate::client::{quote, ImapSession, ListItem};
use crate::roles::encode_mutf7;
use crate::ImapError;

fn no(why: &str) -> ImapError {
    ImapError::Invalid(why.into())
}

/// The path of a folder called `name` under `parent`, or at the top: some
/// servers keep everything under the Inbox.
fn path(list: &[ListItem], parent: Option<&str>, name: &str) -> Result<String, ImapError> {
    let delimiter = |l: &ListItem| l.delimiter.clone().filter(|d| !d.is_empty());
    let d = match parent {
        Some(p) => delimiter(list.iter().find(|l| l.name == p).ok_or_else(|| no("no such folder"))?),
        None => list.iter().find_map(delimiter),
    };
    if name.contains(['%', '*']) || d.as_ref().is_some_and(|d| name.contains(d.as_str())) {
        return Err(no(FOLDER_BAD_NAME));
    }
    let name = encode_mutf7(name);
    match (parent, d) {
        (Some(p), Some(d)) => Ok(format!("{p}{d}{name}")),
        (Some(_), None) => Err(no("this server has no folders in folders")),
        (None, Some(d)) => {
            let inbox = format!("INBOX{d}");
            let mut others = list.iter().filter(|l| !l.name.eq_ignore_ascii_case("INBOX")).peekable();
            let under = others.peek().is_some() && others.all(|l| l.name.starts_with(&inbox));
            Ok(if under { inbox + &name } else { name })
        }
        (None, None) => Ok(name),
    }
}

/// Where a folder goes when it gets another name.
fn renamed(list: &[ListItem], from: &str, name: &str) -> Result<String, ImapError> {
    let l = list.iter().find(|l| l.name == from).ok_or_else(|| no("no such folder"))?;
    let d = l.delimiter.as_deref().filter(|d| !d.is_empty());
    match d.and_then(|d| from.rsplit_once(d)) {
        // The parent need not be a folder of its own.
        Some((parent, _)) => {
            let d = d.unwrap_or_default();
            if name.contains(['%', '*']) || name.contains(d) {
                return Err(no(FOLDER_BAD_NAME));
            }
            Ok(format!("{parent}{d}{}", encode_mutf7(name)))
        }
        None => {
            if name.contains(['%', '*']) || d.is_some_and(|d| name.contains(d)) {
                return Err(no(FOLDER_BAD_NAME));
            }
            Ok(encode_mutf7(name))
        }
    }
}

pub(crate) async fn change(conn: &mut ImapSession, change: &FolderChange) -> Result<Option<String>, ImapError> {
    let list = conn.list().await?;
    let free = |to: &str| match list.iter().any(|l| l.name == to) {
        true => Err(no(FOLDER_EXISTS)),
        false => Ok(()),
    };
    match change {
        FolderChange::Create { name, parent } => {
            let to = path(&list, parent.as_deref(), name)?;
            free(&to)?;
            conn.create_mailbox(&to).await?;
            subscribe(conn, None, &to).await;
            Ok(Some(to))
        }
        FolderChange::Rename { remote_id, name } => {
            let to = renamed(&list, remote_id, name)?;
            if to == *remote_id {
                return Ok(Some(to));
            }
            free(&to)?;
            conn.leave(remote_id).await;
            conn.exec(&format!("RENAME {} {}", quote(remote_id)?, quote(&to)?)).await?;
            subscribe(conn, Some(remote_id), &to).await;
            Ok(Some(to))
        }
        FolderChange::Delete { remote_id } => {
            // The server would delete the mail in it for good.
            let l = list.iter().find(|l| l.name == *remote_id).ok_or_else(|| no("no such folder"))?;
            let inside = l.delimiter.as_deref().filter(|d| !d.is_empty()).map(|d| format!("{remote_id}{d}"));
            if inside.is_some_and(|p| list.iter().any(|l| l.name.starts_with(&p))) || conn.status(remote_id).await?.messages != Some(0) {
                return Err(no(FOLDER_NOT_EMPTY));
            }
            conn.delete_mailbox(remote_id).await?;
            let _ = conn.exec(&format!("UNSUBSCRIBE {}", quote(remote_id)?)).await;
            Ok(None)
        }
    }
}

/// Many mail programs show only folders that are subscribed to.
async fn subscribe(conn: &mut ImapSession, from: Option<&str>, to: &str) {
    for (verb, name) in [("UNSUBSCRIBE", from), ("SUBSCRIBE", Some(to))] {
        let Some(Ok(name)) = name.map(quote) else { continue };
        if let Err(e) = conn.exec(&format!("{verb} {name}")).await {
            tracing::debug!(error = %e, "{verb} failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(names: &[&str], d: &str) -> Vec<ListItem> {
        names.iter().map(|n| ListItem { name: n.to_string(), delimiter: Some(d.into()), attrs: vec![] }).collect()
    }

    #[test]
    fn where_folders_go() {
        let l = list(&["INBOX", "Work", "Work/A"], "/");
        assert_eq!(path(&l, None, "Città").unwrap(), "Citt&AOA-");
        assert_eq!(path(&l, Some("Work"), "B").unwrap(), "Work/B");
        assert!(path(&l, None, "a/b").is_err() && path(&l, None, "a*").is_err() && path(&l, Some("No"), "x").is_err());
        assert_eq!(renamed(&l, "Work/A", "C & D").unwrap(), "Work/C &- D");
        assert_eq!(renamed(&l, "Work", "Job").unwrap(), "Job");
        let l = list(&["INBOX", "INBOX.Sent"], ".");
        assert_eq!(path(&l, None, "x").unwrap(), "INBOX.x");
        assert_eq!(renamed(&l, "INBOX.Sent", "y").unwrap(), "INBOX.y");
        assert_eq!(path(&list(&["INBOX"], "."), None, "x").unwrap(), "x");
    }
}
