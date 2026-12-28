# Compatibility pins (composition, not a monorepo)

Each product versions independently. This table is the **last combination we claim works together**. Consumers that import another repo must pin these refs — not `main`.

| Product | Role | Pin (Ferrum v0.5.18, 27 Dec 2026) |
|---------|------|-------------------|
| Ferrum | Data/compute | tag **v0.5.19** (`VERSIONS.lock` `FERRUM_VERSION`); image `:v0.5.19-compute` for BRA standalone (DRS and WES; `:v0.5.19-drs` for DRS only); one image per GA4GH standard since v0.5.5 (`:v0.5.19-trs`, `-beacon`, `-htsget`, `-wes`, `-tes`; ADR-044). BRA `main` pins `:v0.5.19-compute`. v0.5.19 is a fix release: a stream that ended early looked like a complete object, so a caller kept a prefix and believed it had the whole file. Consumers that serve Crypt4GH objects, which is the default, want this one |
| ga4gh-infra | Identity | tag **ga4gh-infra-v0.2.18** (`043e91c`); Compose/GHCR stack images **`:0.2.18`** (crate version 0.2.18; `ga4gh-clearinghouse` for `external-auth` from the same tag) |
| Solum | Clinical library | tag **v0.1.7**; consumes ferrum-core from Ferrum **v0.5.16** (Solum `config/ci/ferrum-revision.txt`). Neither v0.5.17 nor v0.5.18 changes code Solum links -- the first made the four version numbers one, the second only rebuilt the images -- so the join holds across both steps |
| Solum-Demo | Runnable clinical demo | Solum **v0.1.7** (`PINNED_VERSIONS.txt` `Solum-ref`) |
| HelixTest | Conformance (GA4GH only; Ferrum-only checks are `tools/ferrum-checks`) | tag **v0.2.3** (Ferrum `HELIXTEST_SHA`) |
| ferrum-meta | Schema plane | tag **v0.1.0** / SHA **e34fce4** (`FERRUM_META_SHA`; vendored into Ferrum `profiles/meta/schema/`). Do not vendor `main`. |
| HELIOS | Signed evidence | tag **v0.1.5** (PyPI `helios-audit==0.1.5`); reads export JSON from disk; no required Ferrum API |
| BRA | Researcher UI | tag **v0.2.21** (Ferrum's `compute` image `:v0.5.17-compute` as its DRS and WES; no WES of its own) |
| crypt4gh-rs | Crypt4GH crate | tag **v0.4.1-s4.4** (`9bd5460`), `[patch.crates-io]` in Ferrum, Solum, Synaptic-Core (HelixTest no longer uses it from v0.2.0) |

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
