# Installation

This guide covers prerequisites, quick demo, building from source, single-node production, Ansible-based HPC deployment, Kubernetes/Helm, configuration reference, upgrading, uninstall, and troubleshooting.

Deployment scenarios and update delivery strategy:
`docs/deployment/README.md`

---

## Prerequisites

| Requirement | Minimum | Recommended | Notes |
|-------------|---------|-------------|--------|
| Rust | 1.100 (see `rust-toolchain.toml`) | 1.100.0 | For building from source |
| Docker | 20.10+ | 24+ | For demo stack |
| PostgreSQL | 14 | 16 | For production |
| MinIO or S3 | — | — | S3-compatible storage |
| Keycloak (optional) | 22 | 23 | OIDC / Passports |

---

## License & Usage

Ferrum is free under the Apache License, Version 2.0. See [LICENSE](../LICENSE) and [LICENSING-HISTORY.md](../LICENSING-HISTORY.md).
Published images: `ghcr.io/synapticfour/ferrum:edge`. Auth-on clone without reading `pilot.toml`: `make eval`.

Paid are services and commitments. For Ferrum that offer is Ferrum Professional. Prices are on the [consulting page](https://synapticfour.com/en/consulting/). There is no combo SKU. See [COMMERCIAL.md](COMMERCIAL.md) · [contact@synapticfour.com](mailto:contact@synapticfour.com).

---

## Quick demo (macOS / Linux)

### Full stack (Docker required)

```bash
# Install ferrum CLI
curl -sSf https://raw.githubusercontent.com/SynapticFour/Ferrum/main/install.sh | sh
export PATH="$HOME/.ferrum/bin:$PATH"

# Start Docker demo (lightweight stack from install.sh; full stack when run from repo clone)
ferrum demo start

# Verify services
ferrum demo status
```

When run **from a cloned repository**, `ferrum demo start` uses `deploy/docker-compose.yml`
(PostgreSQL, SeaweedFS as the object store, Keycloak, init seeding, UI). After `install.sh` only, it starts the
lighter pre-built image stack under `~/.ferrum/demo/`. For the canonical full demo:

```bash
git clone https://github.com/SynapticFour/Ferrum
cd Ferrum
make demo
ferrum demo status
```

The demo stack includes: **ferrum-gateway**, **PostgreSQL 16**, **SeaweedFS** (object store), **Keycloak** (realm + test users), **ferrum-ui**, and **nginx** (full stack). Pre-seeded DRS objects and test users (e.g. `alice`/`bob`) are created by the init container in the full stack. UI: `http://localhost:8082`, API: `http://localhost:8080`.

**Preflight (Docker demo):** `./scripts/deployment_preflight.sh --scenario demo` (8 GB RAM, 20 GB disk, ports 8080/8082 free).

### Edge mode (no Docker — one command)

For offline or resource-constrained machines. The field board is a Raspberry Pi 5, 8 GB, 64-bit, with the data directory on USB SSD or NVMe (ADR-026). The same Edge binary also runs on shared Linux x86_64 laptops and macOS. Those are lab paths, not a second field board:

```bash
curl -sSf https://raw.githubusercontent.com/SynapticFour/Ferrum/main/install.sh | sh
export PATH="$HOME/.ferrum/bin:$PATH"

ferrum demo start --edge
```

- **One process:** `ferrum-gateway` with SQLite (`~/.ferrum/ferrum.db`) and local objects (`~/.ferrum/objects/`).
- **No internet** required at runtime after install.
- **Services:** DRS, Beacon, htsget; WES/TES/TRS need Postgres and are unavailable in this mode.

Verify in a second window: `ferrum demo status` and `curl http://127.0.0.1:8080/health`. Stop with
Ctrl+C, or with `ferrum demo stop` in the second window. `status` in the answer is `degraded` when
less than a tenth of the disk is free or the clock could not be checked; the node works all the same.

**Preflight (Edge mode):** `./scripts/deployment_preflight.sh --scenario edge`

**Native optimized binary** (single executable, auto-detect OS/CPU):

```bash
./scripts/build-edge-native.sh --install
# or: make edge
```

Full guide, platform matrix, and RAM/disk expectations: [docs/AFRICA-DEPLOYMENT.md](AFRICA-DEPLOYMENT.md).

---

## Building from source

```bash
git clone https://github.com/SynapticFour/Ferrum
cd Ferrum
cargo build --release
# Binaries in target/release/ferrum-gateway
# Optional: Docker daemon as TES backend (Bollard) — not included in default build
# cargo build --release -p ferrum-gateway --features tes-docker
```

On **Apple M4 (aarch64)**:

```bash
cargo build --release --target aarch64-apple-darwin
```

### Container images (GHCR variants)

Published tags on `ghcr.io/synapticfour/ferrum` (see [IMAGE-VARIANTS.md](IMAGE-VARIANTS.md)):

| Tag | Binary |
|-----|--------|
| `:<git-sha>` / `:latest` | **full** stack |
| `:<git-sha>-edge` / `:edge` | DRS + Beacon + htsget + Crypt4GH (SQLite). Does not serve WES, TES, TRS, or Passports. |
| `:<git-sha>-edge-infra` / `:edge-infra` | edge + ga4gh-infra hooks |

```bash
./scripts/build-variant-image.sh --variant edge --platform linux/arm64 --tag ferrum:edge-local
```

---

## Single-node install (design target)

This procedure is a design target for one computer with an external database and object store. It is not a record of a production deployment, and this repository does not record a clinical pilot. The public status is early use.

### a) Install PostgreSQL 16 and run migrations

```bash
# Debian/Ubuntu
sudo apt install postgresql-16

sudo -u postgres createuser -P ferrum
sudo -u postgres createdb -O ferrum ferrum
```

Migrations run automatically on first gateway start if `run_migrations = true` in config.

### b) Install MinIO or configure S3

Use MinIO (`minio server /data`) or any S3-compatible endpoint. Create a bucket (e.g. `ferrum`) and note endpoint, access key, and secret.

### c) Download Ferrum binary

Download from [GitHub Releases](https://github.com/SynapticFour/Ferrum/releases) for your platform (e.g. `ferrum-gateway-x86_64-unknown-linux-musl.tar.gz`). Extract to `/usr/local/bin/ferrum-gateway`.

### d) Create `/etc/ferrum/config.toml`

```toml
bind = "0.0.0.0:8080"

[database]
url = "postgres://ferrum:YOUR_PASSWORD@localhost:5432/ferrum"
run_migrations = true

[storage]
backend = "s3"
s3_endpoint = "https://minio.example.com"
s3_region = "us-east-1"
s3_bucket = "ferrum"
s3_access_key_id = "YOUR_ACCESS_KEY"
s3_secret_access_key = "YOUR_SECRET_KEY"

[auth]
require_auth = true
jwks_url = "https://auth.example.com/realms/ferrum/protocol/openid-connect/certs"

[services]
enable_drs = true
enable_wes = true
enable_tes = true
enable_trs = true
enable_beacon = true
enable_passports = true
enable_crypt4gh = true
```

### e) Create systemd service

```ini
# /etc/systemd/system/ferrum-gateway.service
[Unit]
Description=Ferrum GA4GH Gateway
After=network.target postgresql.service

[Service]
Type=simple
User=ferrum
Group=ferrum
ExecStart=/usr/local/bin/ferrum-gateway
Environment="FERRUM_CONFIG=/etc/ferrum/config.toml"
WorkingDirectory=/var/lib/ferrum
Restart=always
RestartSec=5

[Install]
WantedBy=multi-user.target
```

### f) Start and enable service

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now ferrum-gateway
```

### g) Configure nginx reverse proxy

See `deploy/reverse-proxy/` for pilot examples with **Basic Auth** and TLS (`Caddyfile.pilot.example`, `nginx.pilot.conf.example`).

Minimal nginx (TLS only):

```nginx
upstream ferrum {
    server 127.0.0.1:8080;
}
server {
    listen 443 ssl http2;
    server_name ferrum.example.com;
    ssl_certificate     /etc/ssl/certs/ferrum.pem;
    ssl_certificate_key /etc/ssl/private/ferrum-key.pem;
    location / {
        proxy_pass http://ferrum;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        client_max_body_size 100M;
    }
}
```

### h) Verify

```bash
ferrum demo status
curl -s https://your-host/health
```

---

## Distributed HPC (Ansible)

```bash
cd deploy/ansible
cp inventory/hpc.yml.example inventory/hpc.yml
# Edit inventory with your nodes
ansible-playbook playbooks/install-ferrum.yml -i inventory/hpc.yml
```

**Inventory structure:**

- **head_node** — Runs gateway, optionally PostgreSQL.
- **compute_nodes** — Slurm workers; WES/TES submit jobs here. (LSF is not implemented.)
- **storage_nodes** — NFS or MinIO; Ferrum data and DRS objects.

Use **vault** for secrets. `vault_ferrum_db_password` is required: `install-postgres.yml` stops without it. SLURM integration is configured via WES/TES executor settings (e.g. `workflow_engine_params` and Ferrum config).

---

## Kubernetes / Helm

```bash
# Install chart from this repository checkout
helm install ferrum ./deploy/helm \
  --namespace ferrum \
  --create-namespace \
  --set config.database.url="postgres://user:pass@postgres.example.com:5432/ferrum" \
  --set config.storage.s3_endpoint=https://minio.example.com \
  --set config.storage.s3_bucket=ferrum \
  --values ./deploy/helm/values-production.yaml
```

**values-production.yaml** typically sets:

- `replicaCount`, `image.repository`, `image.tag`
- `existingSecret` for DB URL and S3 credentials
- `config.auth.jwks_url`, `config.auth.require_auth`
- `ingress.enabled`, `ingress.hosts`, `ingress.tls`
- `resources.limits` / `resources.requests`

---

## Reaching an edge node from the network

The edge profile listens on `127.0.0.1:8080` when neither a config file nor `FERRUM_BIND` sets `bind`. That address is reachable on the same machine. Another machine, or another container, does not reach a process bound only to loopback inside the container. Set `FERRUM_BIND` (for example `0.0.0.0:8080` inside a container) and control exposure with the published port or a firewall. The full profile is unchanged (`0.0.0.0:8080` when bind is unset). Ferrum-Lab-Kit sets `FERRUM_BIND` explicitly. The Demo Pi installer and village compose need the same explicit bind (see `_review/edge-bind-usage.md`).

## Configuration reference

| Section | Option | Type | Default | Description |
|---------|--------|------|---------|--------------|
| (root) | `bind` | string | `0.0.0.0:8080` (full); `127.0.0.1:8080` (edge) | Listen address. The edge profile is the gateway built without the `full` feature. A configuration file that exists and fails to parse stops the process; it is not replaced by this default. |
| `[database]` | `url` | string | — | PostgreSQL URL (overrides driver/params) |
| | `run_migrations` | bool | true | Run migrations on startup |
| | `max_connections` | u32 | see below | PostgreSQL pool max size; default ≈ `min(100, max(10, 2 × CPU cores))` |
| | `min_connections` | u32 | 2 | Minimum idle connections (PostgreSQL) |
| | `acquire_timeout_secs` | u64 | 10 | Max wait for a pool connection |
| | `idle_timeout_secs` | u64 | 600 | Recycle idle connections after this many seconds |
| | `max_lifetime_secs` | u64 | 1800 | Max lifetime of a pooled connection |
| `[storage]` | `backend` | string | `local` | `local` or `s3` |
| | `base_path` | string | — | For local backend |
| | `s3_endpoint` | string | — | S3/MinIO endpoint |
| | `s3_region` | string | — | AWS region |
| | `s3_bucket` | string | — | Bucket name |
| | `s3_access_key_id` | string | — | Access key |
| | `s3_secret_access_key` | string | — | Secret key |
| `[auth]` | `require_auth` | bool | **true** | Require JWT/Passport. Demo `local.toml` / compose set `false` (NON-PILOT). |
| | `jwks_url` | string | — | JWKS for token validation |
| | `jwks_file` | string | — | Offline JWKS JSON path |
| | `jwks_cache_ttl_secs` | u64 | 3600 | JWKS cache TTL (field nodes may set 7 days) |
| | `issuer` | string | — | Expected JWT issuer |
| | `audience` | string | — | Expected JWT `aud` (`FERRUM_AUTH__AUDIENCE`) |
| `[services]` | `enable_drs` | bool | true | Enable DRS |
| | `enable_wes` | bool | true | Enable WES |
| | `enable_tes` | bool | true | Enable TES |
| | `enable_trs` | bool | true | Enable TRS |
| | `enable_beacon` | bool | true | Enable Beacon |
| | `enable_passports` | bool | true | Enable Passports |
| | `enable_crypt4gh` | bool | true | Enable Crypt4GH layer |
| | `enable_htsget` | bool | true | Enable htsget tickets and streams |
| `[encryption]` | `enabled` | bool | false | High-level encryption flag |
| `[ingest]` | `default_encrypt_upload` | bool | **true** | Crypt4GH on multipart upload when the client omits `encrypt` (ADR-041, [CRYPT4GH.md](CRYPT4GH.md#encryption-at-rest-is-the-default)). `false` stores such uploads as plaintext and logs a warning at start |
| | `max_upload_bytes` | u64 (optional) | — | Max upload size; unset or `0` → 1 GiB |
| | `content_check` | `off` \| `warn` \| `quarantine` \| `reject` | `warn` | Is an upload what its name or MIME type says? `warn` stores it and records the finding, `quarantine` withholds its bytes until an admin releases it, `reject` refuses it with 422 ([INGEST-LAB-KIT.md](INGEST-LAB-KIT.md#content-check-at-ingest)) |
| | `require_sample_origin` | list of workspace ids, or `"*"` | `[]` | Uploads into these workspaces must carry `sample_origin` (a JSON object: `sample_id`, `collected_by`, `collected_at`, `location` or `source`); kept on the object and in its ingest node in the provenance graph |
| `[logging]` | `level` | string | `info` | Log level |
| `[outbreak]` | `enabled` | bool | false | Enable Outbreak Mode API and emergency Beacon/DRS policy ([OUTBREAK-MODE.md](OUTBREAK-MODE.md)) |
| | `policies` | array | — | Named policies: `trigger_pathogen`, `emergency_recipients`, `access_level`, … |

### Passports and roles

When `require_auth = true`, operators issue GA4GH Passports with **Visas** that grant Ferrum-specific scopes. Common visas:

| Visa | Grants |
|------|--------|
| `ferrum:admin` | Full administrative access (includes outbreak activation) |
| `ferrum:outbreak_activator` | Activate/deactivate outbreak policies; approve emergency DRS downloads for WHO/Africa CDC partners |
| `ferrum:collector` | ONT ingest and field metadata capture (Edge mode) |
| `ferrum:analyst` | Read-only analysis (Beacon, published datasets) |
| `ferrum:sync_operator` | Queue and push sync jobs when link returns |

Field Edge shared devices without ga4gh-infra UI: see [FIELD-AUTH-OFFLINE.md](FIELD-AUTH-OFFLINE.md) (`ferrum auth account add|login`).

### Field sync (Edge → hub)

When connectivity returns, queue and push local DRS objects to a central hub:

```bash
ferrum sync enqueue --all-local --target https://hub.example.org
ferrum sync push --target https://hub.example.org
ferrum sync export --output /media/usb/field-bundle.tar.gz
```

See [FIELD-SYNC-QUEUE.md](FIELD-SYNC-QUEUE.md) and [FIELD-SYNC-HUB.md](FIELD-SYNC-HUB.md).

Outbreak Mode is **off by default** (`[outbreak] enabled = false`). When enabled, only users with `ferrum:outbreak_activator` or `ferrum:admin` may call `/api/v1/outbreak/activate`, `/deactivate`, or `/approve-download/{drs_id}`. Emergency recipients listed in an active policy receive Beacon access without a dataset Visa; DRS byte access still requires an explicit download approval. See [OUTBREAK-MODE.md](OUTBREAK-MODE.md).


| Variable | Default | Description |
|----------|---------|-------------|
| `FERRUM_INGEST__DEFAULT_ENCRYPT_UPLOAD` | `true` | Same as `[ingest].default_encrypt_upload` |
| `FERRUM_ENCRYPTION__CRYPT4GH_KEY_DIR` | local storage: `<objects root>-keys`, or `<objects root>/.crypt4gh-keys` if that exists or the root is its own mount; S3: none (required) | Node key directory (`{id}.sec`, `{id}.pub`) |
| `FERRUM_SYNC__HUB_PUBLIC_KEY` / `FERRUM_SYNC__HUB_KEY_ID` | unset / `node` | Hub Crypt4GH key for re-wrapping on `sync push` / `sync export` ([FIELD-SYNC-QUEUE.md](FIELD-SYNC-QUEUE.md)) |
| `FERRUM_ENCRYPTION__GENERATE_NODE_KEY` | `true` | Create the node key on first start when none exists and no object is encrypted to it; never replaces a key |
| `FERRUM_INGEST__MAX_UPLOAD_BYTES` | — | Same as `[ingest].max_upload_bytes` |
| `FERRUM_INGEST__CONTENT_CHECK` | `warn` | Same as `[ingest].content_check` |
| `FERRUM_INGEST__REQUIRE_SAMPLE_ORIGIN` | — | Same as `[ingest].require_sample_origin`, comma-separated |
| `FERRUM_POSIX_IO_THREADS` | `32` | Size of the dedicated Rayon pool for blocking POSIX filesystem work (`ferrum-storage` local backend: put/delete/exists/size) and Crypt4GH on-disk key reads. Increase on HPC nodes with many concurrent local-object or decrypt workloads. |
| `FERRUM_DRAIN_TIMEOUT_SECS` | `300` | Gateway graceful shutdown: max seconds to wait for in-flight DRS stream responses after SIGTERM/Ctrl+C before the process exits. |

### Performance / TB-scale (optional builds)

- **[PERFORMANCE.md](../PERFORMANCE.md)** — `libdeflate` (BGZF), OpenDAL, BAM lazy ingest feature, benchmarks.
- **[STORAGE-BACKENDS.md](STORAGE-BACKENDS.md)** — `ferrum-storage` backends, `put_file` vs `put_bytes`, OpenDAL caveats.

---

## Upgrading

1. Download the new binary from [Releases](https://github.com/SynapticFour/Ferrum/releases).
2. Replace `/usr/local/bin/ferrum-gateway` (or your install path).
3. Nothing to do for the database: it is migrated at the start (`run_migrations = true`). Back it up first.
4. Restart the service: `sudo systemctl restart ferrum-gateway`.

Migrations are backward compatible within a major version. For major upgrades, check the release notes.

### Recommended update policy by path

- **Single-node:** pin binary/image versions, run preflight, deploy, smoke-test, keep rollback binary/tag.
- **HPC/Ansible:** version playbook variables, deploy to staging nodes first, then production wave rollout.
- **Kubernetes:** pin image/chart versions and deploy via `helm upgrade`; rollback via `helm rollback`.
- **Air-gapped:** use signed offline bundles and staged import; rollback by re-importing previous bundle.

Operational templates:
- `docs/deployment/UPDATE-SOP.md`
- `docs/deployment/RELEASE-CHECKLIST.md`

---

## Uninstall

**Installed with `install.sh`:** everything is in `~/.ferrum`, and nothing was changed outside it.

```bash
ferrum demo stop
rm -r ~/.ferrum/bin ~/.ferrum/demo      # the program; your files stay
```

`~/.ferrum/objects`, `~/.ferrum/ferrum.db` and the key folder `~/.ferrum/objects-keys` are your data.
Without the key the files cannot be read again. Delete them only if you no longer need them. Remove
the `export PATH` line from your shell profile if you added it.

Installed as a service:

**Remove service and binary (keep data):**

```bash
sudo systemctl stop ferrum-gateway
sudo systemctl disable ferrum-gateway
sudo rm /etc/systemd/system/ferrum-gateway.service
sudo rm /usr/local/bin/ferrum-gateway
sudo systemctl daemon-reload
```

**Full removal (including data):**

- Drop database: `DROP DATABASE ferrum;`
- Remove MinIO bucket or local data directory.
- Remove `/etc/ferrum/` and `/var/lib/ferrum/` if desired.

---

## Troubleshooting

| Symptom | Likely cause | Fix |
|---------|--------------|-----|
| Can't connect to DB | Wrong URL, pg_hba.conf | Check `database.url`, allow host in `pg_hba.conf` |
| Crypt4GH decryption fails | Node key mismatch or wrong object | Ensure node keypair matches ingest key; verify object_id |
| WES workflows stuck in QUEUED | Executor config, SLURM connection | Check WES executor config, SLURM `squeue`, logs |
| 403 on DRS access | Passport expired or missing Visa | Refresh Passport; ensure Visa covers dataset/resource |
| 503 on service routes | Service disabled or state not built | Set `enable_*` in config and ensure gateway builds state |
| Health returns 503 | DB or storage unreachable | Check connectivity to PostgreSQL and S3/MinIO |

---

*[← Documentation index](README.md)*
