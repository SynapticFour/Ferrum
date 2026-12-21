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

## Residency audit

Each successful peer fan-out appends a `peer_query_sent` entry to the [data residency audit log](DATA-RESIDENCY-AUDIT.md).
