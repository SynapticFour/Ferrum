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
