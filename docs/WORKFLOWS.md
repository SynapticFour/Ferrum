# Workflow execution guide

This guide covers submitting workflows (Nextflow, CWL, WDL, Snakemake) via the WES API and Ferrum UI, using DRS objects as inputs, **Slurm** HPC execution, and live log streaming. **LSF is not implemented.**

**Engine matrix (`workflow_type`, TES images):** [WES-WORKFLOW-ENGINES.md](WES-WORKFLOW-ENGINES.md).

---

## Nextflow

### Submit via WES API

```bash
curl -X POST "https://ferrum.example.com/ga4gh/wes/v1/runs" \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "workflow_params": {},
    "workflow_type": "NFL",
    "workflow_type_version": "DSL2",
    "workflow_url": "https://github.com/org/repo/main.nf",
    "workflow_engine_params": {
      "project": "my-slurm-project",
      "queue": "normal"
    }
  }'
```

`workflow_type` **`NFL`**, **`nextflow`**, or **`nxf`** all route to the Nextflow executor (see [WES-WORKFLOW-ENGINES.md](WES-WORKFLOW-ENGINES.md)).

### Submit via Ferrum UI

Use the **Workflows** tab: paste workflow URL (or upload), set params, optional `workflow_engine_params`, and submit. Run status and logs are shown in the UI.

### DRS inputs

Use `drs://` URIs in `workflow_params`. On submission Ferrum WES replaces each one with a
URL the engine fetches itself (ADR-047). **Ferrum** stages nothing and copies nothing, and a
submission does not wait for a transfer -- which is why this works the same for a local engine,
Slurm and TES.

The **engine** does fetch that URL, and writes the bytes into its own working directory for the
run. So a registered 200 GB input is read out of Ferrum once per run and lands a second time
under the engine's work directory: "the data stays where it is" describes registration and
Ferrum, not the run. Where Ferrum and the engine see the same disk, that copy is avoidable: see below.

### Reading an input where it already is (ADR-048)

Set `drs.workflow_input_local_roots` to the storage roots a workflow may read from directly. It is
a list and belongs in the configuration file; an environment variable cannot carry it.
Ferrum then **hard-links** a resolved input into the run's own `inputs/` directory and gives the
engine the absolute path of that link. Two inputs with the same name stay two files: the second
one is linked in `inputs/2/`. A hard link is made in constant time and costs no space,
at 4 MB or 200 GB alike, and the link carries the object's name rather than `stream`.

It applies only to an **unencrypted** object on **local** storage, inside one of those roots, on
the same device as the run directory, and only where this process runs the workflow itself -- a
TES backend never sees this filesystem. Everything else resolves to the URL above, which always
works; a link that cannot be made is not a failed run.

The engine is never given the storage path itself. A path into the storage tree would let a
workflow read every sibling in it, and a filesystem path carries none of the per-object
authorization DRS applies.

Unset -- the default -- no path is ever handed over. Ferrum cannot check that the engine's mount
is read-only or that the run directory is not shared with someone else's work, so the operator
states where that holds.

What the engine gets depends on how the object is stored:

| Stored | The engine receives | Why |
|---|---|---|
| Crypt4GH at rest (the default, ADR-041) | `<public base>/api/v1/drs/objects/<id>/stream/<file name>?input_token=…` | `/stream` decrypts server-side. A presigned bucket URL would be node-key ciphertext, which no workflow can read. |
| Plaintext on S3 or MinIO | a presigned bucket URL | Ferrum stays out of the data path. |
| Registered as an external URL (`register` with kind `url`) | that URL, unchanged | This node stores none of its bytes, so there is nothing to presign and nothing to stream. Registration keeps no headers for such an object, so nothing of ours is handed over. The URL is re-checked against the same SSRF policy registration used, because here the **engine** does the fetching: a submitter must not be able to point it at an internal address. |

The `input_token` is a capability for **that one object**, and it expires. It is minted only
after the submitter's own read access has been checked -- the same check DRS `/stream` and an
htsget ticket pass -- so a workflow input cannot read what its submitter cannot read. It is
not a Passport and cannot be used as one.

Two things follow. A URL carrying a capability reaches logs like any URL, so treat run logs
accordingly. And a `drs://` that cannot be resolved **refuses the run**, naming the URI and
the reason, rather than reaching the engine as a string it cannot open.

The base is `FERRUM_PUBLIC_BASE_URL`, falling back to `https://<drs hostname>` -- so a
node served over plain HTTP, or behind a proxy on another host or port, hands out a URL
that actually resolves. The last path segment is the object's own file name, because an
engine takes the file name from the URL and a step that keys on `.fastq.gz` or `.bam`
would otherwise see every input called `stream`. The name is sanitised to one path
segment; `/stream` without it still works.

A stream that ends early is visible as a failure rather than a short success: a
decryption error, a storage read error or a read timeout aborts the response body, so a
client sees a truncated message. Before 2026-12-28 these ended the body cleanly with
HTTP 200 and a caller kept a prefix believing it was the object.

**Setup.** Set `drs.workflow_input_secret` (env `FERRUM_DRS__WORKFLOW_INPUT_SECRET`, or
`file:///path` for a Docker or Kubernetes secret). Do **not** reuse `auth.jwt_secret`: a
token signed with the secret this node validates incoming Passports with would be accepted
as a Passport. Unset, a `drs://` input is refused and the refusal names this setting:

