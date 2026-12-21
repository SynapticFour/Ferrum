# Field sync queue

Design reference for **ADR-019** / **Phase 4 (T4)**. Edge nodes queue DRS objects for upstream sync when connectivity returns.

## Problem

Researchers ingest sequencing data offline on the field edge board (Raspberry Pi 5, 8 GB, 64-bit, USB SSD or NVMe). Objects live in local SQLite + filesystem storage. When VSAT, mobile tether, or a visit to a connected site provides bandwidth, operators upload selected objects (and linked ferrum-meta bundles) to a hub without re-running MinION ingest.

## Queue model

SQLite table `sync_queue` (edge / embedded backend):

| Column | Type | Purpose |
|--------|------|---------|
| `id` | TEXT PK | ULID |
| `object_id` | TEXT | DRS object to sync |
| `target_url` | TEXT | Hub base URL or DRS endpoint |
| `state` | TEXT | `pending`, `in_progress`, `completed`, `failed` |
| `bytes_total` | INTEGER | Object size at enqueue time |
| `bytes_sent` | INTEGER | Progress for resume |
| `resume_token` | TEXT | Links to `transfer_checkpoints` when used |
| `crypt4gh` | BOOLEAN | Object stored encrypted |
| `metadata_ref` | TEXT | Optional ferrum-meta submission alias |
| `created_at` | TEXT | ISO8601 |
| `last_attempt_at` | TEXT | ISO8601 |
| `error_message` | TEXT | Last failure (truncated) |

## CLI

```bash
ferrum sync status
ferrum sync enqueue --all-local --target https://hub.example.org
ferrum sync enqueue --object-id <drs-id> --target https://hub.example.org
ferrum sync push --target https://hub.example.org
ferrum sync push --dry-run
ferrum sync export --output /media/usb/field-bundle.tar.gz [--policy outbreak-policy]
```

## USB export over HTTP

A field board without the CLI writes the same bundle over its API (`ferrum:sync_operator` or admin):

```bash
curl -H "Authorization: Bearer $ADMIN_TOKEN" -o /media/usb/field-bundle.tar.gz \
  http://field-node:8080/api/v1/sync/export
```

It holds the sync queue, or every local object when the queue is empty. Crypt4GH objects are re-wrapped for the hub's key pinned in `[sync] hub_public_key`; without it an export with encrypted objects fails (409). The node logs `sneakernet_exported`.

## USB import on the hub

The hub reads a bundle from `ferrum sync export` with one call (`ferrum:sync_operator` or admin):

```bash
curl -H "Authorization: Bearer $ADMIN_TOKEN" \
  -F origin=field-node-ilorin -F bundle=@/media/usb/field-bundle.tar.gz \
  https://hub.example.org/api/v1/sync/import
```

Each object goes through the normal upload path. A Crypt4GH object, re-wrapped for the hub's key on export, is opened and its plaintext SHA-256 compared with the manifest; a plain object is hashed and compared the same way. An object whose checksum does not match is reported as failed and not stored; the others are imported. Every imported object gets an ingest node with channel `usb_import` and the given `origin` in the provenance graph, and a residency entry `sneakernet_imported`. A manifest entry without a SHA-256 is refused.

## HTTP API (optional)

When DRS is configured on the gateway:

```http
GET /api/v1/sync/status
POST /api/v1/sync/enqueue?object_id=…&target=…
POST /api/v1/sync/enqueue?all_local=true&target=…
```

End to end with two gateways: `deploy/scripts/ci-sync-e2e.sh` (CI job `sync-e2e`) cuts the link part-way through a 12 MiB object and checks the resume, the 409, idempotence and the edge residency chain.

## Config (`[sync]`)

```toml
[sync]
default_target_url = "https://hub.example.org"
encrypt_on_push = false
require_metadata_ref = false
allowed_duo_codes = []
allowed_consent_types = []
outbreak_policy_on_export = "default"
register_on_push = true   # ga4gh-infra service registry when online
# The hub's Crypt4GH public key (base64 or path to its .pub). Optional for `sync push`
# (fetched from the hub), required for `sync export` of encrypted objects.
# hub_public_key = "/etc/ferrum/hub-node.pub"
# hub_key_id = "node"
# Larger uploads go in chunks and resume where a broken link stopped them.
chunked_threshold_bytes = 8388608
```

