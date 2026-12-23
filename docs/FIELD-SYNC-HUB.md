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

## Pushing over HTTP (F14)

`ferrum sync push` was a command line only, so a tour, a field tablet or anyone's own
interface had to shell into the node to do the one thing a field node exists for.

```
POST /api/v1/sync/push?target=https://hub.example&dry_run=false
GET  /api/v1/sync/push
```

Both need `ferrum:sync_operator` or `ferrum:admin`, like import and export.

**The POST does not wait.** A field node pushes over whatever link it has and a queue can
take minutes; a request that waits for that times out on the caller's side while the upload
carries on, which is the worst of both. So it answers `202` with what it is about to
attempt — the target, whether it is a dry run, and how many items were pending — and the
caller watches it:

- `GET /api/v1/sync/status` is the queue itself, which the push updates item by item. It
  was already there, and it is the honest source: the node's own state rather than a report
  about it.
- `GET /api/v1/sync/push` is this run: when it started, against which target, whether it is
  still going, and the per-item outcome once it has finished. `state` is `running`,
  `finished`, `failed` (the push itself could not run, which is not the same as items
  failing) or `none` if nothing has run since the node started.

One push at a time per node. A second POST while one is running answers `409` and names the
run holding the slot, rather than pushing the same items twice over a link already busy.

The run report lives in memory only. A node that restarts mid-push loses the report and not
the work: the queue rows carry the state, the next push picks up what was left, and
`/api/v1/sync/status` says what that is.

The caller's own bearer token is passed on to the hub, so the hub records who pushed rather
than recording the node.
