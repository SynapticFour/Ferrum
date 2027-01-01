# Architecture Overview

This document describes the technical architecture of Ferrum: the monorepo design, service composition, data flows, and deployment topologies.

---

## System diagram

```mermaid
graph TD
  subgraph Crates["Ferrum Crates"]
    GW[ferrum-gateway]
    CORE[ferrum-core]
    STOR[ferrum-storage]
    DRS[ferrum-drs]
    HTSGET[ferrum-htsget]
    TRS[ferrum-trs]
    WES[ferrum-wes]
    TES[ferrum-tes]
    BEACON[ferrum-beacon]
    PASS[ferrum-passports]
    C4[ferrum-crypt4gh]
    EMBED[ferrum-embed]
  end

  subgraph External["External"]
    PG[(PostgreSQL)]
    SQLITE[(SQLite file)]
    OBJ[S3-compatible store]
    LOCAL[Local FS]
    KC[Keycloak]
  end

  GW --> DRS
  GW --> HTSGET
  GW --> TRS
  GW --> WES
  GW --> TES
  GW --> BEACON
  GW --> PASS
  GW --> C4
  DRS --> CORE
  DRS --> STOR
  HTSGET --> CORE
  TRS --> CORE
  WES --> CORE
  TES --> CORE
  BEACON --> CORE
  PASS --> CORE
  C4 --> CORE
  GW --> CORE
  GW --> EMBED
  EMBED --> SQLITE
  EMBED --> LOCAL

  HTSGET --> DRS

  DRS --> PG
  BEACON --> PG
  BEACON --> SQLITE
  WES --> PG
  TES --> PG
  TRS --> PG
  BEACON --> PG
  PASS --> PG
  DRS --> C4
  STOR --> OBJ
  DRS --> STOR
  C4 --> OBJ
  PASS --> KC
```

**ferrum-core** is the foundation (ADR-043): config, database and dialect, auth with Passport and visa checks, errors, time, SSRF guards, health, OpenAPI helpers, IO helpers, shared vocabulary (organisms, genomic file kinds, provenance graph types) and the **hook traits** through which features plug into the standard crates. Features across standards are their own crates behind those hooks: `ferrum-audit`, `ferrum-power`, `ferrum-outbreak`, `ferrum-provenance` (lineage store), `ferrum-access` (workspaces, ADS, Solum consent, WES run access), `ferrum-sync`, `ferrum-edge-accounts`, `ferrum-ops`. `deploy/scripts/ci-pure-crates.sh` checks both rules in CI. **ferrum-embed** selects embedded **SQLite** + **LocalStorage** vs production **PostgreSQL** + **S3** based on `[africa]` config, `FERRUM_OFFLINE=1`, or absent `database.url`. See [AFRICA-DEPLOYMENT.md](AFRICA-DEPLOYMENT.md). **Object storage** (`LocalStorage`, `S3Storage` behind the default `s3` feature, optional OpenDAL) lives in **`ferrum-storage`**; DRS and the gateway depend on it for ingest and streaming. The gateway's `full` and `edge` features enable `s3`; a build without either is local-files only. Gateway start-up (config, storage, database, service wiring) lives in `ferrum_gateway::server`, so the binary and **`ferrum-mobile`** (C ABI for iOS and Android app shells, experimental, ADR-039) run the same start-up; see [FIELD-MOBILE.md](FIELD-MOBILE.md). See [STORAGE-BACKENDS.md](STORAGE-BACKENDS.md) and [PERFORMANCE.md](../PERFORMANCE.md).

### Backend selection (Edge mode)

| `EmbedMode` | When | Database | Object storage |
|---|---|---|---|
| `Full` | `database.url` is PostgreSQL | PostgreSQL | S3-compatible store |
| `Sqlite` | `FERRUM_OFFLINE=1`, `[africa] offline_first`, or default sqlite driver | SQLite file | Local path |
| `Auto` | Resolved from config (default) | — | — |

**Laptop binary:** Release artifacts and `./scripts/build-edge-native.sh` produce a **slim single binary** (`--features edge`, profile `release-edge`) with DRS/Beacon/htsget only. The full Docker/production gateway is built with `--features full` (default for `cargo build -p ferrum-gateway`). See [AFRICA-DEPLOYMENT.md](AFRICA-DEPLOYMENT.md).

---

## Provenance and lineage

When enabled (PostgreSQL + optional `ProvenanceStore`), Ferrum records edges between DRS objects and WES runs: **input** (object → run), **output** (run → object), **derived_from** (object → object). Edges are stored in `provenance_edges`; the recursive view `provenance_lineage` supports upstream/downstream traversal. DRS records `derived_from` on ingest; WES records inputs from `drs://` URIs in `workflow_params` and outputs when runs complete. For a signed record of each run, HELIOS reads all this over the API. See [PROVENANCE.md](PROVENANCE.md) for API, UI, and RO-Crate export.

