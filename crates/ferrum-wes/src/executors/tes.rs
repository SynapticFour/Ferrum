//! SPDX-License-Identifier: Apache-2.0
//!
//! GA4GH Task Execution Service (TES) as a WES execution backend.
//! Submits each WES run as a single TES task (container running the workflow engine).
//!
//! **Defaults** match historical behaviour (minimal `image` + `command`, no volumes): suitable for
//! CI/HelixTest and simple demos. **Optional** env-driven modes add bind mounts, shell launchers,
//! and sidecar files under the WES work dir — see **`docs/TES-DOCKER-BACKEND.md`** and
//! **`docs/WES-WORKFLOW-ENGINES.md`**.
//!
//! Poll status is the TES task state — no synthetic QUEUED/RUNNING delay for HelixTest.

use crate::error::{Result, WesError};
use crate::executor::{ProcessHandle, WesRun, WorkflowExecutor};
use crate::types::RunState;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::RwLock;

/// JSON body for POST /tasks (aligned with `ferrum_tes::types` where applicable).
#[derive(Debug, Serialize)]
struct TesTaskRequest {
    executors: Vec<TesExecutorBody>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inputs: Option<Vec<TesInput>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outputs: Option<Vec<TesOutput>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    volumes: Option<Vec<serde_json::Value>>,
}

#[derive(Debug, Serialize)]
struct TesExecutorBody {
    image: String,
    command: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    entrypoint: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    workdir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    env: Option<HashMap<String, String>>,
}

#[derive(Debug, Serialize)]
struct TesInput {
    url: String,
    path: String,
}

#[derive(Debug, Serialize)]
struct TesOutput {
    path: String,
}

#[derive(Debug, Deserialize)]
struct TesTaskResponse {
    id: String,
    #[allow(dead_code)]
    state: Option<String>,
}

pub struct TesExecutorBackend {
    base_url: String,
    client: reqwest::Client,
    /// run_id -> TES task id
    run_to_task: RwLock<HashMap<String, String>>,
    /// run_id -> WES work dir (for TES log files)
    run_to_work_dir: RwLock<HashMap<String, PathBuf>>,
    /// run_id -> caller Bearer (for TES require_auth)
    run_to_bearer: RwLock<HashMap<String, String>>,
    /// The last reachability verdict and when it was taken. `service-info` is read often enough
    /// that asking the TES on every request would be a cost of its own, and a backend that just
    /// answered is not going to have vanished a second later.
    reachable: RwLock<Option<(std::time::Instant, Option<String>)>>,
}

/// How long a reachability verdict stands before the TES is asked again.
const REACHABILITY_CACHE: std::time::Duration = std::time::Duration::from_secs(30);

fn env_truthy(name: &str) -> bool {
    matches!(
        std::env::var(name).map(|s| s.to_ascii_lowercase()),
        Ok(s) if matches!(s.as_str(), "1" | "true" | "yes" | "on")
    )
}

fn workflow_params_meaningful(p: &serde_json::Value) -> bool {
    match p {
        serde_json::Value::Null => false,
        serde_json::Value::Object(o) => !o.is_empty(),
        _ => true,
    }
}

/// Legacy default: image + argv only (no entrypoint override). Unchanged for compatibility.
fn env_tes_image(var: &str, default: &str) -> String {
    std::env::var(var)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default.to_string())
}

/// The TES endpoint a task container should call back on. Inside a container the URL Ferrum
/// uses may not resolve, so an operator can name the inside one.
fn tes_endpoint_for_tasks() -> String {
    std::env::var(ENV_TES_INTERNAL_URL)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("FERRUM_WES_TES_URL").ok())
        .unwrap_or_else(|| "http://localhost:8000".to_string())
}

/// Internal gateway URL reachable from TES task containers (TRS `/ga4gh/...` descriptor paths).
fn tes_task_gateway_base() -> String {
    std::env::var("FERRUM_WES_GATEWAY_INTERNAL_URL")
        .or_else(|_| std::env::var("FERRUM_PUBLIC_BASE_URL"))
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "http://host.docker.internal:8080".to_string())
}

fn legacy_task_env(workflow_url: &str) -> HashMap<String, String> {
    let mut env = HashMap::new();
    env.insert(
        "FERRUM_WES_WORKFLOW_URL".to_string(),
        workflow_url.to_string(),
    );
    env.insert(
        "FERRUM_WES_GATEWAY_BASE".to_string(),
        tes_task_gateway_base(),
    );
    if let Ok(cli) = std::env::var("FERRUM_TES_DOCKER_CLI_CONTAINER_PATH") {
        let cli = cli.trim();
        if !cli.is_empty() {
            env.insert("FERRUM_TES_DOCKER_CLI".to_string(), cli.to_string());
        }
    }
    if env_truthy("FERRUM_TES_DOCKER_MOUNT_SOCKET") {
        // cwltool images ship an older docker CLI; match modern Docker Desktop daemons.
        env.insert("DOCKER_API_VERSION".to_string(), "1.44".to_string());
    }
    env
}

const RESOLVE_URL_BASH: &str = r#"set -euo pipefail
URL="$FERRUM_WES_WORKFLOW_URL"
[[ "$URL" != http* ]] && URL="$FERRUM_WES_GATEWAY_BASE$URL"
"#;

const RESOLVE_URL_SH: &str = r#"set -eu
URL="$FERRUM_WES_WORKFLOW_URL"
case "$URL" in
  http* ) ;;
  * ) URL="$FERRUM_WES_GATEWAY_BASE$URL" ;;
esac
"#;

/// Host `docker` CLI bind (see cwltool launcher) — Cromwell Local backend invokes `docker run`.
const TES_DOCKER_CLI_PATH_SETUP: &str = r#"[ -n "${FERRUM_TES_DOCKER_CLI:-}" ] && [ -x "${FERRUM_TES_DOCKER_CLI}" ] && mkdir -p /tmp/ferrum-bin && ln -sf "${FERRUM_TES_DOCKER_CLI}" /tmp/ferrum-bin/docker && export PATH="/tmp/ferrum-bin:${PATH}"
"#;

/// The Cromwell that starts WDL runs over TES, unless `FERRUM_WES_TES_IMAGE_WDL` names another.
///
/// Not 92, and not the `93-0232cbd` snapshot this was until v0.5.20: in both, the backend that
/// starts a task's container only gets the image name when the hash lookup found a digest. The
/// launch script turns that lookup off (it needs a registry, and fails on `name:tag@sha256:`),
/// so every task that names an image failed with "No coercion defined from ... Containers to
/// 'String?'". Broken upstream by c785af10f, repaired by 063911695, in no release yet.
/// 91 is the last release from before. Ferrum-GA4GH-Demo#16.
const CROMWELL_IMAGE: &str = "broadinstitute/cromwell:91";

