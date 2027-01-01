# Deployment shapes

What each shape **needs**, and what is **verified**. Helix baseline: HelixTest already runs; Helix productizes conformance/security/benchmark; evidence stays HELIOS. Green CI is not GA4GH certification. No clinical pilot deployment is claimed.

## Shapes

| Shape | Processes / deps | Auth / TES | Verified? |
|-------|------------------|------------|-----------|
| **Edge** | **One** Ferrum gateway process; SQLite (or embedded DB path); **local files** for objects (`FERRUM_STORAGE__BACKEND=local`). No Postgres, no object store, no IdP required. | Operator config; often offline JWKS cache | `make edge` / native binary paths exist. **Offline edge install from the GitHub offline bundle: documented-not-verified** until someone runs `import_offline_bundle` + edge on air-gapped hardware and records evidence. |
| **Lean node (`deploy/lean-node/`)** | The Edge shape above, as a compose profile an operator can copy: one gateway process, SQLite, local files, Caddy for TLS. Two containers, no Postgres, no object store. | External broker (`BROKER_ISSUER`); accepts other nodes' brokers via `FERRUM_AUTH__TRUSTED_ISSUERS` (N2) | Peak resident memory **measured in CI** against a 128 MB check (19 MB at rest and under light traffic, container capped at 512 MB); the compose file is read with `.env.example` on every change. A node under real load is **not** covered: see `deploy/lean-node/README.md`. |
| **A field node that computes (`full` or `compute` profile + Postgres)** | For a site that must run a pipeline while offline: assembly, AMR typing, lineage calling. Not a bigger lean node -- a different shape. WES refuses SQLite on purpose (`WES requires PostgreSQL`), so this needs Postgres, a second database to back up, and hardware that can carry both. | As the full profile | Choose it deliberately (ADR-045). The lean node stays WES-free because that is the property it exists to prove; a team with no network for days learns of a bad run at the hub, and the instrument's own numbers are what answer "keep or re-prep" in the field. |
| **Lean node + its own ADS (`deploy/lean-node/docker-compose.ads.yml`)** | The lean node, plus the GA4GH Access Decision Service on SQLite: the institute that holds the data decides about it, instead of asking the hub (N4). Three containers, still no Postgres. | Same broker as the node — and it must be the same one, which `check-ads.sh` enforces because nothing at runtime does | ADS measured at **23 MB resident**, capped at 128 MB; the node's own budget is unchanged. The overlay is merged with the base file in CI, and `test-check-ads.sh` covers the mistakes the checker exists for. Signed visas and a DAC browser are **not** in this shape: both need the full stack. |
| **Demo / laptop (`make up`)** | Gateway + **Postgres** + **S3 object store** (reference: SeaweedFS) + Keycloak + UI + init + nginx. | Auth **off**; TES **noop**; HelixTest stubs **on** | CI HelixTest / microbench against this Compose family. |
| **Demo + real TES (`make up-tes`)** | Demo stack + Docker TES backend. | inherits demo | CI `test-tes` when stack is up. |
| **Full / pilot (`make up-pilot-local`)** | Demo deps + **ga4gh-infra** (broker, visa-registry, ADS, …) + mock-idp. | Passport / JWKS | Local pilot CI jobs; not a clinical pilot. |
| **Helm / k8s** | Gateway Deployment; **operator-supplied** Postgres + S3 (+ optional IdP). Chart does not install Postgres/Seaweed/MinIO. | values-driven | Chart packages; cluster bring-up is operator-verified. |

## “One gateway” means

The **full** gateway is one HTTP process for DRS, WES, TES, TRS, Beacon, htsget, Passports, and Crypt4GH — not “zero dependencies.”

- **Edge binary:** DRS, Beacon, htsget, and Crypt4GH, in one process with local disk and SQLite. It does not serve WES, TES, TRS, or Passports.
- **Full demo:** the full gateway process **plus** Postgres and object storage (and usually an IdP/broker for Passports).

## Reaching an edge node from the network

The edge profile listens on `127.0.0.1:8080` when neither a config file nor `FERRUM_BIND` sets `bind`. The full profile stays `0.0.0.0:8080`. A process bound only to loopback inside a container is not reached by a published port or by another container's DNS name. Set `FERRUM_BIND` (for example `0.0.0.0:8080` inside a container) and control exposure with the published port or a firewall. Ferrum-Lab-Kit sets `FERRUM_BIND` explicitly. The Demo Pi installer and village compose need the same explicit bind (see `_review/edge-bind-usage.md`).

## “All APIs in one offline binary”

**Not verified** as a single claim. The release ships gateway tarballs and (optionally) an offline *image* bundle for the Compose demo shape. The edge binary serves DRS, Beacon, htsget, and Crypt4GH with local storage. It does not serve WES, TES, TRS, or Passports, and it is not the same artifact as the full Compose offline tarball. Treat “offline” as shape-specific until an operator records a successful air-gapped run ([documented-not-verified](#shapes) for edge offline bundle).

## Object storage

Reference Compose uses **SeaweedFS** (Apache-2.0). Garage (AGPL-3.0) and MinIO (AGPL-3.0, Hub/binary currently unusable anonymously) are BYO / alternatives — [TESTED-S3-BACKENDS.md](TESTED-S3-BACKENDS.md).

## Prerequisites (`make up`)

- Docker Engine
- Compose: **`docker compose`** (plugin) **or** standalone **`docker-compose`** — Makefile detects either via `deploy/scripts/compose-cmd.sh`
- Enough RAM/disk for Postgres + SeaweedFS + Keycloak + gateway builds