---

## Monorepo design philosophy

Ferrum uses a single Cargo workspace so that:

- **Atomic refactoring** — Changes to shared types (e.g. in `ferrum-core`) and all consumers can be committed and tested together.
- **Shared types** — DRS, WES, TES, and others use the same `FerrumConfig`, `DatabasePool`, and error types without version drift.
- **Single CI** — One pipeline runs tests and clippy for the entire codebase.
- **Independent deployment** — The gateway binary is one artifact; individual services are enabled via config flags and composed at runtime.

---

## ferrum-core (shared foundation)

| Module | Responsibility | Key crates |
|--------|----------------|------------|
| `config.rs` | Layered config (defaults → file → env), `FerrumConfig` | serde, config |
| `db.rs` | SQLite/PostgreSQL pool, migrations | sqlx |
| `auth.rs` | JWT validation, JWKS, optional auth | jsonwebtoken, reqwest |
| `io/posix.rs` | Dedicated Rayon pool for blocking POSIX I/O (used by `ferrum-storage` local backend and Crypt4GH keystore) | rayon, tokio |
| `error.rs` | `FerrumError`, result type | thiserror |
| `types.rs` | Shared GA4GH types (checksums, access methods) | serde |
| `health.rs` | Health check endpoint | axum |

### ferrum-storage (object backends)

| Type | Responsibility |
|------|----------------|
| `ObjectStorage` trait | `put_bytes`, `get` (async read), `delete`, `exists`, `size` — used as `Arc<dyn ObjectStorage>` in DRS |
| `LocalStorage` | POSIX files under a base path; blocking I/O via `ferrum_core::io::posix` |
| `S3Storage` | S3-compatible API; multipart `put_bytes` from 5 MiB; **`put_file`** for path-based streaming uploads (8 MiB / 64 MiB parts) |
| `OpenDalStorage` (feature `opendal`) | Apache OpenDAL `Operator` wrapper for many backends |

---

## Service isolation model

Each service crate exposes a `router()` (or equivalent) that returns an `axum::Router`. The gateway composes them by nesting under standard GA4GH paths. Every standard, DRS included, is a cargo feature of `ferrum-gateway` (ADR-044), so one gateway can be built with a single standard (`profile-trs`, `profile-beacon`, `profile-htsget`, `profile-wes`, `profile-tes`) or a bundle (`profile-drs`, `profile-edge`, `profile-compute`, `full`); see [BUILDING-BLOCKS.md](BUILDING-BLOCKS.md).

**Per-service pattern:**

```rust
// Each service crate
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/objects/:id", get(get_object))
        .route("/objects", post(create_object))
}

// Gateway composes all (ingest API shares cloned AppState behind Arc)
let ingest_state = Arc::new(drs_state.clone());
let app = Router::new()
    .nest("/ga4gh/drs/v1", ferrum_drs::router(drs_state))
    .nest("/api/v1/ingest", ferrum_drs::ingest_api_v1_router(ingest_state))
    .nest("/ga4gh/htsget/v1", ferrum_htsget::router(htsget_state))
    .nest("/ga4gh/trs/v2", ferrum_trs::router(trs_state))
    .nest("/ga4gh/wes/v1", ferrum_wes::router(wes_state))
    .nest("/ga4gh/tes/v1", ferrum_tes::router(tes_state))
    .nest("/ga4gh/beacon/v2", ferrum_beacon::router(beacon_state))
    .nest("/passports/v1", ferrum_passports::router(passport_state))
    .nest("/api/v1/crypt4gh", ferrum_crypt4gh::router());
```

State (DB pool, storage, repo) is constructed in the gateway from config and passed into each service. Services that are disabled return 503 for their routes.

---

## Data flow diagrams

### a) Data ingest flow

```mermaid
sequenceDiagram
  participant Client
  participant DRS
  participant Crypt4GH as Crypt4GH Layer
  participant Storage

  Client->>DRS: POST /api/v1/ingest/* or /api/v1/drs/ingest/*
  DRS->>DRS: Validate, compute checksums
  DRS->>Crypt4GH: Encrypt (node key)
  Crypt4GH->>Storage: Write encrypted stream
  Storage-->>Crypt4GH: OK
  Crypt4GH-->>DRS: OK
  DRS->>DRS: Insert drs_objects, storage_references
  DRS-->>Client: 201 { id }
```

### b) Transparent Crypt4GH download flow