const WDL_BASH_LAUNCH_SCRIPT: &str = r#"set -euo pipefail
TES_DOCKER_CLI_PATH_SETUP_PLACEHOLDER
URL="$FERRUM_WES_WORKFLOW_URL"
[[ "$URL" != http* ]] && URL="$FERRUM_WES_GATEWAY_BASE$URL"
curl -fsSL "$URL" -o workflow.wdl
SOURCE=workflow.wdl
# A relative import only resolves from where the file came from: hand Cromwell the URL.
if grep -Eq "^[[:space:]]*import[[:space:]]+[\"'][^\"':]+[\"']" workflow.wdl; then SOURCE="$URL"; fi
RUN_ROOT="${FERRUM_WES_HOST_RUN_DIR:-.}"
cat > cromwell-tes.conf <<EOF
include required(classpath("application"))
backend {
  default = "Local"
  providers {
    Local {
      config {
        root = "${RUN_ROOT}"
        docker-root = "${RUN_ROOT}"
      }
    }
  }
}
docker {
  enabled = true
  hash-lookup {
    enabled = false
  }
}
EOF
INPUTS_ARGS=
[ -f inputs.json ] && INPUTS_ARGS="--inputs inputs.json"
exec java -Dconfig.file=cromwell-tes.conf -jar /app/cromwell.jar run "$SOURCE" $INPUTS_ARGS
"#;

/// Cromwell's TES backend, as its own documentation gives it. Two things differ from the other
/// engines and are easy to get wrong: the endpoint here carries the **`/v1/tasks`** path, where
/// Nextflow's plugin appends its own; and `include required(classpath("application"))` has to
/// stay, or the defaults from Cromwell's `application.conf` are gone.
fn cromwell_tes_backend(endpoint: &str) -> String {
    let endpoint = endpoint.trim_end_matches('/');
    format!(
        r#"include required(classpath("application"))
backend {{
  default = "TES"
  providers {{
    TES {{
      actor-factory = "cromwell.backend.impl.tes.TesBackendLifecycleActorFactory"
      config {{
        endpoint = "{endpoint}/v1/tasks"
        root = "cromwell-executions"
        dockerRoot = "/cromwell-executions"
        concurrent-job-limit = {jobs}
      }}
    }}
  }}
}}
"#,
        jobs = tes_native_jobs()
    )
}

fn wdl_bash_launch_script() -> String {
    let script = WDL_BASH_LAUNCH_SCRIPT.replace(
        "TES_DOCKER_CLI_PATH_SETUP_PLACEHOLDER",
        TES_DOCKER_CLI_PATH_SETUP,
    );
    if !tes_native() {
        return script;
    }
    // Natively, Cromwell submits each call to TES instead of running it beside itself. The
    // Local backend block the script writes is replaced wholesale; the Docker block goes with
    // it, because TES decides how a task is containerised, not Cromwell.
    let start = script
        .find("include required(classpath(\"application\"))")
        .expect("the launch script writes a Cromwell config");
    let end = script.find("\nEOF\n").expect("that config ends at EOF");
    format!(
        "{}{}{}",
        &script[..start],
        cromwell_tes_backend(&tes_endpoint_for_tasks()),
        &script[end..]
    )
}

fn shell_launcher(
    image: String,
    script: &str,
    env: HashMap<String, String>,
    posix_sh: bool,
) -> TesExecutorBody {
    let entrypoint = if posix_sh {
        vec!["/bin/sh".to_string(), "-c".to_string()]
    } else {
        vec!["/bin/bash".to_string(), "-lc".to_string()]
    };
    TesExecutorBody {
        image,
        entrypoint: Some(entrypoint),
        command: vec![script.to_string()],
        workdir: None,
        env: Some(env),
    }
}

/// Opt-in: the driver configures its engine to submit each process back to TES, instead of
/// running them inside the driver container.
pub const ENV_TES_NATIVE: &str = "FERRUM_WES_TES_NATIVE";
/// The TES endpoint as seen from inside a task container, when that differs from the URL Ferrum
/// uses. Falls back to the configured TES URL.
pub const ENV_TES_INTERNAL_URL: &str = "FERRUM_WES_TES_INTERNAL_URL";

/// How many jobs an engine may have in flight at once when TES does the distributing. One is
/// the old behaviour and would defeat the point; the default is modest because each job becomes
/// a task on someone else's cluster.
fn tes_native_jobs() -> u32 {
    std::env::var("FERRUM_WES_TES_NATIVE_JOBS")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(8)
}

fn tes_native() -> bool {
    env_truthy(ENV_TES_NATIVE)
}

/// What Nextflow needs to hand its processes to TES, as its own documentation gives it: the
/// `nf-ga4gh` plugin, the `tes` executor and an endpoint **without** a trailing slash -- with one
/// the plugin does not normalise the URLs and every request fails.
///
/// `nf-ga4gh` needs Nextflow 25.10.0 or newer, and Ferrum's default image is older than that, so
/// [`nextflow_native_refusal`] turns that mismatch into a configuration error rather than a run
/// that fails inside the engine.
fn nextflow_tes_config(endpoint: &str) -> String {
    format!(
        "plugins {{\n  id 'nf-ga4gh'\n}}\nprocess.executor = 'tes'\ntes.endpoint = '{}'\n",
        endpoint.trim_end_matches('/')
    )
}

/// Whether an image tag reads as at least `min`. None when the tag is not a version we can
/// read: an operator who pinned their own image knows it better than a comparison here does, so
/// such a tag is left alone rather than refused.
///
/// A leading `v` is ignored, so `v7.32.4` and `25.10.0` are both read.
fn image_tag_at_least(image: &str, min: (u32, u32)) -> Option<bool> {
    let tag = image.rsplit_once(':')?.1.trim_start_matches('v');
    let (major, rest) = tag.split_once('.')?;
    let minor = rest.split(['.', '-']).next()?;
    let (major, minor) = (major.parse::<u32>().ok()?, minor.parse::<u32>().ok()?);
    Some((major, minor) >= min)
}

/// `nf-ga4gh` needs Nextflow 25.10.0 or newer.
const NEXTFLOW_MIN_FOR_TES: (u32, u32) = (25, 10);
/// `snakemake-executor-plugin-tes` needs Snakemake 8.0 or newer.
const SNAKEMAKE_MIN_FOR_TES: (u32, u32) = (8, 0);

fn nextflow_image_is_new_enough(image: &str) -> Option<bool> {
    image_tag_at_least(image, NEXTFLOW_MIN_FOR_TES)
}

