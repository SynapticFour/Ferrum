# ferrum-edge-accounts migrations (postgres)

Migrations after the v0.5.3 baseline for the tables this crate owns (ADR-043 point 3).
Name them `<YYYYMMDDNNNNNN>_<description>.up.sql` / `.down.sql`, after
`ferrum_core::migrate::BASELINE_LAST_VERSION` and unique across all crates; add the same
version for the other dialect. `deploy/scripts/ci-migrations.sh` checks this.
The gateway runs them after the baseline when this crate is built in.