```mermaid
sequenceDiagram
  participant Client
  participant DRS
  participant Crypt4GH as Crypt4GH Layer
  participant Storage

  Client->>DRS: GET /objects/{id}/access (Auth + X-Crypt4GH-Public-Key)
  DRS->>DRS: Auth + resolve object
  DRS->>Crypt4GH: Open stream (object_id, client_pubkey)
  Crypt4GH->>Storage: get(object_id)
  Storage-->>Crypt4GH: Encrypted stream (node key)
  Crypt4GH->>Crypt4GH: Decrypt header (node key)
  Crypt4GH->>Crypt4GH: Re-encrypt header (client key)
  Crypt4GH-->>DRS: Stream (new header + same body)
  DRS-->>Client: 200 stream
```

### c) Workflow execution flow

```mermaid
sequenceDiagram
  participant Client
  participant WES
  participant DRS
  participant Engine as WES Engine
  participant SSE as Log stream

  Client->>WES: POST /runs (workflow + DRS inputs)
  WES->>DRS: Resolve drs:// URIs to access URLs
  WES->>Engine: Submit run (Nextflow/CWL/WDL/Snakemake)
  WES-->>Client: 200 { run_id }
  Client->>WES: GET /runs/{id}/logs/stream
  WES->>SSE: Attach to run logs
  Engine-->>SSE: stdout/stderr
  SSE-->>Client: SSE event stream
```

### d) Authorization flow

```mermaid
sequenceDiagram
  participant Client
  participant IdP as Identity Provider
  participant Broker as Passport Broker
  participant Ferrum as Ferrum (Passports + DRS)

  Client->>IdP: Login
  IdP-->>Client: Access token
  Client->>Broker: Request Passport (token)
  Broker->>Broker: Issue Visas (policies)
  Broker-->>Client: GA4GH Passport (JWT)
  Client->>Ferrum: GET /objects/{id} (Authorization: Bearer <passport>)
  Ferrum->>Ferrum: Validate Passport, check Visa
  Ferrum->>Ferrum: Resolve object, apply Crypt4GH re-wrap
  Ferrum-->>Client: 200 stream
```

### e) htsget ticket -> DRS stream flow

```mermaid
sequenceDiagram
  participant Client
  participant Htsget as htsget (/ga4gh/htsget/v1)
  participant DRS

  Client->>Htsget: GET /reads/:id or POST /reads/:id (JSON ticket)
  Htsget->>DRS: Resolve object id + access/stream classification
  Htsget-->>Client: 200 ticket (urls: GET /api/v1/drs/objects/{id}/stream)
  Client->>DRS: GET /api/v1/drs/objects/{id}/stream (+ optional auth)
  DRS-->>Client: 200 stream (plaintext or Crypt4GH-enabled path)
```

---

## Database schema overview

### DRS

```mermaid
erDiagram
  drs_objects ||--o{ drs_checksums : has
  drs_objects ||--o{ drs_access_methods : has
  drs_objects ||--o| storage_references : has
  drs_objects {
    text id PK
    text name
    bigint size
    timestamptz created_time
    timestamptz updated_time
  }
  storage_references {
    text object_id PK,FK
    text storage_backend
    text storage_key
    boolean is_encrypted
  }
  drs_access_methods {
    text object_id PK,FK
    text type
    jsonb access_url
  }
```

### WES

```mermaid
erDiagram
  wes_runs ||--o{ wes_run_log : has
  wes_runs ||--o{ wes_task_logs : has
  wes_runs {
    text id PK
    text state
    timestamptz created_at
    timestamptz updated_at
  }
  wes_run_log {
    bigint id PK
    text run_id FK
    text stream
    text msg
  }
  wes_task_logs {
    text run_id FK
    text task_id
    text stream
    text msg
  }
```

### Beacon

```mermaid
erDiagram
  beacon_datasets ||--o{ beacon_variants : has
  beacon_datasets {
    text id PK
    text name
  }
  beacon_variants {
    bigint id PK
    text dataset_id FK
    text reference_name
    bigint start
    text ref
    text alt
  }
```

---

## Async streaming architecture

**Plaintext DRS `GET …/stream`** (unencrypted objects): storage `AsyncRead` → bounded `mpsc` channel (backpressure for slow clients) → HTTP body; read timeout on storage I/O avoids hung tasks.

**Crypt4GH** download uses a **streaming chain**:

1. **`ObjectStorage::get()`** (`ferrum-storage`) — `AsyncRead` of the encrypted object (S3 or local).
2. **Crypt4GHDecryptHeader** — Reads and decrypts the header with the node’s secret key; exposes the same body stream.
3. **Crypt4GHReEncryptHeader** — Re-encrypts only the header for the client’s public key; body is passed through.
4. **Bounded channel** — Decrypted chunks go through a **bounded** Tokio `mpsc` into the HTTP body, with a **client send timeout** so slow/dead clients cannot grow unbounded buffers.
5. **axum::Body** — Stream is sent to the client over TLS.