/// `cwl-tes` is a different program from `cwltool` -- it submits each step to TES instead of
/// running it -- and it is not in the `cwltool` image. There is no Ferrum default for it: an
/// image would have to be named here, and naming one that may not exist is how a run fails at
/// the registry. So the operator names it.
fn cwl_tes_image() -> Option<String> {
    std::env::var("FERRUM_WES_TES_IMAGE_CWL_TES")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Why this deployment cannot run CWL through TES natively, or None.
fn cwl_native_refusal() -> Option<String> {
    cwl_tes_image().is_none().then(|| {
        format!(
            "{ENV_TES_NATIVE} is set, but no image is named in \
             FERRUM_WES_TES_IMAGE_CWL_TES. CWL through TES needs cwl-tes, which is a different \
             program from cwltool and is not in the cwltool image, and Ferrum ships no default \
             for it. Name an image that has cwl-tes, or unset {ENV_TES_NATIVE} to let cwltool \
             run the steps itself"
        )
    })
}

/// Why this deployment cannot run Snakemake through TES natively, or None.
fn snakemake_native_refusal(image: &str) -> Option<String> {
    match image_tag_at_least(image, SNAKEMAKE_MIN_FOR_TES) {
        Some(false) => Some(format!(
            "{ENV_TES_NATIVE} is set, but the Snakemake image {image} is older than 8.0, which is \
             where executor plugins begin. Set FERRUM_WES_TES_IMAGE_SNAKEMAKE to a newer image, \
             or unset {ENV_TES_NATIVE} to let the driver run its jobs itself"
        )),
        _ => None,
    }
}

/// Why this deployment cannot run Nextflow through TES natively, or None.
fn nextflow_native_refusal(image: &str) -> Option<String> {
    match nextflow_image_is_new_enough(image) {
        Some(false) => Some(format!(
            "{ENV_TES_NATIVE} is set, but the Nextflow image {image} is older than 25.10.0, which \
             is what the nf-ga4gh plugin needs. Set FERRUM_WES_TES_IMAGE_NEXTFLOW to a newer \
             image, or unset {ENV_TES_NATIVE} to let the driver run its processes itself"
        )),
        _ => None,
    }
}

/// The image whose container starts a run of this type, as configured here.
fn engine_image(workflow_type: &str) -> String {
    match workflow_type.to_lowercase().as_str() {
        "nextflow" | "nxf" | "nfl" => {
            env_tes_image("FERRUM_WES_TES_IMAGE_NEXTFLOW", "nextflow/nextflow:24.10.3")
        }
        "cwl" => tes_native()
            .then(cwl_tes_image)
            .flatten()
            .unwrap_or_else(|| {
                env_tes_image(
                    "FERRUM_WES_TES_IMAGE_CWL",
                    "quay.io/commonwl/cwltool:3.2.20260413085819",
                )
            }),
        "wdl" => env_tes_image("FERRUM_WES_TES_IMAGE_WDL", CROMWELL_IMAGE),
        "snakemake" | "smk" => env_tes_image(
            "FERRUM_WES_TES_IMAGE_SNAKEMAKE",
            "snakemake/snakemake:v7.32.4",
        ),
        _ => env_tes_image("FERRUM_WES_TES_IMAGE_DEFAULT", "alpine:3.20"),
    }
}

/// Why this deployment cannot hand the jobs of this type to TES one by one, or None.
fn native_refusal(workflow_type: &str) -> Option<String> {
    if !tes_native() {
        return None;
    }
    match workflow_type.to_lowercase().as_str() {
        "nextflow" | "nxf" | "nfl" => nextflow_native_refusal(&engine_image(workflow_type)),
        "snakemake" | "smk" => snakemake_native_refusal(&engine_image(workflow_type)),
        "cwl" => cwl_native_refusal(),
        _ => None,
    }
}

/// Shell launcher scripts: resolve relative TRS URLs, fetch descriptors, run engine with correct entrypoint.
/// CWL images are minimal and often lack `/bin/bash`; use POSIX `/bin/sh` there.
fn legacy_executor_body(workflow_type: &str, workflow_url: &str) -> TesExecutorBody {
    let env = legacy_task_env(workflow_url);

    match workflow_type.to_lowercase().as_str() {
        "nextflow" | "nxf" | "nfl" => {
            let image = engine_image(workflow_type);
            // Natively, each process becomes its own TES task. Otherwise the driver runs them
            // itself, which is one big task -- see the gap table in WES-WORKFLOW-ENGINES.md.
            let config = if tes_native() {
                nextflow_tes_config(&tes_endpoint_for_tasks())
            } else {
                "docker {\n    enabled = false\n}\n".to_string()
            };
            let script = format!(
                "{RESOLVE_URL_BASH}curl -fsSL \"$URL\" -o workflow.nf
cat > nextflow.config <<'FERRUM_NXF_CONFIG'
{config}FERRUM_NXF_CONFIG
exec nextflow run workflow.nf -ansi-log false
"
            );
            shell_launcher(image, &script, env, false)
        }
        "cwl" => {
            if let Some(image) = tes_native().then(cwl_tes_image).flatten() {
                // Each step becomes a TES task. cwl-tes takes the endpoint as it is.
                let script = format!(
                    "{RESOLVE_URL_BASH}curl -fsSL \"$URL\" -o workflow.cwl
INPUTS=
[ -f inputs.json ] && INPUTS=\"--input inputs.json\"
exec cwl-tes --tes {} workflow.cwl $INPUTS
",
                    tes_endpoint_for_tasks()
                );
                shell_launcher(image, &script, env, true)
            } else {
                shell_launcher(
            engine_image(workflow_type),
            &format!(
                "{RESOLVE_URL_SH}[ -n \"${{FERRUM_TES_DOCKER_CLI:-}}\" ] && [ -x \"${{FERRUM_TES_DOCKER_CLI}}\" ] && mkdir -p /tmp/ferrum-bin && ln -sf \"${{FERRUM_TES_DOCKER_CLI}}\" /tmp/ferrum-bin/docker && export PATH=\"/tmp/ferrum-bin:${{PATH}}\"
RUN_DIR=\"${{FERRUM_WES_HOST_RUN_DIR:-.}}\"
mkdir -p \"$RUN_DIR/tmp\"
export TMPDIR=\"$RUN_DIR/tmp\"
export URL RUN_DIR
python3 -c 'import os,urllib.request; d=os.environ[\"RUN_DIR\"]; urllib.request.urlretrieve(os.environ[\"URL\"], os.path.join(d,\"workflow.cwl\"))'
if [ -f \"$RUN_DIR/inputs.json\" ]; then exec cwltool --tmpdir \"$RUN_DIR/tmp\" --outdir \"$RUN_DIR\" --quiet \"$RUN_DIR/workflow.cwl\" \"$RUN_DIR/inputs.json\"; else exec cwltool --tmpdir \"$RUN_DIR/tmp\" --outdir \"$RUN_DIR\" --quiet \"$RUN_DIR/workflow.cwl\"; fi
"
            ),
            env,
            true,
                )
            }
        }
        "wdl" => shell_launcher(
            engine_image(workflow_type),
            &wdl_bash_launch_script(),
            env,
            false,
        ),
        "snakemake" | "smk" => {
            let image = engine_image(workflow_type);
            // Natively, each job goes to TES through the executor plugin. Otherwise one job at a
            // time runs in the driver container, which is what `--cores 1 -j1` says.
            let run_args = if tes_native() {
                format!(
                    "--executor tes --tes-url {} --default-resources -j{}",
                    tes_endpoint_for_tasks(),
                    tes_native_jobs()
                )
            } else {
                "--cores 1 -j1".to_string()
            };
            let script = format!(
                "{RESOLVE_URL_BASH}wget -qO Snakefile \"$URL\"
exec /opt/conda/envs/snakemake/bin/snakemake --snakefile Snakefile {run_args}
"
            );
            shell_launcher(image, &script, env, false)
        }
        _ => shell_launcher(
            engine_image(workflow_type),
            &format!("{RESOLVE_URL_SH}echo \"Ferrum TES smoke: $FERRUM_WES_WORKFLOW_URL\"\n"),
            env,
            true,
        ),
    }
}

/// Build TES task from WES run. Side effects: may write `inputs.json` / `params.json` under
/// `work_dir` when opt-in env modes are enabled (files are only visible inside the task if the
/// deployment bind-mounts the same host path — see docs).
fn build_tes_task_request(run: &WesRun, work_dir: &Path) -> Result<TesTaskRequest> {
    // Say it rather than quietly running the workflow the old way. A deployment that asked for
    // TES-native execution and silently got one big task again is the kind of downgrade nobody
    // notices until they wonder why nothing scales.
    if let Some(reason) = native_refusal(&run.workflow_type) {
        return Err(crate::error::WesError::Validation(reason));
    }
    let wdl_bash = env_truthy("FERRUM_WES_TES_WDL_BASH_LAUNCH");
    let nf_file = env_truthy("FERRUM_WES_TES_NEXTFLOW_FILE_LAUNCH");
    let host_prefix = std::env::var("FERRUM_WES_TES_WORK_HOST_PREFIX")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let container_mount_prefix = std::env::var("FERRUM_WES_TES_CONTAINER_MOUNT_PREFIX")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let wt = run.workflow_type.to_lowercase();
    let wf_url = run.workflow_url.as_str();

    if wdl_bash && wt == "wdl" && workflow_params_meaningful(&run.workflow_params) {
        let path = work_dir.join("inputs.json");
        let json = serde_json::to_string_pretty(&run.workflow_params)
            .map_err(|e| WesError::Executor(format!("serialize workflow_params: {}", e)))?;
        std::fs::write(&path, json)?;
    }

    if nf_file
        && matches!(wt.as_str(), "nextflow" | "nxf" | "nfl")
        && workflow_params_meaningful(&run.workflow_params)
    {
        let path = work_dir.join("params.json");
        let json = serde_json::to_string_pretty(&run.workflow_params)
            .map_err(|e| WesError::Executor(format!("serialize workflow_params: {}", e)))?;
        std::fs::write(&path, json)?;
    }

    if wt == "cwl" && workflow_params_meaningful(&run.workflow_params) {
        let path = work_dir.join("inputs.json");
        let json = serde_json::to_string_pretty(&run.workflow_params)
            .map_err(|e| WesError::Executor(format!("serialize workflow_params: {}", e)))?;
        std::fs::write(&path, json)?;
    }

    let mut volumes: Option<Vec<serde_json::Value>> = None;
    if let Some(ref prefix) = host_prefix {
        let host_run = format!("{}/{}", prefix.trim_end_matches('/'), run.run_id);
        let container_run = container_mount_prefix
            .as_ref()
            .map(|cp| format!("{}/{}", cp.trim_end_matches('/'), run.run_id))
            .unwrap_or_else(|| host_run.clone());
        // Nested docker (cwltool) requires the same absolute path on host and in the task container.
        let bind = if env_truthy("FERRUM_TES_DOCKER_MOUNT_SOCKET") {
            format!("{host_run}:{host_run}:rw")
        } else {
            format!("{host_run}:{container_run}:rw")
        };
        volumes = Some(vec![serde_json::Value::String(bind)]);
    }

    let container_workdir = std::env::var("FERRUM_WES_TES_CONTAINER_WORKDIR")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    // When WORK_HOST_PREFIX + bash/file launch modes are on, inputs live under `{prefix}/{run_id}`.
    // Derive per-run `workdir` if CONTAINER_WORKDIR is unset (stock Ferrum only supported a static env).
    let bash_or_file_mode =
        (wdl_bash && wt == "wdl") || (nf_file && matches!(wt.as_str(), "nextflow" | "nxf" | "nfl"));
    let per_run_mount = host_prefix.as_ref().map(|prefix| {
        let host_run = format!("{}/{}", prefix.trim_end_matches('/'), run.run_id);
        if env_truthy("FERRUM_TES_DOCKER_MOUNT_SOCKET") {
            host_run
        } else {
            container_mount_prefix
                .as_ref()
                .map(|cp| format!("{}/{}", cp.trim_end_matches('/'), run.run_id))
                .unwrap_or(host_run)
        }
    });
    let executor_workdir = container_workdir.clone().or_else(|| {
        if bash_or_file_mode || host_prefix.is_some() {
            per_run_mount.clone()
        } else {
            None
        }
    });

    let mut base_env = HashMap::new();
    base_env.insert(
        "FERRUM_WES_WORKFLOW_URL".to_string(),
        run.workflow_url.clone(),
    );
    if let Some(ref prefix) = host_prefix {
        base_env.insert(
            "FERRUM_WES_HOST_RUN_DIR".to_string(),
            format!("{}/{}", prefix.trim_end_matches('/'), run.run_id),
        );
    }

    let executor = if wdl_bash && wt == "wdl" {
        TesExecutorBody {
            image: env_tes_image("FERRUM_WES_TES_IMAGE_WDL", CROMWELL_IMAGE),
            entrypoint: Some(vec!["/bin/bash".to_string(), "-lc".to_string()]),
            command: vec![wdl_bash_launch_script()],
            workdir: executor_workdir.clone(),
            env: Some({
                let mut e = legacy_task_env(wf_url);
                e.extend(base_env);
                e
            }),
        }
    } else if nf_file && matches!(wt.as_str(), "nextflow" | "nxf" | "nfl") {
        TesExecutorBody {
            image: env_tes_image(
                "FERRUM_WES_TES_IMAGE_NEXTFLOW",
                "nextflow/nextflow:24.10.3",
            ),
            entrypoint: Some(vec!["/bin/bash".to_string(), "-lc".to_string()]),
            command: vec![
                "set -euo pipefail; URL=\"$FERRUM_WES_WORKFLOW_URL\"; [[ \"$URL\" != http* ]] && URL=\"$FERRUM_WES_GATEWAY_BASE$URL\"; curl -fsSL \"$URL\" -o workflow.nf; printf '%s\\n' 'docker {' '    enabled = true' '}' > nextflow.config; if [ -f params.json ]; then exec nextflow run workflow.nf -ansi-log false -params-file params.json; else exec nextflow run workflow.nf -ansi-log false; fi".to_string(),
            ],
            workdir: executor_workdir.clone(),
            env: Some({
                let mut e = legacy_task_env(wf_url);
                e.extend(base_env);
                e
            }),
        }
    } else {
        let mut exec = legacy_executor_body(&run.workflow_type, wf_url);
        if let Some(ref wd) = executor_workdir {
            exec.workdir = Some(wd.clone());
        }
        let mut env = exec.env.take().unwrap_or_else(|| legacy_task_env(wf_url));
        env.extend(base_env);
        exec.env = Some(env);
        exec
    };

    Ok(TesTaskRequest {
        executors: vec![executor],
        inputs: None,
        outputs: None,
        volumes,
    })
}

#[derive(Debug, Deserialize)]
struct TesTaskLogEntry {
    stdout: Option<String>,
    stderr: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TesTaskDetail {
    #[allow(dead_code)]
    id: String,
    state: Option<String>,
    logs: Option<Vec<TesTaskLogEntry>>,
}

impl TesExecutorBackend {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            client: reqwest::Client::new(),
            reachable: RwLock::new(None),
            run_to_task: RwLock::new(HashMap::new()),
            run_to_work_dir: RwLock::new(HashMap::new()),
            run_to_bearer: RwLock::new(HashMap::new()),
        }
    }

    fn apply_bearer(
        &self,
        mut req: reqwest::RequestBuilder,
        run_id: &str,
        bearer_override: Option<&str>,
    ) -> reqwest::RequestBuilder {
        let token = bearer_override.map(str::to_string).or_else(|| {
            self.run_to_bearer
                .read()
                .ok()
                .and_then(|m| m.get(run_id).cloned())
        });
        if let Some(t) = token {
            req = req.header("Authorization", format!("Bearer {t}"));
        }
        req
    }

    /// Pull TES task logs into the WES work dir (`stdout.txt` / `stderr.txt`) for the UI.
    pub async fn persist_logs(&self, run_id: &str, work_dir: &Path) -> Result<()> {
        let task_id = self
            .run_to_task
            .read()
            .map_err(|e| WesError::Executor(format!("lock poisoned: {}", e)))?
            .get(run_id)
            .cloned();
        let Some(task_id) = task_id else {
            return Ok(());
        };
        self.write_logs_from_task(&task_id, work_dir, run_id).await
    }

    async fn write_logs_from_task(
        &self,
        task_id: &str,
        work_dir: &Path,
        run_id: &str,
    ) -> Result<()> {
        let url = format!("{}/tasks/{}", self.base_url, task_id);
        let resp = self
            .apply_bearer(self.client.get(&url), run_id, None)
            .send()
            .await
            .map_err(|e| WesError::Executor(format!("TES get task for logs: {}", e)))?;
        if !resp.status().is_success() {
            return Ok(());
        }
        let text = resp
            .text()
            .await
            .map_err(|e| WesError::Executor(e.to_string()))?;
        let task: TesTaskDetail = serde_json::from_str(&text).unwrap_or(TesTaskDetail {
            id: task_id.to_string(),
            state: None,
            logs: None,
        });
        self.write_logs_from_detail(work_dir, &task).await
    }

    async fn write_logs_from_detail(&self, work_dir: &Path, task: &TesTaskDetail) -> Result<()> {
        let Some(logs) = task.logs.as_ref() else {
            return Ok(());
        };
        let Some(entry) = logs.first() else {
            return Ok(());
        };
        if let Some(ref stdout) = entry.stdout {
            if !stdout.is_empty() {
                let _ = tokio::fs::write(work_dir.join("stdout.txt"), stdout).await;
            }
        }
        if let Some(ref stderr) = entry.stderr {
            if !stderr.is_empty() {
                let _ = tokio::fs::write(work_dir.join("stderr.txt"), stderr).await;
            }
        }
        Ok(())
    }
}

#[async_trait]
impl WorkflowExecutor for TesExecutorBackend {
    /// Ask the TES whether it is there. Nothing has to be installed on this host for a TES
    /// backend, so the only thing that can make it unusable is not answering.
    ///
    /// A TES cannot be asked which workflow languages it supports: its `service-info` extends
    /// the GA4GH structure with storage endpoints, not languages, because TES knows nothing of
    /// workflows. So the types come from the engine images configured here and the reachability
    /// from this call -- see WES-WORKFLOW-ENGINES.md.
    async fn unavailable_because(&self) -> Option<String> {
        if let Some((taken, verdict)) = self.reachable.read().ok().and_then(|g| g.clone()).as_ref()
        {
            if taken.elapsed() < REACHABILITY_CACHE {
                return verdict.clone();
            }
        }
        let url = format!("{}/service-info", self.base_url.trim_end_matches('/'));
        let verdict = match self
            .client
            .get(&url)
            .timeout(std::time::Duration::from_secs(5))
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => None,
            Ok(r) => Some(format!(
                "the TES backend at {} answered {} for service-info, so no workflow can be sent \
                 to it",
                self.base_url,
                r.status()
            )),
            Err(e) => Some(format!(
                "the TES backend at {} cannot be reached ({e}), so no workflow can be sent to it",
                self.base_url
            )),
        };
        if let Ok(mut g) = self.reachable.write() {
            *g = Some((std::time::Instant::now(), verdict.clone()));
        }
        verdict
    }

    /// `FERRUM_TES_ALLOWED_IMAGES` is the list of the TES in this gateway. With a TES elsewhere
    /// it is not set here, and that TES decides when the task arrives.
    fn type_unavailable_because(&self, workflow_type: &str) -> Option<String> {
        native_refusal(workflow_type).or_else(|| {
            ferrum_core::security::image_allowlist::image_refusal(&engine_image(workflow_type))
        })
    }

    fn supported_languages(&self) -> Vec<(String, Vec<String>)> {
        vec![
            (
                "Nextflow".to_string(),
                vec![
                    "22.10".to_string(),
                    "23.04".to_string(),
                    "24.10".to_string(),
                ],
            ),
            (
                "CWL".to_string(),
                vec!["1.0".to_string(), "1.1".to_string(), "1.2".to_string()],
            ),
            (
                "WDL".to_string(),
                vec!["1.0".to_string(), "1.1".to_string()],
            ),
            ("Snakemake".to_string(), vec!["7".to_string()]),
        ]
    }

    async fn submit(
        &self,
        run: &WesRun,
        work_dir: &Path,
        _log_sink: Option<Arc<crate::log_stream::LogSink>>,
    ) -> Result<ProcessHandle> {
        let body = build_tes_task_request(run, work_dir)?;
        let url = format!("{}/tasks", self.base_url);
        let run_id = run.run_id.clone();
        if let Some(ref bearer) = run.auth_bearer {
            self.run_to_bearer
                .write()
                .map_err(|e| WesError::Executor(format!("lock poisoned: {}", e)))?
                .insert(run_id.clone(), bearer.clone());
        }
        let resp = self
            .apply_bearer(
                self.client.post(&url).json(&body),
                &run_id,
                run.auth_bearer.as_deref(),
            )
            .send()
            .await
            .map_err(|e| WesError::Executor(format!("TES create task: {}", e)))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| WesError::Executor(e.to_string()))?;
        if !status.is_success() {
            return Err(WesError::Executor(format!(
                "TES returned {}: {}",
                status, text
            )));
        }
        let task: TesTaskResponse = serde_json::from_str(&text)
            .map_err(|e| WesError::Executor(format!("TES response parse: {}", e)))?;
        self.run_to_task
            .write()
            .map_err(|e| WesError::Executor(format!("lock poisoned: {}", e)))?
            .insert(run_id.clone(), task.id.clone());
        self.run_to_work_dir
            .write()
            .map_err(|e| WesError::Executor(format!("lock poisoned: {}", e)))?
            .insert(run_id.clone(), work_dir.to_path_buf());
        Ok(ProcessHandle { run_id })
    }

    async fn cancel(&self, handle: &ProcessHandle) -> Result<()> {
        let task_id = self
            .run_to_task
            .read()
            .map_err(|e| WesError::Executor(format!("lock poisoned: {}", e)))?
            .get(&handle.run_id)
            .cloned();
        if let Some(id) = task_id {
            // Ferrum TES router uses POST /tasks/{id}/cancel (see ferrum-tes `lib.rs`).
            let url = format!("{}/tasks/{}/cancel", self.base_url, id);
            let _ = self
                .apply_bearer(self.client.post(&url), &handle.run_id, None)
                .send()
                .await;
            self.run_to_task
                .write()
                .map_err(|e| WesError::Executor(format!("lock poisoned: {}", e)))?
                .remove(&handle.run_id);
            let _ = self
                .run_to_bearer
                .write()
                .map(|mut m| m.remove(&handle.run_id));
        }
        Ok(())
    }

    async fn poll_status(&self, handle: &ProcessHandle) -> Result<(RunState, Option<i32>)> {
        let run_id = &handle.run_id;
        let task_id = self
            .run_to_task
            .read()
            .map_err(|e| WesError::Executor(format!("lock poisoned: {}", e)))?
            .get(run_id)
            .cloned();
        let Some(id) = task_id else {
            return Ok((RunState::Unknown, None));
        };
        let url = format!("{}/tasks/{}", self.base_url, id);
        let resp = self
            .apply_bearer(self.client.get(&url), run_id, None)
            .send()
            .await
            .map_err(|e| WesError::Executor(format!("TES get task: {}", e)))?;
        if !resp.status().is_success() {
            return Ok((RunState::Unknown, None));
        }
        let text = resp
            .text()
            .await
            .map_err(|e| WesError::Executor(e.to_string()))?;
        let task: TesTaskDetail = serde_json::from_str(&text).unwrap_or(TesTaskDetail {
            id: id.clone(),
            state: Some("UNKNOWN".to_string()),
            logs: None,
        });
        let state = match task.state.as_deref().unwrap_or("UNKNOWN") {
            "QUEUED" => RunState::Queued,
            "INITIALIZING" => RunState::Initializing,
            "RUNNING" => RunState::Running,
            "PAUSED" => RunState::Paused,
            "COMPLETE" => RunState::Complete,
            "EXECUTOR_ERROR" => RunState::ExecutorError,
            "SYSTEM_ERROR" => RunState::SystemError,
            "CANCELED" | "CANCELING" => RunState::Canceled,
            _ => RunState::Unknown,
        };

        if state != RunState::Running
            && state != RunState::Queued
            && state != RunState::Initializing
            && state != RunState::Paused
            && state != RunState::Unknown
        {
            let work_dir = self
                .run_to_work_dir
                .read()
                .map_err(|e| WesError::Executor(format!("lock poisoned: {}", e)))?
                .get(run_id)
                .cloned();
            if let Some(work_dir) = work_dir {
                let _ = self.write_logs_from_detail(&work_dir, &task).await;
            }
            self.run_to_task
                .write()
                .map_err(|e| WesError::Executor(format!("lock poisoned: {}", e)))?
                .remove(run_id);
            let _ = self.run_to_bearer.write().map(|mut m| m.remove(run_id));
            self.run_to_work_dir
                .write()
                .map_err(|e| WesError::Executor(format!("lock poisoned: {}", e)))?
                .remove(run_id);
        }
        Ok((state, None))
    }
}

