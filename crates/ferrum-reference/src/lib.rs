// SPDX-License-Identifier: Apache-2.0
//! Pluggable reference genome registry for Ferrum.

pub mod handlers;
pub mod mismatch;
pub mod registry;
pub mod types;

pub use handlers::reference_api_v1_router;
pub use mismatch::{check_reference_mismatch, ReferenceMismatchHook};
pub use registry::ReferenceRegistry;
pub use types::{
    LoadReferenceRequest, PopulationScope, ReferenceGenome, RegisterReferenceRequest,
    WesReferenceWarning,
};

/// This crate's migrations after the v0.5.3 baseline (ADR-043 point 3); the gateway
/// runs them when this crate is built in.
pub fn migrations() -> ferrum_core::migrate::CrateMigrations {
    ferrum_core::crate_migrations!("ferrum-reference")
}
