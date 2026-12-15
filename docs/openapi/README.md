# Ferrum OpenAPI documents

Ferrum keeps GA4GH and Ferrum-only operations apart ([ADR-042](../DECISIONS.md)), and the committed documents follow the same line:

| File | Contents |
|------|----------|
| [`ga4gh-drs.openapi.json`](ga4gh-drs.openapi.json) | DRS operations Ferrum implements, `/ga4gh/drs/v1` |
| [`ga4gh-wes.openapi.json`](ga4gh-wes.openapi.json) | WES, `/ga4gh/wes/v1` |
| [`ga4gh-tes.openapi.json`](ga4gh-tes.openapi.json) | TES, `/ga4gh/tes/v1` |
| [`ga4gh-trs.openapi.json`](ga4gh-trs.openapi.json) | TRS, `/ga4gh/trs/v2` |
| [`ga4gh-beacon.openapi.json`](ga4gh-beacon.openapi.json) | Beacon v2, `/ga4gh/beacon/v2` |
| [`ga4gh-htsget.openapi.json`](ga4gh-htsget.openapi.json) | htsget, `/ga4gh/htsget/v1` |
| [`ferrum-api.openapi.json`](ferrum-api.openapi.json) | **Ferrum-only** operations: `/api/v1/...` (DRS object management and ingest, WES provenance, TRS registration, Crypt4GH), Passport broker `/passports/v1`, Cohorts `/cohorts/v1` |
| [`ferrum.openapi.json`](ferrum.openapi.json) | All of the above merged: the implementation map of the whole gateway |

A `ga4gh-*` document lists only operations that the product's specification defines. Each one is the same document the gateway serves at runtime as `/ga4gh/<product>/<version>/openapi.json` (Swagger UI at `…/swagger-ui`), with gateway-absolute paths. Schemas can still carry Ferrum fields on a spec response (for example `DrsObject.checksum_status`); [GA4GH.md](../GA4GH.md) lists them.

**Source of truth for GA4GH products is the published OpenAPI of that standard**, not this file.

| Product | Spec to implement / validate against |
|---------|--------------------------------------|
| DRS | [data-repository-service-schemas](https://ga4gh.github.io/data-repository-service-schemas/) |
| WES | [workflow-execution-service-schemas](https://ga4gh.github.io/workflow-execution-service-schemas/) |
| TES | [task-execution-service-schemas](https://ga4gh.github.io/task-execution-service-schemas/) |
| TRS | [tool-registry-service-schemas](https://ga4gh.github.io/tool-registry-service-schemas/) |
| Beacon v2 | Beacon v2 framework schemas |
| htsget | [hts-specs `htsget-openapi.yaml`](https://github.com/samtools/hts-specs) |
| Passports / visas | [ga4gh-passport-v1](https://github.com/ga4gh-duri/ga4gh-passport-v1) (JWT claims, not this dump) |

HelixTest already vendors those OpenAPI documents (WES, TES, TRS, htsget) and validates responses against them. Ferrum’s README / [GA4GH.md](../GA4GH.md) link the same URLs.

## What these files are

A **committed dump of what this Ferrum gateway process exposes**, generated from the same **utoipa** types as runtime `/openapi.json`. Use it to see:

- Gateway-absolute paths (`/ga4gh/drs/v1/service-info`, not `/service-info`)
- Which operations are GA4GH (`ga4gh-*`) and which are **Ferrum-only** (`ferrum-api`)
- Drift: `make prove` / `make openapi-check` fail if someone changed utoipa and forgot to commit the JSON

Pin at a **Ferrum git tag** when you need “what did this binary claim to serve”, not when you need the GA4GH standard.

## What this is not

- Not a replacement for the published GA4GH OpenAPI
- Not official **GA4GH certification**
- Not a complete inventory of every internal route. If a path is missing here, it is not a supported Ferrum integration surface yet
- Not an auth policy. `make up` is auth-off. `make eval` is HS256. Passports/AAI are `make up-pilot-local`

## Regenerate

```bash
make openapi        # write every document
make prove          # cargo test, including dump-vs-utoipa drift
```
