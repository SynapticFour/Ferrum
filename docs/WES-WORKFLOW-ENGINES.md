# WES workflow engines (WDL, Nextflow, CWL, Snakemake)


## What a node advertises

`GET /ga4gh/wes/v1/service-info` lists in `workflow_type_versions` only the types this node can
actually run. An engine that is not installed is left out, and the reason is in the tag
`ferrum_workflow_types_unavailable` so an operator can see why a type they expected is missing.
A submission of such a type is refused with that same sentence rather than failing inside the
engine.

Pick engines per deployment, in any combination: each is simply present or not.

| Workflow type | Needs on the host | Notes |
|---|---|---|
| `Nextflow` | `nextflow` on `PATH` | needs a JRE |
| `CWL` | `cwltool` on `PATH` | |
| `Snakemake` | `snakemake` on `PATH` | |
| `WDL` | `FERRUM_WES_CROMWELL_JAR` and `java`, or `miniwdl` on `PATH` | chosen with `FERRUM_WES_WDL_ENGINE` |

With a **TES backend** configured, the engine runs there and nothing has to be installed here:
the TES executor's own types are advertised instead. That is why a node with no engine at all
can still offer workflows -- it sends them on. A type whose engine image is not on
`FERRUM_TES_ALLOWED_IMAGES` is left out as well. That list is read by the TES in this gateway; a
TES elsewhere has its own rules, which Ferrum cannot ask for.

No published Ferrum image carries a workflow engine (see
[IMAGE-VARIANTS.md](IMAGE-VARIANTS.md)); they are installed in the deployment.

Ferrum **WES** routes runs to an executor from **`workflow_type`** (and optional **`workflow_engine_params`**) on the run request. This matches common **GA4GH WES** expectations: clients submit **`workflow_type` + `workflow_url`** (and attachments).

---

## Supported `workflow_type` values (Ferrum)

