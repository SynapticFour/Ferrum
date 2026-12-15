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
| `outbreak` | With `--outbreak-policy`: `POST /api/v1/outbreak/activate`, `GET /api/v1/outbreak/policies` shows it active, `GET /api/v1/outbreak/audit` lists entries, `POST /api/v1/outbreak/deactivate`, `GET /api/v1/audit/residency/verify` reports `chain_valid`. Needs an `outbreak_activator` token in `--bearer` when auth is on. Skipped without a policy |
| `federation` | `GET /api/v1/beacon/federated/g_variants` on the local gateway; a Beacon query on `--peer` (skipped without a peer) |
| `crypt4gh` | DRS delivery with `X-Crypt4GH-Public-Key` is Crypt4GH re-wrapped for the client key and decrypts to the DRS SHA-256; the node-decrypted `/api/v1/drs/objects/{id}/stream` matches (skipped when the stream serves ciphertext). Skipped without `--crypt4gh-key` and `--crypt4gh-object` |
| `infra` | ga4gh-infra broker sign-in through the mock IdP issues a Passport; Ferrum DRS accepts it for `--passport-object`. Skipped without `--broker` |

| Option | Env | Default |
|--------|-----|---------|
| `--base` | `FERRUM_BASE` | `http://127.0.0.1:8080` |
| `--peer` | `FERRUM_PEER_URL` | none |
| `--bearer` | `FERRUM_BEARER` | none (needed when ingest, Outbreak Mode or audit require auth) |
| `--min-references` | | 6 |
| `--report` | | `table` (`json` for CI) |
| `--crypt4gh-key`, `--crypt4gh-object`, `--crypt4gh-passphrase`, `--crypt4gh-public-key`, `--crypt4gh-plain-url` | `CRYPT4GH_CLIENT_SECRET_KEY_PATH`, `CRYPT4GH_ENCRYPTED_DRS_OBJECT_ID`, `CRYPT4GH_CLIENT_KEY_PASSPHRASE`, `CRYPT4GH_CLIENT_PUBLIC_KEY_B64`, `C4_PLAIN_DOWNLOAD_URL` | none |
| `--outbreak-policy` | `FERRUM_OUTBREAK_POLICY` | none |
| `--broker`, `--mock-idp-host`, `--passport-object` | `GA4GH_BROKER_URL`, `MOCK_IDP_HOST`, `HELIXTEST_AUTH_OBJECT_ID` | none, `127.0.0.1:9100`, `test-object-1` |

`ferrum-checks passport --broker URL` prints a Passport from the broker sign-in, for
HelixTest's `HELIXTEST_PASSPORT`. URLs on the gateway's own DRS paths are sent to
`--base`, because the node's public DRS hostname may not resolve where the checks run.

Exit code 1 when any check fails; skipped checks do not fail the run. The `ont` suite
writes one object and one pathogen annotation; the `outbreak` suite activates and
deactivates a policy named `ferrum-checks`. Run it against a test node, not production.