**Peak memory** for Crypt4GH is bounded by channel capacity × chunk size plus header work (~64 KB order), not whole-file buffering for the body pipeline.

---

## Configuration system

Config is resolved in this order (later overrides earlier):

1. Built-in defaults  
2. `/etc/ferrum/config.toml`  
3. `./config.toml` or `~/.ferrum/config.toml`  
4. Path from `FERRUM_CONFIG` env var  
5. Environment variables `FERRUM_*` (nested keys use double underscore, e.g. `FERRUM_DATABASE__URL`)

Example `config.toml`:

```toml
bind = "0.0.0.0:8080"

[database]
url = "postgres://user:pass@host:5432/ferrum"
run_migrations = true
# Optional pool tuning (see INSTALLATION.md reference):
# max_connections, min_connections, acquire_timeout_secs, idle_timeout_secs, max_lifetime_secs

[storage]
backend = "s3"
s3_endpoint = "http://object-store:8333"
s3_bucket = "ferrum"

[auth]
require_auth = true
jwks_url = "https://auth.example.com/realms/ferrum/protocol/openid-connect/certs"

[services]
enable_drs = true
enable_wes = true
# ...
```

---

## Deployment topologies

The reference object store in the demo stack is SeaweedFS. Any other S3-compatible store, MinIO included, is one you bring yourself: see [TESTED-S3-BACKENDS.md](TESTED-S3-BACKENDS.md).

### a) Single-node (MacBook demo)

```mermaid
flowchart LR
  subgraph Mac["MacBook"]
    G[ferrum-gateway]
    PG[(PostgreSQL)]
    S3[SeaweedFS]
    K[Keycloak]
  end
  Browser --> G
  G --> PG
  G --> S3
  G --> K
```

### b) Single-node (design target)

This diagram is a design target for one server. It is not a record of a production deployment, and this repository does not record a clinical pilot.

```mermaid
flowchart LR
  subgraph Server["Single server"]
    N[nginx TLS]
    G[ferrum-gateway]
    PG[(PostgreSQL)]
    S3[S3-compatible store]
  end
  Internet --> N
  N --> G
  G --> PG
  G --> S3
```

### c) Distributed HPC cluster

```mermaid
flowchart TB
  subgraph Head["Head node"]
    N[nginx]
    G[ferrum-gateway]
  end
  subgraph Compute["Compute nodes"]
    C1[SLURM worker 1]
    C2[SLURM worker 2]
  end
  subgraph Data["Data layer"]
    PG[(PostgreSQL)]
    S3[S3-compatible store]
    NFS[NFS]
  end
  Users --> N
  N --> G
  G --> PG
  G --> S3
  G --> C1
  G --> C2
  C1 --> NFS
  C2 --> NFS
```

---

## ARM64 and edge hardware

Ferrum treats **ARM64** (Raspberry Pi 5 / Cortex-A76, Apple M-series) as a **first-class** build target alongside x86_64 servers.

| Topic | Implementation |
|-------|----------------|
| **Build flags** | Repo-root [`.cargo/config.toml`](../.cargo/config.toml) — per-target `target-cpu` + SIMD/crypto features; see [PERFORMANCE.md](../PERFORMANCE.md) |
| **Crypt4GH** | `ferrum-crypt4gh` → `crypt4gh` crate (ChaCha20-Poly1305). **NEON** via `+neon` on aarch64 |
| **Hardware AES** | ARMv8 `+aes` in RUSTFLAGS; Crypt4GH payloads are ChaCha-based, not AES-GCM |
| **DRS I/O** | `LocalStorage` opens `tokio::fs::File` (streaming); DRS `/stream` uses 64 KiB chunked reads |
| **Beacon index** | SQLite queries — **no mmap** index files in current design |
| **Binary size** | `ferrum-gateway` **<50 MB** target on ARM64 release (CI size check) |
| **CI** | `build-arm64` cross-compiles workspace; `benchmark-arm64` compiles Crypt4GH benches on `main` |
| **Field install** | [Ferrum-Lab-Kit `install-edge.sh`](https://github.com/SynapticFour/Ferrum-Lab-Kit/blob/main/install-edge.sh), `./scripts/build-edge-native.sh` |

Details: [PERFORMANCE.md](../PERFORMANCE.md) (repo root).

---

## Design principles

Ferrum prioritizes predictable behavior, explicit interfaces, and complete standard implementations with clear operational boundaries.

---

*[← Documentation index](README.md)*