| `workflow_type` (case-insensitive) | Direct executor (no TES) | When **`FERRUM_WES_TES_URL`** / TES is configured |
|-----------------------------------|---------------------------|---------------------------------------------------|
| **`wdl`** | Cromwell or miniwdl, see [WDL](#wdl-imports-and-engine) | TES: **`broadinstitute/cromwell:91`** + bash launcher. Optional **`FERRUM_WES_TES_WDL_BASH_LAUNCH`** adds `inputs.json` + workdir binds (see [TES-DOCKER-BACKEND.md](TES-DOCKER-BACKEND.md)). |
| **`nextflow`** or **`nxf`** | `NextflowExecutor` | TES: **`nextflow/nextflow:24.10.3`** (bash: curl + `nextflow run`). Optional **`FERRUM_WES_TES_NEXTFLOW_FILE_LAUNCH`** adds `params.json` + workdir binds. |
| **`cwl`** | `cwltool` | TES: **`quay.io/commonwl/cwltool:3.2.20260413085819`** (bash launcher; TRS URLs via `FERRUM_WES_GATEWAY_INTERNAL_URL`) |
| **`snakemake`** | `snakemake` | TES: **`snakemake/snakemake:v7.32.4`** |

**Without TES:** `FERRUM_WES_EXECUTOR=local` makes WES run the engine itself, in its own environment, even when TES is reachable (the `compute` image sets it; Nextflow is on its PATH). A `file:` `workflow_url` is passed to the engine as a path. `workflow_attachment` files are written into the run directory, which is the engine's launch directory (Nextflow: `${launchDir}`); with TES they are not passed on. Nextflow gets `workflow_params` through `-params-file` (before v0.5.3 the local executor passed `--params-file`, which Nextflow reads as a pipeline parameter, so the params were ignored).

**A workflow that runs this way is a program with Ferrum's own rights.** It can read what the gateway can read: every stored file, the node's secret key and the database password, whatever the access rules say. So let only people you trust with all of that submit runs, or list the workflows you allow in `allowed_workflow_sources`, or send runs to a TES, where each task has a container of its own. With sign-in on and no such list, the gateway logs a warning at start.

The list is an offer, not a duty. The [WES specification](https://ga4gh.github.io/workflow-execution-service-schemas/docs/) asks a server to check that a caller may submit runs and leaves the rules to whoever runs it. It names no allowlist and says nothing about workflows from strangers.

**Attached `nextflow.config`:** Nextflow runs this file as code when it starts. If `allowed_workflow_sources` is set, a run request that attaches one is refused with 400. Put site settings into the allowed workflow itself or into `$NXF_HOME/config`. Without an allowlist the attachment is accepted, because a caller can run any workflow there anyway. On a shared server, set the allowlist.

**WDL without TES** needs one setting first, see [WDL](#wdl-imports-and-engine).

**Apple Silicon:** set **`FERRUM_TES_DOCKER_PLATFORM=linux/amd64`** (`make up-tes` does this by default) — **`nextflow/nextflow`** is amd64-only.

**Source:** `crates/ferrum-wes/src/run_manager.rs` (`executor_for_type`), `crates/ferrum-wes/src/executors/tes.rs` (`build_tes_task_request`, `legacy_executor_body`).

**No fork required for Nextflow** — submit WES with `workflow_type: "Nextflow"` (or `nextflow` / `nxf`) and a **`workflow_url`** pointing at your script (e.g. TRS URL, `https://`, or `file:` where your deployment allows it). TES must be reachable and the **task image** must contain a working **Nextflow** install (default public image above).

---

## WDL: imports and engine

### Workflows made of several files

Most published WDL collections split a workflow into many files that import each other by relative path, for example `import "../../tasks/task_x.wdl"`. Such an import can only be followed from where the workflow came from. Ferrum therefore gives the engine the original location:

| How the run starts | What the engine gets |
|--------------------|----------------------|
| Local or Slurm, `https://…` | The URL. The engine fetches imported files itself. |
| Local or Slurm, `file:///…` | The path. Works without a network: check out the whole collection on the node. |
| TES | The URL if the file has a relative import, otherwise the downloaded `workflow.wdl` as before. |

The server has to serve the files under their own paths, as `raw.githubusercontent.com` does. A TRS descriptor URL serves one file, so a workflow with relative imports does not run from there.

Limits:

- `allowed_workflow_sources` checks `workflow_url` only. Imported files are fetched by the engine and are not checked. List sources you trust as a whole.
- TES tasks cannot read `file:` URLs.
- `drs://` values in the inputs are resolved to fetchable URLs before the engine starts (ADR-047); a `drs://` inside the workflow text is not, because Ferrum does not rewrite a workflow.

### Choosing the engine (local and Slurm)

| Variable | Meaning |
|----------|---------|
| `FERRUM_WES_WDL_ENGINE` | `cromwell` (default) or `miniwdl`. miniwdl has to be on the `PATH`. |
| `FERRUM_WES_CROMWELL_JAR` | Absolute path of the Cromwell JAR. Required for Cromwell. On Slurm the path has to exist on the compute nodes. Not Cromwell 92: with the hash lookup off, it cannot start a task that names an image. |

Without a usable setting the run is refused with a message that names the variable. A relative JAR path is refused as well: it would be looked up in the run directory, where a caller's attachments are stored. See ADR-046 in [DECISIONS.md](../DECISIONS.md).

The `compute` image contains neither engine. Install one on the host, or build an image on top of it. Both engines start a container for each task, so they also need Docker or another container runtime they support.

### Cromwell versions

Use Cromwell 91 or older for tasks that name a container image.

| Cromwell | Task with `docker` on the Local backend |
|----------|------------------------------------------|
| 87, 90, 91 | Runs |
| 92 | Fails: `No coercion defined … of type 'cromwell.backend.validation.Containers' to 'String?'` |
| 93 (default TES image) | Not tested |

If WDL runs over TES end in `EXECUTOR_ERROR`, look for that message in the log and set `FERRUM_WES_TES_IMAGE_WDL` to an older Cromwell image.

### Example: Theiagen's PHB workflows on a node without internet

[PHB](https://github.com/theiagen/public_health_bioinformatics) is a collection of 84 WDL workflows, 81 of which import other files by relative path.

```bash
# once, while the node is online: the workflows, and the container images they name
git clone --branch v5.0.0 https://github.com/theiagen/public_health_bioinformatics.git /opt/phb

# gateway settings
export FERRUM_WES_EXECUTOR=local
export FERRUM_WES_WDL_ENGINE=miniwdl
export FERRUM_WES_ALLOWED_WORKFLOW_SOURCES=file:///opt/phb/
```

```json
{
  "workflow_type": "WDL",
  "workflow_type_version": "1.0",
  "workflow_url": "file:///opt/phb/workflows/utilities/file_handling/wf_concatenate_illumina_lanes.wdl",
  "workflow_params": {
    "concatenate_illumina_lanes.samplename": "sample1",
    "concatenate_illumina_lanes.read1_lane1": "/data/sample1_L001_R1.fastq.gz",
    "concatenate_illumina_lanes.read1_lane2": "/data/sample1_L002_R1.fastq.gz"
  }
}
```

What was run, and what was not: [evidence/2026-12-28-wdl-imports](evidence/2026-12-28-wdl-imports/README.md). WES needs Postgres, so this is the `compute` or `full` profile and not the edge build (ADR-045).

---

## `workflow_engine_params` (examples)

| Key | Effect |
|-----|--------|
| **`ferrum_backend`** / **`ferrum-backend`** | Value **`slurm`** forces **Slurm** when TES is **not** configured. Value **`lsf`** returns a validation error (**LSF is not implemented**). |

For **Docker / Podman TES** (long runs, scratch space, nested engines), see **[TES-DOCKER-BACKEND.md](TES-DOCKER-BACKEND.md)** — **`executors[].entrypoint`**, host bind mounts, WES → TES volume strategy.

---

## Roadmap / gaps (for benchmark repos)

| Topic | Status |
|-------|--------|
| **Nextflow + DRS URI inputs** | WES resolves **`drs://`** in `workflow_params` to a fetchable URL on submission, under the submitter's own read access (ADR-047); align **TES** mounts with engine expectations (see TES doc). |
| **Custom Nextflow images / JVM flags** | Default TES path uses **public** images; per-run **`container_image`** / arbitrary TES JSON is still a product gap — use custom TES clients or extend Ferrum when needed. |
| **WDL / nested Docker** | Opt-in **`FERRUM_WES_TES_WDL_BASH_LAUNCH`**, **`FERRUM_WES_TES_WORK_HOST_PREFIX`**, and TES **`FERRUM_TES_DOCKER_*`** env vars (see [TES-DOCKER-BACKEND.md](TES-DOCKER-BACKEND.md)). |

### The shape this is heading for: every run through TES

**Decided 2026-12-29.** WES should execute nothing itself and hand every run to a TES backend,
so that the interface stays as small as it can be. The GA4GH split is exactly this: TES runs
tasks, a workflow engine decomposes a workflow into tasks, and WES is the front door. Ferrum
already does the important half -- with `tes_url` set, `all_executors()` returns only TES, and
the TES path submits the **engine itself** as a driver task with a per-type image
(`FERRUM_WES_TES_IMAGE_WDL`, `FERRUM_WES_TES_IMAGE_NEXTFLOW`).

What is missing before "always through TES" is a promise we can keep:

All four engines already have a TES driver, each with its own image and its own override:
`FERRUM_WES_TES_IMAGE_NEXTFLOW`, `FERRUM_WES_TES_IMAGE_CWL`, `FERRUM_WES_TES_IMAGE_WDL`,
`FERRUM_WES_TES_IMAGE_SNAKEMAKE`, and `FERRUM_WES_TES_IMAGE_DEFAULT` for anything else.

| Gap | What it means |
|---|---|
| The driver does not distribute | The engine runs its processes inside the driver container -- `docker { enabled = false }` for Nextflow, `--cores 1 -j1` for Snakemake -- rather than submitting them back as TES tasks. One big task, not a TES-native workflow. Each engine needs its own setting: Nextflow a `tes` process executor, Cromwell a TES backend in its config, Snakemake its TES executor plugin, and CWL a different tool entirely (`cwl-tes`, not `cwltool`). |

**Nextflow, first of the four.** `FERRUM_WES_TES_NATIVE=1` makes the Nextflow driver write a
config with the `nf-ga4gh` plugin and `process.executor = 'tes'`, so each process becomes its own
TES task. Two things its documentation is firm about and that are enforced here: the endpoint
carries **no trailing slash** (with one the plugin does not normalise its URLs and every request
fails), and the plugin needs **Nextflow 25.10.0 or newer** -- Ferrum's default image is older, so
asking for native execution with it refuses the submission naming the image, rather than quietly
running one big task again. `FERRUM_WES_TES_INTERNAL_URL` names the endpoint as a task container
sees it, when that differs.

Nextflow still needs the TES backend's shared work directory, so object storage both can reach is
part of this, not an optional extra.

**Snakemake, second of the four.** The same switch makes the Snakemake driver run
`--executor tes --tes-url ...` through `snakemake-executor-plugin-tes`, so each job becomes a TES
task instead of one job at a time in the driver container. Executor plugins begin at **Snakemake
8.0** and Ferrum's default image is `v7.32.4`, so that mismatch refuses the submission the same
way. `FERRUM_WES_TES_NATIVE_JOBS` caps how many jobs an engine keeps in flight (default 8);
leaving it at one would defeat the point.

Worth knowing before counting on it: in that plugin each task is essentially a one-step Snakemake
workflow, which is not the most direct shape a TES-native run could take.

**Cromwell and CWL, the other two.** Cromwell gets a TES backend written into its config
(`TesBackendLifecycleActorFactory`), which replaces the Local backend the launcher used to write.
Its endpoint carries the `/v1/tasks` path, unlike Nextflow's plugin which appends its own -- a
difference easy to get wrong in either direction.

CWL is the one that needs more than a setting: `cwl-tes` is a **different program** from
`cwltool`, it is not in the `cwltool` image, and Ferrum names no default image for it. Set
`FERRUM_WES_TES_IMAGE_CWL_TES` to an image that has it; without one, asking for native CWL is
refused with that sentence rather than guessed around.

**Not exercised.** No run has gone through this against a real TES; the tests hold the generated
config and the refusal, not a working pipeline. All four engines can now hand their work to TES. What none of
them has is a run against a real TES: the tests hold the generated configuration and the
refusals, not a working pipeline.

| Reachability | Closed by this change: a TES that does not answer is not advertised. |

**Local execution stays, as an exception the operator switches on.** Not for tidiness' sake: a
single lab node -- Lab-Kit's own case -- would otherwise need a TES service as well, so Ferrum's
code would get simpler while the smallest install got one more moving part. TES is the default
and the documented path; a single node may still run an engine itself.

**A TES cannot be asked which workflow languages it supports.** TES `service-info` extends the
GA4GH structure with *storage endpoints*, not languages, because TES knows nothing of workflows.
So `workflow_type_versions` is derived from "an engine image is configured for this type" **and**
"the TES answers" -- the types from configuration, the reachability from TES. What is worth
reading from a TES is its storage protocols: a workflow with `s3://` inputs cannot run on a TES
that only handles local files.


---

## Related docs

- [WORKFLOWS.md](WORKFLOWS.md) — user-oriented run flow, logs, engines.
- [GA4GH.md](GA4GH.md) — WES paths and auth.
- [HELIXTEST-INTEGRATION.md](HELIXTEST-INTEGRATION.md) — CI conformance coverage.

---

*[← Documentation index](README.md)*
