# WDL workflows with relative imports (2026-12-28)

Recorded report. One unchanged workflow from Theiagen's PHB collection was submitted to a Ferrum gateway through the WES API and ran to `COMPLETE` with miniwdl and with Cromwell 91.

## Not covered

- **Theiagen's container images were not used.** The test machine had no access to a container registry. Both tasks ran in a local stand-in image with bash and coreutils, tagged with the names the workflow asks for. The two tasks only need `cat`, `gzip` and `date`.
- **No analysis workflow was run.** This one joins sequencing lanes. TheiaProk, TheiaCoV and the others were only checked for their imports.
- **The default TES image (Cromwell 93) was not run,** and no TES server was involved. The TES launch script was run directly with Cromwell 91.
- Slurm was not run.

## Setup

- Ferrum: branch `feat/wes-wdl-imports`, gateway built with `--no-default-features --features profile-compute`, `FERRUM_WES_EXECUTOR=local`, Postgres 16, Linux x86_64
- PHB: v5.0.0, commit `b6414ab527884205c5260f92b0c34fd37f50345d`
- Workflow: `workflows/utilities/file_handling/wf_concatenate_illumina_lanes.wdl`, which imports two files through `../../../tasks/`
- Input: two gzip files holding the lines `L1` and `L2`
- miniwdl 1.16.0 and the Cromwell JARs from the Broad Institute's GitHub releases
- Over `http`, the PHB checkout was served by `python3 -m http.server`

## Runs through the WES API

| Engine | `workflow_url` | State | Merged file | Version reported by PHB |
|--------|----------------|-------|-------------|-------------------------|
| miniwdl 1.16.0 | `file:///` | `COMPLETE` | `L1 L2` | PHB v5.0.0 |
| miniwdl 1.16.0 | `http://` | `COMPLETE` | `L1 L2` | PHB v5.0.0 |
| Cromwell 91 | `file:///` | `COMPLETE` | `L1 L2` | PHB v5.0.0 |
| Cromwell 91 | `http://` | `COMPLETE` | `L1 L2` | PHB v5.0.0 |
| Cromwell 92 | `file:///` and `http://` | `EXECUTOR_ERROR` | none | none |
| Cromwell, no JAR configured | `file:///` | refused, names the setting | none | none |

## TES launch script, before and after

The script WES sends to TES, run directly with the same workflow and Cromwell 91. The JAR path was the only edit.

| Script | Exit code | Result |
|--------|-----------|--------|
| `main` | 1 | `Failed to import '../../../tasks/utilities/file_handling/task_cat_lanes.wdl'` |
| This branch | 0 | `Succeeded` |

## Imports of the whole collection

`miniwdl check` was run on all 84 `wf_*.wdl` files by URL. All 84 resolved their imports. 81 of them use relative imports. This check reads and type-checks the files. It does not run them.

## Cromwell 92

Cromwell 92 fails on its Local backend for every task that names a container image, also outside Ferrum:

```text
java.lang.IllegalArgumentException: No coercion defined from 'standin:local' of type
'cromwell.backend.validation.Containers' to 'String?'.
```

A one-task workflow with `runtime { docker: … }` succeeded with 87, 90 and 91 and failed with 92, with Cromwell's default settings and with Ferrum's TES settings.

## Repeat it

```bash
git clone --branch v5.0.0 https://github.com/theiagen/public_health_bioinformatics.git /opt/phb
printf 'L1\n' | gzip > /tmp/L1.fastq.gz
printf 'L2\n' | gzip > /tmp/L2.fastq.gz

# gateway on Postgres with the compute profile, plus
export FERRUM_WES_EXECUTOR=local FERRUM_WES_WDL_ENGINE=miniwdl

curl -X POST http://127.0.0.1:8080/ga4gh/wes/v1/runs \
  -H 'Content-Type: application/json' -d '{
  "workflow_type": "WDL",
  "workflow_type_version": "1.0",
  "workflow_url": "file:///opt/phb/workflows/utilities/file_handling/wf_concatenate_illumina_lanes.wdl",
  "workflow_params": {
    "concatenate_illumina_lanes.samplename": "s1",
    "concatenate_illumina_lanes.read1_lane1": "/tmp/L1.fastq.gz",
    "concatenate_illumina_lanes.read1_lane2": "/tmp/L2.fastq.gz"
  }
}'
```

With access to a registry this uses Theiagen's own images, which is the next run worth recording.
