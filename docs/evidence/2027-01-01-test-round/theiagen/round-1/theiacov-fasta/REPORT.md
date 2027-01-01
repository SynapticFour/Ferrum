# Theiagen TheiaCoV_FASTA, SARS-CoV-2 reference genome: PASS

- Date: 2026-12-31T143935Z
- Run through: Ferrum WES API, sha256 of the gateway 29020f83ac0f003e, commit b1ab0e9ac98d105becd4a15617e4eb5b07a9906d
- Workflow: https://github.com/theiagen/public_health_bioinformatics.git v5.0.0, commit b6414ab527884205c5260f92b0c34fd37f50345d, `workflows/theiacov/wf_theiacov_fasta.wdl`
- Engine: miniwdl v1.16.0
- Machine: Linux x86_64, 8 CPU, 31 GB

The same workflow with its input files from three places. Everything else is equal, the reference files always come from the local cache.

| Input from | State | Minutes | CPU seconds of Ferrum |
|---|---|---|---|
| original files | `COMPLETE` | 2.2 | 0.97 |
| DRS, plaintext | `COMPLETE` | 1.0 | 0.45 |
| DRS, Crypt4GH | `COMPLETE` | 0.9 | 0.36 |

Each ran once, so small differences in minutes are chance. What Crypt4GH costs is measured separately at the end.

## original files

| Output | Expected | Got | |
|---|---|---|---|
| `theiacov_fasta.assembly_length_unambiguous` | 29903 | 29903 | ok |
| `theiacov_fasta.pango_lineage` | B | B | ok |
| `theiacov_fasta.nextclade_clade` | 19A | 19A | ok |
| `theiacov_fasta.theiacov_fasta_version` | v5.0.0 | PHB v5.0.0 | ok |

## DRS, plaintext

| Output | Expected | Got | |
|---|---|---|---|
| `theiacov_fasta.assembly_length_unambiguous` | 29903 | 29903 | ok |
| `theiacov_fasta.pango_lineage` | B | B | ok |
| `theiacov_fasta.nextclade_clade` | 19A | 19A | ok |
| `theiacov_fasta.theiacov_fasta_version` | v5.0.0 | PHB v5.0.0 | ok |

## DRS, Crypt4GH

| Output | Expected | Got | |
|---|---|---|---|
| `theiacov_fasta.assembly_length_unambiguous` | 29903 | 29903 | ok |
| `theiacov_fasta.pango_lineage` | B | B | ok |
| `theiacov_fasta.nextclade_clade` | 19A | 19A | ok |
| `theiacov_fasta.theiacov_fasta_version` | v5.0.0 | PHB v5.0.0 | ok |

## Signed record with HELIOS

One record for each run, written by HELIOS 0.3.0 with `helios ferrum-watch`, which ran next to Ferrum the whole time and found the finished runs itself. The key was made for this check and its private half deleted afterwards. A signature shows that a record was not changed after signing, not that the analysis is right.

Public key, SHA-256 of `helios.pub`: `ad421a557adb7544e94614cc0c65da43eb72c7c4864fbeb0a362d857c9ef205e`

| Check | original files | DRS, plaintext | DRS, Crypt4GH |
|---|---|---|---|
| the record was written without a command for this run | ok | ok | ok |
| `helios verify` accepts the report | ok | ok | ok |
| it rejects the report after one character was changed | ok | ok | ok |
| it rejects the report for somebody who does not trust the key | ok | ok | ok |
| `helios verify --files`: all files still have the recorded hashes | ok | ok | ok |
| `helios verify --files` notices a changed result | ok | ok | ok |
| the lab's input files are in the record with the right hash | ok | ok | ok |
| the record names Ferrum, the engine and the workflow with versions | ok | ok | ok |
| every step's container is recorded with its digest | ok | ok | ok |
| Ferrum's own origin graph names every DRS input, and so does the record | not applicable | ok | ok |
| files in the record: inputs and references / results | 3 / 11 | 3 / 11 | 3 / 11 |
| containers in the record | 6 | 7 | 7 |

What the records say they do not know:

- checksum: miniwdl has no checksum for empty.bed and possibly for further files.

What HELIOS itself criticises about the runs:

- `RUN-RECORD-001` (warn): Not in the record: checksum.

7 of 11 result files are byte for byte the same in all runs.
Different, for example because they contain a date, a path or a random order:

- `MN908947.3.nextclade.json`
- `MN908947.3.vadr.tar.gz`
- `MN908947.3_vadr-fasta-files.zip`
- `outputs.json`

## Reading and storing a large file

4096 MiB of random bytes on this machine's disk. Reading: median of 5 rounds, in turn, file already in memory cache. CPU is the gateway's own. Storing: once.

| | Stored as | Seconds | MiB/s | CPU seconds | CPU s per GiB |
|---|---|---|---|---|---|
| Store | plaintext | 60.41 | 68 | 25.38 | 6.34 |
| Store | Crypt4GH | 85.07 | 48 | 71.56 | 17.89 |
| Read | plaintext | 7.53 | 544 | 11.28 | 2.82 |
| Read | Crypt4GH | 8.18 | 501 | 21.51 | 5.38 |

Reading Crypt4GH costs **2.56 CPU seconds more per GiB** than reading plaintext.

Container images named in the task logs:

- `us-docker.pkg.dev/general-theiagen/nextstrain/nextclade:3.21.0`
- `us-docker.pkg.dev/general-theiagen/python/python:3.8.18-slim`
- `us-docker.pkg.dev/general-theiagen/staphb/pangolin:4.4-pdata-1.39`
- `us-docker.pkg.dev/general-theiagen/staphb/vadr:1.7.2-slim`
- `us-docker.pkg.dev/general-theiagen/theiagen/alpine-plus-bash:3.20.0`
- `us-docker.pkg.dev/general-theiagen/theiagen/utility:1.1`
