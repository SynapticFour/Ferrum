# Compatibility pins (composition, not a monorepo)

Each product versions independently. This table is the **last combination we claim works together**. Consumers that import another repo must pin these refs — not `main`.

| Product | Role | Pin (Ferrum v0.5.21, 30 Dec 2026) |
|---------|------|-------------------|
| Ferrum | Data/compute | tag **v0.5.21** (`VERSIONS.lock` `FERRUM_VERSION`); image `:v0.5.21-compute` for BRA standalone (DRS and WES; `:v0.5.21-drs` for DRS only); one image per GA4GH standard since v0.5.5 (`:v0.5.21-trs`, `-beacon`, `-htsget`, `-wes`, `-tes`; ADR-044). BRA `main` pins `:v0.5.21-compute`. v0.5.21 hard-links workflow inputs on a shared filesystem (ADR-048), refuses a registered file that changed instead of serving it cut back, resolves a url-registered object to its own URL, and lets Nextflow and Snakemake hand their work to a TES. **Operators on a Compose deployment want this one:** the PostgreSQL migrations added after the frozen baseline had never been applied there, so a column the newer code writes was missing and the first write answered 500 with nothing in the log |
| ga4gh-infra | Identity | tag **ga4gh-infra-v0.2.19** (`b87aa8a`); Compose/GHCR stack images **`:0.2.19`** (crate version 0.2.19; `ga4gh-clearinghouse` for `external-auth` from the same tag). The `:0.2.18` images announce `0.2.17` in their `service-info`: the crates were not bumped for that tag, and every service answers `CARGO_PKG_VERSION`. Prefer `:0.2.19`, where the two agree |
| Solum | Clinical library | tag **v0.1.8**; consumes ferrum-core from Ferrum **v0.5.21** (Solum `config/ci/ferrum-revision.txt`) |
| Solum-Demo | Runnable clinical demo | Solum **v0.1.8** (`PINNED_VERSIONS.txt` `Solum-ref`) |
| HelixTest | Conformance (GA4GH only; Ferrum-only checks are `tools/ferrum-checks`) | tag **v0.2.3** (Ferrum `HELIXTEST_SHA`) |
| ferrum-meta | Schema plane | tag **v0.1.0** / SHA **e34fce4** (`FERRUM_META_SHA`; vendored into Ferrum `profiles/meta/schema/`). Do not vendor `main`. |
| HELIOS | Signed evidence | tag **v0.2.0** (PyPI `helios-audit==0.2.0`); reads export JSON from disk; no required Ferrum API. There is no `0.1.5` on PyPI: that tag carried pyproject 0.1.4 and the release went green shipping nothing |
| BRA | Researcher UI | tag **v0.2.23** (Ferrum's `compute` image `:v0.5.21-compute` as its DRS and WES; no WES of its own) |
| crypt4gh-rs | Crypt4GH crate | tag **v0.4.1-s4.6** (`bab22a9`), `[patch.crates-io]` in Ferrum, Solum, Synaptic-Core (HelixTest no longer uses it from v0.2.0) |

The tags `v0.5.17`, `v0.5.16`, `v0.5.15`, `v0.5.14`, `v0.5.13`, `v0.5.12`, `v0.5.11`, `v0.5.9`, `v0.5.8`, `v0.5.7`, `v0.5.6`, `v0.5.5`, `v0.5.4`, `v0.5.3` and `v0.5.2` pin ga4gh-infra 0.2.17, HelixTest v0.2.3 (redirects to another host or port fail), Solum v0.1.5 and HELIOS v0.1.4, the security releases of 16–18 December 2026. v0.5.1 and v0.5.0 pinned Solum v0.1.4, ga4gh-infra 0.2.16 and HelixTest v0.2.1. v0.4.0 moved Ferrum-only endpoints to `/api/v1` (ADR-042) and kept the old paths as deprecated aliases; v0.5.0 removes them (G7). Clients that still call the old paths get 404 or 405. The full join is recorded in `synapticfour-business/product/suite/suite-manifest.toml` (suite 2026.12).

Source of truth for Ferrum×infra×HelixTest×meta: this repo’s [`VERSIONS.lock`](../VERSIONS.lock). A product `main` may be ahead of this join.

## Release train

A **Ferrum tag** is the composition contract. After this table and `VERSIONS.lock` change:

1. Ferrum CI green against the new `GA4GH_INFRA_REF` (optional `clearinghouse` feature).
2. Lab-Kit Compose image tags follow the infra stack version when that repo is updated. Lab-Kit `main` is still on `:0.2.17`; this join moved to 0.2.18 on 2026-12-27 and Lab-Kit has not followed yet.
3. Showcase `PINNED_VERSIONS.txt` only after published artefacts are regenerated.
4. Demos (Ferrum-GA4GH-Demo, Solum-Demo) follow **one repo at a time**.

Do not cut ten sibling tags on the same day. Optional joins (Passports, Solum HTTP, BRA subject-link) stay optional.

Identity of each product: [IDENTITY.md](IDENTITY.md).
