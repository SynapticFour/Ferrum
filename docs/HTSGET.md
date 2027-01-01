# Ferrum htsget

JSON tickets are served at `/ga4gh/htsget/v1`. Object identifiers are the same as **DRS** (canonical id, alias, or `drs://host/id` when the host matches `FERRUM_DRS_HOSTNAME`).

Design and the decision for htsget-rs: [HTSGET-REGIONS-DESIGN.md](HTSGET-REGIONS-DESIGN.md).

Service-info `type.version` is the string **`1.3.0`**. That is the string Ferrum emits. The upstream htsget specification document is now **1.3.1**. This page does not change the emitted string to 1.3.1.

## What a ticket contains

| Request | Ticket |
|---------|--------|
| No `referenceName` / `regions`, no `class` | One URL: the whole object, `{base}/api/v1/drs/objects/{id}/stream`. No index needed. |
| `referenceName` (+ optional `start` / `end`), or POST `regions` | Header bytes, the bytes that hold the records of the region(s), and the end-of-file marker. Needs an index (below). |
| `class=header` | Header bytes and the end-of-file marker. Needs an index. |

`start` is 0-based inclusive and `end` exclusive, as in the htsget spec. A ticket can contain records just outside the region (the index works in blocks or containers); clients filter. Overlapping POST regions do not duplicate records. `fields`, `tags` and `notags` are accepted and not applied; service-info says `fieldsParameterEffective: false`.

