# Crypt4GH downloader — design note

Status: prepared, not scheduled. No crate and no binary ship with Ferrum v0.3.17. `tools/crypt4gh-download.sh` is the client that exists today.

This note answers two questions. Is a separate Rust downloader worth building? If it is built later, what must it speak so it is not a Ferrum-only tool?

## What already exists

Crypt4GH v1 splits a small header from the ciphertext body. Re-wrapping changes the header. The body is copied. The node private key stays on the server.

| Piece | Role |
| --- | --- |
| Ferrum `GET .../stream` without `X-Crypt4GH-Public-Key` | Plaintext over TLS. Analysis, WES, TES, whole-object htsget, UI. |
| Ferrum `GET .../stream` with `X-Crypt4GH-Public-Key` | Header rewrap. From image tag `v0.3.17`. |
| Ferrum `GET .../access/{id}` | JSON `AccessUrl`, not bytes. With the header on an encrypted object, `url` is Ferrum `/stream`, not a presigned bucket URL. |
| `tools/crypt4gh-download.sh` | Passport, one follow, write the body only when it starts with `crypt4gh`. Decrypt stays `crypt4gh decrypt`. |
| [crypt4gh](https://crates.io/crates/crypt4gh) and the vendored fork | Encrypt, decrypt, re-encrypt. A downloader must call this crate. It must not reimplement the format. |
| [pyega3](https://github.com/EGA-archive/ega-download-client) | EGA Data API. Files arrive unencrypted over HTTPS. It does not speak DRS. |
| [EGA Live Outbox](https://ega-archive.org/access/download/files/live-outbox/) | EGA rewraps to the key registered on the account. The user fetches `.c4gh` over SFTP and runs `crypt4gh decrypt`. |
| `crypt4gh reencrypt` | Operator tool. It needs the private key of a current recipient. A customer must never receive the node key. |

## Is a Rust downloader needed?

A second product is justified only if one static binary should do all of the following:

1. Call a GA4GH DRS 1.x `access` URL, follow one `https` URL, and repeat `X-Crypt4GH-Public-Key` plus the bearer.
2. Download a Crypt4GH v1 object from any HTTPS URL that already returns `crypt4gh` bytes (a rewrapped file, an EGA outbox object saved to disk, an htsget ticket URL).
3. Decrypt with the caller’s private key through the `crypt4gh` crate, or stop and leave the `.c4gh` file for htslib.

It is not justified as a replacement for pyega3. The EGA Data API is an EGA account API. It returns plaintext and uses EGA credentials. A Ferrum passport does not authenticate there. Cloning that client in Rust would track a private vendor API and would not exercise rewrap.

It is not justified as a second Crypt4GH library. Header rewrap of a file the caller already holds is `crypt4gh reencrypt`, and only for someone who already has a recipient private key.

The shell script covers Ferrum. A Rust binary is the portable form of that script plus “decrypt or keep the Crypt4GH file”, for machines without bash or Python. Build it when a customer asks for a single file they can drop on a workstation. Until then the script and `crypt4gh decrypt` are the supported path.

## Shape, if it is built

One binary, pure Rust, no C toolchain, TLS via rustls. Working name `c4gh-get`. Apache-2.0. It does not link Ferrum. It does not embed a node key, a passport, or a service URL.

```text
c4gh-get drs   --base URL --object ID --access ID --pubkey-b64 B64 --out FILE
c4gh-get https --url URL --pubkey-b64 B64 --out FILE
c4gh-get decrypt --sk CLIENT.sec --in FILE.c4gh --out FILE
```

`drs` and `https` write a file only when the first eight bytes are `crypt4gh`. Any other body is discarded. The process exits non-zero. That covers plaintext `/stream`, a presigned node-key object whose header was not rewrapped, and an error page.

`drs` flow:

1. `GET {base}/ga4gh/drs/v1/objects/{id}/access/{access_id}` with `Authorization: Bearer` from `FERRUM_PASSPORT` or `GA4GH_PASSPORT` and `X-Crypt4GH-Public-Key`.
2. Parse JSON `url` when the body is JSON. Follow that URL once. Send the same two headers again. A second JSON body is a failure, not another follow.
3. A URL that is not `http` or `https` is a failure.
4. Optional `--decrypt` runs the `decrypt` subcommand on the bytes just written. The private key path is `CRYPT4GH_SECRET_KEY`. An empty passphrase matches Crypt4GH’s usual key file. The key is not printed and not sent.

`https` is the same byte check for a URL the caller already has: an htsget ticket, a rewrapped object URL, or a file hosted as `.c4gh`. If the server is Ferrum and the object is encrypted, the caller still passes the public-key header. Servers that ignore the header and return node-key ciphertext fail the magic check instead of being saved under a plaintext name.

`decrypt` is a thin call to `crypt4gh::decrypt`. htslib remains a valid decryptor for the file `drs` wrote. The binary does not shell out.

Public-key bytes are standard base64 of the raw 32-byte X25519 key, or base64 of a Crypt4GH public-key file. The same rule as Ferrum and htsget. An OpenSSH key is rejected.

## What it will not do

- Register a key with EGA, speak the EGA Data API, or open an SFTP outbox.
- Re-encrypt with a node private key.
- Treat a JSON `AccessUrl` as file bytes.
- Follow more than one URL.
- Claim that a downloaded file is GA4GH-certified, clinically valid, or the plaintext checksum. The DRS checksum, when the server is Ferrum v0.3.17 or later, is the plaintext. The downloader can print the checksums the DRS object advertises. It does not invent one.
- Add signatures, RO-Crate, or PDF. Evidence stays in HELIOS.

## Interoperability checklist for a later implementation

The tests that would make the binary more than a Ferrum client:

- DRS access JSON with an `https` `url`, one follow, header repeated. Fixture, no network.
- Body `crypt4gh…` is kept. Body `{"url":` on the second response is rejected. Body that is not Crypt4GH is rejected and the output path is absent.
- Round-trip: encrypt to key A with the `crypt4gh` crate, re-encrypt the header to key B, `decrypt` with B yields the plaintext, decrypt with A fails.
- An htsget ticket URL is just `https`. No htsget ticket parser in the first cut. Region bytes are a server concern.
- A recorded EGA `.c4gh` file decrypts with `decrypt` when the test key is the recipient. No live EGA call.

Those tests use the crypt4gh crate and temporary files. They do not need Ferrum, EGA, or a passport.
