// SPDX-License-Identifier: Apache-2.0
//! Migration runner (ADR-043 point 3).
//!
//! The migrations up to v0.5.3 are a frozen **baseline**: Postgres in
//! `ferrum-core/migrations`, SQLite in `ferrum-embed/migrations`. They stay where they
//! are, byte for byte, so existing databases keep their recorded checksums. Their tables
//! are shared across crates (the first migration already creates DRS, WES, TES and TRS
//! tables), so they cannot be split without changing files.
//!
//! New migrations live in the crate that owns the tables, in
//! `<crate>/migrations/postgres` and `<crate>/migrations/sqlite` (both dialects, same
//! version), with versions after [`BASELINE_LAST_VERSION`] and unique across crates
//! (`deploy/scripts/ci-migrations.sh`). The gateway runs the baseline, then the sets of
//! the crates it was built with ([`run_crate_migrations`]).
//!
//! Tables that several crates read and write (`pathogen_annotations`) take their new
//! migrations in `ferrum-core/shared-migrations/{postgres,sqlite}` ([`shared_migrations`]).
//! That set runs right after the baseline, wherever the baseline runs: the gateway and
//! every standalone binary.
//!
//! Every migrator shares sqlx's `_sqlx_migrations` table and so runs with
//! `ignore_missing`: versions applied by another crate's set are not an error.

use crate::{FerrumError, FerrumPool, Result};
use sqlx::migrate::Migrator;

/// Last version of the frozen baseline (`20261217000001_drs_object_owner`, v0.5.3).
pub const BASELINE_LAST_VERSION: i64 = 20261217000001;

/// One crate's migrations, both dialects. Build it with [`crate_migrations!`](crate::crate_migrations).
pub struct CrateMigrations {
    pub name: &'static str,
    pub postgres: Migrator,
    pub sqlite: Migrator,
}

/// Migrations for tables shared across crates (see the module docs).
pub fn shared_migrations() -> CrateMigrations {
    CrateMigrations {
        name: "ferrum-core (shared tables)",
        postgres: sqlx::migrate!("./shared-migrations/postgres"),
        sqlite: sqlx::migrate!("./shared-migrations/sqlite"),
    }
}

/// Run [`shared_migrations`] for the pool's dialect. Call it right after the baseline.
pub async fn run_shared_migrations(pool: &FerrumPool) -> Result<()> {
    run_crate_migrations(pool, vec![shared_migrations()]).await
}

/// Run one migrator on the pool, tolerating versions that other migrators applied.
pub async fn run_migrator(pool: &FerrumPool, mut migrator: Migrator) -> Result<()> {
    migrator.set_ignore_missing(true);
    pool.run_migrations(migrator).await
}

/// Run each crate's migrations for the pool's dialect, in the given order.
pub async fn run_crate_migrations(pool: &FerrumPool, sets: Vec<CrateMigrations>) -> Result<()> {
    for set in sets {
        let migrator = match pool {
            FerrumPool::Postgres(_) => set.postgres,
            FerrumPool::Sqlite(_) => set.sqlite,
        };
        run_migrator(pool, migrator).await.map_err(|e| {
            FerrumError::Internal(anyhow::anyhow!("migrations of {}: {e}", set.name))
        })?;
    }
    Ok(())
}

/// The calling crate's [`CrateMigrations`] from `./migrations/postgres` and
/// `./migrations/sqlite` (paths relative to the crate's `Cargo.toml`).
#[macro_export]
macro_rules! crate_migrations {
    ($name:expr) => {
        $crate::migrate::CrateMigrations {
            name: $name,
            postgres: ::sqlx::migrate!("./migrations/postgres"),
            sqlite: ::sqlx::migrate!("./migrations/sqlite"),
        }
    };
}
