# Replacing chrono (issue #142)

`chrono` is flagged unmaintained (RUSTSEC-2026-0543, informational, no vulnerability). `deny.toml` carries an exception until **2027-03-31**. This page records the formats Ferrum must keep, the choice between `time` and `jiff`, and the order of the switch. The decision is ADR-040 in [DECISIONS.md](../DECISIONS.md) (Accepted 2026-12-09).

## What must not change

Timestamps leave Ferrum as text in four formats. Since this change every one of them is produced by `ferrum_core::timefmt` and pinned by its tests (`cargo test -p ferrum-core --lib timefmt`).

| Format | Example | Where |
|---|---|---|
| `wire_rfc3339` | `2025-12-09T08:00:00.120+00:00` | WES run logs and task logs, WES metrics, passports `expires_at`, DRS `expires_at` of access URLs, ops records, sync queue and sync export, edge accounts, power and clock status |
| `wire_millis_z` | `2025-12-09T08:00:00.120Z` | DRS object `created_time` and `updated_time` |
| `wire_micros_z` | `2025-12-09T08:00:00.120000Z` | Input to the residency audit hash chain |
| serde of the type | `2025-12-09T08:00:00.120Z` | Structs that hold a timestamp field directly: residency audit entries, cohorts, workspaces, provenance, MII Connect |

Two traps found while pinning:

1. **Trailing zeros.** chrono writes fractions in groups of three digits and keeps zeros inside the group (`.120`). `time` and `jiff` both trim to `.12` in their default RFC 3339 output and in serde. Without a custom formatter the switch would change WES, TES, passport and serde timestamps for about one value in ten. Clients that compare strings, and HelixTest fixtures, would see a difference.
2. **The residency audit chain.** Each entry's hash covers the timestamp text (`wire_micros_z`). Stored chains are verified against that text for as long as they exist. `residency::hash_pin_tests` pins the canonical JSON and its SHA-256, so any change to the text fails the test before it can break `verify_chain` on existing data.

Timestamps read from the database are not text in this sense: sqlx decodes them into the timestamp type. DRS also reads some version times as `CAST(created_time AS TEXT)`, which is the database's own format and does not involve chrono.

## time or jiff

Both were tried against the four formats with sqlx 0.9.1 (the version in `Cargo.lock`).

| | `time` 0.3.55 | `jiff` 1.1.1 |
|---|---|---|
| sqlx 0.9 | Built-in feature `time` (Postgres `timestamptz` and SQLite) | Separate crate `jiff-sqlx` 1.0 with wrapper types; builds with sqlx 0.9.1 |
| Rows with `FromRow` / `query_as` tuples | Use `OffsetDateTime` directly | Need the wrapper type in each row struct, then `.to_jiff()` |
| Already in the build | Yes, through `aws-config` in `full` builds (not in edge builds without `s3`) | No |
| Default RFC 3339 output | Trims zeros (`.12`) | Trims zeros (`.12`) |
| `+00:00` offset | Needs a format description | `strftime("%:z")` or `display_with_offset` |
| Fixed fraction width | Format description with `subsecond(digits: 3)` | `{:.3}` / `{:.6}` precision |
| Durations | `time::Duration` | `jiff::SignedDuration` |
| MSRV | 1.88 | 1.85 (`jiff-sqlx`: 1.94) |

Neither crate reproduces chrono's output on its own, so `timefmt` keeps a small formatter in either case. The difference is the database layer: with `time`, the 9 `FromRow` structs and the `query_as` tuples keep a plain field type; with `jiff`, every one of them gets a wrapper type and a conversion.

**Decision: `time`** (ADR-040, accepted). It is the smaller change at the database layer, sqlx supports it directly, and it is already compiled into `full` builds. `jiff` has the nicer API, and it would be the right choice if sqlx gains a built-in `jiff` feature before the switch starts.

## Order of the switch

Each step is one PR with green CI. Nothing changes on the wire, so no release note beyond the CHANGELOG is needed.

1. **This change.** `ferrum_core::timefmt` (`WireTime`, `parse_rfc3339`), all formatting and parsing call sites moved to it, golden tests for the four formats, hash pin for the residency chain. Behaviour unchanged.
2. **`timefmt` on `time`** (done). `WireTime` is implemented for `OffsetDateTime` with the group-of-three fraction; `wire_serde` and the field modules `timefmt::serde_utc` / `serde_utc_opt` reproduce chrono's serde text; `parse_rfc3339_time` accepts what `parse_rfc3339` accepts (including lower-case `t`/`z`). The golden tests run against both types, and a test compares chrono and time on 20 000 instants up to 2200 in all four formats. `chrono_to_time` / `time_to_chrono` bridge crates that have and have not moved; they go in step 5. `time` is a workspace dependency (already in `Cargo.lock` through `aws-config`).
3. **`ferrum-core`**: `clock`, `power`, `ops`, `residency`, `sync_queue`, `sync_export`, `edge_accounts`, `provenance`. Residency first; its hash pin is the gate.
4. **One crate per PR**: `drs`, `wes`, `tes`, `trs`, `beacon`, `passports`, `cohorts`, `workspaces`, `mii-connect`, `gateway`, `cli`. Each switches its sqlx feature from `chrono` to `time` when its last row type is moved.
5. **Remove `chrono`** from all manifests, check `cargo tree -i chrono` is empty, delete the RUSTSEC-2026-0543 exception from `deny.toml`, close #142.

Before step 4 touches a service, its JSON should be compared against the HelixTest and conformance runs (`conformance.yml`, MII and Africa conformance) of the previous step, since those are the closest thing to a client view.

## Not covered by `timefmt`

`ferrum-cli ingest watch` builds a run id with `%Y%m%dT%H%M%S`. That is a name, not a timestamp anyone parses; it moves with the CLI in step 4.
