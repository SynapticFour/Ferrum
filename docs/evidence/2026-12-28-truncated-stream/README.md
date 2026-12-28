# A corrupted object must not look complete (2026-12-28)

How to check, on your own machine, that a Ferrum `/stream` download fails when the
stored bytes are damaged, instead of handing over a prefix that looks like the
whole object. Fixed in v0.5.19; present in every earlier version that serves
Crypt4GH objects.

## What was wrong

`/stream` sends its HTTP status before the body, and the bytes are produced by a
separate task. Every item of that stream was mapped to `Ok`, so a decryption
failure, a storage read error or a read timeout merely dropped the sender: hyper
wrote the terminating chunk and the response ended cleanly with `200`. The caller
kept however many bytes had arrived and had no way to tell they were not the
object. A workflow would have analysed a truncated genome and reported a result.

Found by flipping one bit in a stored Crypt4GH object: the downloader received
131,072 of 324,003 bytes and reported success.

The fix sends the failure down the same channel as the bytes, as an `Err`, so
hyper abandons the body and the client sees a truncated message.

## Proof A: from a source checkout, no infrastructure

```
git checkout v0.5.19
cargo test -p ferrum-drs --test a_truncated_stream_is_not_a_success
```

Two tests. The first encrypts a 320 kB payload, flips one bit at the midpoint of
the ciphertext, and requires the client to end with an error. The second requires
an intact object to still arrive whole and byte-correct.

Both halves are needed. Either alone proves nothing: a door that refuses everyone
satisfies the first, and the behaviour being fixed here satisfied the second.

**Counter-proof.** Undo the fix and the first test must go red. In
`crates/ferrum-drs/src/handlers.rs`, change the failure path of the plaintext
producer back to a bare `break` instead of sending `Err(truncated(...))`. The test
then reports a body that ended cleanly after a prefix -- the number it prints is
the same kind of number as the 131,072 above.

Run on the release commit by CI (20 jobs, all green). Takes a few minutes and
needs no Docker, no database and no network.

## Proof B: end to end, on a Ferrum you run

This is the one a customer tends to believe, because it uses the published image
rather than the source. The shape of it:

1. Start a Ferrum that stores objects encrypted (the default) with local storage.
2. Put a file in and download it once. Keep the bytes and their checksum.
3. On the host, flip one bit somewhere in the middle of the stored object file
   under the storage path -- not in the header.
4. Download again with `curl -f -o out.bin`.

Before v0.5.19: `curl` exits `0`, writes a short file, and nothing in the
response says so. From v0.5.19: `curl` exits non-zero with a transfer error, and
the partial file is visibly short.

Compare the two by pointing the same steps at two image digests. For v0.5.19 the
DRS image is
`ghcr.io/synapticfour/ferrum:v0.5.19-drs@sha256:0cb79a1d315d51d1293914cae2ade8c18f7493108fc8503fa733d92f7ab1d70d`
(image run 52281005818). The images are public, so this needs no credentials.

### Not covered

- **This sequence was not executed in this form.** It is written from the code and
  from the failure that was reproduced in Proof A, not from a recorded run. The
  machine this was written on has no container runtime.
- **The ingest step depends on how your instance is set up**, so step 2 is
  described rather than given as a command. The maintained setups for trying this
  are in Ferrum-Lab-Kit.
- **Only the Crypt4GH path was exercised.** A storage read error and a read
  timeout take the same corrected path in the code, but neither was provoked.
- **The demo host cannot show the failing half**, because damaging stored data
  needs access to the host. Against the public demo only the intact half is
  visible: a ranged request returns correct bytes.
