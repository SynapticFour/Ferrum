// SPDX-License-Identifier: Apache-2.0
//! Field sync (ADR-019, ADR-041): the Edge → hub queue, push with Crypt4GH re-wrap and
//! the sneakernet bundle. Moved out of `ferrum-core` (ADR-043 phase 3). Its tables are
//! still created by the core migrations.

pub mod sync_export;
pub mod sync_push;
pub mod sync_queue;

pub use ferrum_core::HubRewrap;
pub use sync_export::{build_sneakernet_bundle, SneakernetManifest};
pub use sync_push::{push_pending_items, PushItemResult, PushOptions};
pub use sync_queue::{
    consent_allows_sync, enqueue_all_local, enqueue_object, hub_push_error_message,
    list_local_object_ids, list_pending_for_target, list_queue_items, load_metadata_document,
    load_object_sync_info, mark_completed, mark_failed, mark_in_progress, normalize_target_url,
    submission_passes_policy, SyncObjectInfo, SyncQueueItem, STATE_COMPLETED, STATE_FAILED,
    STATE_IN_PROGRESS, STATE_PENDING,
};

/// This crate's migrations after the v0.5.3 baseline (ADR-043 point 3); the gateway
/// runs them when this crate is built in.
pub fn migrations() -> ferrum_core::migrate::CrateMigrations {
    ferrum_core::crate_migrations!("ferrum-sync")
}
