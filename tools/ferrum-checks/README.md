# ferrum-checks

Black-box checks of the endpoints Ferrum adds on top of GA4GH (`/api/v1/...`), run
against a live gateway over HTTP. GA4GH conformance is HelixTest's job; this tool
checks only what is Ferrum's own, so it lives next to the API it tests (ADR-042).

```bash
cargo run -p ferrum-checks -- --base http://127.0.0.1:8080 --suite all
cargo run -p ferrum-checks -- --suite ont --suite outbreak --report json
```

| Suite | Checks |
|-------|--------|
| `references` | `GET /api/v1/references` returns at least `--min-references` (default 6) entries |
| `ont` | `POST /api/v1/ingest/ont` with a synthetic POD5 stub creates a DRS object; the object has `ont_metrics`; a Beacon v2 `organism` filter finds it, without deprecation headers |
| `outbreak` | `POST /api/v1/outbreak/activate` and `/deactivate`; `GET /api/v1/audit/residency/verify` reports `chain_valid` (skipped when Outbreak Mode is off or needs auth) |
| `federation` | `federate=true` Beacon query on the local gateway; a Beacon query on `--peer` (skipped without a peer) |

| Option | Env | Default |
|--------|-----|---------|
| `--base` | `FERRUM_BASE` | `http://127.0.0.1:8080` |
| `--peer` | `FERRUM_PEER_URL` | none |
| `--bearer` | `FERRUM_BEARER` | none (needed when ingest, Outbreak Mode or audit require auth) |
| `--min-references` | | 6 |
| `--report` | | `table` (`json` for CI) |

Exit code 1 when any check fails; skipped checks do not fail the run. The `ont` suite
writes one object and one pathogen annotation; the `outbreak` suite activates and
deactivates a policy named `ferrum-checks`. Run it against a test node, not production.
