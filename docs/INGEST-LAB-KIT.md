# Ingest API for Ferrum Lab Kit

**Audience:** [Ferrum Lab Kit](https://github.com/SynapticFour/Ferrum-Lab-Kit) and other **non-interactive** clients. Ferrum owns GA4GH DRS semantics, storage, and optional Crypt4GH; Lab Kit only configures backends and calls these endpoints.

**Field Edge profile:** Lab Kit `field-edge` maps to Ferrum **Edge mode** (`--edge`, SQLite, local storage). Install via Ferrum [`install-field-edge.sh`](../scripts/install-field-edge.sh) or Lab Kit `install-edge.sh --profile field-edge`. See [FIELD-ECOSYSTEM.md](FIELD-ECOSYSTEM.md).

## Overview

| Path | Purpose |
|------|---------|
| `POST /api/v1/ingest/register` | Register **URLs** or **existing blobs** (metadata + DRS access methods; no mandatory copy). |
| `POST /api/v1/ingest/upload` | Multipart **upload** into configured object storage; optional **Crypt4GH** (Ferrum node key). |
| `GET /api/v1/ingest/jobs/{job_id}` | **Job** status and result/error payload (idempotency + auditing). |

These routes are mounted on the **ferrum-gateway** when DRS is enabled (same auth stack as the rest of the gateway).

Legacy GA4GH-adjacent ingest remains under `POST /api/v1/drs/ingest/*` with Ferrum’s classic `{ "error", "message" }` error shape. **`/api/v1/ingest/*` uses structured errors** for scripting:

```json
{
  "code": "validation_error",
  "message": "items must be non-empty",
  "details": null
}
```

## Authentication

Same as other gateway routes:

- **Demo / dev:** default middleware may attach a demo user when `FERRUM_AUTH__REQUIRE_AUTH` is not `true`.
- **Production:** set `FERRUM_AUTH__REQUIRE_AUTH=true` and configure JWT / JWKS per [INSTALLATION.md](INSTALLATION.md). Pass `Authorization: Bearer <token>`.

Lab Kit should read tokens from env (e.g. `FERRUM_TOKEN`), a file, or OIDC-provided credentials—Ferrum does not prompt interactively on these paths.

## Configuration (Ferrum, not Lab Kit)

```toml
[ingest]
# Multipart uploads are encrypted with Crypt4GH when the client omits the `encrypt`
# field. Default true (ADR-041); false stores them as plaintext.
default_encrypt_upload = true
# Optional cap (bytes). Unset or 0 → default 1 GiB.
# max_upload_bytes = 1073741824
# Is an upload what its name says? off | warn (default) | quarantine | reject
# content_check = "warn"
```

Env overlay: `FERRUM_INGEST__DEFAULT_ENCRYPT_UPLOAD`, `FERRUM_INGEST__MAX_UPLOAD_BYTES`, `FERRUM_INGEST__CONTENT_CHECK`.

### Content check at ingest

Every upload that passes through Ferrum (`/api/v1/drs/ingest/file`, chunked uploads,
`/api/v1/ingest/ont`, batch `path` imports) is checked against its declared format before
it is stored or encrypted. The declared format comes from the file name (extension, after
`.gz`/`.bgz`) or the MIME type. Ferrum reads the first 256 KiB of the plaintext, opens
gzip/BGZF, and recognizes FASTQ, FASTA, SAM, BAM, CRAM, VCF, BCF, BED and the BAI, CSI,
tabix and CRAM indexes by magic bytes and by their first records (a FASTQ record needs
`@`, bases, `+` and as many Phred+33 quality values as bases). It also names common
other files (MP3, PDF, PNG, ZIP, executables …) so a finding says what the file looks like.

| Verdict | Meaning |
|---|---|
| `ok` | The file is what it says (or, unnamed, a recognized genomic format) |
| `not_checked` | No genomic claim to check, e.g. `consent.pdf` |
| `mismatch` | A genomic claim and a different genomic format (a VCF named `.bam`) |
| `not_genomic` | A genomic claim and no genomic format (an MP3 named `.bam`) |
| `malformed` | The claimed format, but its first records are broken |
| `encrypted_unreadable` | A Crypt4GH container sent without `already_encrypted`: Ferrum cannot read it |

`[ingest] content_check` decides what a finding does: `warn` (default) stores the object
and records the finding; `quarantine` stores it but withholds its bytes from everyone but
admins until an admin calls `POST /api/v1/drs/objects/{id}/content-check/release`
(recorded as `content_check_released` in the residency log); `reject` refuses the upload
with **422** `content_check_failed` and the inspection as `details`; `off` checks nothing.
The ingest response carries the result as `content_check`, and
`GET /api/v1/drs/objects/{id}/content-check` returns it later. An object whose content did
not check out gets no htsget readiness flag, and a quarantined object no post-ingest work
until it is released.

The check reads only the head of the file: it catches the wrong file, not every damaged
one. Already-encrypted sync uploads (`already_encrypted=true`) were checked on the node
where they were first uploaded and are not checked again.

**Crypt4GH (upload encrypt):**

- Set `[encryption].crypt4gh_key_dir` (or `FERRUM_ENCRYPTION__CRYPT4GH_KEY_DIR`) with `{crypt4gh_master_key_id}.pub` / `.sec`.
- Encryption uses the **node public key** as recipient; ciphertext is stored under `drs/<ulid>`. Decryption for `GET …/stream` uses the same node private key (see [CRYPT4GH.md](CRYPT4GH.md)).

**Storage:**

- `storage.backend = "s3"` → S3-compatible `put_bytes`; DRS `storage_references.storage_backend` is the configured backend name (e.g. `s3`). S3 is not in the same transaction as the DRS row. A process death can leave a bucket object without a row, or a row whose key is not in the bucket.
- Otherwise the gateway uses **`LocalStorage`** under `storage.base_path` or `./ferrum-blobs` by default, and records `storage.backend` in DRS (e.g. `local`).

`create_object_with_id` inserts the object row, checksums, storage reference, and access method in one database transaction. Process death rolls that transaction back, so a `drs_objects` row is not left without a storage reference.

For local storage, ingest copies bytes to a `.ferrum-partial-*` file in the same directory, fsyncs that file, commits the transaction, then renames the partial onto the final key. Startup removes those partials from the object directory when they are older than one hour, and does not delete other files. A partial is not a DRS object. A kill before commit leaves no row and no file at the final key. A kill after commit and before rename leaves a row that has a storage reference and a partial, with the final key absent, until that hour passes.

## Idempotency

Include **`client_request_id`** (opaque string, unique per logical operation from the client):

- **Register:** JSON field `client_request_id` on `POST /register`.
- **Upload:** multipart field `client_request_id`.

If the same `client_request_id` was already processed, Ferrum returns the **existing job** (`job_id`, `status`, `result` / `error`) without duplicating work. Concurrent duplicates rely on a DB unique index and resolve to one job.

## `POST /api/v1/ingest/register`

**Body (JSON):**

```json
{
  "client_request_id": "optional-stable-id",
  "workspace_id": "optional",
  "ferrum_meta": { "...": "full ferrum-meta submission object" },
  "metadata_profile": "pathogen",
  "metadata_ref": "dataset_path001",
  "items": [
    {
      "kind": "url",
      "url": "https://example.org/data.bam",
      "name": "optional",
      "mime_type": "optional",
      "derived_from": ["drs://localhost/parent-id"]
    },
    {
      "kind": "existing_object",
      "storage_backend": "s3",
      "storage_key": "my-bucket/prefix/object.dat",
      "size": 1048576,
      "name": "display name",
      "description": "optional",
      "mime_type": "optional",
      "is_encrypted": false,
      "checksums": [{ "type": "sha-256", "checksum": "..." }],
      "ont_metadata": {
        "format": "pod5",
        "run_id": "run-001",
        "sample_id": "sample-A",
        "organism": "Plasmodium_falciparum",
        "dorado_basecalled": false
      }
    }
  ]
}
```

- **`url`:** SSRF-checked; creates a DRS object with `storage_backend: url` (no blob copy).
### Registering does not copy; running a workflow still does

Registration itself writes no bytes -- a 20 GB file is registered in hundredths of a second.
A workflow run is a different matter: the engine fetches the input URL and writes it into its
own working directory, so the bytes land once per run (see
[WORKFLOWS.md](WORKFLOWS.md)). Measured 2026-12-28. For a large registered input that is the
cost to plan for, and it is not avoided by registering instead of ingesting.

### Many files

Send many items in one request. A request is written in a few steps, whatever its size, and each
step waits for the disk once. One million files of 1 kB on local storage, 1,000 in a request and 8
requests at a time, took 49 seconds with Postgres 16 on a machine with 2 CPUs and a disk slowed down to the speed of a
cloud server's (2026-12-31). With one file in a request the same machine managed about 240 per
second, because every request waits for the disk.

For object storage (S3) Ferrum asks the storage about every file first. How long that takes
depends on the storage and was not measured.

### What a registered object is checked against

A registered object is not copied, so its file can change afterwards. Ferrum compares two facts from the storage's metadata, without reading the content:

| Fact | Recorded | Catches |
|---|---|---|
| Size | from the request | a file that grew or shrank |
| Modification time (disk) or ETag (S3) | at registration | a file that was written again, also with the same length |

**At registration** every item of the request is checked first. A file that is not there, or has another size than the request says, refuses the whole request with 400, and nothing of it is registered. The same holds for every other mistake in an item, such as a key that is not allowed.

**When somebody reads** (`/stream`, a presigned link) a file that no longer fits is refused with 409. No byte of it is sent. **When a workflow is submitted** with such a file as a `drs://` input, the run is refused and the message says why.

Not covered:

- A program that rewrites a file and puts the old modification time back. Only a checksum of the content shows that, and Ferrum does not compute one while serving.
- Objects registered before this check existed. They have no recorded time and are compared by size alone. Register them again to get it.
- htsget and the Beacon index. They read the stored file without this comparison.
- A backend that reports neither. The read goes on, and the log says that it was not verified.

**After a restore from backup or a move to a new disk** the modification time is usually new although the data are the same. Copying with the times kept (`cp -p`, `rsync -t`) avoids that. Otherwise confirm the files:

```
POST /api/v1/ingest/register/confirm
{"object_ids": ["01J..."]}
```

With a SHA-256 from the registration, Ferrum reads the file and compares it. Without one it cannot tell, and wants `"accept_without_checksum": true`: then it is the caller's word. Another size or another checksum is never accepted, that is a new object. Each confirmation goes into the residency log, if one is configured.

- **`existing_object`:** **Register / index only** — creates DRS metadata pointing at the given `storage_backend` + `storage_key`. Ferrum looks whether its own storage has the file (see above). It does **not** verify that credentials or cluster visibility allow access for others; operators must align IAM/network with their deployment. Use `kind: "url"` for HTTPS references, not `existing_object` with `storage_backend: url`.
- **`ferrum_meta` (optional):** Inline ferrum-meta submission (YAML-equivalent JSON). Validated via `ferrum-meta-connect`; stored in `metadata_submissions`; all registered objects get `metadata_ref` (dataset alias).
- **`metadata_ref` (optional):** Link an existing stored submission by alias without inline bundle.
- **`metadata_profile` (optional):** `core`, `pathogen`, or `h3africa` when validating `ferrum_meta`.
- **`ont_metadata` (optional on `existing_object`):** Same JSON shape as ONT ingest (`format`, `run_id`, `sample_id`, `organism`, …). Ferrum stores QC in `drs_objects.ont_metrics` and adds a **pathogen annotation** for Beacon when `organism` is set.

**Response (200):**

```json
{
  "job_id": "01JQ…",
  "status": "succeeded",
  "job_type": "register",
  "result": {
    "object_ids": ["…"],
    "self_uris": ["drs://hostname/id", "…"]
  }
}
```

On validation failure after the job row is created, `status` becomes `failed` and `error` holds a JSON error descriptor; the HTTP response body still uses the structured `code` / `message` form.

## `POST /api/v1/ingest/upload`

**Multipart fields** (same as `POST /api/v1/drs/ingest/file` plus optional idempotency):

| Field | Required | Description |
|-------|----------|-------------|
| `file` | yes | File bytes |
| `name` | no | Object name |
| `mime_type` | inferred from part if omitted | |
| `encrypt` | no | `true` / `1` → Crypt4GH with node pubkey; if omitted, `[ingest].default_encrypt_upload` applies |
| `expected_sha256` | no | Reject if mismatch |
| `workspace_id` | no | Requires authenticated workspace editor/owner |
| `client_request_id` | no | Idempotency key |
| `ferrum_meta` | no | ferrum-meta submission (JSON or YAML text); validated, stored and linked to the new object |
| `metadata_ref` | no | Alias of a submission this node has; linked to the new object (not together with `ferrum_meta`) |
| `metadata_conflict` | no | `reject`: a `ferrum_meta` whose alias this node holds with other content is a **409** and nothing is stored (edge sync sends it). Without it, an upload stores a new version of the submission |

**Response (200):** job envelope with `result.object_ids`, `result.self_uris`, `result.size`, and `result.metadata_ref` when a submission was linked.

`POST /api/v1/ingest/upload/chunk` takes the same metadata fields (checked on the first chunk, stored with the last) plus `total_bytes`, `chunk_offset` and `upload_token`; see [FIELD-SYNC-QUEUE.md](FIELD-SYNC-QUEUE.md).

## `GET /api/v1/ingest/jobs/{job_id}`

Returns the same job shape as the POST responses: `job_id`, `status` (`running` \| `succeeded` \| `failed`), `job_type`, optional `result`, optional `error`.

## `GET /api/v1/ingest/jobs`

Lists recent ingest jobs (newest first, default limit **50**). Response:

```json
{
  "jobs": [
    {
      "job_id": "01HXYZ…",
      "status": "running",
      "job_type": "upload",
      "result": null,
      "error": null
    }
  ]
}
```

The Ferrum UI Data Browser polls this endpoint to show in-progress uploads and registrations after the import dialog is closed.

When the request includes a valid Passport JWT, the list is **scoped to that user**: only jobs whose `client_request_id` matches the Ferrum UI prefix `ferrum-ui:{sub}:…` or `ferrum-ui-register:{sub}:…` (URL-safe base64 of the JWT `sub` claim). Unauthenticated calls return the global recent list (dev/demo).

## Example: curl

```bash
BASE=http://localhost:8080
HDR=(-H "Authorization: Bearer $TOKEN")  # omit if demo auth

curl -sS "${HDR[@]}" "$BASE/api/v1/ingest/register" \
  -H "Content-Type: application/json" \
  -d '{"client_request_id":"demo-1","items":[{"kind":"url","url":"https://example.com/f.txt","name":"demo"}]}'

curl -sS "${HDR[@]}" "$BASE/api/v1/ingest/upload" \
  -F "client_request_id=demo-upload-1" \
  -F "file=@./README.md;type=text/plain"

curl -sS "${HDR[@]}" "$BASE/api/v1/ingest/jobs/<job_id_from_response>"

curl -sS "${HDR[@]}" "$BASE/api/v1/ingest/jobs"
```

Verify DRS: `GET $BASE/ga4gh/drs/v1/objects/<object_id>`.

## ONT (Nanopore) ingestion

| Path | Purpose |
|------|---------|
| `POST /api/v1/ingest/ont` | Stores a non-empty multipart `file` under a caller-declared POD5, FAST5, BLOW5, or FASTQ label, plus caller-supplied quality fields when sent. Does not parse those formats or compute Q-score or N50. |

**Fields:**

| Part | Content |
|------|---------|
| `ont_metadata` | JSON [`OntIngestRequest`](../crates/ferrum-ont/src/types.rs): `format`, `run_id`, `sample_id`, `organism`, `dorado_basecalled`, optional `quality_metrics`, optional provenance (`collector`, `collected_at`, `location_label`, `latitude`, `longitude`) |
| `ferrum_meta` | Optional YAML or JSON ferrum-meta submission; validated and linked as `metadata_ref` on created object(s) |
| `file` | Uploaded bytes stored as declared (POD5/FAST5/BLOW5/FASTQ). Not parsed. |
| `fastq_file` | Optional pre-basecalled FASTQ; when present, Ferrum creates a **bundle** (raw member + FASTQ member) |

Example `ont_metadata`:

```json
{
  "format": "pod5",
  "source_path": "/data/run001/sampleA.pod5",
  "run_id": "run-001",
  "sample_id": "sample-A",
  "organism": "Plasmodium_falciparum",
  "dorado_basecalled": false,
  "quality_metrics": {
    "mean_qscore": 11.2,
    "read_count": 12000,
    "n50": 14500,
    "read_length_histogram": [[1000, 400], [2000, 350]]
  }
}
```

Response includes `object_id`, `self_uri`, `organism`, `format`, and `size`. When `fastq_file` is supplied, `bundle_id` and member `self_uris` are also returned. QC metrics are stored in `drs_objects.ont_metrics` (JSONB on PostgreSQL, JSON text on SQLite).

### `POST /api/v1/ingest/ont-metrics`

Update QC metrics on an existing ONT object (e.g. after an external Dorado/WDL workflow):

```json
{
  "drs_object_id": "<drs object id>",
  "quality_metrics": {
    "mean_qscore": 12.1,
    "read_count": 15000,
    "n50": 16000,
    "read_length_histogram": [[1000, 420]]
  }
}
```

Returns `200` with the updated object summary. Requires the same auth as other ingest routes.

**Note:** Ferrum does **not** run basecalling. Provide `fastq_file` or set `dorado_basecalled: true` only when basecalling was done outside Ferrum.

A minimal end-to-end script (no auth header; use demo gateway) lives at [`scripts/demo_ingest_lab_kit.sh`](../scripts/demo_ingest_lab_kit.sh).

### `POST /api/v1/ingest/pathogen-annotations`

Set the pathogen annotation of an existing DRS object, for example after AMRFinderPlus or a serotyping tool has run, together with the sample metadata. The Beacon pathogen filters `organism`, `amrGene`, `serotype`, `qScore`, `collectionDate`, `country`, `host` and `sampleType` read these fields. The ONT ingest routes only write `organism` and the Q-score; AMR genes, serotype and virulence factors come in through this route. Requires the same auth as other ingest routes.

```json
{
  "drs_object_id": "<drs object id>",
  "organism": "Vibrio cholerae",
  "amr_genes": ["blaCTX-M-15", "catB9"],
  "serotype": "O1 Ogawa",
  "virulence_factors": ["ctxA", "tcpA"],
  "ont_qscore_min": 12.5,
  "taxon_id": 666,
  "collection_date": "2024-03-07",
  "country": "KE",
  "host": "Homo sapiens",
  "host_taxon_id": 9606,
  "sample_type": "stool"
}
```

Only `drs_object_id` and `organism` are required; `dataset_id` and `taxon_id` (NCBI Taxonomy ID, positive integer) are optional. The organism is stored with underscores as spaces and whitespace collapsed; case is kept. Entries are trimmed, empty entries dropped and duplicates removed; at most 500 entries of up to 128 characters per list. The first call for an object creates the annotation (`201`, `"created": true`). A later call updates it in place (`200`, `"created": false`): organism, AMR genes, serotype and virulence factors are replaced; `ont_qscore_min`, `dataset_id` and `taxon_id` are kept when not sent. Unknown objects return `404`.

Sample metadata (all optional): `collection_date` is a full ISO 8601 day (`YYYY-MM-DD`; partial dates are refused), `country` an ISO 3166-1 alpha-2 code (stored in upper case), `host` an organism name (stored like `organism`) with an optional positive `host_taxon_id`, and `sample_type` free text of up to 128 characters (stored in lower case, whitespace collapsed). A field that is not sent keeps its stored value; the response shows the values sent in this call. A malformed value returns `400` and writes nothing.

## Tests & coverage

- **Unit tests (CI):** `ferrum-drs` — JSON shape of structured errors and deserialization of `POST /register` bodies (`api_v1` test module). `ferrum-core` — `[ingest]` effective upload size defaults.
- **HelixTest:** does not yet call `/api/v1/ingest/*`; see [HELIXTEST-INTEGRATION.md](HELIXTEST-INTEGRATION.md).
- **Manual / demo:** [`scripts/demo_ingest_lab_kit.sh`](../scripts/demo_ingest_lab_kit.sh) against a running gateway.

## Semver / stability

`/api/v1/ingest/*` is intended as a **stable, versioned** contract for Lab Kit. Breaking changes should bump the path (e.g. `/api/v2/ingest/…`) or be gated behind explicit deprecation.

## Design notes (resolved for v1)

| Topic | Choice |
|-------|--------|
| Service placement | Routes on **ferrum-gateway** (no separate ingest microservice). |
| Federation | **Single-site** DRS hostname per deployment; no cross-site federation in this API v1. |
| Register checksums | **Optional** on `existing_object`; policy can be tightened in config later. |
| Multi-tenant | **Workspace** optional on requests; broader org templates remain operator-defined (buckets, IAM). |

---

*[← Documentation index](README.md)*
