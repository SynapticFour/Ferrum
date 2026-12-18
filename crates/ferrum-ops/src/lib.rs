// SPDX-License-Identifier: Apache-2.0
//! Field operations (Edge): SQLite backup and restore, local object integrity checks.
//! Moved out of `ferrum-core` (ADR-043 phase 3); `OperationsConfig` and the
//! `PlaintextOpener` hook stay in core.

pub mod ops;

pub use ops::{
    create_field_backup, resolve_sqlite_path, restore_field_backup, verify_local_checksums,
    BackupManifest, IntegrityReport,
};
