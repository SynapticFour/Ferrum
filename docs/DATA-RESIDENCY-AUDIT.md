# Data Residency Audit Log

Ferrum keeps hash-chained rows for the residency events that are recorded. Each row stores `prev_hash` and a SHA-256 of a canonical JSON form of that row. While the database triggers remain, those rows are not updated or deleted through SQL. The log is not a list of every data movement, and it does not prove that data stayed inside an institution.

## Properties

- **Append-only** — rows cannot be updated or deleted via SQL triggers or HTTP API.
- **Chained** — each entry includes `prev_hash` (SHA-256 of the prior entry) and `entry_hash` (SHA-256 of canonical JSON for this row). The previous hash is read and the new row is inserted in one transaction, so concurrent appends keep a single chain.
- **Dual backend** — PostgreSQL and SQLite (Laptop Mode).

## Schema

Table `residency_audit`:

| Column | Description |
|--------|-------------|
| `event_type` | e.g. `data_accessed`, `data_downloaded`, `data_uploaded`, `collection_recorded`, `beacon_query`, `peer_query_sent`, `outbreak_activated` |
| `drs_id` | Optional DRS object id |
| `requester` | Passport `sub` or client IP |
| `destination` | Peer name, issuer, or IP |
| `data_left_node` | `true` when bytes leave the node (downloads) |
| `bytes_transferred` | Optional byte count |
| `prev_hash` / `entry_hash` | Chain links |

## HTTP API

### Query range

```http
GET /api/v1/audit/residency?from=2026-01-01T00:00:00Z&to=2026-12-31T23:59:59Z
```

Response includes `entries` and `chain_valid`. Query parameters are `from` and `to` only. There is no page size and no cursor. A caller with no admin claim sees only rows whose `requester` is their own `sub`. An admin sees the range. This route uses the bearer claims when they are present. It is not the unauthenticated verify route below.

### Verify chain

```http
GET /api/v1/audit/residency/verify
```

This route does not read `Authorization`. It stays that way (ADR-027). The body is chain metadata and not the log:

| Field | Meaning |
|-------|---------|
| `chain_valid` | Whether each stored row's hash matches the previous row |
| `entry_count` | How many rows were hashed |
| `first_timestamp` | Timestamp of the first row, if any |
| `last_timestamp` | Timestamp of the last row, if any |
| `last_hash` | Hash of the last row |

There is no `entries` array, no `requester`, no `drs_id`, and no event payload. `entry_count` and the two timestamps say that the log is non-empty and when it spans. They do not name a person or an object.

```json
{
  "chain_valid": true,
  "entry_count": 1042,
  "first_timestamp": "...",
  "last_timestamp": "...",
  "last_hash": "..."
}
```

### Residency proof for one object (R1, since v0.5.7)

```http
GET /api/v1/audit/residency/proof?drs_id=<DRS id>
```

Lists every event the log holds for one object, oldest first, and checks the whole chain. Like the listing, it needs a bearer when `require_auth` is on (ADR-031), because it shows when an object was read. It names no requester and no client address; the destination is kept only for in-node compute reads (`compute:<run>`).

| Field | Meaning |
|-------|---------|
| `node.name`, `node.jurisdiction` | From `[audit] node_name` and `jurisdiction` (ISO 3166-1 alpha-2). The operator declares them; Ferrum does not detect them. |
| `summary.events` | Events for this object |
| `summary.left_node` | Events where the object's bytes left this node (downloads). `0` means: the log records no time when the object's bytes left the node. |
| `summary.compute_reads` | In-node compute reads (`compute_input_read`) |
| `events[]` | `id`, `timestamp`, `event_type`, `data_left_node`, `bytes`, `destination` (compute reads only), `entry_hash` |
| `chain` | Same body as `/verify` |
| `scope` | What the proof covers and what it does not |

The proof covers what this node logged. It does not cover copies made outside Ferrum, for example by someone with access to the server's disks. Sign it (HELIOS) to keep a copy that cannot be changed later.

### In-node compute reads (R1)

An execution gate or TES worker on the same node reads its inputs over `/stream` like any client. Without a marker that read is a `data_downloaded` with `data_left_node = true`, although the bytes stay on the node. Configure a shared token and send it with the run id:

```toml
[audit]
jurisdiction = "DE"
node_name = "Synaptic Four demo"
compute_token_env = "FERRUM_RESIDENCY_COMPUTE_TOKEN"   # default name; at least 32 characters
```

