# igv.js reads an encrypted BAM file from Ferrum, 2027-01-01

The question: can the genome viewer igv.js, in a page on another address, show a region of a BAM
file that lies encrypted in Ferrum, for a signed-in person only?

| | |
|---|---|
| Ferrum | development build after v0.5.23, with the three changes below. **v0.5.23 itself does not pass.** |
| Viewer | igv.js 3.9.0, and the older 2.11.2, in Chrome, page on `127.0.0.1:18090`, Ferrum on `127.0.0.1:18080` |
| Settings | `auth.require_auth` and `auth.require_passport_for_bytes` on, `security.allowed_origins` names the page |
| Data | 40,000 invented reads on a made-up sequence of 29,903 bases (`make_reads.py`). No person, no virus. |
| At rest | the stored file begins with `crypt4gh` |

| Case | Result |
|---|---|
| Signed in | The region is shown. At position 10,029 both versions count 229 reads, 114 C and 115 T. pysam counts the same in the original file. |
| Not signed in | 401, nothing is shown |
| Signed in, page on an address that is not named | the browser refuses |

![igv.js with the region](igv.png)

## What had to change in Ferrum

1. `security.allowed_origins` had no effect on the APIs, only on `/health`.
2. The browser asks first whether it may send `Authorization`, `Range` and `Cache-Control`. Ferrum did not answer that.
3. The ticket did not name the sign-in for the data addresses. igv.js sends only what the ticket names, as the htsget rules say, and got a 401.

## Not checked

CRAM and VCF in the viewer, files of a whole human genome, and other viewers. Nor cBioPortal itself: it
contains igv.js 2.11 for its copy-number segments, and no connection to Ferrum exists.

## Repeat it

`make_reads.py` writes the files, `start-ferrum.sh` starts a test server, `open.mjs` opens the page
in Chrome and prints the counts. `open.mjs` needs `playwright-core`, the page needs `igv.min.js`
from the npm package `igv` beside it.