```json
{
  "workflow_params": {
    "input_bam": "drs://ferrum.example.com/ga4gh/drs/v1/objects/sample01"
  }
}
```

### Engine params (example)

| Param | Description |
|-------|-------------|
| `project` | SLURM account / project |
| `queue` | Partition name |
| `max_retries` | Number of retries |

### Example workflow

```groovy
// main.nf
nextflow.enable.dsl = 2
process run_bam {
  input: path bam
  output: path "out.txt"
  script: "samtools flagstat $bam > out.txt"
}
workflow {
  run_bam(Channel.fromPath(params.input_bam))
}
```

---

## CWL (Common Workflow Language)

### Submit via WES API

```bash
curl -X POST "https://ferrum.example.com/ga4gh/wes/v1/runs" \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "workflow_params": { "input_file": {"class": "File", "location": "drs://host/objects/abc"} },
    "workflow_type": "CWL",
    "workflow_type_version": "v1.2",
    "workflow_url": "https://example.com/workflow.cwl",
    "workflow_engine_params": {}
  }'
```

### DRS integration

Use `location: "drs://host/ga4gh/drs/v1/objects/{id}"` in workflow params. WES replaces it with a fetchable URL on submission (ADR-047); nothing is staged, so cwltool downloads it itself.

### Engine

Ferrum uses **cwltool** (or configured CWL runner). Set `workflow_engine_params` as needed for your runner.

---

## WDL (Cromwell or miniwdl)

Workflows that import other files by relative path work when `workflow_url` points at the original file, over `https://` or as `file:///`. Engine settings, Cromwell versions and an example: [WES-WORKFLOW-ENGINES.md](WES-WORKFLOW-ENGINES.md#wdl-imports-and-engine).

### Submit via WES API

```bash
curl -X POST "https://ferrum.example.com/ga4gh/wes/v1/runs" \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "workflow_params": {},
    "workflow_type": "WDL",
    "workflow_type_version": "1.1",
    "workflow_url": "https://example.com/pipeline.wdl",
    "workflow_engine_params": { "project": "myproject" }
  }'
```

### DRS inputs

`drs://` values in `workflow_params` are resolved before Cromwell or miniwdl starts, like
every other engine (ADR-047), so a WDL workflow reads stored objects directly. Until
2026-12-28 they reached the engine unchanged and neither could open them; that is fixed, and
`docs/WORKFLOWS.md` describes what the engine receives.

---

## Snakemake

### Submit via WES API

```bash
curl -X POST "https://ferrum.example.com/ga4gh/wes/v1/runs" \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "workflow_type": "SMK",
    "workflow_type_version": "8",
    "workflow_url": "https://example.com/Snakefile",
    "workflow_params": { "input": "drs://host/objects/abc" },
    "workflow_engine_params": { "cores": 4 }
  }'
```

### Engine params

| Param | Description |
|-------|-------------|
| `cores` | Max cores per run |
| `jobs` | Max parallel jobs |
| Slurm | Same as Nextflow (project, queue, etc.) when using the Slurm backend |

---

## HPC execution

Ferrum WES/TES submit jobs to **Slurm** via `workflow_engine_params` (`ferrum_backend=slurm`) and executor configuration. LSF is not implemented and returns a validation error.

- **Resource specification:** Use engine params such as `queue`, `project`, `memory`, `cpus`, `walltime` (names may vary by executor).
- **Monitoring:** Use WES `GET /runs/{id}` and `/runs/{id}/logs` or the Ferrum UI. For SLURM, jobs appear in `squeue`; Ferrum tracks run_id ↔ job id internally.

---

## If Ferrum restarts during a run

Applies to engines that WES starts itself on this computer. Ferrum notes the engine's process id and start time in `state.json` in the run directory.

| What happened | State after the next start |
|---|---|
| The engine is still working | `RUNNING`. Ferrum watches it again, and cancel works |
| The engine finished meanwhile | miniwdl: from `miniwdl/outputs.json` or `error.json`. Nextflow: from `.nextflow/history` |
| The engine is gone and left no word | `SYSTEM_ERROR`. The end is unknown; it does not mean that the workflow failed |

Cromwell, cwltool and Snakemake tell their end only through the exit code. If they finish while Ferrum is down, the run becomes `SYSTEM_ERROR` although results may be in the run directory.

Such a run carries `ferrum:restarted` in its outputs. What the engine printed after the restart is not in the logs. A normal stop of Ferrum (`SIGTERM`) ends the engines too, and so does stopping a container that holds both. Slurm and TES runs are not covered.

## Live log streaming

Stream run logs over SSE:

```bash
curl -N -H "Authorization: Bearer $TOKEN" \
  "https://ferrum.example.com/api/v1/wes/runs/$RUN_ID/logs/stream"
```

Events are emitted as the workflow produces stdout/stderr. The Ferrum UI uses this endpoint for the live log view.

---

## DRS integration summary

| Feature | Description |
|---------|-------------|
| **Inputs** | Use `drs://<ferrum-host>/ga4gh/drs/v1/objects/<id>` in workflow params or workflow definitions. |
| **Resolution** | WES resolves to access URL (or staged path); auth (Passport) is passed so DRS returns authorized URLs or streams. |
| **Outputs** | Configure auto-ingest of workflow outputs back into DRS (implementation-specific); otherwise register outputs manually via DRS ingest API. |

---

*[← Documentation index](README.md)*