#[cfg(test)]
mod tests {
    use super::{legacy_executor_body, wdl_bash_launch_script};

    fn assert_hash_lookup_disabled(script: &str) {
        assert!(
            script.contains("enabled = false"),
            "Cromwell config must disable hash lookup: {script}"
        );
        assert!(
            !script.contains("method = \"local\""),
            "local hash lookup breaks name:tag@sha256 image refs: {script}"
        );
    }

    /// The lookup is off, so the image must be a Cromwell that can start a container without it.
    /// 92 and the 93 snapshot cannot; every WDL task over TES failed with them.
    #[test]
    fn cromwell_can_start_a_container_without_the_hash_lookup() {
        let tag = super::CROMWELL_IMAGE.rsplit(':').next().unwrap();
        assert_ne!(tag, "92");
        assert_ne!(tag, "93-0232cbd");
        let legacy = legacy_executor_body("wdl", "https://example.test/workflow.wdl");
        assert_eq!(legacy.image, super::CROMWELL_IMAGE);
    }

    #[test]
    fn wdl_launch_disables_local_hash_lookup() {
        assert_hash_lookup_disabled(&wdl_bash_launch_script());
        let legacy = legacy_executor_body("wdl", "https://example.test/workflow.wdl");
        assert_hash_lookup_disabled(&legacy.command.join("\n"));
    }

