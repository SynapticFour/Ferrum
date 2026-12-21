# Ferrum as building blocks: one GA4GH API per image

Ferrum releases one gateway image per GA4GH standard (ADR-044), so a system built by someone else can take a single API from Ferrum (only TRS, only Beacon, ...) and run it as a service. Each image carries only that standard's crates. The rest of the gateway comes with it unchanged: authentication (OIDC, GA4GH Passports and visas, external auth), health, service-info, audit, rate limits, CORS and metrics. Under `/ga4gh/<product>/<version>` an image serves only the specification (ADR-042). A client written against it therefore works against any conformant implementation, and Ferrum can be replaced without changing the client.

The bundles stay as they are: `drs`, `edge`, `compute`, `full` (see [IMAGE-VARIANTS.md](IMAGE-VARIANTS.md)). Ferrum Lab Kit picks the smallest image for a set of APIs.

## The images

| Standard | Image | Database | Also contains | OpenAPI | CI proof |
|----------|-------|----------|---------------|---------|----------|
| TRS 2.0 | `ghcr.io/synapticfour/ferrum:<tag>-trs` | Postgres | the Ferrum TRS registration route (`/api/v1/trs/internal/register`) | [ga4gh-trs](openapi/ga4gh-trs.openapi.json) | `ci-profile.sh trs` |
| Beacon v2 | `ghcr.io/synapticfour/ferrum:<tag>-beacon` | SQLite or Postgres | federation, reference data, residency audit, `ferrum beacon-index` | [ga4gh-beacon](openapi/ga4gh-beacon.openapi.json) | `ci-profile.sh beacon` |
| htsget 1.3 | `ghcr.io/synapticfour/ferrum:<tag>-htsget` | SQLite or Postgres | DRS 1.4 and the Ferrum DRS API, its object store | [ga4gh-htsget](openapi/ga4gh-htsget.openapi.json), [ga4gh-drs](openapi/ga4gh-drs.openapi.json) | `ci-profile.sh htsget` |
| WES 1.1 | `ghcr.io/synapticfour/ferrum:<tag>-wes` | Postgres | JRE and Nextflow (local executor) | [ga4gh-wes](openapi/ga4gh-wes.openapi.json) | `ci-profile.sh wes` |
| TES 1.1 | `ghcr.io/synapticfour/ferrum:<tag>-tes` | Postgres | | [ga4gh-tes](openapi/ga4gh-tes.openapi.json) | `ci-profile.sh tes` |
| DRS 1.4 | `ghcr.io/synapticfour/ferrum:<tag>-drs` | SQLite or Postgres | Ferrum DRS API (ingest, catalog, streaming, sync), Crypt4GH | [ga4gh-drs](openapi/ga4gh-drs.openapi.json) | `ci-profile.sh drs` |

Each image answers 404 on every other GA4GH product. CI proves this for every image before release (`deploy/scripts/ci-profile.sh <name>`, jobs `profile-drs` and `profile-standard` in `ci.yml`):

1. `cargo tree` contains no crate of another standard. trs, beacon, wes and tes contain no `ferrum-drs`.
2. A route test: the standard's endpoints answer 200, and every other product answers 404.
3. HelixTest runs for exactly that standard.
4. Where DRS is built in, a 256 MiB upload and download raise peak memory by less than 64 MiB.

The single-standard images are published from the first release after ADR-044 (v0.5.5). Until then, build one locally with `./scripts/build-variant-image.sh --variant trs` (any of the names above).

## Configuration

Every image reads the same settings (environment variables `FERRUM_<SECTION>__<KEY>`, or a TOML file named by `FERRUM_CONFIG`):

