// SPDX-License-Identifier: Apache-2.0
//! Is a stored object still the one the catalogue describes?
//!
//! `POST /ingest/register` with kind `existing_object` never copies the file, so somebody else
//! can rewrite it afterwards. Two cheap facts are compared, both from one look at the storage's
//! metadata and without reading a byte of content: the size, and the version mark recorded at
//! registration (modification time on disk, ETag on S3). The mark is what catches a change that
//! keeps the length: a workflow used to compute on other data and end as COMPLETE.
//!
//! What this does not prove: that the content is right. A program that rewrites a file and puts
//! the old modification time back is not noticed.

use crate::error::{DrsError, Result};
use crate::state::AppState;
use ferrum_core::FerrumError;

/// Refuses when the stored bytes are missing or are no longer the ones that were recorded.
///
/// `recorded_size` is compared when it is known and the object is stored as plaintext. For a
/// Crypt4GH object the catalogue holds the plaintext size, which never equals the stored one.
pub async fn check_unchanged(
    state: &AppState,
    canonical: &str,
    key: &str,
    recorded_size: Option<u64>,
) -> Result<()> {
    let Some(storage) = state.storage.as_ref() else {
        return Ok(());
    };
    if let Some(recorded) = recorded_size.filter(|s| *s > 0) {
        match storage.size(key).await {
            Ok(actual) if actual != recorded => {
                return Err(size_changed(canonical, actual, recorded))
            }
            Ok(_) => {}
            Err(e) => unreadable(canonical, e)?,
        }
    }
    let Some(recorded) = state.repo.get_version_mark(canonical).await? else {
        return Ok(());
    };
    match storage.version_mark(key).await {
        Ok(Some(now)) if now != recorded => Err(DrsError::Changed(format!(
            "stored object {canonical} was written again after it was registered (recorded \
             {recorded}, now {now}). A registered object is not copied, so its content may be \
             different. If the change is intended, register the file again, or confirm it with \
             POST /api/v1/ingest/register/confirm"
        ))),
        Ok(_) => Ok(()),
        Err(e) => unreadable(canonical, e),
    }
}

/// The refusal for a size that no longer matches, in one wording for every reader.
pub fn size_changed(canonical: &str, actual: u64, recorded: u64) -> DrsError {
    DrsError::Changed(format!(
        "stored object does not match the catalogue: {canonical} is {actual} bytes in storage, \
         the catalogue records {recorded}. A registered object is not copied, so the file may \
         have changed since it was registered."
    ))
}

/// A missing object is an answer. A storage that cannot tell is not: some backends report
/// neither size nor mark, and a read that worked before must not start to fail over it.
fn unreadable(canonical: &str, e: FerrumError) -> Result<()> {
    if let FerrumError::NotFound(m) = e {
        return Err(DrsError::NotFound(format!("storage object missing: {m}")));
    }
    tracing::warn!(
        target: "ferrum_drs::unchanged",
        object_id = %canonical,
        error = %e,
        "the storage cannot say whether this object changed; continuing unverified"
    );
    Ok(())
}
