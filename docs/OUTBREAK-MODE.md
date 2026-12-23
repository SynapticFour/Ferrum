# Outbreak Mode

Outbreak Mode enables **policy-based, auditable emergency sharing** during declared pathogen outbreaks. It is **opt-in** and **disabled by default**.

## Why policy-based access?

After COVID-19, countries that shared genomic data quickly sometimes faced travel restrictions and punitive responses. Outbreak Mode lets operators:

1. **Activate a named policy** when an outbreak is declared.
2. Grant **emergency Beacon yes/no access** to pre-approved recipients (WHO, Africa CDC, etc.) for a specific pathogen.
3. Keep **full DRS downloads** behind explicit per-object approval.
4. Log **every action** to an append-only `outbreak_audit` table.

## Configuration

```toml
[outbreak]
enabled = false  # must be explicitly true

[[outbreak.policies]]
name = "mpox_who_emergency"
trigger_pathogen = "Monkeypox_virus"
emergency_recipients = ["who.int", "africacdc.org"]
access_level = "beacon_only"   # or "full" (downloads still need approval)
gisaid_auto_package = true
```

| Field | Meaning |
|-------|---------|
| `trigger_pathogen` | Organism name matched against Beacon pathogen filters and DRS tags. Same organism after normalization (case ignored, `_` as space); no partial matches |
| `emergency_recipients` | Institution domains or exact recipient IDs. A domain (`who.int`) matches the token issuer's host or a subdomain of it, and a verified affiliation `role@who.int` (an `AffiliationAndRole` visa or broker group), also `role@lab.who.int`. An exact ID matches an equal issuer URL, `sub` or affiliation (a trailing `/` is ignored on issuers). A `sub` never matches a domain, and there is no substring matching. |
| `access_level` | `beacon_only` = yes/no Beacon queries bypass DAC; `full` tier still requires download approval |
| `gisaid_auto_package` | Hint for operators to run the GISAID CLI (see below) |

## Authentication

| Role | Visa / scope | Capability |
|------|----------------|------------|
| `outbreak_activator` | Passport visa `ferrum:outbreak_activator` | Activate/deactivate policies, approve downloads |
| Emergency recipient | Issuer or verified affiliation in `emergency_recipients` | Beacon yes/no queries for `trigger_pathogen` while policy active |
| Admin | `ferrum:admin` | Same as activator |

Outbreak Mode only restricts emergency recipients (a `full` policy holds their DRS downloads until approved). It never restricts anyone else: an anonymous reader, or one whose identity matches no active policy, gets what the other access rules give them, whether or not `[outbreak] enabled = true`.

## HTTP API

Base path: `/api/v1/outbreak` (gateway, when `[outbreak] enabled = true` and Beacon/DB configured).

### Activate

```http
POST /api/v1/outbreak/activate
Content-Type: application/json

{
  "policy": "mpox_who_emergency",
  "activated_by": "user@institution.org"
}
```

Requires `outbreak_activator` or admin.

### Deactivate

```http
POST /api/v1/outbreak/deactivate
Content-Type: application/json

{
  "policy": "mpox_who_emergency",
  "reason": "outbreak contained"
}
```

Emergency access is revoked immediately. Deactivation is audited.

### Approve download

```http
POST /api/v1/outbreak/approve-download/{drs_id}
Content-Type: application/json

{
  "recipient": "who.int",
  "approved_by": "dac-chair@institution.org"
}
```

Required even under `access_level = "full"` for DRS object download.

### Read API

All need an `outbreak_activator` (or admin) token; without one the answer is 401/403.

| Method | Path | Returns |
|--------|------|---------|
| GET | `/api/v1/outbreak/policies` | `enabled`, and every configured policy with `trigger_pathogen`, `emergency_recipients`, `access_level`, `active` and the current `activation` |
| GET | `/api/v1/outbreak/activations?active=true&limit=50` | Activation history, newest first (`activated_at`, `deactivated_at`, `deactivation_reason`, …) |
| GET | `/api/v1/outbreak/approvals?policy=…&limit=50` | Download approvals (`drs_object_id`, `recipient`, `approved_by`, `approved_at`) |
| GET | `/api/v1/outbreak/audit?policy=…&limit=50&before_id=…` | The append-only `outbreak_audit` trail, newest first; `next_before_id` pages back |

