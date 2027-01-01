# Crypt4GH: Transparent Encryption

> Ferrum stores data encrypted at rest using the shared Crypt4GH library [SynapticFour/crypt4gh-rs](https://github.com/SynapticFour/crypt4gh-rs) (fork of EGA-archive/crypt4gh-rust, Apache-2.0; see its `NOTICE`), pinned in the workspace `[patch.crates-io]`. By default, downloads can be **re-wrapped** for the requester’s public key (Crypt4GH on the wire). Optionally, **`GET /api/v1/drs/objects/{id}/stream`** decrypts server-side and sends **plaintext** over TLS so clients without a Crypt4GH library still see the logical file (see below).

This document describes how Crypt4GH works, Ferrum’s header re-wrapping extension, the DRS **stream** endpoint, security invariants, key management, and client usage.

---

## How Crypt4GH works (standard)

The [Crypt4GH](https://github.com/elixir-oslo/crypt4gh) format defines:

- A **header** (encrypted with one or more recipient public keys) containing session keys and segment info.
- **Data segments** encrypted with ChaCha20-Poly1305 using keys derived from the header.

Key exchange uses **X25519**; encryption uses **ChaCha20-Poly1305**. Recipients decrypt the header with their private key to obtain the session key, then decrypt the segments.

```mermaid
flowchart LR
  subgraph File["Crypt4GH file"]
    H[Encrypted header]
    S1[Segment 1]
    S2[Segment 2]
    S3[...]
  end
  H --> S1 --> S2 --> S3
```

---

## Ferrum’s extension — header re-wrapping

**Problem:** Standard Crypt4GH requires knowing all recipients at ingest time. In a multi-tenant or Passport-based system, recipients are not known in advance.

**Solution:** At ingest, Ferrum encrypts objects with a **node master key** as the sole recipient. On download, after authorization, Ferrum **re-wraps only the header** for the requester’s public key. The body is never re-encrypted.

**Upload paths:** Multipart ingest (`POST /api/v1/drs/ingest/file` and **`POST /api/v1/ingest/upload`**) encrypts by default (`[ingest].default_encrypt_upload = true`, ADR-041); a client can send `encrypt=false` so the stored blob is Crypt4GH-encrypted to the node public key before `put_bytes`. Requires `crypt4gh_key_dir` and key files; see [INGEST-LAB-KIT.md](INGEST-LAB-KIT.md).

- **Ingest:** Client (or pipeline) sends plaintext or already-encrypted data; Ferrum encrypts with the node key and stores header + body.
- **Download:** Client sends auth (e.g. Passport) and `X-Crypt4GH-Public-Key`. Ferrum decrypts the header with the node key, re-encrypts the header for the client’s key, and streams **new header + same body** to the client.

```mermaid
sequenceDiagram
  participant Client
  participant DRS
  participant Crypt4GH as Crypt4GH Layer
  participant Storage

  Client->>DRS: GET /objects/{id}/access (Auth + X-Crypt4GH-Public-Key)
  DRS->>DRS: Authorize
  DRS->>Crypt4GH: open_stream(object_id, client_pubkey)
  Crypt4GH->>Storage: get(object_id)
  Storage-->>Crypt4GH: Encrypted stream (node key)
  Crypt4GH->>Crypt4GH: Decrypt header (node key)
  Crypt4GH->>Crypt4GH: Re-encrypt header (client key)
  Crypt4GH-->>DRS: Stream: new header + same body
  DRS-->>Client: 200 body
```

> **O(1) re-encryption** — The Crypt4GH header is typically &lt; 1 KB. Re-wrapping a 500 GB BAM file takes the same time as re-wrapping a 1 KB text file. The body stream passes through with zero-copy semantics.

---

## DRS stream — plaintext to the client (decrypt at rest)

For tools and pipelines that expect a normal byte stream (e.g. plain BAM/VCF over HTTPS), Ferrum exposes:

`GET /api/v1/drs/objects/{object_id}/stream`

- **Unencrypted objects:** bytes are streamed from configured storage (`local`, `s3`, `minio`).
- **Crypt4GH-encrypted objects** (`storage_references.is_encrypted = true`): without `X-Crypt4GH-Public-Key`, the gateway decrypts with the **node private key** from `encryption.crypt4gh_key_dir` (file `{crypt4gh_master_key_id}.sec`, default id `node`) and streams **decrypted** bytes. Analysis, WES, TES, whole-object htsget and the UI use this path. The response header is `X-Ferrum-DRS-Stream-Path: crypt4gh_decrypt`.
- **The same URL with `X-Crypt4GH-Public-Key`:** Ferrum re-wraps only the header for that X25519 key and streams a Crypt4GH file. The body ciphertext is copied. The node key cannot decrypt that download. The response header is `X-Ferrum-DRS-Stream-Path: crypt4gh_rewrap`. A key that is not base64 of 32 bytes, or a missing node key, fails closed and does not return plaintext. `?raw=true` still returns the stored bytes and does not re-wrap.

Configuration (TOML or `FERRUM_ENCRYPTION__*` env):

- `crypt4gh_key_dir` — directory of server key files. Each id is `{id}.sec` and `{id}.pub`.
- `crypt4gh_master_key_id` — basename used when an encrypted object has no key id of its own (default `node`).
- `crypt4gh_decrypt_stream` — when `false`, encrypted objects return a validation error on `/stream` (plaintext streaming disabled).

### One server key per file

A stored file has one Crypt4GH recipient: the server key named on that object (`storage_references.crypt4gh_key_id`). The payload key is the session key inside that file's header, so two files do not share a payload key. The directory can hold as many server keys as there are files. `/stream`, checksums, htsget and header rewrap load the private key recorded for that object. A missing key fails closed. The caller does not send the server key id.

An encrypted ingest writes the id it used. A registration of an already encrypted file sends `crypt4gh_key_id` with the object. An older row with no id still opens with `crypt4gh_master_key_id`.

New files can use a new id while older files keep theirs. Replacing a key for one file rewrites that file's header. The other files stay as they are.

**Security note:** Plaintext leaves the server over the **TLS** connection only; it is not written to disk as part of this handler. Operators who require Crypt4GH on the wire as well should use re-wrap flows or disable this path.

### DRS checksums are the logical file

`spawn_checksum_job` advertises SHA-256, SHA-512, and MD5 of the bytes `/stream` returns. For an encrypted object that is the plaintext after the node key decrypts it. A plain object is hashed as stored. The catalog `size` stays the stored byte count, header included. If the node key directory or the private key is missing, the checksum status is `failed` and the ciphertext hash is not published. The same `encryption.crypt4gh_key_dir` and `crypt4gh_master_key_id` already used by `/stream` are enough. Image tag `v0.3.16` hashes the stored bytes. Image tag `v0.3.17` publishes the plaintext checksum.

### Benchmarking Plain vs. Crypt4GH (external repos)

For **reproducible** comparisons over the **GA4GH DRS API** (micro-benchmarks, demo stacks), see **[PERFORMANCE-CRYPT4GH.md](PERFORMANCE-CRYPT4GH.md)** — paired objects (same payload), **`GET .../stream`** timing, response header **`X-Ferrum-DRS-Stream-Path`**, structured logs (`ferrum_drs::stream`), and seeded **`microbench-plain-v1`**.

---

## Security invariants

1. **Zero plaintext at rest** — Stored objects are encrypted under the node key when Crypt4GH ingest is used.
2. **In transit** — Re-wrap mode sends Crypt4GH for the client’s key. **Stream mode** sends decrypted bytes over **TLS** only (operator choice).
3. **Per-requester encryption** — Re-wrap downloads get a header encrypted for that requester’s public key.
4. **Authorization before decryption** — Access control (e.g. Passport/Visa, dataset grants) is enforced before streaming or re-wrap.
5. **Node key isolation** — The node private key is not returned to clients; it is used only server-side for decrypt/re-wrap.
6. **A fresh nonce for every data segment** — required by the Crypt4GH specification and checked by `crates/ferrum-crypt4gh/tests/segment_nonces.rs`.

### Objects encrypted before 2026-12-09: segment nonce reuse

Until the fix of 2026-12-09, the vendored `crypt4gh` `encrypt` (from the upstream crate) used **one** random nonce for every 64 KiB segment of a file. Every Crypt4GH object Ferrum encrypted at ingest (`encrypt=true`, `default_encrypt_upload`, `encrypt_bytes_for_pubkey`) and larger than one segment has repeated nonces under its session key.

- **Who can exploit it:** anyone who holds the ciphertext body but not a private key — a storage or backup operator, an S3 provider, a sync hub, someone who copies the files. Requesters who receive a re-wrapped header hold the session key anyway and gain nothing.
- **What they get:** the XOR of any two plaintext segments of the same object (with known file structure such as BAM, CRAM or FASTQ headers, much of the plaintext can follow), and the ability to forge segments that still pass the tag check.
- **Header re-wrapping does not repair it:** it changes the header, not the body.
- **Remedy:** decrypt each affected object with the node key and encrypt it again with this version (new session key, fresh nonce per segment). Objects up to 64 KiB, objects uploaded already encrypted by the client, and objects never encrypted by Ferrum are not affected. An affected object is recognisable without a key: the first 12 bytes of its first two body segments are equal.

---

## Encryption at rest is the default

Since ADR-041 (2026-12-09) multipart uploads are stored as Crypt4GH, encrypted to the node key, unless the client sends `encrypt=false` or the operator sets `[ingest].default_encrypt_upload = false` (the gateway then logs a warning at every start).

- **Where the node key lives.** `[encryption].crypt4gh_key_dir` / `FERRUM_ENCRYPTION__CRYPT4GH_KEY_DIR` when set. Otherwise, with local object storage, `<objects root>-keys`, a folder beside the objects (new installations since 0.5.24). Who copies or backs up only the objects folder does not have the key, so **back up the key folder separately**. It is still the same disk: who takes the disk has both. The key stays inside, in `<objects root>/.crypt4gh-keys`, when one already lies there, when the objects root is a mount of its own (a container volume or PVC: a folder beside it would be lost with the container), or when Ferrum may not create a folder beside it. The gateway then warns at every start. To move the key: stop Ferrum, move the folder to another disk, set the variable, start again. Existing objects stay readable. With S3-compatible storage there is no default; set the variable to a persistent path or, on Kubernetes, `config.encryption.keySecret` (see `deploy/helm/values.yaml`).
- **First start.** When the directory holds neither `{id}.sec` nor `{id}.pub` and no stored object is encrypted to that key, the gateway creates the pair (`.sec` 0600, directory 0700, written under a temporary name, synced, checked, then renamed) and prints a warning to back it up. `[encryption].generate_node_key = false` turns this off. `ferrum-node-keygen` creates a pair the same way for keys kept outside Ferrum (Kubernetes Secret, separate volume).
- **Fails closed.** The gateway does not start when the key is missing and objects are encrypted to it (a lost or unmounted key directory; a new key would not open them), when only one of the two files exists, or when no key directory is known. It never falls back to plaintext.
- **Back up the secret key.** Without `{id}.sec` the encrypted objects cannot be read; there is no recovery. Keep a copy apart from the data backups.
- **What it protects against.** Access to the stored bytes without the key: storage and backup operators, S3 providers, sync hubs, copied disks. It does **not** protect against someone who has the whole machine when the key sits on the same disk; for that the key needs a passphrase or a hardware key store (TPM, Android Keystore, iOS Keychain), which is not built yet.
- **What stays as it is.** Objects registered by URL (Ferrum stores no bytes), the batch path import of objects already in storage, and uploads the client encrypted itself.
- **DRS `size` and checksums** describe the plaintext that `/stream` returns, also for encrypted objects.
- **Sync to a hub.** `sync push` and `sync export` re-wrap the header of an encrypted object for the hub's public key and send the body unchanged; the hub checks it with its own key and the plaintext checksum and stores it as sent (docs/FIELD-SYNC-QUEUE.md). `GET /api/v1/ingest/crypt4gh-public-key` publishes a node's public key and fingerprint.
- **Ranges and htsget.** `Range` on `/stream` returns plaintext bytes of an encrypted object, decrypting only the touched segments. htsget region tickets for clients without a Crypt4GH key (samtools, IGV) are plaintext over TLS; clients that send `X-Crypt4GH-Public-Key` get Crypt4GH tickets for their key (docs/HTSGET.md). Both follow `encryption.crypt4gh_decrypt_stream`.
- **Cost.** Recorded in [PERFORMANCE-CRYPT4GH.md](PERFORMANCE-CRYPT4GH.md#recorded-edge-gateway-20-mb-plaintext-vs-crypt4gh-2026-12-09).

## Key management

| Store | Use case | Notes |
|-------|----------|--------|
| **LocalKeyStore** | Single-node, file-based | Keys in `/etc/ferrum/keys/` or config path |

### Demo stack (`make up` / `make up-tes`)

`ferrum-init` generates a node keypair (`node.sec` / `node.pub`) into the Docker volume **`crypt4gh-keys`**, mounted at `/data/ferrum/keys` on init and gateway. Gateway env:

- `FERRUM_ENCRYPTION__CRYPT4GH_KEY_DIR=/data/ferrum/keys`
- `FERRUM_ENCRYPTION__CRYPT4GH_MASTER_KEY_ID=node` (default)

`GET /admin/config` exposes `services.crypt4gh_ingest_ready` when both key files exist. Encrypted uploads (`encrypt=true` on ingest) and plaintext `/stream` decryption work while **MinIO** (`minio-data`) and **`crypt4gh-keys`** volumes persist.

**Recovery:** `docker compose down` keeps volumes; encrypted objects remain readable via `/stream`. **`docker compose down -v`** (or `make destroy`) deletes `crypt4gh-keys` and `minio-data` — re-run `make up` to regenerate keys; previously encrypted blobs in MinIO become unreadable without the old private key.

---

## Client usage

`GET /ga4gh/drs/v1/objects/{id}/access/{access_id}` returns JSON (`{"url":"..."}`), not the file. When the request carries `X-Crypt4GH-Public-Key` and the object is encrypted, that `url` is Ferrum’s `/stream` endpoint, not a presigned bucket URL. The client sends the same header again on that URL. A presigned bucket URL is node-key ciphertext. The header does not reach Ferrum there, so a rewrap request does not use one.

`key.pub.b64` is the standard base64 of the raw 32-byte X25519 public key. Base64 of a Crypt4GH public-key file is also accepted. The header value is not an OpenSSH key.

```bash
# Header value: base64 of the 32-byte X25519 public key.
export CRYPT4GH_PUBLIC_KEY_B64="$(python3 -c 'import base64,pathlib,sys; from crypt4gh.keys import get_public_key; sys.stdout.write(base64.b64encode(get_public_key(sys.argv[1])).decode())' ~/.crypt4gh/client.pub)"

tools/crypt4gh-download.sh \
  "https://ferrum.institution.edu" \
  "$OBJECT_ID" \
  "https" \
  -o data.c4gh

crypt4gh decrypt --sk ~/.crypt4gh/client.sec < data.c4gh > data.bam
```

`tools/crypt4gh-download.sh` sends the passport and the public key, follows one access URL, and writes the body only when it begins with `crypt4gh`. Decryption stays in the Crypt4GH tool you already have. The script does not implement Crypt4GH and never sees the node private key.

Image tag `v0.3.17` contains this `/stream` rewrap. Against `v0.3.16` the client still receives either plaintext from `/stream` or node-key ciphertext from a presigned URL.

---

## Download clients that already exist

These tools were checked against their own documentation. None of them calls a GA4GH DRS URL with `X-Crypt4GH-Public-Key`.

| Tool | What it does | Use with Ferrum |
| --- | --- | --- |
| [pyega3](https://github.com/EGA-archive/ega-download-client) | EGA Data API. Files arrive unencrypted over HTTPS. | No. It does not speak DRS. The outcome matches Ferrum `/stream` without a client key: plaintext on TLS. |
| [EGA Live Outbox](https://ega-archive.org/access/download/files/live-outbox/) | The user registers a Crypt4GH public key on the EGA account. EGA re-wraps the header. The user fetches `.c4gh` over SFTP and runs `crypt4gh decrypt`. | No. The rewrap happens inside EGA. The client cannot be pointed at a Ferrum DRS URL. |
| [`crypt4gh reencrypt`](https://github.com/EGA-archive/crypt4gh) | Re-encrypts a header, including `--header-only`. `--sk` is the private key of a current recipient. | Operator tool only. A customer download must not receive the node private key. |
| `crypt4gh decrypt`, [elixir-oslo/crypt4gh](https://github.com/elixir-oslo/crypt4gh), [crypt4gh-rust](https://crates.io/crates/crypt4gh) | Decrypt a Crypt4GH v1 file with the recipient private key. | Yes, after Ferrum has re-wrapped the download. |

The missing piece was the DRS call, not another Crypt4GH implementation. `tools/crypt4gh-download.sh` is that call. It is Apache-2.0, in this repository, and small enough to ship with Ferrum rather than as a separate product.

---

## Compatibility

Ferrum’s Crypt4GH layer is compliant with the **Crypt4GH v1** specification. After a rewrap, compatible decryptors include:

- [ga4gh/crypt4gh](https://github.com/elixir-oslo/crypt4gh) (reference implementation)
- [crypt4gh-rust](https://crates.io/crates/crypt4gh) (Rust)
- [crypt4gh](https://pypi.org/project/crypt4gh/) (Python, EGA-archive)

Key files loaded from a path (`load_recipient_keys`, node keys) may be Crypt4GH key files or OpenSSH ed25519 keys. An OpenSSH key is converted to X25519 as libsodium does (`crypto_sign_ed25519_pk_to_curve25519` / `_sk_to_curve25519`), so a file encrypted to an OpenSSH key opens in the Python tool and the reverse. `crates/ferrum-crypt4gh/tests/interop.rs` checks both directions with a test-only key. The HTTP header for a download rewrap still takes a raw X25519 key, never an OpenSSH key.

---

*[← Documentation index](README.md)*