    /// Run the launch script with stub `curl` and `java`, and return the workflow
    /// argument Cromwell would have been given.
    fn cromwell_source_for(wdl: &str, url: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        std::fs::write(dir.path().join("served.wdl"), wdl).unwrap();
        for (name, body) in [
            // curl -fsSL URL -o FILE
            ("curl", "cp served.wdl \"$4\""),
            // java -Dconfig.file=X -jar JAR run SOURCE
            ("java", "printf '%s' \"$5\" > source.txt"),
        ] {
            let path = bin.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        let status = std::process::Command::new("bash")
            .args(["-c", &wdl_bash_launch_script()])
            .current_dir(dir.path())
            .env("PATH", path)
            .env("FERRUM_WES_WORKFLOW_URL", url)
            .env("FERRUM_WES_GATEWAY_BASE", "http://gateway:8080")
            .env_remove("FERRUM_TES_DOCKER_CLI")
            .env_remove("FERRUM_WES_HOST_RUN_DIR")
            .status()
            .unwrap();
        assert!(status.success());
        std::fs::read_to_string(dir.path().join("source.txt")).unwrap()
    }

    #[test]
    fn relative_imports_keep_the_url() {
        let url = "https://example.test/phb/workflows/main.wdl";
        for import in [
            "import \"../tasks/a.wdl\" as a",
            "import 'lib.wdl'",
            "  import \"sub/b.wdl\"",
        ] {
            let wdl = format!("version 1.0\n{import}\nworkflow w {{}}\n");
            assert_eq!(cromwell_source_for(&wdl, url), url, "{import}");
        }
    }

    #[test]
    fn a_gateway_path_becomes_a_full_url_for_imports() {
        let got = cromwell_source_for("import \"b.wdl\"\n", "/ga4gh/trs/v2/x/descriptor");
        assert_eq!(got, "http://gateway:8080/ga4gh/trs/v2/x/descriptor");
    }

    #[test]
    fn a_self_contained_wdl_still_runs_from_the_download() {
        for wdl in [
            "version 1.0\nworkflow w {}\n",
            "version 1.0\nimport \"https://example.test/lib.wdl\"\nworkflow w {}\n",
            "version 1.0\n# import \"../old.wdl\"\nworkflow w {}\n",
        ] {
            let got = cromwell_source_for(wdl, "https://example.test/main.wdl");
            assert_eq!(got, "workflow.wdl", "{wdl}");
        }
    }
}

#[cfg(test)]
mod tes_native_tests {
    //! Handing each process to TES, and refusing to pretend where it cannot work.