`limit` is capped at 500.

## Audit trail

All activations, deactivations, Beacon queries under emergency access, and download approvals append rows to `outbreak_audit`. There is **no delete API** for audit rows.

## GISAID submission package

`build_gisaid_package` in `ferrum-outbreak` writes a GISAID EpiCoV-style archive (CSV +
FASTA inside `.tar.gz`) from objects tagged with the policy's `trigger_pathogen` through
`pathogen_annotations`. It is a library function: there is no `ferrum outbreak package`
command, and this page claimed one until 22 December 2026.

For a package from the command line, use the profile-driven path instead, which works for
any archive with a profile under `profiles/submission/`:

```bash
ferrum submission list
ferrum submission check --profile ena-reads --records runs.json
```

See [SUBMISSION-PROFILES.md](SUBMISSION-PROFILES.md). A GISAID profile is not shipped: the
column list in the code was never checked against the published specification, and a
profile that names a source it has not read would be worse than none.

A column nobody recorded is written empty — the collection date included. Until 22
December 2026 the package filled those columns in (`ONT`, `original`, `unknown`,
`2025-01-01`), which stated at an archive what no laboratory had written down.

## Interaction with Beacon pathogen filters

When Outbreak Mode is active and a recipient matches `emergency_recipients`, Beacon queries with `organism` matching `trigger_pathogen` bypass normal DAC checks for **boolean/count** responses. Coordinate-based human variant queries are unaffected unless pathogen filters are also supplied.

## Laptop / offline deployments

Outbreak tables migrate on both PostgreSQL and SQLite (embed). Policies remain config-driven; activation state lives in the database.

---

*[← Africa deployment](AFRICA-DEPLOYMENT.md) · [Documentation index](README.md)*


## What a package contains, and what it does not

`sequences.fasta` holds a record for every entry whose sequence this node could read, and
nothing for the others. Until 23 Dec 2026 it held `NNNNATCGATCG` for all of them, because
both callers passed that literal: a package of fabricated sequence data, in a file meant to
be submitted. Ferrum now fills in nothing it was not given.

`metadata.txt` says whether the package can be submitted as it stands:

```
policy=klebsiella_ng_emergency
generated=ferrum
entries=2
entries_without_sequence=1
submittable=no
note=this package is a metadata draft: 1 of 2 entries carry no sequence. Ferrum did not
     invent one. Add the bases before submitting.
```

A package built from the catalogue alone — `ferrum outbreak package`, and the sync path —
has the metadata but not the bases, because those callers hold the catalogue and not the
object's bytes. That is a draft worth having, and it says so. Reading the sequences out of
the objects needs a caller with the node's storage, which the HTTP path (F14) is.


## Building a package over HTTP (F14)

```
POST /api/v1/outbreak/packages?policy=<name>&dry_run=false
```

Needs `ferrum:outbreak_activator` or `ferrum:admin`. Answers the `.tar.gz`, with an
`X-Ferrum-Package` header carrying `entries`, `with_sequence` and `submittable`, so a caller
streaming the bytes to disk learns whether it may be submitted without unpacking it.
`dry_run=true` answers that report as JSON and builds nothing.

**This is the path that can put the real sequences in.** The command line holds the
catalogue and not the objects, so it packages metadata and says so. This endpoint runs
inside the node, and reads each isolate's bases through the same reader the sequence
endpoint uses: the Crypt4GH view where the object is encrypted at rest, the stored SHA-256
verified rather than assumed, and gzip unpacked. A submission package is the last place to
serve bytes nobody checked.

Where it cannot produce a sequence it says which entry and why, in the response and in the
archive's metadata, and it fills nothing in:

| what it found | what it reports |
| --- | --- |
| one FASTA record | its bases, line breaks removed |
| several records | `a draft assembly of N contigs, not one submission sequence` |
| not FASTA | `the object is not FASTA, so it holds no submission sequence` |
| too large, checksum mismatch, or a node that will not decrypt server-side | the reader's own reason, unchanged |

A draft assembly is the interesting case. Joining 73 contigs into one string would invent a
molecule that does not exist, under a name an archive reads as a genome. So it is left out,
counted, and named.
