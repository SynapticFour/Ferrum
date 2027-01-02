# Federated Beacon (P2P)

Ferrum supports **peer-to-peer federated Beacon queries** without a central coordinator. Each node maintains its own peer list and fans out queries when explicitly requested.

## Enable federation

Federation is **disabled by default**.

```toml
[federation]
enabled = true
fan_out_parallel = true
aggregate_strategy = "union"   # union | intersection | local_first
peer_requests_per_minute = 10

[[federation.peers]]
name = "KEMRI-Wellcome"
beacon_endpoint = "https://ferrum.kemri-wellcome.org/ga4gh/beacon/v2"
timeout_ms = 5000
# service_token = "..."   # optional Bearer for peer auth

[[federation.peers]]
name = "IRESSEF-Dakar"
beacon_endpoint = "https://ferrum.iressef.org/ga4gh/beacon/v2"
timeout_ms = 8000

# A Beacon v2 that is not Ferrum, e.g. Progenetix (bycon, cancer copy-number variants)
[[federation.peers]]
name = "progenetix"
beacon_endpoint = "https://progenetix.org/beacon"
timeout_ms = 8000
forward_filters = false   # holds no pathogen samples: filtered queries skip it
```

`beacon_endpoint` is the peer's Beacon base path. A trailing slash is optional; Ferrum adds it when it reads the config.

`forward_filters` (default `true`): with `false`, queries that carry filters (organism, AMR gene, collection date, country, host, sample type) do not go to this peer, and `info.federation.peerResults` lists it with `skipped` and the reason instead of an error. Use it for a Beacon that holds no such records and refuses filters it does not know.

## Try it on one computer

[demo/federation-edge](../demo/federation-edge/README.md) starts two Edge nodes that federate with each other, loads synthetic data, and checks the answer and both audit logs. No Docker.

## Query API

Local-only (default — unchanged HelixTest behaviour):

```http
GET /ga4gh/beacon/v2/g_variants?referenceName=1&start=1000&referenceBases=A&alternateBases=T
```

Federated fan-out (opt-in):

```http
GET /api/v1/beacon/federated/g_variants?referenceName=1&start=1000&referenceBases=A&alternateBases=T
```

Ranges and variant types (v0.5.8): `start` and `end` take one integer or a bracket of two (`start=7500000,7674000&end=7675000,7800000`), and `variantType` (e.g. `EFO:0030067` for a copy-number loss, or `DEL`) narrows the query:

```http
GET /api/v1/beacon/federated/g_variants?referenceName=17&start=7500000,7674000&end=7675000,7800000&variantType=EFO:0030067&requestedGranularity=count
```

Locally, a bracket scans from the first `start` to the last `end`, and `variantType` is matched against the stored variant type; the VCF index stores `SNV` (`SNP` and `SO:0001483` mean the same), so a node with only sequence variants answers 0 for a deletion query instead of counting its SNVs.

### What goes to the peers

Each peer gets a Beacon v2 request body: `POST <beacon_endpoint>/g_variants` (falling back to `g_variants/query` on 404/405), with `start` and `end` as arrays of one or two integers as `genomicVariations/requestParameters` defines them, `variantType` when set, unset parameters left out, and the filters in `query.filters`. Before v0.5.8 Ferrum sent single integers, which Beacons such as bycon refuse; Ferrum's own `POST /g_variants` now takes both forms. For one release, a peer that answers 400 or 422 to the array form is asked once more in the old form, unless the query has a bracket or a `variantType`, which the old form cannot carry.

### Behaviour

- Peers are queried **in parallel** when `fan_out_parallel = true`.
- Unreachable peers are **non-fatal**; local results are returned and `info.federation.warnings` lists failed peers.
- **`union`** (default): `exists = local OR any peer`; counts summed.
- **`intersection`**: all responders must agree.
- **`local_first`**: response reflects local data; peer payloads appear in `info.federation.peerResults`.
- Per-peer rate limit defaults to **10 requests/minute** (`peer_requests_per_minute`).

## Auth

Configure `service_token` per peer for Bearer authentication. Open-access public Beacons can omit the token.

### Trusting more than one broker (N2)

A node in another country has its own identity provider. Without this it would have to
send its researchers to the first node's broker, which is exactly the dependency a
federation is meant to avoid. A node therefore trusts further Passport issuers beside
`FERRUM_AUTH__ISSUER`, each with **its own** JWKS:

```toml
[auth]
issuer = "https://broker.de.example"
jwks_url = "https://broker.de.example/jwks.json"

[[auth.trusted_issuers]]
issuer = "https://broker.za.example"
jwks_url = "https://broker.za.example/jwks.json"
```

or, where configuration comes from the environment:

```bash
FERRUM_AUTH__TRUSTED_ISSUERS="https://broker.za.example=https://broker.za.example/jwks.json"
```

Pairs are separated by commas or whitespace, and split on the first `=` so a JWKS URL may
carry a query string.

What this does not change:

- **Keys are never shared.** Each issuer is verified against the JWKS it names. An entry
  without both halves, or with a JWKS that is not an `http(s)` URL, is dropped with a
  warning — a local file path will not do.
- **The audience check still applies**, to every issuer alike.
- **The primary issuer is not trusted twice**, and a repeated entry falls away.
- An issuer that is not on the list is refused as before.

Trusting an issuer means trusting whom it calls a researcher. Add one when the other node
is a partner whose account handling you know, not because a token from it arrived.

## Residency audit

Each successful peer fan-out appends a `peer_query_sent` entry to the [data residency audit log](DATA-RESIDENCY-AUDIT.md).

## The second node

A partner who only holds their own samples and answers queries about them does not need a
copy of the first node's stack. `deploy/lean-node/` is a compose profile for exactly that
case: one Ferrum process, SQLite, local files, Caddy for TLS, and `FERRUM_AUTH__TRUSTED_ISSUERS` filled
in with the brokers whose researchers may reach it. It does not mint visas — it accepts
them. See `deploy/lean-node/README.md` for what it is not.

### Who decides about the partner's data (N4)

A node can answer queries about its samples while someone else decides who may read them:
by default a federated node asks whoever holds the grants, usually the hub. For a partner
who holds the data *and* the responsibility, `deploy/lean-node/docker-compose.ads.yml`
adds that node's own Access Decision Service on SQLite, and points Ferrum at it. The
institute decides; the hub learns the outcome rather than making it.

This matters most where the data cannot leave and the decision should not either — an
institute whose ethics committee answers for its own cohort. It costs one container at
23 MB measured, which is why it is possible on a lean node at all, and the grants then
live on that node and nowhere else (`ads-data`, back it up).

The node and its ADS must trust the same broker; nothing at runtime notices when they do
not, so `deploy/lean-node/check-ads.sh` compares the two before a deploy. Signed visas
still need a visa-registry, which is the full stack.

For a node running the ADS without any Ferrum at all, ga4gh-infra ships the same profile
standalone: see its `docs/deployment-scenarios.md`.