```http
GET /api/v1/drs/objects/<id>/stream
X-Ferrum-Compute-Run: tes:task-1
X-Ferrum-Compute-Token: <the token>
```

The read is then logged as `compute_input_read` with `data_left_node = false` and destination `compute:tes:task-1`. A wrong or missing token, or a malformed run id (only letters, digits and `._:-`, at most 128 characters), leaves it a `data_downloaded`. Keep the token on the node: whoever holds it can mark reads as staying on the node.

`DELETE`, `PUT`, and `POST` on `/residency` return **405 Method Not Allowed**.

## Pseudonyms and retention (D1)

```toml
[audit]
pseudonymize_requesters = true
pseudonym_key_file = "/data/keys/residency-pseudonym.key"   # 32 bytes, created 0600 on first start
retention_days = 365        # 0 = keep forever (default)
archive_dir = "/data/residency-archive"
```

**Pseudonyms.** With `pseudonymize_requesters`, the log stores `psn:` + the first 32 hex digits of HMAC-SHA-256(node key, subject) instead of the subject. The same subject gets the same pseudonym on this node, another node's key gives another, and a requester still finds their own entries (the query maps their subject through the same key). Destroying the key file makes the stored pseudonyms unlinkable to people (Art. 17 GDPR); the chain stays verifiable, because it hashes what is stored. Entries written before the switch keep their subjects. The gateway refuses to start when the setting is on and the key file cannot be read or created.

**Retention.** With `retention_days` and `archive_dir`, the gateway archives once a day every entry older than the period (the newest entry always stays as chain head): it verifies the segment, writes it to `archive_dir` as `residency-<first id>-<last id>.jsonl` (a header line with the hash it chains from, then one entry per line), records a checkpoint (`residency_audit_checkpoints`: last id, last hash, file name, file SHA-256), deletes the archived rows, and appends `residency_archived` with the file name and its SHA-256. Only rows a checkpoint covers can be deleted; checkpoints cannot be changed or deleted. `GET /api/v1/audit/residency/verify` verifies the remaining chain from the newest checkpoint. An archive file verifies on its own (`ferrum_audit::verify_archive`): its entries chain from the header's hash to its last hash, and its SHA-256 matches the checkpoint and the `residency_archived` entry. Moving the archive files off the node, keeping them for the legal period and deleting them afterwards is the operator's part.

## Integration points

| Event | `event_type` | `data_left_node` |
|-------|--------------|------------------|
| DRS access URL | `data_accessed` | false |
| DRS `/stream` | `data_downloaded` | true |
| DRS `/stream` by the in-node compute reader (R1) | `compute_input_read` | false |
| ONT multipart ingest | `data_uploaded` | false, when a residency log is configured and the insert succeeds. Uses `append_warn`: a failed insert is logged and the object can still be stored. That path is not fail-closed. |
| `POST /api/v1/ingest/register` | `data_uploaded` | false, one entry for each object. When a residency log is configured, uses `append_all`: the entries of a request go into the chain in one step, in the order of the request. A failed insert fails the request and the new object rows are deleted. If that delete also fails, the request is still an error and objects may remain. There is no setting that makes register ignore the error. When no log is configured, no row is written. This path does not use `append_warn`. |
| ONT ingest with provenance | `collection_recorded` | false (`destination` holds JSON: collector, geo, metadata_ref). Uses `append_warn`. |
| Beacon query | `beacon_query` | false |
| Federation fan-out | `peer_query_sent` | false |

Outbreak activations should also be logged (see [OUTBREAK-MODE.md](OUTBREAK-MODE.md)).

## Verification workflow

1. Export entries via the query API (or DB backup).
2. Call `/verify` after incidents or audits.
3. `chain_valid` covers the rows that are still in the table. While the triggers exist, UPDATE and DELETE are rejected. After the triggers are dropped, a holder of the database file can replace the table with a new chain that verifies. A filtered query can report `chain_valid` false while the full chain verifies. `data_left_node` is the boolean stored on the row. It is not a check against an institution boundary.

## When an audit write fails

`append` returns the error. Callers that propagate it fail the request. That is fail-closed. There is no configuration flag that turns a failed `append` into success.

`append_warn` logs the error and returns. The caller continues. ONT multipart ingest uses `append_warn`. `POST /api/v1/ingest/register` does not use `append_warn`.

Genesis hash: 64 zero hex digits (`000…000`).
