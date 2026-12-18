// SPDX-License-Identifier: Apache-2.0
//! Moved out of `ferrum-core` (ADR-043 phase 3). Tables are still created by the core migrations.

pub mod gisaid;
pub mod outbreak;

pub use gisaid::{missing_gisaid_fields, validate_gisaid_metadata, GISAID_REQUIRED_FIELDS};
pub use outbreak::{
    build_gisaid_package, ActivateRequest, ActivationView, ApproveDownloadRequest,
    DeactivateRequest, DownloadApprovalView, EmergencyMatch, GisaidEntry, OutbreakAuditView,
    OutbreakService, PathogenPackageRow,
};

/// This crate's migrations after the v0.5.3 baseline (ADR-043 point 3); the gateway
/// runs them when this crate is built in.
pub fn migrations() -> ferrum_core::migrate::CrateMigrations {
    ferrum_core::crate_migrations!("ferrum-outbreak")
}
