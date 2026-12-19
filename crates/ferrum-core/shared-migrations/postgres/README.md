# Shared-table migrations (postgres)

Migrations after the v0.5.3 baseline for tables that several crates read and write
(for example `pathogen_annotations`: DRS and Outbreak write it, Beacon reads it). They
run right after the baseline wherever the baseline runs (gateway and standalone
binaries), so no crate set can be missing. Tables owned by one crate keep their
migrations in that crate (`<crate>/migrations/postgres`).

Name them `<YYYYMMDDNNNNNN>_<description>.up.sql` / `.down.sql`, after
`ferrum_core::migrate::BASELINE_LAST_VERSION` and unique across all crates; add the same
version for the other dialect. `deploy/scripts/ci-migrations.sh` checks this.
