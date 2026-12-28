# Theiagen workflows against Ferrum v0.5.19, including Crypt4GH (2026-12-28)

Recorded report. Two unchanged Theiagen workflows were submitted to a Ferrum gateway through
the WES API and ran to completion with Theiagen's own container images, three times each:
from the original files, from DRS objects stored unencrypted, and from DRS objects stored
Crypt4GH-encrypted. Every run passed on the first attempt.

## What came out

Expected values were identical across all three runs: lineage B for SARS-CoV-2, and O1 El Tor
with ST69 for cholera.

| Minutes | Original files | DRS, unencrypted | DRS, Crypt4GH |
|---------|----------------|------------------|---------------|
| TheiaCoV | 1.8 | 0.9 | 0.8 |
| TheiaProk | 19.2 | 17.2 | 17.3 |

The first column is slower because that run also pulled the containers.

Crypt4GH cost, measured separately: about **2 CPU-seconds per GB** on read and **8-10 CPU-seconds
per GB** on write. On a 4 MB bacterial genome that is below the noise -- which is what the table
shows: the Crypt4GH column is not slower than the unencrypted one.

## Setup

- Ferrum built from tag `v0.5.19`
- Theiagen's published container images, not stand-ins
- Workflows started from assembled genomes
- Single cloud server, deleted afterwards; cost under USD 0.50

## What this does not cover

- Both runs in the table above started from assembled genomes. A separate TheiaProk run
  **from raw reads passed in 23 minutes** on the same release, so the path is no longer
  untested; it is simply not part of the three-way comparison above.
- **Nothing here supports an "offline" claim.** The server had internet throughout. Ferrum's
  own [DEPLOYMENT-SHAPES.md](../../DEPLOYMENT-SHAPES.md) already records offline operation as
  documented-not-verified, and this run does not change that.
- The gateway was built from source. The published `full-infra` image contains no workflow
  engine at all -- see [IMAGE-VARIANTS.md](../../IMAGE-VARIANTS.md) -- and the release's Linux
  binary is the small variant, which serves no WES.

## Fixes confirmed in this release

Four problems were reported against the branch at `2200facc`. Three are confirmed fixed by this
run: the URL handed to the workflow honours `FERRUM_PUBLIC_BASE_URL`, the object's filename
survives instead of becoming `stream`, and a corrupted object now fails the download instead of
arriving as a short file that looks complete.

The fourth was **not** fixed and is fixed separately: a decryption failure still wrote about
300 kB to the log, because the cap added in v0.5.19 sat inside `DecryptingReader` while
`/stream` logs the error it gets from `stream_decrypt` and reached the uncapped text that way.
The cause is upstream: `crypt4gh`'s `UnableToDecryptBlock` carries the block and printed it,
rendering 327,716 characters for one failed 64 KiB segment.
