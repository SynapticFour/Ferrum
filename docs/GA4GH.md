# GA4GH standards implementation

This document lists each GA4GH standard implemented by Ferrum: version, specification link, endpoints, auth requirements, Ferrum-specific extensions, and known limitations.

---

## If you already work with GA4GH APIs

These patterns match what many **reference stacks**, **Starter Kit** deployments, and **interop tutorials** in the GA4GH ecosystem use—so Ferrum should feel familiar:

| Convention | How Ferrum maps to it |
|------------|------------------------|
| **Path layout** | APIs live under **`/ga4gh/<product>/<major-version>/…`** on the **gateway** (single host), e.g. `…/ga4gh/drs/v1/…`, `…/ga4gh/wes/v1/…` — the usual prefix pattern for [GA4GH technical standards](https://www.ga4gh.org/) and their published OpenAPI bases. |
| **Service info** | Each product exposes **`GET …/service-info`** (DRS, WES, TES, TRS, htsget reads/variants). The cross-product [**GA4GH Discovery service-info**](https://github.com/ga4gh-discovery/ga4gh-service-info) spec describes the common metadata shape; **removing `/service-info` from the URL** yields the usual **API base** clients expect for that service (see also [Starter Kit — configuring service-info](https://starterkit.ga4gh.org/docs/concepts-and-guides/configuring-service-info)). |
| **Bearer auth & Passports** | Protected routes expect **`Authorization: Bearer <JWT>`** when auth is enabled; **GA4GH Passports / Visas** ([Passport v1](https://github.com/ga4gh-duri/ga4gh-passport-v1)) are validated for dataset and service access—aligned with **AAI** practice in ELIXIR and other nodes. |
| **`drs://` URIs** | Objects use canonical **`drs://<drs_hostname>/<object_id>`** (hostname from Ferrum DRS config, not the full HTTP path). Resolve with **`GET /ga4gh/drs/v1/objects/{id}`** or by passing the URI where the API accepts it. |
| **DRS access vs bytes** | Use **`GET …/access/{access_id}`** for a **JSON** URL (and optional presigned URL on S3/MinIO); use **`GET …/stream`** for **raw bytes**—see [DRS: access vs stream](#drs-get-accessaccess_id-vs-get-stream). |
| **OpenAPI** | **Source of truth** is the published OpenAPI for each GA4GH standard ([links below](#drs-data-repository-service)). Ferrum commits one document per product with only the operations the specification defines (`docs/openapi/ga4gh-<product>.openapi.json`, also served at `/ga4gh/<product>/<version>/openapi.json`), and one Ferrum API document for everything Ferrum adds (`docs/openapi/ferrum-api.openapi.json`). See [openapi/README.md](openapi/README.md). These are implementation maps, not replacement specs. |
| **Conformance-style checks** | Community-oriented automated checks: **[HelixTest](https://github.com/SynapticFour/HelixTest)** in Ferrum mode (see [HELIXTEST-INTEGRATION.md](HELIXTEST-INTEGRATION.md)); align expectations with official **testbeds** and implementers’ forums rather than assuming CI covers every spec edge case. |

**Not every GA4GH product has a single global registry** you must register with to be “valid”—interop is usually **pairwise** (your client ↔ your Ferrum base URL + auth). For **federated** setups (e.g. Beacon networks), follow that network’s registration and metadata requirements.

---

## What is GA4GH and what Ferrum adds (ADR-042)

Paths under **`/ga4gh/<product>/<version>/`** carry only what the released GA4GH specification defines. Every Ferrum-only endpoint lives under **`/api/v1/…`**. The tables below list both, in separate tables per product.

**Migration.** The Ferrum-only endpoints below used to sit under the GA4GH paths. v0.4.x answered the old paths as deprecated aliases (`Deprecation`, `Sunset: Fri, 15 Jan 2027`, `Link: rel="successor-version"`). Since v0.5.0 (G7) the old paths answer 404 or 405; only the new paths work.

| Old path (removed in v0.5.0) | New path |
|-----------------------------|----------|
| `/ga4gh/drs/v1/objects` (`GET` list, `POST` create) | `/api/v1/drs/objects` |
| `/ga4gh/drs/v1/objects/{id}` (`PUT`, `DELETE`) | `/api/v1/drs/objects/{id}` |
| `/ga4gh/drs/v1/objects/{id}/stream`, `/view`, `/contents`, `/provenance` | `/api/v1/drs/objects/{id}/…` |
| `/ga4gh/drs/v1/ingest/file`, `/url`, `/batch` | `/api/v1/drs/ingest/…` |
| `/ga4gh/wes/v1/runs/{id}/resume`, `/logs/stream`, `/logs/stdout`, `/logs/stderr`, `/outputs/files/{file_id}`, `/provenance`, `/export/ro-crate`, `/metrics`, `/metrics/report` | `/api/v1/wes/runs/{id}/…` |
| `/ga4gh/wes/v1/runs/stale/reconcile`, `/provenance/graph`, `/cost/estimate`, `/cost/summary`, `/cache`, `/cache/stats` | `/api/v1/wes/…` |
| `/ga4gh/tes/v1/tasks/{id}/cancel` | `/ga4gh/tes/v1/tasks/{id}:cancel` (TES 1.1) or `/api/v1/tes/tasks/{id}/cancel` |
| `/ga4gh/tes/v1/demo/echo-output` | `/api/v1/tes/demo/echo-output` |
| `/ga4gh/trs/v2/internal/register`, `/tools/{id}/versions/{v}/descriptor[/{type}]` | `/api/v1/trs/…` |
| `/ga4gh/crypt4gh/v1/…` (Crypt4GH is a file format, not an API) | `/api/v1/crypt4gh/…` |
| `/ga4gh/beacon/v2/query`, `/g_variants/query`, `/individuals/query`, `/biosamples/query` (POST) | `POST /ga4gh/beacon/v2/g_variants`, `/individuals`, `/biosamples` (Beacon v2), or `/api/v1/beacon/…` |

DRS access URLs, htsget tickets and WES run logs now point at the new paths. WES tool auto-registration maps a TRS base of `…/ga4gh/trs/v2` to `…/api/v1/trs`.

---

## DRS (Data Repository Service)

- **Version:** 1.4
- **Specification:** [ga4gh/data-repository-service-schemas](https://ga4gh.github.io/data-repository-service-schemas/)

**GA4GH DRS**

| Method | Path | Description | Auth required |
|--------|------|-------------|----------------|
| GET | `/ga4gh/drs/v1/service-info` | Service info | No |
| GET | `/ga4gh/drs/v1/objects/{object_id}` | Get object metadata | Optional (config) |
| OPTIONS | `/ga4gh/drs/v1/objects/{object_id}` | Authorization information | No |
| GET | `/ga4gh/drs/v1/objects/{object_id}/access/{access_id}` | **JSON** AccessUrl: download **URL** (+ optional headers); **not** object bytes | Yes (when auth enabled) |

Not implemented from DRS 1.4: bulk retrieval (`POST /objects`), bulk authorization (`OPTIONS /objects`), Passport-in-body `POST /objects/{object_id}`.

**Ferrum extensions** (`/api/v1/drs`)

| Method | Path | Description | Auth required |
|--------|------|-------------|----------------|
| GET | `/api/v1/drs/objects` | List objects (paginated) | See `anonymous_read` |
| POST | `/api/v1/drs/objects` | Register a stored file (collector or admin) | Yes |
| PUT | `/api/v1/drs/objects/{object_id}` | Update object (owner, editor of its workspace, or admin) | Yes |
| DELETE | `/api/v1/drs/objects/{object_id}` | Delete object (owner, editor of its workspace, or admin) | Yes |
| GET | `/api/v1/drs/objects/{object_id}/stream` | **Binary** octet stream of object bytes; Crypt4GH at-rest objects decrypted server-side when configured | Optional (dataset rules apply) |
| GET | `/api/v1/drs/objects/{object_id}/view` | Inline preview | Optional |
| GET | `/api/v1/drs/objects/{object_id}/contents` | Bundle members | Optional |
| GET | `/api/v1/drs/objects/{object_id}/provenance` | Provenance graph of the object | Optional |
| POST | `/api/v1/drs/ingest/file` | Multipart file upload | Yes |
| POST | `/api/v1/drs/ingest/url` | Ingest from URL | Yes |
| POST | `/api/v1/drs/ingest/batch` | Batch ingest | Yes |

When `FERRUM_AUTH__REQUIRE_AUTH=true` (or config `require_auth`, which defaults on), `POST`, `PUT`, and `DELETE` on `/api/v1/drs/objects`, and `POST` on `/ingest/file`, `/ingest/url`, and `/ingest/batch`, return **401** if the bearer token is missing. Omitting `workspace_id` does not skip that check (ADR-027). A token that is present still has to be a workspace editor or owner when `workspace_id` is set. `require_auth=false` is the explicit non-pilot switch. It is not the default.

### Reading without signing in: `anonymous_read` (ADR-049)

Objects bound to a dataset or a workspace always need the matching permission. For all other objects, `auth.anonymous_read` (env `FERRUM_AUTH__ANONYMOUS_READ`) says what a caller who is not signed in may read:

| Value | List and details | File contents |
|---|---|---|
| `none` | 401 | 401 |
| `metadata` | yes | 401 |
| `all` | yes | yes |

When the setting is missing:

- **A new node** with `require_auth = true` answers `none`. It decides this at its first start and keeps it.
- **A node that already held objects before v0.5.24** keeps `all`, as before, and logs a warning at every start. Set `none` to close it, or `all` to keep it and silence the warning.
- With `require_auth = false` (trials only) everyone reads everything.

It covers the DRS routes, `/stream`, `/view`, `/contents`, `/sequence`, `/provenance` and htsget. `service-info` and `/health` stay open.

Beacon has [its own levels](#beacon-v2) for each dataset. On a node with `none` or `metadata`, the dataset that an uploaded VCF creates starts as `controlled`, and pathogen queries need a sign-in. An administrator can open a dataset.

**Signed in does not mean allowed to see one file and not another.** With `none`, everyone whose sign-in this node accepts reads every object that belongs to no dataset and no workspace. At a node that accepts a large identity provider, that can be many people. To limit files to certain people, bind them to a dataset or workspace, or use [owner isolation](#owner-isolation-drsisolation-bra-standalone).

The older switch `auth.require_passport_for_bytes` (ADR-030) still works: `true` is `metadata`, `false` is `all`. `anonymous_read` wins when both are set.

With external auth, Visas that Ferrum fetches from the issuer's UserInfo endpoint (Passports without embedded Visas, ADR-034) are reused for at most `FERRUM_AUTH__USERINFO_CACHE_SECS` seconds (default **60**, `0` turns the cache off, max 3600), and never past the token's `exp`. A Visa revoked at the broker or visa-registry stops working within that time (ADR-038).

`POST /ga4gh/drs/v1/objects` does not accept a caller-supplied `access_url`. `create_object_with_id` writes `access_url` as `https://{FERRUM_DRS_HOSTNAME}/ga4gh/drs/v1/objects/{id}/access/{access_id}`. `FERRUM_PUBLIC_BASE_URL` is a separate public prefix (htsget tickets and other links). It does not replace that hostname. To publish a GIAB file, register a catalog object whose bytes contain the NCBI URL (`storage_backend=local`), or `POST /api/v1/ingest/register` with `kind: "url"` so the external URL is the storage key. The DRS access method URL is still the Ferrum access URL, not the GIAB URL.

### Who sees which object

`GET /objects/{id}`, the byte paths and the catalog `GET /api/v1/drs/objects` apply the same rules. The catalog leaves out what the caller may not see, and `offset`/`limit` count visible objects. The rules are registered access policies (ADR-043, crate `ferrum-drs-policy`):

- an object bound to a dataset needs a dataset grant (Passport visa or ADS);
- an object bound to a workspace needs membership;
- Outbreak Mode and Solum consent apply when they are configured;
- owner isolation applies when `[drs.isolation]` is set (below).

Without any policy, bound objects are refused (fail closed).

### Owner isolation (`[drs.isolation]`, BRA standalone)

Ferrum records who created each object: the caller's subject and team. `[drs.isolation] mode` decides who sees it. The modes are the same as BRA's `ISOLATION_MODE`:

| `mode` | Who sees an object |
|---|---|
| `off` (default) | No owner rule. Datasets and workspaces decide as above. |
| `user` | The caller who created it. |
| `team` | Anyone in the creator's team. |
| `open` | Everyone (development and demos only). |

In `user` and `team` mode:
- creating an object needs a signed-in caller;
- objects without a recorded owner (created before this release, or anonymously) stay hidden;
- admins (`ferrum:admin`) see everything.

The team comes from the token, in BRA's order:
1. the first `AffiliationAndRole` visa → `org:<value>`
2. the first entry of `groups_claim`, prefixed with `groups_prefix`
3. `organization_claim` → `org:<value>`
4. otherwise `user:<sub>`, a team of one

`PUT` and `DELETE` on `/api/v1/drs/objects/{id}` first check that the caller may see the object. To import objects whose owner is not the importing admin, use `PUT /api/v1/drs/objects/{id}/owner` with `{"owner_sub": …, "owner_team": …}` (requires `ferrum:admin`).

Set the claim names to the values of BRA's IdP profile, so that both compute the same team:

```toml
[drs.isolation]
mode = "team"                      # FERRUM_DRS__ISOLATION__MODE
groups_claim = "groups"            # FERRUM_DRS__ISOLATION__GROUPS_CLAIM
groups_prefix = "group:"           # FERRUM_DRS__ISOLATION__GROUPS_PREFIX
organization_claim = "organization" # FERRUM_DRS__ISOLATION__ORGANIZATION_CLAIM
```

### Versioned ingest API (Lab Kit / automation)

Stable routes on the **gateway** (same auth as DRS). Errors: JSON `{ "code", "message", "details?" }`. Reference: [INGEST-LAB-KIT.md](INGEST-LAB-KIT.md).

| Method | Path | Description |
|--------|------|-------------|
| POST | `/api/v1/ingest/register` | Register URLs or existing storage objects (metadata-only bind) |
| POST | `/api/v1/ingest/register/confirm` | Confirm registered files that were restored or moved, by checksum or on the caller's word |
| POST | `/api/v1/ingest/upload` | Multipart upload; optional Crypt4GH; `client_request_id` for idempotency |
| GET | `/api/v1/ingest/jobs/{job_id}` | Job status and result |

**Also Ferrum:** Ingest under `/api/v1/drs/ingest/*` and `/api/v1/ingest/*`; `GET /api/v1/drs/objects/{id}/stream` for plaintext delivery of Crypt4GH-encrypted blobs (see [CRYPT4GH.md](CRYPT4GH.md)); Crypt4GH header re-wrap via `X-Crypt4GH-Public-Key` where layered.
**Limitations:** Bundles use same storage model; no custom `access_id` types beyond `https`.

### DRS: `GET .../access/{access_id}` vs `GET .../stream`

| Endpoint | Response | Notes |
|----------|----------|--------|
| **`.../access/{access_id}`** | **`application/json`** — `url` string (and optional `headers`, `expires_at`) | `access_url` in the DB may be a JSON string or `{"url":"…"}`; both are read correctly. For **S3/MinIO** backends, Ferrum may replace `url` with a **presigned** URL when presigning is configured; if presign fails, the stored URL is returned (logged warning). |
| **`.../stream`** | **Raw bytes** (`Content-Type` from object metadata or `application/octet-stream`) | Direct read from storage (with optional Crypt4GH decrypt). **Not** a JSON wrapper. |

Same distinction as [TES-DOCKER-BACKEND.md — DRS: metadata vs bytes](TES-DOCKER-BACKEND.md#drs-metadata-vs-bytes-cross-reference).

### Nested containers & WES → TES volume strategy

Workflow engines started via **WES → TES** may run **nested** containers (`docker`/`podman` inside the task). Host bind mounts and scratch paths must be consistent on the **host** (see [TES-DOCKER-BACKEND.md — Nested container execution / Host path contract](TES-DOCKER-BACKEND.md#nested-container-execution--host-path-contract-wes--tes)). **Symmetric host path vs `/work`-only** alignment between WES defaults and site mounts is **documented as an open design area**, not fully automated in code.

---

## WES (Workflow Execution Service)

- **Version:** 1.1
- **Specification:** [ga4gh/workflow-execution-service-schemas](https://ga4gh.github.io/workflow-execution-service-schemas/)

**GA4GH WES**

| Method | Path | Description | Auth required |
|--------|------|-------------|----------------|
| GET | `/ga4gh/wes/v1/service-info` | Service info | No |
| GET | `/ga4gh/wes/v1/runs` | List runs | Yes |
| POST | `/ga4gh/wes/v1/runs` | Submit run | Yes |
| GET | `/ga4gh/wes/v1/runs/{run_id}` | Run log | Yes |
| GET | `/ga4gh/wes/v1/runs/{run_id}/status` | Run status | Yes |
| POST | `/ga4gh/wes/v1/runs/{run_id}/cancel` | Cancel run | Yes |
| GET | `/ga4gh/wes/v1/runs/{run_id}/tasks` | List tasks | Yes |

**Ferrum extensions** (`/api/v1/wes`)

| Method | Path | Description |
|--------|------|-------------|
| POST | `/api/v1/wes/runs/{run_id}/resume` | Resume from checkpoint |
| GET | `/api/v1/wes/runs/{run_id}/logs/stream` | Stream logs (SSE) |
| GET | `/api/v1/wes/runs/{run_id}/logs/stdout`, `/logs/stderr` | Stored log files (the run log's `stdout`/`stderr` point here) |
| GET | `/api/v1/wes/runs/{run_id}/outputs/files/{file_id}` | Output file download or preview |
| GET | `/api/v1/wes/runs/{run_id}/provenance`, `/api/v1/wes/provenance/graph` | Provenance |
| GET | `/api/v1/wes/runs/{run_id}/export/ro-crate` | RO-Crate export |
| GET | `/api/v1/wes/runs/{run_id}/metrics`, `/metrics/report` | Resource metrics |
| POST/GET | `/api/v1/wes/cost/estimate`, `/cost/summary` | Cost |
| GET/DELETE | `/api/v1/wes/cache/stats`, `/cache` | Call cache |
| POST | `/api/v1/wes/runs/stale/reconcile` | Reconcile stale runs (admin) |

**Also Ferrum:** DRS URI resolution for workflow inputs; Slurm backend via `workflow_engine_params` (`ferrum_backend=slurm`). LSF is not implemented.
**Limitations:** Engine-specific params depend on executor (Nextflow, CWL, WDL, Snakemake).
**Workflow types:** See **[WES-WORKFLOW-ENGINES.md](WES-WORKFLOW-ENGINES.md)** (`nextflow` / `nxf` / **`NFL`**, WDL, CWL, Snakemake; TES default images).

---

## TES (Task Execution Service)

- **Version:** 1.1
- **Specification:** [ga4gh/task-execution-service-schemas](https://ga4gh.github.io/task-execution-service-schemas/)

| Method | Path | Description | Auth required |
|--------|------|-------------|----------------|
| POST | `/ga4gh/tes/v1/tasks` | Create task | Yes |
| GET | `/ga4gh/tes/v1/tasks/{id}` | Get task | Yes |
| GET | `/ga4gh/tes/v1/tasks` | List tasks | Yes |
| POST | `/ga4gh/tes/v1/tasks/{id}:cancel` | Cancel task (TES 1.1; answers `{}`) | Yes |
| GET | `/ga4gh/tes/v1/service-info` | Service info | No |

**Ferrum extensions** (`/api/v1/tes`): `POST /api/v1/tes/tasks/{id}/cancel` (older cancel form, answers `{"id": …}`), `GET /api/v1/tes/demo/echo-output` (demo only).

**Also Ferrum:** HPC backend (Slurm) for task execution; Docker/Podman executors accept optional **`executors[].entrypoint`** (Docker Engine API semantics) for images with a fixed `ENTRYPOINT`. See [TES-DOCKER-BACKEND.md](TES-DOCKER-BACKEND.md).
**Limitations:** Input/output mounting follows TES spec; DRS inputs resolved to URLs or paths by executor.

---

## TRS (Tool Registry Service)

- **Version:** 2.0
- **Specification:** [ga4gh/tool-registry-service-schemas](https://ga4gh.github.io/tool-registry-service-schemas/)

| Method | Path | Description | Auth required |
|--------|------|-------------|----------------|
| GET | `/ga4gh/trs/v2/tools` | List tools | No |
| GET | `/ga4gh/trs/v2/tools/{id}` | Get tool | No |
| GET | `/ga4gh/trs/v2/tools/{id}/versions` | List versions | No |
| GET | `/ga4gh/trs/v2/tools/{id}/versions/{version_id}/{type}/descriptor` | Get descriptor | No |
| GET | `/ga4gh/trs/v2/service-info` | Service info | No |

**Ferrum extensions** (`/api/v1/trs`): `POST /api/v1/trs/internal/register` (WES auto-registration), `GET /api/v1/trs/tools/{id}/versions/{version_id}/descriptor/{type}` and `…/descriptor?type=` (non-standard descriptor forms).
**Limitations:** Tool registration is admin/DB-driven; no automatic sync from external registries.

---

## Beacon v2

- **Version string emitted:** `2.0`. Handlers set response `meta.apiVersion` to `v2.0.0`, and `GET /info` sets `api_version` to `v2.0`. Those are the strings the server emits. They are not the Beacon framework release. The framework release referred to here is **v2.2.0** (the OpenAPI file at that tag also has `info.version` `2.0.0`).
- **Specification:** [ga4gh-beacon/beacon-v2](https://github.com/ga4gh-beacon/beacon-v2)

The router mounted at `/ga4gh/beacon/v2` registers these routes (`crates/ferrum-beacon/src/lib.rs`):

| Method | Path | Beacon v2 response |
|--------|------|--------------------|
| GET | `/ga4gh/beacon/v2/` and `/info` | `beaconInfoResponse`: `meta` (`beaconId`, `apiVersion`, `returnedSchemas`) and `response` (`id`, `name`, `apiVersion`, `environment`, `organization`, `version`) |
| GET | `/ga4gh/beacon/v2/service-info` | GA4GH service-info (`type` `org.ga4gh` / `beacon`, `organization`, `environment`) |
| GET | `/ga4gh/beacon/v2/configuration` | `beaconConfigurationResponse`: `maturityAttributes.productionStatus`, `securityAttributes` (`boolean`, `PUBLIC`), `entryTypes` |
| GET | `/ga4gh/beacon/v2/entry_types` | `entryTypes` (`genomicVariant`) |
| GET | `/ga4gh/beacon/v2/map` | `beaconMapResponse`: endpoint set `genomicVariant` with `rootUrl` and `filteringTermsUrl` (absolute when `FERRUM_PUBLIC_BASE_URL` is set) |
| GET | `/ga4gh/beacon/v2/filtering_terms` | Filtering terms: one `ontologyTerm` per stored `NCBITaxon` id, plus the alphanumeric terms `organism`, `amrGene`, `serotype`, `qScore`, `collectionDate`, `country`, `host`, `sampleType`; resource `NCBITaxon`. |
| GET | `/ga4gh/beacon/v2/g_variants` | Variant query (query parameters). |
| POST | `/ga4gh/beacon/v2/g_variants` | Variant query (request body). |
| POST | `/ga4gh/beacon/v2/individuals`, `/biosamples` | Return empty result lists. |

`environment` comes from `FERRUM_BEACON_ENVIRONMENT` (`prod`, `test`, `dev`, `staging`; default `prod`), and `productionStatus` follows it.

**Ferrum extensions** (`/api/v1/beacon`): `GET /api/v1/beacon/datasets` and `PUT /api/v1/beacon/datasets/{id}/access` (dataset access levels, admin; see below), `GET` and `POST /api/v1/beacon/federated/g_variants` (P2P federation, ADR-014; the GET takes the same query parameters as Beacon `GET /g_variants`, the POST the same request body as Beacon `POST /g_variants`, so alphanumeric sample filters such as `country` or `collectionDate` reach the peers; `info.federation.local` and `info.federation.peerResults` give this node's and each peer's `exists` / `count` / `error` under every strategy; `federate=true` on the Beacon path is a deprecated alias for this release), `POST /api/v1/beacon/query` and the older `POST .../g_variants/query`, `.../individuals/query`, `.../biosamples/query` (same handlers as the spec POSTs). The old `/ga4gh/beacon/v2/...` forms answer as deprecated aliases in this release.

The same router also serves Swagger UI at `/swagger-ui` and OpenAPI JSON at `/openapi.json`. Those paths are not Beacon framework routes.

`GET /individuals`, `GET /biosamples`, `GET /datasets` and single-entry paths are not mounted.

Each dataset has an access level: public, registered or controlled. An admin sets it with `PUT /api/v1/beacon/datasets/{id}/access`. `/configuration` lists the levels that the datasets of this node use, `PUBLIC` always among them.

**Assemblies, chromosomes, and filters:** Coordinate queries accept human assemblies and human chromosomes only. The assembly whitelist is `GRCh37`, `GRCh38`, `hg19`, `hg38`, and `T2T-CHM13v2.0`. Chromosomes are `1`–`22`, `X`, `Y`, and `M` (stored with a `chr` prefix). Entry-type ids follow the default model (`genomicVariant`).

**Pathogen queries (ADR-042).** Pathogen annotations are queried with Beacon v2 filters on `g_variants`:

| Filter | Form | Example |
|--------|------|---------|
| Organism by NCBI Taxonomy | ontology filter | `{"id": "NCBITaxon:666"}`; GET `?filters=NCBITaxon:666` |
| Organism by name | alphanumeric, `=` | `{"id": "organism", "operator": "=", "value": "Vibrio cholerae"}` (compared after normalization) |
| Resistance gene | alphanumeric, `=` | `{"id": "amrGene", "operator": "=", "value": "blaNDM-1"}` |
| Serotype | alphanumeric, `=` | `{"id": "serotype", "operator": "=", "value": "O1"}` |
| Minimum ONT Q-score | alphanumeric, `>=` or `>` | `{"id": "qScore", "operator": ">=", "value": 12}` |
| Collection date | alphanumeric, `=` `>=` `>` `<=` `<` | `{"id": "collectionDate", "operator": ">=", "value": "2024-01-01"}` (full ISO day; several filters narrow one range) |
| Country of collection | alphanumeric, `=` | `{"id": "country", "operator": "=", "value": "KE"}` (ISO 3166-1 alpha-2, any case) |
| Host | alphanumeric, `=` | `{"id": "host", "operator": "=", "value": "NCBITaxon:9606"}` or a name such as `Homo sapiens` |
| Sample type | alphanumeric, `=` | `{"id": "sampleType", "operator": "=", "value": "stool"}` (any case) |

Filters are AND-ed; pathogen filters inside an OR group are rejected (400). The host is an alphanumeric filter because a bare `NCBITaxon:<id>` filter selects the pathogen. An annotation without a value never matches a filter on that value. Malformed values (a partial date, a country name instead of a code) are a 400. Federated queries forward the sample-metadata filters; a peer older than v0.5.5 refuses them, which shows as a peer error, not as an unfiltered count. `responseSummary.numTotalResults` carries the count for `requestedGranularity: count`. The reference genome that matches the organism is in `info.referenceGenome`.

v0.5.0 (G7) removed the v0.4.x legacy form: `requestParameters` / GET fields `organism`, `amrGene`, `serotype`, `minQscore` and the filter id `PathoGenFilter` no longer select pathogen data; `federate=true` on `/ga4gh/beacon/v2/g_variants` no longer fans out (use `GET /api/v1/beacon/federated/g_variants`). Responses no longer carry `meta.referenceGenome`, `meta.warnings`, `meta.peerResults` or the `response.exists` / `response.count` object; read `info.referenceGenome`, `info.federation` and `responseSummary`. Federated queries send the filters only, so peers older than v0.4.0 do not see pathogen constraints.

**Who sees which dataset (F11).** Each Beacon dataset has an access level. A pathogen answer (boolean or count) only counts annotations in datasets the requester may see. A variant query reads one dataset, and answers 401 or 403 when the requester may not see it. **Up to v0.5.23 variant queries ignored the level.** `/configuration` lists the levels in use as Beacon `securityLevels`.

| Level | Beacon `securityLevels` | Who sees the dataset |
|-------|-------------------------|----------------------|
| `public` | `PUBLIC` | Anyone, without a token |
| `registered` | `REGISTERED` | Any signed-in user (a valid token; not the placeholder identity an auth-off node injects) |
| `controlled` | `CONTROLLED` | A `ControlledAccessGrants` visa whose value is the dataset id, a Ferrum admin, or an emergency recipient under an active Outbreak Mode policy for the queried organism (each such query is written to `outbreak_audit`) |

Annotations without a dataset (`dataset_id` empty in `POST /api/v1/drs/pathogen-annotations`) are public on a node with `anonymous_read = "all"`, and need a sign-in otherwise. The level of a new dataset: `controlled` with `ferrum beacon-index` unless `--access-level` is given, and for uploads as described [above](#reading-without-signing-in-anonymous_read-adr-049); `public` for datasets published over `/api/v1/datasets/publish`, because publishing is the request. An admin lists datasets with `GET /api/v1/beacon/datasets` and sets a level with `PUT /api/v1/beacon/datasets/{id}/access` and `{"access_level": "registered"}` (Ferrum API, not Beacon). Existing datasets stay `public`.

**Limitations:** Large deployments may require indexing tuning. Resistance genes are matched by symbol (alphanumeric filter); ARO ontology ids are not mapped yet.

---

## Passports (GA4GH DURI)

- **Version:** 1.0
- **Specification:** [ga4gh-duri/ga4gh-passport-v1](https://github.com/ga4gh-duri/ga4gh-passport-v1)

| Method | Path | Description | Auth required |
|--------|------|-------------|----------------|
| GET | `/passports/v1/keys` | JWKS for Passport verification | No |
| (internal) | Passport validation on DRS/WES/TES/Beacon | Validate Visa claims | N/A |

Passports are **Bearer tokens** presented to DRS, WES, TES, and Beacon. Ferrum validates the Passport JWT and Visa claims (e.g. dataset access) before authorizing the request.

**Ferrum extensions:** Configurable trusted Passport Brokers and Visa assertion sources.
**Limitations:** Visa format and policies must match configured expectations.

---

## htsget

- **Protocol family:** htsget tickets + service-info; **data via DRS stream**. Region tickets and `class=header` come from the object's index via htsget-rs; without regions the ticket is the whole object. Service-info `type.version` is the string `1.3.0`. The upstream specification document is now 1.3.1. Ferrum still emits `1.3.0`.
- **Specification:** [hts-specs htsget](https://samtools.github.io/hts-specs/htsget.html)

| Method | Path | Description | Auth required |
|--------|------|-------------|----------------|
| GET | `/ga4gh/htsget/v1/reads/service-info` | GA4GH service-info + `htsget` capability block (reads) | No |
| GET | `/ga4gh/htsget/v1/variants/service-info` | Same for variants | No |
| GET | `/ga4gh/htsget/v1/reads/{id}` | Reads ticket (`id` = one path segment: DRS id / alias; embed `/` as `%2F`) | Optional (dataset rules, same as DRS) |
| POST | `/ga4gh/htsget/v1/reads/{id}` | Reads ticket (JSON body; no query string) | Optional |
| GET | `/ga4gh/htsget/v1/variants/{id}` | Variants ticket | Optional |
| POST | `/ga4gh/htsget/v1/variants/{id}` | Variants ticket | Optional |

**Ferrum behaviour:** A ticket without regions contains one URL: `GET /ga4gh/drs/v1/objects/{id}/stream`. Region and header tickets contain stream URLs with `Range` headers plus `data:` URLs (end-of-file marker, blocks cut at record boundaries); see [HTSGET.md](HTSGET.md). The ticket URL base is `FERRUM_PUBLIC_BASE_URL` when that variable is set. When it is unset, the base is `https://` plus `FERRUM_DRS_HOSTNAME`, and that hostname defaults to `localhost`, so the default ticket URL base is `https://localhost`. Region requests without an index object return 404 `NotFound`. HTTP `Range` on unencrypted `/stream` reads only the requested bytes from storage. Crypt4GH-encrypted objects reject `Range` on the decrypting stream; `/stream?raw=true` serves ranges of the stored ciphertext for Crypt4GH tickets.
**Limitations:** Region and header requests need an index object; `fields` / `tags` are not applied; Crypt4GH region tickets take one region per request and no BCF. CRAM/BCF tickets are issued only when the stored object is classified as such (mime or name). Enable with `services.enable_htsget` (default true); requires DRS DB (same as gateway DRS). See [HTSGET.md](HTSGET.md) and [OPERATOR-TRUST.md](OPERATOR-TRUST.md).

---

## Conformance testing

Automated checks against the **demo** stack use [HelixTest](https://github.com/SynapticFour/HelixTest) in Ferrum mode. That CI job is a **demo lifecycle** check (noop TES, auth skipped, stubs on) — **not** GA4GH certification. See [HELIXTEST-INTEGRATION.md](HELIXTEST-INTEGRATION.md) and [OPERATOR-TRUST.md](OPERATOR-TRUST.md).

---

## Interoperability

- **Using Ferrum DRS with external WES (e.g. Terra):** Point the external WES at Ferrum’s DRS **HTTP base** (e.g. `https://ferrum.example.com/ga4gh/drs/v1`). Use canonical **`drs://<drs_hostname>/{object_id}`** URIs (see DRS `self_uri` / hostname config) or the WES client’s DRS resolution (e.g. FISS) with that base URL—not the object path inside the `drs://` scheme.
- **Using external DRS with Ferrum WES:** Not yet. Ferrum WES resolves a `drs://` URI whose host is **this** node (ADR-047); a foreign host is refused on submission with a message saying so, rather than reaching the engine as a URI it cannot open. The intended shape is that the foreign node accepts this node's Passports and Visas -- collaboration through the trust chain GA4GH already defines, not a list of permitted hosts. Until then, stage foreign objects yourself and give the workflow a path or an `https://` URL.
- **Federated Beacon:** Ferrum can send queries to configured Beacon peers and exposes the routes listed above. Response `beaconId` is the fixed string `org.ga4gh.ferrum.beacon`. No Beacon Network listing was verified. Exposing these routes is not a record of network membership.

---

## Passport and Visa configuration

Configure trusted Passport Brokers and Visa policies in `config.toml`:

```toml
[auth]
require_auth = true
jwks_url = "https://broker.example.com/jwks"
passport_endpoints = ["https://broker.example.com"]
```

Visa policies (e.g. which Visa assertions grant access to which datasets) are configured per deployment; see [ARCHITECTURE.md](ARCHITECTURE.md) for the authorization flow and [INSTALLATION.md](INSTALLATION.md) for auth options.

---

*[← Documentation index](README.md)*
