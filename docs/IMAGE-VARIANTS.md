# Ferrum gateway image variants

Lab Kit and operators should **select a published variant**, not compile an ad-hoc matrix of every GA4GH combination. Runtime `FERRUM_SERVICES__ENABLE_*` still hides unused routes inside a variant.

## Published tags (`ghcr.io/synapticfour/ferrum`)

| Variant | Cargo | Surfaces compiled in | GHCR tags |
|---------|--------|----------------------|-----------|
| **full** | default (`full`) | Beacon, DRS, htsget, WES, TES, TRS, Passports, discovery, `/admin`, … | `:<sha>`, `:<sha>-full`, `:latest` (full image of the latest release; no other variant sets it), `:full`, version tags |
| **edge** | `--no-default-features --features edge` (= `profile-edge`, ADR-043) | DRS + Beacon + htsget + Crypt4GH on SQLite | `:<sha>-edge`, `:edge` |
| **edge-infra** | `--no-default-features --features edge,external-auth` | edge + ga4gh-infra clearinghouse + service-registry | `:<sha>-edge-infra`, `:edge-infra` |
| **drs** | `--no-default-features --features profile-drs` | ADR-043 profile `drs`: DRS 1.4, Ferrum DRS API (`/api/v1/drs`, ingest, metadata, sync), Crypt4GH, auth; SQLite or Postgres. No Beacon, htsget, WES, TES, TRS. Used by BRA standalone. | `:<sha>-drs`, `:drs`, `:<tag>-drs` |
| **compute** | `--no-default-features --features profile-compute`, Dockerfile target `runtime-compute` | ADR-043 profile `compute`: DRS as in `drs`, plus WES 1.1, TES 1.1, TRS 2.0 on Postgres. Debian runtime with a JRE and Nextflow 24.10.6 (`-dist`, checksum pinned); `FERRUM_WES_EXECUTOR=local` runs workflows in the container. Used by BRA standalone. | `:<sha>-compute`, `:compute`, `:<tag>-compute` |
| **full-infra** | default `full` + `--features external-auth,tes-docker` | full surfaces **plus** broker Passport clearinghouse / service-registry hooks **and** Bollard TES | `:<sha>-full-infra`, `:full-infra`, `:<tag>-full-infra` |

`:<sha>` without a suffix is always **full** (backward compatible).

**full-infra** is the published image that both validates ga4gh-infra Passports and compiles WES/TES/TRS/`/admin` (including `GET /admin/config` for ferrum-ui). From **v0.3.7**, `full-infra` also compiles **`tes-docker`** (Bollard) so `FERRUM_TES_BACKEND=docker` works; set `DOCKER_HOST` (e.g. socket proxy) and optionally `FERRUM_TES_ALLOWED_IMAGES`. Override still via `FERRUM_GATEWAY_FEATURES`.

htsget is part of **edge** at compile time; Lab Kit `field-edge` still sets `FERRUM_SERVICES__ENABLE_HTSGET=false` so the route is off. Since ADR-043 step 4, Beacon (with federation, reference data, Outbreak and residency routes) and htsget are gateway features (`beacon`, `htsget`), both in `full` and `edge`; `--no-default-features --features edge` is unchanged.

