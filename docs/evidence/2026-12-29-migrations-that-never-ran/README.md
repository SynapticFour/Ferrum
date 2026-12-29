# A well-formed migration that no deployment ever applied

**29 December 2026.** A DRS ingest against the Docker stack answered HTTP 500 and the
gateway's log held nothing but its six startup lines.

## What was wrong

`storage_references` had no `version_mark` column. The migration that adds it
(`crates/ferrum-core/shared-migrations/postgres/20261229000001_storage_version_mark.up.sql`)
is correct, is present for both dialects, and passed every migration check in CI.

It had never been applied, and neither had
`20261219000001_pathogen_sample_metadata` (10 days old) or the audit crate's
`20261221000001_residency_retention` (8 days old).

Two facts together:

- `deploy/docker-compose.yml` sets `FERRUM_DATABASE__RUN_MIGRATIONS: "false"`, so the
  gateway does not migrate. Both call sites of `run_shared_migrations` and
  `run_crate_migrations` sit behind that flag.
- `deploy/Dockerfile.init` copied `crates/ferrum-core/migrations` and nothing else, so
  the only thing that does migrate never had the other sets.

So in every Docker deployment, only the frozen baseline set was ever applied. The
mechanism for per-crate and shared migrations (ADR-043) had never worked there.

## Two deployment modes, two owners of migrations

This is why nobody noticed, and it is worth knowing on its own:

| Mode | Who migrates | State |
| --- | --- | --- |
| `deploy/docker-compose.yml` (and every overlay on it) | the init container | was missing two sets |
| `deploy/helm` (`run_migrations: true`) | the gateway itself | always correct |
| standalone binary (default `run_migrations = true`) | the gateway itself | always correct |

Anyone who checked under Helm or ran the binary directly saw the columns. Only the
Compose path, which is what the demo and the CI smoke test use, did not have them.

`check-migrations-shipped.sh` measures the Compose path only, and asserts that the
gateway still does not own migrations there -- if that flag is ever flipped, the check
says so rather than quietly measuring the wrong owner.

## Why nothing caught it

`deploy/scripts/ci-migrations.sh` checked that migrations are well-formed: baseline
unchanged, versions unique and after the baseline, both dialects present. All true.
It never asked whether anything applies them.

`crates/ferrum-gateway/tests/migrations_upgrade.rs` applies the shared and crate sets
against a real database and passes. It exercises the Rust path, which the Docker stack
switches off. A test can be green, correct, and about a code path no deployment uses.

Nothing failed at build time or at start-up either. A missing column is silent until the
first write touches it, and then it is one HTTP 500.

## Why the 500 said nothing

`IntoResponse for FerrumError` maps database, migration, storage, encryption, config and
internal errors to a bare 500 and drops the reason. The client should not see it -- such
an error can carry a key id, a bucket name or a query -- but nothing logged it either, so
the only record of the failure was its absence.

## What changed

- The init container now carries all three PostgreSQL sets and applies them.
- `deploy/scripts/check-migrations-shipped.sh` asserts that every PostgreSQL migration
  directory in the repo is copied into the init image and applied by it, and that the
  gateway still does not own migrations. Called from `ci-migrations.sh`.
- Hidden 500s log their reason, capped at 200 characters.

## What to take from it

Three checks agreed the migrations were fine. None of them measured the thing that
matters, which is whether a column exists in a running database. When a mechanism has a
test and a CI check and still does not work, ask which of them ever observed the
deployed system -- and check the cheapest observable fact first. Here it was one
`\d storage_references`.
