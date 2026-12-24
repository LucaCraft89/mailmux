//! Stored mail files that are missing or damaged: opening the message
//! fetches it from the provider again.

use std::time::Duration;

use bytes::Bytes;
use mailmux_core::{BlobHash, UserId};
use mailmux_store::blob::hash_raw;
use mailmux_store::messages::{self, MessageRow};
use mailmux_store::{accounts, uploads, StoreError};
use tokio::sync::Mutex;

use crate::error::{ApiError, ApiResult};
use crate::keys::blob_aad;
use crate::state::AppState;

const PATIENCE: Duration = Duration::from_secs(60);

/// One at a time: a message is asked for by several requests at once, and a
/// lost disk by all of them.
static ONE: Mutex<()> = Mutex::const_new(());

/// The message's stored file, or None if it is not there or not whole.
pub async fn stored(st: &AppState, user: UserId, hash: &BlobHash) -> ApiResult<Option<Vec<u8>>> {
    let ct = match st.blobs.get(user, hash).await {
        Ok(ct) => ct,
        Err(StoreError::NotFound) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let dek = st.keys.dek(&st.store, user).await?;
    Ok(dek.decrypt(&ct, &blob_aad(user, hash)).ok())
}

/// Whether `raw` is the message of `row`. Not every provider gives the same
/// bytes each time (Outlook writes the message anew).
fn same(row: &MessageRow, raw: &[u8]) -> bool {
    hash_raw(raw) == row.blob_hash || row.message_id_hdr.is_some() && mailmux_mime::parse(raw).message_id == row.message_id_hdr
}

/// The raw message, from the store or else from the provider.
pub async fn raw(st: &AppState, user: UserId, row: &mut MessageRow) -> ApiResult<Vec<u8>> {
    if let Some(raw) = stored(st, user, &row.blob_hash).await? {
        return Ok(raw);
    }
    let _one = ONE.lock().await;
    let mut tx = st.store.user_tx(user).await?;
    row.blob_hash = messages::get_message(&mut tx, row.id).await?.blob_hash;
    let copies = messages::message_copies(&mut tx, row.id).await?;
    tx.commit().await?;
    if let Some(raw) = stored(st, user, &row.blob_hash).await? {
        return Ok(raw); // another request was faster
    }
    tracing::warn!(message = %row.id, "the mail file is missing or damaged; fetching it again");
    for (account, remote_id) in copies {
        let fetched = tokio::time::timeout(PATIENCE, async {
            let mut tx = st.store.user_tx(user).await?;
            let acc = accounts::get_account(&mut tx, account).await?;
            tx.commit().await?;
            let provider = crate::sync::provider_for(st, &acc).await?;
            anyhow::Ok(provider.fetch_raw(&remote_id).await?)
        })
        .await;
        match fetched {
            Ok(Ok(raw)) if same(row, &raw) => {
                if let Err(e) = keep(st, user, row, &raw).await {
                    tracing::warn!(message = %row.id, error = ?e, "could not store the fetched mail file");
                }
                return Ok(raw.to_vec());
            }
            Ok(Ok(_)) => tracing::warn!(message = %row.id, %account, "the provider has another message in its place"),
            Ok(Err(e)) => tracing::warn!(message = %row.id, %account, error = %e, "could not fetch the mail file again"),
            Err(_) => tracing::warn!(message = %row.id, %account, "fetching the mail file again took too long"),
        }
    }
    Err(ApiError::Upstream("mail_file_missing".into()))
}

async fn keep(st: &AppState, user: UserId, row: &mut MessageRow, raw: &[u8]) -> ApiResult<()> {
    let hash = hash_raw(raw);
    let dek = st.keys.dek(&st.store, user).await?;
    let ct = dek.encrypt(raw, &blob_aad(user, &hash)).map_err(anyhow::Error::from)?;
    let mut tx = st.store.user_tx(user).await?;
    uploads::lock_blob_write(&mut tx).await?;
    if hash == row.blob_hash {
        st.blobs.delete(user, &hash).await?; // a damaged one; `put` keeps what is there
    } else {
        messages::set_blob_hash(&mut tx, row.id, &hash, raw.len() as i64).await?;
    }
    st.blobs.put(user, &hash, Bytes::from(ct)).await?;
    tx.commit().await?;
    row.blob_hash = hash;
    Ok(())
}