## Upload behaviour

1. Operator runs `sync push` when link is available (no background daemon by default).
2. `sync push` learns the hub's Crypt4GH public key: `[sync] hub_public_key` when set, otherwise `GET <hub>/api/v1/ingest/crypt4gh-public-key` (no bearer; a public key is public). It prints the key id and `fingerprint sha256:…`; compare it with the hub operator's value once, then pin it in `[sync] hub_public_key`.
3. For each `pending` or `failed` item, the CLI sends the object to the hub with `expected_sha256` of the plaintext. Up to `[sync] chunked_threshold_bytes` (default 8 MiB) it is one multipart request to `/api/v1/ingest/upload`; above, it goes in 256 KiB chunks to `/api/v1/ingest/upload/chunk`, and the queue records every chunk the hub acknowledged (`bytes_sent`, `resume_token` = the hub's upload token). When the link breaks, the item is `failed` with that progress kept, and the next `sync push` continues from the byte the hub has (`resumed at byte N`), not from 0. If the hub took a chunk the edge had not recorded, the edge continues from the hub's count; if the hub no longer knows the session, it starts over once.
   - **Crypt4GH object** (the default since ADR-041): the header is re-wrapped for the hub's key and the body is sent unchanged, with `already_encrypted=true` and `crypt4gh_key_id=<hub key id>`. The hub opens it with its key, checks every segment and the plaintext SHA-256, and stores it as sent. Nothing is decrypted on the way and nothing is encrypted twice. Without the hub's key the item fails with a message; plaintext items still go.
   - **Plaintext object** (`encrypt=false` uploads): sent as is over TLS; the hub encrypts it under its own default.
   - A re-wrap makes a new header each time, so the re-wrapped copy of a chunked item waits in `<objects>/.sync-staging/<item>.c4gh` until the item completes; a resumed push sends the rest of the same file. A failed item without progress, or one the hub refused, leaves no copy.
   - **Sample metadata:** an item with a `metadata_ref` carries its ferrum-meta submission (`ferrum_meta`, with `metadata_conflict=reject`) on the request, or on the first and last chunk. The hub stores and links it; a sample it already holds with other metadata is refused (409) before the bytes travel. See [FIELD-SYNC-HUB.md](FIELD-SYNC-HUB.md).
   - Every request carries `client_request_id = ferrum-sync-<item id>`; the hub returns the existing object for a repeated id, so a push repeated after a lost answer adds nothing.
4. Successful push → `state = completed`, append `residency_audit` entry `sync_push_completed`.
5. Failure → `state = failed`, retain `bytes_sent` + `resume_token` for retry.

## Hub conflict policy

See [FIELD-SYNC-HUB.md](FIELD-SYNC-HUB.md): duplicate sample → 409; Edge does not auto-merge.

## Sneakernet export

`ferrum sync export` builds a gzip tar: `manifest.json`, `objects/`, `meta/`, `audit/residency_slice.json`, optional GISAID package.

Encrypted objects are re-wrapped for the hub's key exactly as on `sync push`, so the stick holds no plaintext and nothing only the edge can open. The export is offline, so `[sync] hub_public_key` (or `FERRUM_SYNC__HUB_PUBLIC_KEY`) must be set; otherwise an export that contains encrypted objects fails. `manifest.json` version 2 lists every file in `objects` with `encrypted`, `crypt4gh_key_id` (the hub's), plaintext `size` and `sha256`, so the hub side can check each file after decryption.

## Related

- [DATA-RESIDENCY-AUDIT.md](DATA-RESIDENCY-AUDIT.md)
- [AFRICA-DEPLOYMENT.md](AFRICA-DEPLOYMENT.md)
- **Solum Kenya / H4:** when Edge `[solum]` consent teeth are enabled under `kenya-dpa`, sync targets must respect KE residency; prefer hub in KE. Policy: [H4-OFFLINE-SYNC-POLICY.md](https://github.com/SynapticFour/Solum/blob/main/docs/H4-OFFLINE-SYNC-POLICY.md). Subject bridge: DRS metadata `solum_subject` = Solum `solum_subject_id` after push.
