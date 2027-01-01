# Theiagen TheiaProk_Illumina_PE, raw reads of Salmonella Bareilly: PASS

- Date: 2026-12-31T161831Z
- Run through: Ferrum WES API, sha256 of the gateway 29020f83ac0f003e, commit b1ab0e9ac98d105becd4a15617e4eb5b07a9906d
- Workflow: https://github.com/theiagen/public_health_bioinformatics.git v5.0.0, commit b6414ab527884205c5260f92b0c34fd37f50345d, `workflows/theiaprok/wf_theiaprok_illumina_pe.wdl`
- Engine: miniwdl v1.16.0
- Machine: Linux x86_64, 8 CPU, 31 GB

The same workflow with its input files from three places. Everything else is equal, the reference files always come from the local cache.

| Input from | State | Minutes | CPU seconds of Ferrum |
|---|---|---|---|
| original files | `COMPLETE` | 22.0 | 8.27 |
| DRS, plaintext | `COMPLETE` | 22.1 | 9.20 |
| DRS, Crypt4GH | `COMPLETE` | 21.9 | 10.84 |

Each ran once, so small differences in minutes are chance. What Crypt4GH costs is measured separately at the end.

## original files

| Output | Expected | Got | |
|---|---|---|---|
| `theiaprok_illumina_pe.gambit_predicted_taxon` | Salmonella enterica | Salmonella enterica | ok |
| `theiaprok_illumina_pe.seqsero2s_predicted_serotype` | Bareilly | Bareilly | ok |
| `theiaprok_illumina_pe.sistr_predicted_serotype` | Bareilly | Bareilly | ok |
| `theiaprok_illumina_pe.read_screen_clean` | PASS | PASS | ok |

## DRS, plaintext

| Output | Expected | Got | |
|---|---|---|---|
| `theiaprok_illumina_pe.gambit_predicted_taxon` | Salmonella enterica | Salmonella enterica | ok |
| `theiaprok_illumina_pe.seqsero2s_predicted_serotype` | Bareilly | Bareilly | ok |
| `theiaprok_illumina_pe.sistr_predicted_serotype` | Bareilly | Bareilly | ok |
| `theiaprok_illumina_pe.read_screen_clean` | PASS | PASS | ok |

## DRS, Crypt4GH

| Output | Expected | Got | |
|---|---|---|---|
| `theiaprok_illumina_pe.gambit_predicted_taxon` | Salmonella enterica | Salmonella enterica | ok |
| `theiaprok_illumina_pe.seqsero2s_predicted_serotype` | Bareilly | Bareilly | ok |
| `theiaprok_illumina_pe.sistr_predicted_serotype` | Bareilly | Bareilly | ok |
| `theiaprok_illumina_pe.read_screen_clean` | PASS | PASS | ok |

## Signed record with HELIOS

One record for each run, written by HELIOS 0.3.0 with `helios ferrum-watch`, which ran next to Ferrum the whole time and found the finished runs itself. The key was made for this check and its private half deleted afterwards. A signature shows that a record was not changed after signing, not that the analysis is right.

Public key, SHA-256 of `helios.pub`: `ff58f9452fe8c58002be3d569fca695dcb1584f34f52179195bd950ddf264726`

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
| files in the record: inputs and references / results | 3 / 31 | 3 / 31 | 3 / 31 |
| containers in the record | 17 | 18 | 18 |

26 of 31 result files are byte for byte the same in all runs.
Different, for example because they contain a date, a path or a random order:

- `SRR498397_readMetrics.tsv`
- `SRR498397_readMetrics.tsv`
- `SRR498397_gambit.json`
- `SRR498397_ts_mlst.tsv`
- `outputs.json`

## Reading and storing a large file

4096 MiB of random bytes on this machine's disk. Reading: median of 5 rounds, in turn, file already in memory cache. CPU is the gateway's own. Storing: once.

| | Stored as | Seconds | MiB/s | CPU seconds | CPU s per GiB |
|---|---|---|---|---|---|
| Store | plaintext | 61.69 | 66 | 35.66 | 8.91 |
| Store | Crypt4GH | 84.61 | 48 | 62.95 | 15.74 |
| Read | plaintext | 6.20 | 660 | 9.65 | 2.41 |
| Read | Crypt4GH | 7.14 | 574 | 19.64 | 4.91 |

Reading Crypt4GH costs **2.50 CPU seconds more per GiB** than reading plaintext.

Container images named in the task logs:

- `us-docker.pkg.dev/general-theiagen/bactopia/gather_samples:2.0.2`
- `us-docker.pkg.dev/general-theiagen/ezlabgva/busco:v5.7.1_cv1`
- `us-docker.pkg.dev/general-theiagen/staphb/gambit:1.0.0`
- `us-docker.pkg.dev/general-theiagen/staphb/lyveset:1.1.4f`
- `us-docker.pkg.dev/general-theiagen/staphb/ncbi-amrfinderplus:4.2.7-2026-10-29.1`
- `us-docker.pkg.dev/general-theiagen/staphb/plasmidfinder:2.1.6`
- `us-docker.pkg.dev/general-theiagen/staphb/prokka:1.15.6`
- `us-docker.pkg.dev/general-theiagen/staphb/quast:5.3.0`
- `us-docker.pkg.dev/general-theiagen/staphb/seqsero2s:1.1.4`
- `us-docker.pkg.dev/general-theiagen/staphb/sistr:1.1.3`
- `us-docker.pkg.dev/general-theiagen/staphb/skesa:2.4.0`
- `us-docker.pkg.dev/general-theiagen/staphb/trimmomatic:0.40`
- `us-docker.pkg.dev/general-theiagen/theiagen/alpine-plus-bash:3.20.0`
- `us-docker.pkg.dev/general-theiagen/theiagen/bbtools:39.38_python`
- `us-docker.pkg.dev/general-theiagen/theiagen/fastq-scan:1.0.1-seqkit`
- `us-docker.pkg.dev/general-theiagen/theiagen/mlst:2.23.0-2024-12-31`
- `us-docker.pkg.dev/general-theiagen/theiagen/shovilter:0.2`