    use super::*;

    /// These tests set process-wide environment variables, which every thread in the test binary
    /// shares. Without this they raced each other and one would read another's setting -- which
    /// is how it first showed up. Each test that touches the environment takes this first.
    static ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Clears what these tests set, so a panic cannot leave a setting behind for the next one.
    fn clear_env() {
        for v in [
            ENV_TES_NATIVE,
            ENV_TES_INTERNAL_URL,
            "FERRUM_WES_TES_IMAGE_NEXTFLOW",
            "FERRUM_WES_TES_IMAGE_SNAKEMAKE",
            "FERRUM_WES_TES_IMAGE_CWL_TES",
        ] {
            std::env::remove_var(v);
        }
    }

    #[test]
    fn the_endpoint_loses_its_trailing_slash() {
        // nf-ga4gh does not normalise the URL: with a trailing slash every request fails.
        let config = nextflow_tes_config("http://tes.internal:8000/");
        assert!(
            config.contains("tes.endpoint = 'http://tes.internal:8000'"),
            "the slash survived: {config}"
        );
        assert!(config.contains("id 'nf-ga4gh'"), "no plugin: {config}");
        assert!(
            config.contains("process.executor = 'tes'"),
            "no tes executor: {config}"
        );
    }

    #[test]
    fn an_image_too_old_for_the_plugin_is_refused_with_what_to_do() {
        let refusal = nextflow_native_refusal("nextflow/nextflow:24.10.3")
            .expect("24.10.3 is older than the plugin needs");
        assert!(refusal.contains("25.10.0"), "{refusal}");
        assert!(
            refusal.contains("FERRUM_WES_TES_IMAGE_NEXTFLOW"),
            "the refusal should say what to set: {refusal}"
        );
    }

