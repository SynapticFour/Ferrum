// SPDX-License-Identifier: Apache-2.0
//! Moved out of `ferrum-core` (ADR-043 phase 3). Tables are still created by the core migrations.

pub mod denied_audit;
pub mod residency;

pub use denied_audit::{
    minimize_client_ip, record_authorization_denied, ClientIpMode, DeniedAuditSink,
    DeniedRateLimiter, EVENT_AUTHORIZATION_DENIED,
};
pub use residency::{
    last_transaction_id, load_or_create_pseudonym_key, pseudonym_with, residency_delete_blocked,
    set_pseudonym_key, stored_requester, verify_archive, verify_chain, verify_chain_from,
    ProofEvent, ProofSummary, ResidencyAuditEntry, ResidencyAuditLog, ResidencyAuditQueryResult,
    ResidencyCheckpoint, ResidencyProof, ResidencyVerifyResult, GENESIS_HASH, PROOF_SCOPE,
};

/// This crate's migrations after the v0.5.3 baseline (ADR-043 point 3); the gateway
/// runs them when this crate is built in.
pub fn migrations() -> ferrum_core::migrate::CrateMigrations {
    ferrum_core::crate_migrations!("ferrum-audit")
}
