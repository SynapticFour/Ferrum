// SPDX-License-Identifier: Apache-2.0
//! Post-ingest work: the htsget readiness flag (DRS metadata) and the object
//! events other crates registered (ADR-043). Both wait for the ingest content
//! check (Q1): see [`crate::content_check`]. Beacon indexing of new VCF objects
//! is such a hook; it lives outside this crate.

use crate::state::AppState;
use ferrum_core::{classify_htsget_file, is_htsget_supported, ObjectCreated};
use std::sync::Arc;
use tracing::warn;

const HTSGET_INDEX_META_KEY: &str = "htsget_index_status";

/// Run post-ingest work in the background: the htsget flag when configured, then
/// every registered [`ferrum_core::ObjectEvents`] hook.
pub fn schedule_post_ingest_hooks(
    state: Arc<AppState>,
    object_id: String,
    name: Option<String>,
    mime_type: Option<String>,
) {
    if !state.pipeline.auto_htsget_index && state.object_events.is_empty() {
        return;
    }
    tokio::spawn(async move {
        // Q1: a quarantined object gets no post-ingest work until an admin releases it
        // (the release runs these hooks); one whose content did not check out gets no
        // htsget flag, since the flag says the bytes are readable as that format.
        let record = match crate::content_check::load_record(&state.repo, &object_id).await {
            Ok(r) => r,
            Err(e) => {
                warn!(object_id = %object_id, error = %e, "content check record unreadable");
                None
            }
        };
        if record
            .as_deref()
            .is_some_and(crate::content_check::withholds)
        {
            return;
        }
        let content_ok = record
            .as_deref()
            .is_none_or(crate::content_check::allows_htsget);
        if state.pipeline.auto_htsget_index && content_ok {
            let kind = classify_htsget_file(mime_type.as_deref(), name.as_deref());
            if is_htsget_supported(kind) {
                if let Err(e) = state
                    .repo
                    .set_metadata(&object_id, HTSGET_INDEX_META_KEY, "ready")
                    .await
                {
                    warn!(object_id = %object_id, error = %e, "htsget flag failed");
                }
            }
        }
        let event = ObjectCreated {
            object_id,
            name,
            mime_type,
        };
        state.object_events.object_created(&event).await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn htsget_meta_key_is_stable() {
        assert_eq!(HTSGET_INDEX_META_KEY, "htsget_index_status");
    }
}
