# Theiagen TheiaCoV_Illumina_PE, raw reads of a B.1.1.7 sample: PASS

- Date: 2026-12-31T201020Z
- Run through: Ferrum WES API, sha256 of the gateway 1b4b3dc196f2448c, commit b1ab0e9ac98d105becd4a15617e4eb5b07a9906d
- Workflow: https://github.com/theiagen/public_health_bioinformatics.git v5.0.0, commit b6414ab527884205c5260f92b0c34fd37f50345d, `workflows/theiacov/wf_theiacov_illumina_pe.wdl`
- Engine: miniwdl v1.16.0, MINIWDL__FILE_IO__ALLOW_ANY_INPUT=true
- Machine: Linux x86_64, 8 CPU, 31 GB

The same workflow with its input files from three places. Everything else is equal, the reference files always come from the local cache.

| Input from | State | Minutes | CPU seconds of Ferrum |
|---|---|---|---|
| original files | `COMPLETE` | 6.5 | 2.26 |
| DRS, plaintext | `COMPLETE` | 3.8 | 1.39 |
| DRS, Crypt4GH | `COMPLETE` | 4.2 | 1.68 |

Each ran once, so small differences in minutes are chance. What Crypt4GH costs is measured separately at the end.

## original files

| Output | Expected | Got | |
|---|---|---|---|
| `theiacov_illumina_pe.pango_lineage` | B.1.1.7 | B.1.1.7 | ok |
| `theiacov_illumina_pe.nextclade_clade` | 20I | 20I (Alpha) | ok |
| `theiacov_illumina_pe.percent_reference_coverage` | at least 83 | 86.82 | ok |
| `theiacov_illumina_pe.read_screen_clean` | PASS | PASS | ok |

## DRS, plaintext

| Output | Expected | Got | |
|---|---|---|---|
| `theiacov_illumina_pe.pango_lineage` | B.1.1.7 | B.1.1.7 | ok |
| `theiacov_illumina_pe.nextclade_clade` | 20I | 20I (Alpha) | ok |
| `theiacov_illumina_pe.percent_reference_coverage` | at least 83 | 86.82 | ok |
| `theiacov_illumina_pe.read_screen_clean` | PASS | PASS | ok |

## DRS, Crypt4GH

| Output | Expected | Got | |
|---|---|---|---|
| `theiacov_illumina_pe.pango_lineage` | B.1.1.7 | B.1.1.7 | ok |
| `theiacov_illumina_pe.nextclade_clade` | 20I | 20I (Alpha) | ok |
| `theiacov_illumina_pe.percent_reference_coverage` | at least 83 | 86.82 | ok |
| `theiacov_illumina_pe.read_screen_clean` | PASS | PASS | ok |

## Signed record with HELIOS

One record for each run, written by HELIOS 0.3.0 with `helios ferrum-watch`, which ran next to Ferrum the whole time and found the finished runs itself. The key was made for this check and its private half deleted afterwards. A signature shows that a record was not changed after signing, not that the analysis is right.

Public key, SHA-256 of `helios.pub`: `78109c8f7d4af12263f26ae2d776b46de91b0b367914a3981cab35bb1f8fb527`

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
| files in the record: inputs and references / results | 7 / 39 | 7 / 39 | 7 / 39 |
| containers in the record | 15 | 16 | 16 |

What the records say they do not know:

- checksum: miniwdl has no checksum for k2_viral-refseq_human-GRCh38_20260220.tar.gz and possibly for further files.

What HELIOS itself criticises about the runs:

- `RUN-RECORD-001` (warn): Not in the record: checksum.

35 of 39 result files are byte for byte the same in all runs.
Different, for example because they contain a date, a path or a random order:

- `ERR5405022.ivar.consensus.nextclade.json`
- `ERR5405022.ivar.consensus.vadr.tar.gz`
- `ERR5405022.ivar.consensus_vadr-fasta-files.zip`
- `outputs.json`

## Reading and storing a large file

4096 MiB of random bytes on this machine's disk. Reading: median of 5 rounds, in turn, file already in memory cache. CPU is the gateway's own. Storing: once.

| | Stored as | Seconds | MiB/s | CPU seconds | CPU s per GiB |
|---|---|---|---|---|---|
| Store | plaintext | 60.94 | 67 | 17.93 | 4.48 |
| Store | Crypt4GH | 80.77 | 51 | 64.36 | 16.09 |
| Read | plaintext | 7.65 | 535 | 11.29 | 2.82 |
| Read | Crypt4GH | 8.33 | 492 | 22.04 | 5.51 |

Reading Crypt4GH costs **2.69 CPU seconds more per GiB** than reading plaintext.

Container images named in the task logs:

- `us-docker.pkg.dev/general-theiagen/bactopia/gather_samples:2.0.2`
- `us-docker.pkg.dev/general-theiagen/ncbi/sra-human-scrubber:2.2.1`
- `us-docker.pkg.dev/general-theiagen/nextstrain/nextclade:3.21.0`
- `us-docker.pkg.dev/general-theiagen/python/python:3.8.18-slim`
- `us-docker.pkg.dev/general-theiagen/staphb/ivar:1.3.1-titan`
- `us-docker.pkg.dev/general-theiagen/staphb/pangolin:4.4-pdata-1.39`
- `us-docker.pkg.dev/general-theiagen/staphb/samtools:1.23`
- `us-docker.pkg.dev/general-theiagen/staphb/trimmomatic:0.40`
- `us-docker.pkg.dev/general-theiagen/staphb/vadr:1.7.2-slim`
- `us-docker.pkg.dev/general-theiagen/theiagen/alpine-plus-bash:3.20.0`
- `us-docker.pkg.dev/general-theiagen/theiagen/bbtools:39.38_python`
- `us-docker.pkg.dev/general-theiagen/theiagen/fastq-scan:1.0.1-seqkit`
- `us-docker.pkg.dev/general-theiagen/theiagen/kraken2:2.17.1`
- `us-docker.pkg.dev/general-theiagen/theiagen/snpeff:5.4c`
- `us-docker.pkg.dev/general-theiagen/theiagen/utility:1.1`
