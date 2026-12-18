// SPDX-License-Identifier: Apache-2.0
//! Moved out of `ferrum-core` (ADR-043 phase 3). Tables are still created by the core migrations.

pub mod denied_audit;
pub mod residency;

pub use denied_audit::{
    minimize_client_ip, record_authorization_denied, ClientIpMode, DeniedAuditSink,
    DeniedRateLimiter, EVENT_AUTHORIZATION_DENIED,
};
pub use residency::{
    last_transaction_id, residency_delete_blocked, verify_chain, ResidencyAuditEntry,
    ResidencyAuditLog, ResidencyAuditQueryResult, ResidencyVerifyResult, GENESIS_HASH,
};