    #[test]
    fn a_new_enough_image_is_accepted() {
        assert_eq!(nextflow_native_refusal("nextflow/nextflow:25.10.0"), None);
        assert_eq!(nextflow_native_refusal("nextflow/nextflow:26.10.9"), None);
        assert_eq!(
            nextflow_native_refusal("nextflow/nextflow:26.12.0-edge"),
            None
        );
    }

    /// An operator who pinned something we cannot parse knows their image better than a string
    /// comparison here does, so it is left alone rather than refused.
    #[test]
    fn an_image_we_cannot_read_is_left_alone() {
        assert_eq!(nextflow_native_refusal("my-registry/nextflow:custom"), None);
        assert_eq!(nextflow_native_refusal("nextflow/nextflow"), None);
        assert_eq!(
            nextflow_image_is_new_enough("nextflow/nextflow:latest"),
            None
        );
    }

    #[test]
    fn the_boundary_is_where_the_plugin_says_it_is() {
        assert_eq!(nextflow_image_is_new_enough("x:25.09.9"), Some(false));
        assert_eq!(nextflow_image_is_new_enough("x:25.10.0"), Some(true));
        assert_eq!(nextflow_image_is_new_enough("x:24.12.0"), Some(false));
    }

    /// The refusal must reach the caller, not turn into a quiet fall-back to one big task.
    #[test]
    fn asking_for_native_with_an_old_image_refuses_the_run() {
        let _guard = ENV.lock().unwrap_or_else(|e| e.into_inner());
        clear_env();
        std::env::set_var(ENV_TES_NATIVE, "1");
        std::env::set_var("FERRUM_WES_TES_IMAGE_NEXTFLOW", "nextflow/nextflow:24.10.3");
        let run = crate::executor::WesRun {
            run_id: "run-native".into(),
            workflow_url: "https://example.org/wf.nf".into(),
            workflow_type: "nextflow".into(),
            workflow_type_version: "24.10".into(),
            workflow_params: serde_json::Value::Null,
            workflow_engine_params: serde_json::Value::Null,
            work_dir: None,
            auth_bearer: None,
        };
        let err = build_tes_task_request(&run, std::path::Path::new("/tmp"))
            .expect_err("an old image with native asked for must refuse");
        let err = err.to_string();
        assert!(err.contains("25.10.0"), "{err}");
        std::env::remove_var(ENV_TES_NATIVE);
        std::env::remove_var("FERRUM_WES_TES_IMAGE_NEXTFLOW");
    }

    #[test]
    fn a_snakemake_image_before_plugins_existed_is_refused() {
        let refusal = snakemake_native_refusal("snakemake/snakemake:v7.32.4")
            .expect("executor plugins begin at 8.0");
        assert!(refusal.contains("8.0"), "{refusal}");
        assert!(
            refusal.contains("FERRUM_WES_TES_IMAGE_SNAKEMAKE"),
            "the refusal should say what to set: {refusal}"
        );
        assert_eq!(
            snakemake_native_refusal("snakemake/snakemake:v9.27.2"),
            None
        );
    }

