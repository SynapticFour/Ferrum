# Theiagen TheiaProk_FASTA, Vibrio cholerae N16961: PASS

- Date: 2026-12-31T151349Z
- Run through: Ferrum WES API, sha256 of the gateway 29020f83ac0f003e, commit b1ab0e9ac98d105becd4a15617e4eb5b07a9906d
- Workflow: https://github.com/theiagen/public_health_bioinformatics.git v5.0.0, commit b6414ab527884205c5260f92b0c34fd37f50345d, `workflows/theiaprok/wf_theiaprok_fasta.wdl`
- Engine: miniwdl v1.16.0
- Machine: Linux x86_64, 8 CPU, 31 GB

The same workflow with its input files from three places. Everything else is equal, the reference files always come from the local cache.

| Input from | State | Minutes | CPU seconds of Ferrum |
|---|---|---|---|
| original files | `COMPLETE` | 18.7 | 6.01 |
| DRS, plaintext | `COMPLETE` | 17.7 | 5.83 |
| DRS, Crypt4GH | `COMPLETE` | 17.2 | 5.69 |

Each ran once, so small differences in minutes are chance. What Crypt4GH costs is measured separately at the end.

## original files

| Output | Expected | Got | |
|---|---|---|---|
| `theiaprok_fasta.gambit_predicted_taxon` | Vibrio cholerae | Vibrio cholerae | ok |
| `theiaprok_fasta.abricate_vibrio_serogroup` | O1 | O1 | ok |
| `theiaprok_fasta.abricate_vibrio_biotype` | tcpA_ElTor | tcpA_ElTor | ok |
| `theiaprok_fasta.abricate_vibrio_ctxA` | present | present | ok |
| `theiaprok_fasta.ts_mlst_predicted_st` | 69 | ST69 | ok |

## DRS, plaintext

| Output | Expected | Got | |
|---|---|---|---|
| `theiaprok_fasta.gambit_predicted_taxon` | Vibrio cholerae | Vibrio cholerae | ok |
| `theiaprok_fasta.abricate_vibrio_serogroup` | O1 | O1 | ok |
| `theiaprok_fasta.abricate_vibrio_biotype` | tcpA_ElTor | tcpA_ElTor | ok |
| `theiaprok_fasta.abricate_vibrio_ctxA` | present | present | ok |
| `theiaprok_fasta.ts_mlst_predicted_st` | 69 | ST69 | ok |

## DRS, Crypt4GH

| Output | Expected | Got | |
|---|---|---|---|
| `theiaprok_fasta.gambit_predicted_taxon` | Vibrio cholerae | Vibrio cholerae | ok |
| `theiaprok_fasta.abricate_vibrio_serogroup` | O1 | O1 | ok |
| `theiaprok_fasta.abricate_vibrio_biotype` | tcpA_ElTor | tcpA_ElTor | ok |
| `theiaprok_fasta.abricate_vibrio_ctxA` | present | present | ok |
| `theiaprok_fasta.ts_mlst_predicted_st` | 69 | ST69 | ok |

## Signed record with HELIOS

One record for each run, written by HELIOS 0.3.0 with `helios ferrum-watch`, which ran next to Ferrum the whole time and found the finished runs itself. The key was made for this check and its private half deleted afterwards. A signature shows that a record was not changed after signing, not that the analysis is right.

Public key, SHA-256 of `helios.pub`: `b6ebced77d27e29790ac17a628749b07ae7e6844fba2d345b644f6109468312c`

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
| files in the record: inputs and references / results | 2 / 15 | 2 / 15 | 2 / 15 |
| containers in the record | 9 | 10 | 10 |

What the records say they do not know:

- checksum: miniwdl has no checksum for empty.bed and possibly for further files.

What HELIOS itself criticises about the runs:

- `RUN-RECORD-001` (warn): Not in the record: checksum.

13 of 15 result files are byte for byte the same in all runs.
Different, for example because they contain a date, a path or a random order:

- `N16961_gambit.json`
- `outputs.json`

## Reading and storing a large file

4096 MiB of random bytes on this machine's disk. Reading: median of 5 rounds, in turn, file already in memory cache. CPU is the gateway's own. Storing: once.

| | Stored as | Seconds | MiB/s | CPU seconds | CPU s per GiB |
|---|---|---|---|---|---|
| Store | plaintext | 64.11 | 64 | 33.86 | 8.46 |
| Store | Crypt4GH | 85.64 | 48 | 78.09 | 19.52 |
| Read | plaintext | 8.65 | 474 | 12.73 | 3.18 |
| Read | Crypt4GH | 9.47 | 432 | 24.12 | 6.03 |

Reading Crypt4GH costs **2.85 CPU seconds more per GiB** than reading plaintext.

Container images named in the task logs:

- `us-docker.pkg.dev/general-theiagen/ezlabgva/busco:v5.7.1_cv1`
- `us-docker.pkg.dev/general-theiagen/staphb/abricate:1.0.1-vibrio-cholera`
- `us-docker.pkg.dev/general-theiagen/staphb/gambit:1.0.0`
- `us-docker.pkg.dev/general-theiagen/staphb/ncbi-amrfinderplus:4.2.7-2026-10-29.1`
- `us-docker.pkg.dev/general-theiagen/staphb/plasmidfinder:2.1.6`
- `us-docker.pkg.dev/general-theiagen/staphb/prokka:1.15.6`
- `us-docker.pkg.dev/general-theiagen/staphb/quast:5.3.0`
- `us-docker.pkg.dev/general-theiagen/theiagen/alpine-plus-bash:3.20.0`
- `us-docker.pkg.dev/general-theiagen/theiagen/mlst:2.23.0-2024-12-31`
