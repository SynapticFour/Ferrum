# Field sync — hub conflict policy

When an Edge node pushes objects to a central hub via `ferrum sync push`, the hub may already hold data for the same biological sample or DRS alias. Ferrum Edge **does not auto-merge** conflicting records.

## Hub-side policy (recommended)

| Scenario | HTTP | Hub behaviour | Edge operator action |
|----------|------|---------------|----------------------|
| Sample alias the hub holds with **other** metadata | **409 Conflict** | Refuses the upload before storing anything; JSON `code: conflict` names the alias and its version on the hub | Rename the sample in ferrum-meta at the source, or ask the hub operator; then push again |
| Sample alias the hub holds with the **same** metadata | **200** | Stores the object and links it to the existing submission (no new version) | None |
| Idempotent retry | **200** / job dedup | Returns the object of an earlier request with the same `client_request_id` (`ferrum-sync-{queue-id}`), also for a chunked upload | Safe to re-run `sync push` after a transient failure |

Implemented by the hub's `/api/v1/ingest/upload` and `/upload/chunk` since v0.5.6: the form fields `ferrum_meta` (JSON or YAML), `metadata_ref` (link to a submission the hub has) and `metadata_conflict=reject`, which `sync push` always sends with a submission. Without `metadata_conflict`, an upload with `ferrum_meta` stores a new version of the submission, as `POST /api/v1/ingest/register` does.

## Edge behaviour

- On **409**, queue item → `failed` with the hub's reason and a reference to this document; nothing is retried automatically.
- On a broken link, a chunked item keeps `bytes_sent` and `resume_token`; the next push resumes ([FIELD-SYNC-QUEUE.md](FIELD-SYNC-QUEUE.md)).
- Successful pushes append `sync_push_completed` to [DATA-RESIDENCY-AUDIT.md](DATA-RESIDENCY-AUDIT.md).

## Consent / DUO before enqueue

Configure selective sync in `config.toml`:

```toml
[sync]
require_metadata_ref = true
allowed_duo_codes = ["DUO:0000006", "DUO:0000007"]
allowed_consent_types = ["H3AFRICA_BROAD"]
```

Objects failing policy are skipped at `ferrum sync enqueue` with a warning (not queued).

## Related

- [FIELD-SYNC-QUEUE.md](FIELD-SYNC-QUEUE.md)
- [FIELD-AUTH-OFFLINE.md](FIELD-AUTH-OFFLINE.md) — `ferrum:sync_operator` role
- [DECISIONS.md](../DECISIONS.md) ADR-019, ADR-021