    /// The `v` in Snakemake's tags must not make the version unreadable, or the guard would
    /// silently pass every Snakemake image.
    #[test]
    fn a_leading_v_is_read_as_a_version() {
        assert_eq!(image_tag_at_least("x:v9.27.2", (8, 0)), Some(true));
        assert_eq!(image_tag_at_least("x:v7.32.4", (8, 0)), Some(false));
    }

    #[test]
    fn natively_snakemake_sends_its_jobs_to_tes() {
        let _guard = ENV.lock().unwrap_or_else(|e| e.into_inner());
        clear_env();
        std::env::set_var(ENV_TES_NATIVE, "1");
        std::env::set_var("FERRUM_WES_TES_INTERNAL_URL", "http://tes.internal:8000");
        let body = legacy_executor_body("snakemake", "https://example.org/Snakefile");
        let script = body.command.join("\n");
        std::env::remove_var(ENV_TES_NATIVE);
        std::env::remove_var("FERRUM_WES_TES_INTERNAL_URL");
        assert!(
            script.contains("--executor tes --tes-url http://tes.internal:8000"),
            "no TES executor: {script}"
        );
        assert!(
            !script.contains("--cores 1 -j1"),
            "one job at a time would defeat the point: {script}"
        );
    }

    #[test]
    fn cromwell_gets_the_tes_backend_with_the_path_its_docs_require() {
        let conf = cromwell_tes_backend("http://tes.internal:8000/");
        // Cromwell wants the tasks path in the endpoint; Nextflow's plugin appends its own.
        assert!(
            conf.contains(r#"endpoint = "http://tes.internal:8000/v1/tasks""#),
            "wrong endpoint: {conf}"
        );
        assert!(
            conf.contains("TesBackendLifecycleActorFactory"),
            "no TES backend: {conf}"
        );
        assert!(
            conf.contains(r#"default = "TES""#),
            "TES is defined but not the default: {conf}"
        );
        // Without this the defaults from Cromwell's own application.conf are gone.
        assert!(
            conf.contains(r#"include required(classpath("application"))"#),
            "the defaults are not included: {conf}"
        );
    }

    #[test]
    fn natively_the_wdl_launcher_replaces_the_local_backend() {
        let _guard = ENV.lock().unwrap_or_else(|e| e.into_inner());
        clear_env();
        std::env::set_var(ENV_TES_NATIVE, "1");
        std::env::set_var("FERRUM_WES_TES_INTERNAL_URL", "http://tes.internal:8000");
        let script = wdl_bash_launch_script();
        std::env::remove_var(ENV_TES_NATIVE);
        std::env::remove_var("FERRUM_WES_TES_INTERNAL_URL");
        assert!(
            script.contains("TesBackendLifecycleActorFactory"),
            "{script}"
        );
        assert!(
            !script.contains(r#"default = "Local""#),
            "the Local backend survived: {script}"
        );
        // TES decides how a task is containerised; a docker block from Cromwell would fight it.
        assert!(
            !script.contains("hash-lookup"),
            "the Docker block survived: {script}"
        );
        // The rest of the launcher has to be intact, or nothing runs at all.
        assert!(
            script.contains("-Dconfig.file=cromwell-tes.conf"),
            "{script}"
        );
        assert!(script.contains("curl -fsSL"), "{script}");
    }

    #[test]
    fn without_the_opt_in_the_wdl_launcher_is_untouched() {
        let _guard = ENV.lock().unwrap_or_else(|e| e.into_inner());
        clear_env();
        std::env::remove_var(ENV_TES_NATIVE);
        let script = wdl_bash_launch_script();
        assert!(script.contains(r#"default = "Local""#), "{script}");
        assert!(
            !script.contains("TesBackendLifecycleActorFactory"),
            "{script}"
        );
    }

    /// cwl-tes is not in the cwltool image and Ferrum names no default for it, so asking for
    /// native CWL without an image is a configuration error, not something to guess around.
    #[test]
    fn cwl_without_a_cwl_tes_image_is_refused_and_says_why() {
        let _guard = ENV.lock().unwrap_or_else(|e| e.into_inner());
        clear_env();
        std::env::remove_var("FERRUM_WES_TES_IMAGE_CWL_TES");
        let refusal = cwl_native_refusal().expect("no image named");
        assert!(
            refusal.contains("FERRUM_WES_TES_IMAGE_CWL_TES"),
            "{refusal}"
        );
        assert!(
            refusal.contains("cwl-tes") && refusal.contains("cwltool"),
            "the refusal should say the two tools are not the same: {refusal}"
        );
    }

    #[test]
    fn natively_cwl_uses_the_named_image_and_cwl_tes() {
        let _guard = ENV.lock().unwrap_or_else(|e| e.into_inner());
        clear_env();
        std::env::set_var(ENV_TES_NATIVE, "1");
        std::env::set_var("FERRUM_WES_TES_IMAGE_CWL_TES", "example.org/cwl-tes:0.3.0");
        std::env::set_var("FERRUM_WES_TES_INTERNAL_URL", "http://tes.internal:8000");
        let body = legacy_executor_body("cwl", "https://example.org/wf.cwl");
        std::env::remove_var(ENV_TES_NATIVE);
        std::env::remove_var("FERRUM_WES_TES_IMAGE_CWL_TES");
        std::env::remove_var("FERRUM_WES_TES_INTERNAL_URL");
        assert_eq!(body.image, "example.org/cwl-tes:0.3.0");
        let script = body.command.join("\n");
        assert!(
            script.contains("cwl-tes --tes http://tes.internal:8000"),
            "no cwl-tes call: {script}"
        );
    }

    #[test]
    fn without_the_opt_in_cwl_still_uses_cwltool() {
        let _guard = ENV.lock().unwrap_or_else(|e| e.into_inner());
        clear_env();
        std::env::remove_var(ENV_TES_NATIVE);
        let body = legacy_executor_body("cwl", "https://example.org/wf.cwl");
        assert!(body.image.contains("cwltool"), "{}", body.image);
        assert!(
            !body.command.join("\n").contains("cwl-tes"),
            "cwl-tes appeared without the opt-in"
        );
    }

    /// Without the opt-in the driver keeps running its processes itself, so nothing changes for
    /// a deployment that has not asked for this.
    #[test]
    fn without_the_opt_in_the_config_is_the_old_one() {
        let _guard = ENV.lock().unwrap_or_else(|e| e.into_inner());
        clear_env();
        std::env::remove_var(ENV_TES_NATIVE);
        let body = legacy_executor_body("nextflow", "https://example.org/wf.nf");
        let script = body.command.join("\n");
        assert!(
            script.contains("enabled = false"),
            "the old config is gone: {script}"
        );
        assert!(
            !script.contains("nf-ga4gh"),
            "the plugin appeared without the opt-in: {script}"
        );
    }
}
