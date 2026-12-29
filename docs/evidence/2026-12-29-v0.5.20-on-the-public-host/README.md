<!-- SPDX-License-Identifier: Apache-2.0 -->
# v0.5.20 measured on the public host

**29 December 2026, 23:45 CET**, against `ferrum.demo.synapticfour.tech`, deployed from
s4-showcase `0e4a6949` (Ferrum `v0.5.20-full-infra@sha256:6eb4b5df...`). Anonymous: no
token was sent on any request below.

## What the services announce

All six announce `0.5.20`: DRS (GA4GH type 1.4.0), htsget reads (1.3.0), WES (1.1.0),
Beacon, TRS, TES. The version is the first thing worth measuring, because the image
digest alone does not prove which code is serving.

## Byte paths

| Request | Answer |
| --- | --- |
| `GET /api/v1/drs/objects/<id>/stream` with `Range: bytes=0-99`, encrypted object | 206, `content-range: bytes 0-99/7992` |
| same, whole object | 401 |
| `GET /ga4gh/drs/v1/objects/<id>` | 200, carries an `access_id` |
| `/access/<real access_id>` | 401 |
| `/access/not-a-real-access-id` | 401 -- the same answer, so existence is not leaked |
| `GET /ga4gh/drs/v1/objects/this-object-does-not-exist` | 404 (the deliberate miss) |
| `GET /api/v1/sync/status` | 403 |

The content-range denominator is the catalogue's plaintext size (7992) for an object
stored as Crypt4GH ciphertext, which is the field the regression fixed before this tag
had compared against the wrong number.

## What this measurement cannot show

Every whole download answers 401 on this host: it requires a token for them, by design.
So the path that answered 500 all morning on `main` -- a whole download of a Crypt4GH
object -- cannot be exercised here anonymously, and a 401 is not evidence that it is
fixed. What is evidence: the reproduction on a local stack (ingest 200 after the
migration reached the database), the test in `ferrum-drs`, and the green `test-tes` job.
Stating the 401 as proof would be stating the auth wall as proof.

## ADR-047 / #366 confirmed live

Four seeded objects are registered by URL. A range request against their `/stream`
answers 400 with `stream not supported for storage backend 'url'; use local, s3, or
minio`, and their DRS record instead carries `type: https` with the object's own URL
(`raw.githubusercontent.com/ga4gh/data-repository-service-schemas/...`), not a
`/stream` address. That is what #366 set out to do, measured rather than assumed.

## Open: WES advertises four workflow types

`workflow_type_versions` lists Nextflow, Snakemake, CWL and WDL, with engine versions,
and `tags` is empty -- so #374's filter removed nothing and the node believes it can run
all four. `docs/IMAGE-VARIANTS.md` says no image carries a WDL engine, so on this host
WDL can only run as a TES driver task. A TES is present and announces 0.5.20, which
would make the claim correct. It is not proven: only submitting a WDL run proves it, and
that was not done against the live demo unasked. Worth settling, because #374 exists
precisely so that a node does not advertise what it cannot run.
