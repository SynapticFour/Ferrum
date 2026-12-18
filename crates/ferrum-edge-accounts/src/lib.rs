// SPDX-License-Identifier: Apache-2.0
//! Edge operator accounts (local PIN sign-in, roles as visas) for the `ferrum auth` CLI.
//! Moved out of `ferrum-core` (ADR-043 phase 3). The table is still created by the core
//! migrations.

mod accounts;

pub use accounts::{
    create_account, list_accounts, mint_local_token, normalize_role, verify_account_pin,
    visa_for_role, EdgeOperatorAccount, ROLE_ANALYST, ROLE_COLLECTOR, ROLE_SYNC_OPERATOR,
};

/// This crate's migrations after the v0.5.3 baseline (ADR-043 point 3); the gateway
/// runs them when this crate is built in.
pub fn migrations() -> ferrum_core::migrate::CrateMigrations {
    ferrum_core::crate_migrations!("ferrum-edge-accounts")
}