Region tickets are computed by [htsget-rs](https://github.com/umccr/htsget-rs) (`htsget-search` / `htsget-storage`, MIT) over Ferrum's object storage. URLs are either the DRS stream with an HTTP `Range` header, or `data:` URLs with a few bytes inline (end-of-file markers, cut blocks). Fetch them in order and concatenate.

For plain BAM, VCF.gz and BCF, Ferrum builds the ticket from the same index with noodles: the header ends at the first record's position in the index, and the first and last BGZF block of each index chunk are cut at the record boundary the index records; a cut block is served as a `data:` URL. Block-aligned ranges alone are not a valid file when records span BGZF blocks or the header shares its last block with records. htslib writes such files: every BCF, and BAM or VCF records longer than one block (ultra-long reads, VCFs with many samples).

## Index objects

A region or header request on an object without an index returns **404** `NotFound` with a hint. Ferrum finds the index:

1. from the data object's metadata key `htsget.index` (value: DRS id of the index object), otherwise
2. as the object named `<data object name><suffix>` in the same dataset:

| Format | Index suffix |
|--------|--------------|
| BAM | `.bai` |
| CRAM | `.crai` |
| VCF.gz | `.tbi` |
| BCF | `.csi` |

htsget-rs reads BAI for BAM and TBI for VCF.gz, so a CSI index is not used for those two formats. Write files and indexes with htslib (samtools, bcftools, bgzip, tabix) or tools that write the same layout. Data and index must be in this node's object storage (`local`, `s3` or `minio` backend); URL-registered objects get whole-object tickets only.

## Crypt4GH objects

Uploads are encrypted by default (ADR-041), so most objects, and their indexes, are Crypt4GH at rest. Two kinds of client are served:

- **Standard clients (samtools, IGV, htslib), no key header:** the ticket is **plaintext**. Ferrum cuts the region from the decrypted file and index through a read-only plaintext view, and the ticket URLs are `/stream` with `Range` headers; `/stream` decrypts only the 64 KiB segments a range touches (`X-Ferrum-DRS-Stream-Path: crypt4gh_decrypt_range`). The bytes travel over TLS. `encryption.crypt4gh_decrypt_stream = false` turns this off; such requests then return **400** and ask for a key.
- **Crypt4GH clients:** send the requester's X25519 public key in `X-Crypt4GH-Public-Key` (or `Htsget-Context-Public-Key`, as htsget-rs names it): base64 of the raw 32-byte key or of a Crypt4GH public key file. The ticket is then encrypted for that key, as below.

The ticket starts with a Crypt4GH header re-encrypted for that key, with a data edit list, followed by ranges of the stored ciphertext (`/stream?raw=true`). The client decrypts the concatenation with its own private key. The node key never leaves the node; it is read from `encryption.crypt4gh_key_dir` / `{crypt4gh_master_key_id}.sec`, as for DRS. The index object stays plain.

Limits for Crypt4GH region tickets:

- One region per request (POST with several `regions` returns 400). Send one request per region.
- Records must not span BGZF blocks, because ciphertext blocks are not cut. htslib BAM and bgzip VCF.gz meet this unless a single record is longer than one block.
- BCF: region requests return **400** `UnsupportedFormat`; header and whole-object tickets work.

## Configuration

| Variable | Purpose |
|----------|---------|
| `FERRUM_PUBLIC_BASE_URL` | Scheme + host (+ optional port) prepended to ticket URLs, e.g. `http://127.0.0.1:8080`. When unset, the ticket URL base is `https://` plus `FERRUM_DRS_HOSTNAME`. That hostname defaults to `localhost`, so the default ticket URL base is `https://localhost`. |
| `FERRUM_DRS_HOSTNAME` | Must match DRS URI host and the host embedded in DRS access URLs. |

For plain objects, `Range` on `/stream` reads only the requested bytes from storage (local seek, S3 `Range`, OpenDAL range read). On Crypt4GH objects `/stream` decrypts for the caller and answers `Range` with plaintext bytes, reading and decrypting only the segments the range touches (a resume token works the same way); `/stream?raw=true` returns the stored ciphertext and accepts `Range`, which is what Crypt4GH tickets use.

Ticket requests run the same access checks as DRS. When the request carried an `Authorization` header, the ticket names the same header for every address on this server, so a client that follows the htsget rules needs nothing else. Treat such a ticket like the token itself: it is sent with `Cache-Control: no-store`.

## Genome viewers in the browser

[igv.js](https://github.com/igvteam/igv.js) reads a region of a stored BAM file through htsget, also when the file is encrypted in Ferrum:

```js
igv.createBrowser(div, {
  reference: { id: "my-genome", fastaURL: "ref.fa", indexURL: "ref.fa.fai" },
  locus: "NC_045512.2:10,001-10,100",
  tracks: [{
    type: "alignment", format: "bam", sourceType: "htsget",
    url: "https://ferrum.example.org/ga4gh/htsget/v1/reads/<object-id>",
    oauthToken: "<token>"
  }]
});
```

The page usually lies on another address than Ferrum. Name that address, or the browser refuses to read the answer (from v0.5.24):

```toml
[security]
allowed_origins = ["https://portal.example.org"]
```

Checked on 2027-01-01 with igv.js 3.9.0 and 2.11.2 in Chrome, sign-in on, `auth.require_passport_for_bytes` on and the BAM file encrypted: [what was done](evidence/2027-01-01-igv-htsget/README.md).

## Reads vs variants

Classification uses `mime_type` and optional object `name` (e.g. `.bam`, `.cram`, `.vcf`, `.vcf.gz`, `.bcf`). Wrong endpoint (e.g. VCF object on `/reads/…`) returns htsget `NotFound`.

## Service info

Per spec, use `/reads/service-info` and `/variants/service-info` (not a single `/service-info` at the v1 root). The descriptions state the index and Crypt4GH requirements above.

## Tests

`crates/ferrum-htsget/tests/regions.rs` stores BAM/BAI, VCF.gz/TBI, CRAM/CRAI and BCF/CSI files as DRS objects, requests tickets, fetches every URL through the DRS stream route and parses the result. Expected records come from the original file and its index (noodles), not from htsget-rs. The CRAM and BCF fixtures are written by htslib (`tests/data/make_fixtures.py`). The tests cover records that span BGZF blocks, multi-region POST, `class=header`, missing index, unknown reference, and Crypt4GH tickets that only the requester's key decrypts.

Real data: [docs/evidence/2026-11-21-htsget-giab](evidence/2026-11-21-htsget-giab/README.md) records the v0.3.12 release binary on GIAB HG002 slices (Illumina BAM, ultralong ONT BAM, benchmark VCF.gz and BCF; 36 of 36 cases), with [`scripts/giab-htsget-check.sh`](../scripts/giab-htsget-check.sh) to repeat it.

## Swagger

OpenAPI UI: `/ga4gh/htsget/v1/swagger-ui` (minimal schema).
