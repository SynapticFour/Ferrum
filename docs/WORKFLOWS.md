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
    "workflow_url": "https://github.com/nf-core/demo",
    "workflow_engine_parameters": {
      "profile": "docker",
      "revision": "1.0.2"
    }
  }'
```

`workflow_type` **`NFL`**, **`nextflow`**, or **`nxf`** all route to the Nextflow executor (see [WES-WORKFLOW-ENGINES.md](WES-WORKFLOW-ENGINES.md)).

### Submit via Ferrum UI

Use the **Workflows** tab: paste workflow URL (or upload), set params, optional `workflow_engine_parameters`, and submit. Run status and logs are shown in the UI.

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

### nf-core pipelines

They name their data in a table of samples. Attach it to the run and write `drs://` where the file
names go. Ferrum replaces each one, in `.csv`, `.tsv`, `.txt`, `.json`, `.yaml` and `.yml` files of
up to 16 MiB, under the same access check as in `workflow_params`. One sample that the submitter may
not read refuses the whole run. The objects appear in the run's origin graph.

```csv
sample,fastq_1,fastq_2
A,drs://ferrum.example.com/01HX1,drs://ferrum.example.com/01HX2
```

```bash
curl -X POST "https://ferrum.example.com/ga4gh/wes/v1/runs" -H "Authorization: Bearer $TOKEN" \
  -F workflow_type=Nextflow -F workflow_type_version=DSL2 \
  -F workflow_url=https://github.com/nf-core/viralrecon \
  -F 'workflow_engine_parameters={"profile":"docker","revision":"3.0.0"}' \
  -F 'workflow_params={"input":"samples.csv","outdir":"results","platform":"illumina"}' \
  -F workflow_attachment=@samples.csv
```

These pipelines take only addresses that end in `.fastq.gz`. So in tables, and in the parameters of
Nextflow runs, the link has the form `…/objects/<id>/stream/<input token>/<file name>`. Two things
have to be right for it: the object has a name with that ending, and `drs.workflow_input_secret` is
set. An unencrypted object in a bucket then goes through Ferrum instead of straight from the bucket,
because a presigned address ends in its signature.

A log or a report that removes only the part behind the question mark would show this token. HELIOS
does it right from 0.4.0 on, and finds the inputs of nf-core pipelines from 0.4.1 on.

Attachments reach engines that Ferrum starts itself, not tasks on a TES.

[nf-core/viralrecon runs this way on GitHub](../tools/nf-core-over-wes/README.md) and is compared with
Nextflow alone.

### Engine parameters

| Parameter | Effect |
|-------|-------------|
| `profile` | Nextflow's `-profile`. For runs that Ferrum or Slurm starts, not over TES |
| `revision` | Nextflow's `-r`: tag, branch or commit of the pipeline. With `allowed_workflow_sources` set, the list has to name it, as `<workflow_url>@<revision>`: GitHub serves commits of any fork under the address of the original |
| `ferrum_backend` | `slurm` sends the run to Slurm |

Anything else is ignored.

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
    "workflow_url": "https://example.com/workflow.cwl"
  }'
```

### DRS integration

Use `location: "drs://host/ga4gh/drs/v1/objects/{id}"` in workflow params. WES replaces it with a fetchable URL on submission (ADR-047); nothing is staged, so cwltool downloads it itself.

### Engine

Ferrum uses **cwltool**. It takes no engine parameters. The
[official conformance tests](../tools/cwl-over-wes/README.md) can be run through WES.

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
    "workflow_url": "https://example.com/pipeline.wdl"
  }'
```

### DRS inputs

`drs://` values in `workflow_params` are resolved before Cromwell or miniwdl starts, like
every other engine (ADR-047), so a WDL workflow reads stored objects directly. Until
2026-12-28 they reached the engine unchanged and neither could open them; that is fixed, and
`docs/WORKFLOWS.md` describes what the engine receives.

**Cromwell started by Ferrum gives every fetched file a number for a name** (seen with 91), whatever
the address looks like. A task that looks for `.fastq.gz` or `.bam` in the name then fails. miniwdl
keeps the names. So does Cromwell where the file is hard-linked instead of fetched, see
`drs.workflow_input_local_roots` above.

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
    "workflow_params": { "input": "drs://host/objects/abc" }
  }'
```

### Parameters

`workflow_params` becomes Snakemake's config (`--configfile`). Snakemake runs with one core and takes
no engine parameters.

---

## HPC execution

Ferrum WES/TES submit jobs to **Slurm** via `workflow_engine_parameters` (`ferrum_backend=slurm`) and executor configuration. LSF is not implemented and returns a validation error.

- **Resources:** The job runs with the cluster's defaults. Queue, project, memory and time cannot be set in the run request yet.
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
| **Inputs** | Use `drs://<ferrum-host>/ga4gh/drs/v1/objects/<id>` in `workflow_params` or in an attached table of samples, not inside a workflow. |
| **Resolution** | WES replaces each with a link for this one object, after checking that the submitter may read it. |
| **Outputs** | Configure auto-ingest of workflow outputs back into DRS (implementation-specific); otherwise register outputs manually via DRS ingest API. |

---

*[← Documentation index](README.md)*
