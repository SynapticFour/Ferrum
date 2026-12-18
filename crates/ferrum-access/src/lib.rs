// SPDX-License-Identifier: Apache-2.0
//! Access building blocks shared by DRS policy, WES, cohorts and the gateway: workspace
//! roles, ADS introspection, Solum consent (moved out of `ferrum-core`, ADR-043 phase 3),
//! and the WES run access rules.

pub mod ads;
pub mod solum_consent;
pub mod workspace;

pub use ads::{AdsIntrospectClient, AdsIntrospectError};
pub use solum_consent::{
    enforce_solum_consent, SolumConsentClient, SolumConsentError, SolumConsentStatus,
    SOLUM_SIDECAR_TOKEN_HEADER,
};
pub use workspace::{get_workspace_member_role, is_workspace_editor_or_owner, is_workspace_member};

pub mod wes;
pub use wes::WesAccess;
