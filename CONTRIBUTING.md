# Contributing to Ferrum

Thank you for your interest in contributing. This document covers our code of conduct, development setup, testing, PR process, adding a new GA4GH service, and Rust style.

---

## Maintainers

Ferrum is maintained by Synaptic Four.

We welcome contributors from all backgrounds. We value clear communication, well-documented decisions, and thorough reviews.

**License:** Contributions are licensed under the Apache License, Version 2.0, the same terms as the rest of the project (see [LICENSE](LICENSE)). New first-party Rust files start with `// SPDX-License-Identifier: Apache-2.0`.

Contributions need a Developer Certificate of Origin sign-off. Add it with `git commit -s`. The text is at https://developercertificate.org/.

Paid are services and commitments. For Ferrum that offer is Ferrum Professional. Prices are on the [consulting page](https://synapticfour.com/en/consulting/). See [docs/BUSINESS-MODEL.md](docs/BUSINESS-MODEL.md). If you contribute on behalf of an employer, ensure you have **permission** to contribute under these terms.

**Not legal advice:** Repository docs do not replace counsel for your jurisdiction (employment, IP assignment, export rules, etc.).

---

## Code of conduct

We follow a respectful, inclusive code of conduct. Be kind and professional in issues, PRs, and discussions. Harassment or discriminatory behavior is not tolerated.

---

## Development setup

1. **Rust 1.100** (see `rust-toolchain.toml`; CI uses 1.100.0)

   ```bash
   rustup show
   ```

2. **Clone and build**

   Default `cargo build` / `cargo test` is self-contained (GA4GH Service Info types are vendored in `ferrum-discovery`). The optional `clearinghouse` / gateway `external-auth` feature pulls `ga4gh-clearinghouse` from GitHub (`ga4gh-infra` pin in `VERSIONS.lock`). Docker images still clone `ga4gh-infra` for historical path-layout; you do not need a sibling checkout for a normal compile.

   ```bash
   git clone https://github.com/SynapticFour/Ferrum
   cd Ferrum
   cargo build
   cargo test
   ```

3. **Pre-commit (optional)**

   - Run `cargo fmt` and `cargo clippy` before committing.
   - We recommend:
     - `cargo fmt -- --check` (or format on save in your editor)
     - `cargo clippy --all-targets --all -- -D warnings`

---

## Testing

- **Unit tests:** `cargo test --all`
- **Integration tests:** Same; integration tests live under `*/tests/` or within crates.
- **CI (Rust):** GitHub Actions runs `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace --all-targets` on push and PRs.
- **GA4GH demo lifecycle (HelixTest):** The [Demo lifecycle (HelixTest)](.github/workflows/conformance.yml) workflow builds the **demo** stack (noop TES, `HELIXTEST_SKIP_AUTH`, HelixTest stubs). It is **not** institute or certification evidence. **Pilot auth evidence** is the scheduled [Pilot auth (HelixTest nightly)](.github/workflows/helixtest-pilot-auth.yml) workflow (`pilot.toml`, stubs off, no skip-auth). Coverage notes: [docs/HELIXTEST-INTEGRATION.md](docs/HELIXTEST-INTEGRATION.md). Docker TES: `make up-tes` / CI job `test-tes`.
- **MII Connect:** `cargo test -p ferrum-mii-connect` (includes golden manifest snapshot). Regenerating `profiles/mii/manifest.json` via `ferrum mii sync-manifest` is optional and may hit the public package registry; see [docs/MII-CONNECT.md](docs/MII-CONNECT.md).

---

## PR process and review

1. Open an issue or pick an existing one to discuss the change.
2. Fork, branch from `main`, and implement. Keep commits logical and messages clear.
3. Ensure tests pass and clippy is clean: `cargo test --all && cargo clippy --all-targets --all -- -D warnings`.
4. Open a PR against `main`. Fill in the PR template (if any); reference the issue.
5. Address review feedback. Maintainers will merge when approved and CI is green.

---

## Adding a new GA4GH service

Checklist for adding a new service crate (e.g. a new GA4GH API):

1. **Crate** — Add `crates/ferrum-<name>/` with `Cargo.toml` and dependency on `ferrum-core`.
2. **Router** — Expose a `router(state) -> Router` (or equivalent) that mounts routes under the standard path (e.g. `/ga4gh/<svc>/v1`).
3. **State** — Define an `AppState` (or use shared state) with DB pool, optional `Arc<dyn ferrum_storage::ObjectStorage>`, and any service-specific handles.
4. **Gateway** — In `ferrum-gateway`, add a config flag (e.g. `enable_<svc>`), construct state when enabled, and `app.nest("/ga4gh/<svc>/v1", ferrum_<svc>::router(state))`.
5. **Migrations** — Add SQL migrations to the crate that owns the tables, in `<crate>/migrations/postgres/` and `<crate>/migrations/sqlite/` (same version in both), dated after the v0.5.3 baseline (ADR-043 point 3). `ferrum-core/migrations` and `ferrum-embed/migrations` are a frozen baseline: never edit or add files there. `deploy/scripts/ci-migrations.sh` checks this; a crate new to the gateway needs an entry in `ferrum_gateway::crate_migration_sets()`. A table that several crates read and write (such as `pathogen_annotations`) takes its migrations in `ferrum-core/shared-migrations/{postgres,sqlite}`; that set runs right after the baseline in the gateway and in every standalone binary.
6. **Docs** — Update [ARCHITECTURE.md](docs/ARCHITECTURE.md), [GA4GH.md](docs/GA4GH.md), and [README.md](README.md) with the new service and endpoints.
7. **Tests** — Add unit tests and, if possible, an integration test that hits the new routes.

---

## Rust style guide

- **Formatting:** `rustfmt` (project default).
- **Linting:** `clippy` with `-D warnings`; fix all warnings in new code.
- **Naming:** Follow Rust API guidelines (e.g. `snake_case` for functions, `PascalCase` for types).
- **Errors:** Use `thiserror` / `anyhow` as in the rest of the repo; prefer typed errors in libraries.
- **Tests:** Add or extend **unit tests** for non-trivial logic (parsers, auth checks, URL/storage helpers). Prefer **deterministic** tests without network or real cloud credentials unless the crate already uses an integration pattern for them.
- **Docs:** Public items should have **`///` rustdoc** when behaviour is not obvious; link related types and security-relevant caveats where useful.

---

*[← Back to README](README.md)*