| Setting | Meaning |
|---------|---------|
| `FERRUM_DATABASE__URL` | Postgres URL (`postgres://user:pass@host:5432/db`). Needed for trs, wes and tes. |
| `FERRUM_DATABASE__SQLITE_PATH` | SQLite file when no URL is set (beacon, htsget, drs), e.g. `/data/ferrum.db`. |
| `FERRUM_STORAGE__BASE_PATH` | Local object store (htsget, drs), e.g. `/data/objects`. S3: see [STORAGE-BACKENDS](STORAGE-BACKENDS.md). |
| `FERRUM_PUBLIC_BASE_URL` | The URL clients use; it appears in service-info and DRS access URLs. |
| `FERRUM_AUTH__REQUIRE_AUTH` | `true` in production (the default). `false` only for local trials. |
| `FERRUM_AUTH__ISSUER`, `FERRUM_AUTH__JWKS_URL` | Your OIDC provider. Passport visas are checked by the same layer. |

Migrations run at start (`FERRUM_DATABASE__RUN_MIGRATIONS=true` by default) and create only the tables the image uses, plus the shared ones (audit, access).

## Minimal Compose: TRS

```yaml
services:
  postgres:
    image: postgres:16-alpine
    environment:
      POSTGRES_USER: ferrum
      POSTGRES_PASSWORD: change-me
      POSTGRES_DB: ferrum
    volumes: [pg:/var/lib/postgresql/data]
  trs:
    image: ghcr.io/synapticfour/ferrum:v0.5.10-trs
    depends_on: [postgres]
    ports: ["127.0.0.1:8080:8080"]
    environment:
      FERRUM_DATABASE__URL: postgres://ferrum:change-me@postgres:5432/ferrum
      FERRUM_PUBLIC_BASE_URL: http://localhost:8080
      FERRUM_AUTH__ISSUER: https://login.example.org/realms/lab
      FERRUM_AUTH__JWKS_URL: https://login.example.org/realms/lab/protocol/openid-connect/certs
volumes:
  pg: {}
```

`curl http://localhost:8080/ga4gh/trs/v2/service-info` answers. `/ga4gh/drs/v1/...`, `/ga4gh/wes/v1/...` and every other product answer 404. WES and TES look the same: change the image suffix and the path.

## Minimal Compose: Beacon without DRS

```yaml
services:
  beacon:
    image: ghcr.io/synapticfour/ferrum:v0.5.10-beacon
    ports: ["127.0.0.1:8080:8080"]
    volumes: [beacon:/data]
    environment:
      FERRUM_DATABASE__SQLITE_PATH: /data/ferrum.db
      FERRUM_PUBLIC_BASE_URL: http://localhost:8080
volumes:
  beacon: {}
```

The Beacon image has no upload route, so variants are loaded from the command line. The command writes into the same database and opens no network port:

```bash
docker compose run --rm -v "$PWD/cohort.vcf.gz:/in/cohort.vcf.gz:ro" beacon \
  beacon-index --dataset cohort-2026 --assembly GRCh38 --access-level registered /in/cohort.vcf.gz
```

`--access-level` is `public`, `registered` or `controlled`; new datasets are `controlled` until set. Queries with an `assemblyId` read the dataset of that assembly. Queries without one read the dataset `default`, which `beacon-index` uses when `--dataset` is not given.

## Minimal Compose: htsget

htsget serves reads and variants that are stored as DRS objects, so the image contains DRS too. Upload a BAM or VCF with its index through `POST /api/v1/drs/ingest/file`, then ask htsget for the object id:

```bash
curl -F file=@reads.bam      http://localhost:8080/api/v1/drs/ingest/file
curl -F file=@reads.bam.bai  http://localhost:8080/api/v1/drs/ingest/file
curl "http://localhost:8080/ga4gh/htsget/v1/reads/<object-id>?referenceName=chr1&start=0&end=10000"
```

## More than one API

Two single-standard images can run side by side (for example TRS and WES on one Postgres, with separate databases). For a combination that shares data (WES writing outputs to DRS, Beacon indexing uploaded VCFs), use the bundle that contains both: `compute` (DRS, WES, TES, TRS) or `edge` (DRS, Beacon, htsget). Ferrum Lab Kit makes this choice from a list of APIs.

## Libraries

The standard crates (`ferrum-trs`, `ferrum-beacon`, `ferrum-wes`, ...) depend only on `ferrum-core`, `ferrum-storage` and `ferrum-crypt4gh` (ADR-043). They will be published on crates.io once their library API has held through one phase; until then, depend on them by git tag.
