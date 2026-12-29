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

/// Cromwell 93 local hash lookup treats `name:tag@sha256:` as a digest-only
/// image, fails to find it, then cannot coerce `Containers` to `String`.
/// The WDL image reference is used as written. Ferrum-GA4GH-Demo#16.
fn wdl_bash_launch_script() -> String {
    WDL_BASH_LAUNCH_SCRIPT.replace(
        "TES_DOCKER_CLI_PATH_SETUP_PLACEHOLDER",
        TES_DOCKER_CLI_PATH_SETUP,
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

/// Shell launcher scripts: resolve relative TRS URLs, fetch descriptors, run engine with correct entrypoint.
/// CWL images are minimal and often lack `/bin/bash`; use POSIX `/bin/sh` there.
fn legacy_executor_body(workflow_type: &str, workflow_url: &str) -> TesExecutorBody {
    let env = legacy_task_env(workflow_url);

    match workflow_type.to_lowercase().as_str() {
        "nextflow" | "nxf" | "nfl" => shell_launcher(
            env_tes_image("FERRUM_WES_TES_IMAGE_NEXTFLOW", "nextflow/nextflow:24.10.3"),
            &format!(
                "{RESOLVE_URL_BASH}curl -fsSL \"$URL\" -o workflow.nf
printf '%s\\n' 'docker {{' '    enabled = false' '}}' > nextflow.config
exec nextflow run workflow.nf -ansi-log false
"
            ),
            env,
            false,
        ),
        "cwl" => shell_launcher(
            env_tes_image(
                "FERRUM_WES_TES_IMAGE_CWL",
                "quay.io/commonwl/cwltool:3.2.20260413085819",
            ),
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
        ),
        "wdl" => shell_launcher(
            env_tes_image(
                "FERRUM_WES_TES_IMAGE_WDL",
                "broadinstitute/cromwell:93-0232cbd",
            ),
            &wdl_bash_launch_script(),
            env,
            false,
        ),
        "snakemake" | "smk" => shell_launcher(
            env_tes_image(
                "FERRUM_WES_TES_IMAGE_SNAKEMAKE",
                "snakemake/snakemake:v7.32.4",
            ),
            &format!(
                "{RESOLVE_URL_BASH}wget -qO Snakefile \"$URL\"
exec /opt/conda/envs/snakemake/bin/snakemake --snakefile Snakefile --cores 1 -j1
"
            ),
            env,
            false,
        ),
        _ => shell_launcher(
            env_tes_image("FERRUM_WES_TES_IMAGE_DEFAULT", "alpine:3.20"),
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
            image: env_tes_image(
                "FERRUM_WES_TES_IMAGE_WDL",
                "broadinstitute/cromwell:93-0232cbd",
            ),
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