**Profile `drs` (ADR-043):** the **drs** image. `--no-default-features --features profile-drs` builds DRS 1.4, the Ferrum DRS API (`/api/v1/drs`, `/api/v1/ingest`, `/api/v1/metadata`, `/api/v1/sync`), Crypt4GH and auth on SQLite or Postgres, without Beacon, htsget, federation, reference data, WES, TES or TRS. Every other service path answers 404. CI proof: job `profile-drs` in `ci.yml` (`deploy/scripts/ci-profile.sh drs`). Owner isolation for BRA standalone: `[drs.isolation]` in [GA4GH.md](GA4GH.md#owner-isolation-drsisolation-bra-standalone).

**Profile `compute` (ADR-043 phase 3):** the **compute** image. `--no-default-features --features profile-compute` builds DRS (as in `drs`), WES, TES and TRS on Postgres; Beacon, htsget, federation, reference data, Passports, cohorts, workspaces, discovery and `/admin` answer 404. The image is the Dockerfile target `runtime-compute`: Debian with OpenJDK 17 and Nextflow 24.10.6, running as uid 65532, with `FERRUM_WES_EXECUTOR=local`, `FERRUM_WES_WORK_DIR=/data/wes-runs`, `NXF_HOME=/data/nextflow` and `NXF_OFFLINE=true`. Unset `FERRUM_WES_EXECUTOR` to send runs to TES instead. Workflows run with the gateway's environment (database URL, secrets), so set `FERRUM_WES_ALLOWED_WORKFLOW_SOURCES` to the workflows you trust (for example `file:///opt/workflows/`). CI proof: job `profile-compute` in `ci.yml` (`deploy/scripts/ci-profile.sh compute`), including a real Nextflow run with `workflow_params`.

**Profile `edge` (ADR-043 phase 2):** the **edge** image. `--features edge` is the same build as `--features profile-edge`: DRS, the Ferrum DRS API, Beacon v2 (Outbreak Mode, residency audit, reference data, DRS × Beacon VCF indexing), htsget and Crypt4GH on SQLite. WES, TES, TRS, Passports, cohorts, workspaces and `/admin` answer 404. CI proof: job `profile-edge` in `ci.yml` (`deploy/scripts/ci-profile.sh edge`), with HelixTest `--profile edge` on the fixtures in `profiles/edge/fixtures/`.

## Which images can run a workflow

Serving the WES API and being able to run a workflow are different things. Only **compute** and
**wes** are built on `runtime-compute`: Debian with an OpenJDK 17 JRE and Nextflow, so
`FERRUM_WES_EXECUTOR=local` can run a Nextflow workflow inside the container. Every other
variant, **`full` and `full-infra` included**, is distroless static: no shell, no JRE, no
Nextflow, no Python. WES there can only hand runs to TES.

No published image contains a WDL engine. `FERRUM_WES_WDL_ENGINE=miniwdl` needs miniwdl on the
`PATH`, and `cromwell` needs a JAR at `FERRUM_WES_CROMWELL_JAR`; neither is in any image, so a
WDL run needs one mounted in or an image of your own. Found on 2026-12-28 by building from the
tag because `full-infra` had no miniwdl
([evidence](evidence/2026-12-28-theiagen-workflows-on-v0.5.19/README.md)).

Since then a node **refuses to start** when `FERRUM_WES_WDL_ENGINE` or `FERRUM_WES_CROMWELL_JAR` is set and the engine is not actually there, naming the setting. A node that sets neither starts as before: nothing is promised about WDL and the run-time error already names what to set.

**Single-standard images (ADR-044):** `trs`, `beacon`, `htsget`, `wes` and `tes`, built with `--no-default-features --features profile-<name>`, tags `:<tag>-<name>`. Each serves one GA4GH standard and answers 404 on the others; trs, beacon, wes and tes contain no DRS, htsget contains DRS as its object store. `wes` uses the `runtime-compute` stage (JRE and Nextflow) like `compute`. Configuration, Compose examples and `ferrum beacon-index`: [BUILDING-BLOCKS.md](BUILDING-BLOCKS.md). CI proof: matrix job `profile-standard` in `ci.yml`.

## Local / custom architecture

GHCR gateway images are multi-arch from tag **v0.3.12**: **linux/amd64** and **linux/arm64**, musl/distroless. Tag v0.3.11 has no gateway images (its arm64 build failed); v0.3.10 and earlier are amd64-only; check with `docker buildx imagetools inspect ghcr.io/synapticfour/ferrum:<tag>`. For a local build, a custom feature set, or air-gap:

```bash
./scripts/build-variant-image.sh --variant edge --platform linux/arm64 --tag ferrum:edge-local
```

Ferrum-Lab-Kit wraps the same script (`lab-kit build image`). Override cargo features only when you know the gateway feature flags:

```bash
./scripts/build-variant-image.sh --features edge,external-auth --platform linux/arm64
```

`FERRUM_GATEWAY_FEATURES` always implies `--no-default-features`.

## Data directory

Every image has an empty `/data` (with `/data/objects`) owned by the nonroot user (65532). Mount a named volume there and point SQLite and local storage at it (`FERRUM_DATABASE__SQLITE_PATH=/data/ferrum.db`, `FERRUM_STORAGE__BASE_PATH=/data/objects`). Docker gives a new named volume the image's permissions, so neither root nor an init container is needed. A bind mount keeps the host's permissions: make it writable for uid 65532.

## Docker build args (`deploy/Dockerfile` and `deploy/Dockerfile.gateway`)

| ARG | Meaning |
|-----|---------|
| `FERRUM_VARIANT` | `full` (default), `edge`, `edge-infra`, `full-infra`, `drs`, `compute`, `trs`, `beacon`, `htsget`, `wes`, `tes` |
| `FERRUM_GATEWAY_FEATURES` | Optional cargo feature list; overrides `FERRUM_VARIANT` |
| `TARGETARCH` | `amd64` / `arm64` (BuildKit). Selects musl target in `deploy/Dockerfile`. |
| `FERRUM_GIT_SHA` | Recorded as `FERRUM_BUILD__GIT_SHA` |
| `FERRUM_BUILD_PROFILE` | Recorded as `FERRUM_BUILD__PROFILE` |

## Lab Kit mapping

| Profile / selection | Variant |
|---------------------|---------|
| `field-edge`, `beacon-only`, no WES/TES/TRS | `edge` |
| `field-edge+infra` (and other co-deploy without WES/TES/TRS) | `edge-infra` |
| `institute`, `drs-wes`, GDI, any WES/TES/TRS (built-in passports) | `full` |
| institute + ga4gh-infra broker Passports (WES/TES/TRS/admin) | `full-infra` |

## Which variant is the external-auth gateway

`edge-infra` is the SQLite image for external auth (ga4gh-infra clearinghouse and service registry) with DRS, Beacon, htsget, and Crypt4GH. It does not serve WES, TES, TRS, or Passports, and it does not compile `/admin`. `full-infra` is the Postgres image that adds those full surfaces **and** `external-auth`. `full` is the same full surfaces without `external-auth`. `edge` is SQLite without `external-auth`.

WES/TES HelixTest stubs are process env (`FERRUM_WES_HELIXTEST_STUBS` / `FERRUM_TES_HELIXTEST_STUB`), not an image variant. When stubs are on, service-info must label itself **simulated** (see ADR-033).

GHCR publish builds each gateway variant twice, natively: amd64 on `ubuntu-latest`, arm64 on `ubuntu-24.04-arm`. Each pushes by digest; `docker-gateway-merge` joins both under the tags. `ferrum-ui` builds its static files once and publishes the nginx stage for both architectures.

## GHCR matrix / runner minutes

Tag pushes build `full`, `edge`, `edge-infra`, `full-infra`, `drs`, `compute` and the ADR-044 single-standard images `trs`, `beacon`, `htsget`, `wes`, `tes` for two architectures (22 gateway jobs, 11 merge jobs) plus `ferrum-ui`. `workflow_dispatch` defaults to `["full","edge","edge-infra","drs","compute"]`; pass `variants: '["full-infra"]'` to build only that gateway (plus UI). Rough wall time per gateway job on `ubuntu-latest` with GHA cache warm: **15–25 minutes**; cold: **30–45 minutes**. Four-variant tag run ≈ **120–200 runner-minutes** for gateways (both architectures; free on public repositories) + ~10–20 for UI (parallel matrix).

## Health, readiness, metrics

`GET /health` returns `status` `ok` or `degraded`. Degraded means low disk space on the configured data path or clock skew past the NTP threshold. `GET /ready` returns `status` `ready` and does not check the database. This pass does not make `/ready` stricter.

There is no Prometheus scrape route. WES run metrics (`GET /api/v1/wes/runs/{id}/metrics`) are per-run JSON on the full image. They are not a node exporter.

## The checks image

`ghcr.io/synapticfour/ferrum-checks` is not a gateway variant. It holds one binary,
`ferrum-checks`, static on distroless (~10 MB, `deploy/Dockerfile.checks`), for the two
architectures the gateway is built for. Same tags as a release: `:<sha>`, `:v<version>`,
and `:latest` from the default branch.

It exists because the checks used to run only in CI, against a gateway that same job had
built. That proves the code; it does not look at the node an operator runs. With the image,
the checks run next to that node:

```sh
docker run --rm --network <the node's network> \
  ghcr.io/synapticfour/ferrum-checks:<tag> \
  --base http://field-node:8080 --suite ont --report json
```

It reads a node over HTTP and writes a report to standard output. It never writes to the
node's disk, and it has no shell. GA4GH conformance is not its job — that stays HelixTest
(ADR-042); this covers the Ferrum-only endpoints under `/api/v1`.

`ci.yml` builds it on every change and checks that an absent node comes back as failures
rather than a clean run, so a broken Dockerfile does not wait for a tag to surface.
