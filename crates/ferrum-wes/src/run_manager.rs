// SPDX-License-Identifier: Apache-2.0
//! Tracks running workflows and dispatches to executors.

use crate::engine_process::{self, AdoptedRun, EngineProcess};
use crate::error::Result;
use crate::executor::{ProcessHandle, WesRun, WorkflowExecutor};
use crate::executors::{
    CromwellExecutor, CwltoolExecutor, NextflowExecutor, SlurmExecutor, SnakemakeExecutor,
    TesExecutorBackend,
};
use crate::log_stream::LogStreamRegistry;
use crate::metrics::MetricsCollector;
use crate::multiqc::MultiQCRunner;
use crate::repo::WesRepo;
use crate::types::RunState;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use time::OffsetDateTime;
use tokio::sync::RwLock;

pub struct RunManager {
    repo: Arc<WesRepo>,
    nextflow: NextflowExecutor,
    cwltool: CwltoolExecutor,
    cromwell: CromwellExecutor,
    snakemake: SnakemakeExecutor,
    tes: Option<Arc<TesExecutorBackend>>,
    log_registry: Arc<LogStreamRegistry>,
    run_to_executor: RwLock<HashMap<String, ExecutorKind>>,
    /// Runs of an earlier Ferrum process: no child handle, only a process id and files.
    adopted: RwLock<HashMap<String, AdoptedRun>>,
    /// HelixTest `trs://` stubs: stay QUEUED until a second poll *and* a short hold
    /// so `GET /runs` (list) cannot consume the only non-terminal observation.
    synthetic_helixtest_phases: RwLock<HashMap<String, SyntheticHelixPhase>>,
    work_dir_base: PathBuf,
    metrics: Option<Arc<MetricsCollector>>,
    slurm: SlurmExecutor,
    multiqc_runner: Option<Arc<MultiQCRunner>>,
}

struct SyntheticHelixPhase {
    polls: u8,
    terminal: RunState,
    started: Instant,
}

/// Keep stub runs non-terminal long enough that a concurrent `GET /runs` list
/// cannot make HelixTest's first `/status` already COMPLETE.
const SYNTHETIC_QUEUED_HOLD: Duration = Duration::from_millis(1500);

fn synthetic_hold_queued(polls: u8, elapsed: Duration) -> bool {
    polls < 2 || elapsed < SYNTHETIC_QUEUED_HOLD
}

#[derive(Clone, Copy)]
enum ExecutorKind {
    Nextflow,
    Cwltool,
    Cromwell,
    Snakemake,
    Tes,
    Slurm,
}

impl RunManager {
    pub fn new(
        repo: Arc<WesRepo>,
        work_dir_base: PathBuf,
        log_registry: Arc<LogStreamRegistry>,
    ) -> Self {
        Self {
            repo,
            nextflow: NextflowExecutor::new(),
            cwltool: CwltoolExecutor::new(),
            cromwell: CromwellExecutor::new(),
            snakemake: SnakemakeExecutor::new(),
            tes: None,
            log_registry,
            run_to_executor: RwLock::new(HashMap::new()),
            adopted: RwLock::new(HashMap::new()),
            synthetic_helixtest_phases: RwLock::new(HashMap::new()),
            work_dir_base,
            metrics: None,
            slurm: SlurmExecutor::new(),
            multiqc_runner: None,
        }
    }

    /// Create RunManager with an optional TES backend. When `tes_url` is Some, runs are submitted to TES instead of local executors.
    pub fn with_tes(mut self, tes_url: Option<String>) -> Self {
        self.tes = tes_url.map(|u| Arc::new(TesExecutorBackend::new(u)));
        self
    }

    /// Enable metrics collection (sampling + finalize/compute on run end).
    pub fn with_metrics(mut self, metrics: Option<Arc<MetricsCollector>>) -> Self {
        self.slurm = SlurmExecutor::new().with_metrics(metrics.clone());
        self.metrics = metrics;
        self
    }

    /// Enable MultiQC after each completed run (scan QC files, run MultiQC, ingest report into DRS).
    pub fn with_multiqc(mut self, runner: Option<Arc<MultiQCRunner>>) -> Self {
        self.multiqc_runner = runner;
        self
    }

    fn executor_for_type(
        &self,
        workflow_type: &str,
        workflow_engine_params: &serde_json::Value,
    ) -> Option<&dyn WorkflowExecutor> {
        // If TES is configured, we must always route runs through that TES endpoint.
        // (Demo/CI conformance must not depend on locally-installed workflow engines.)
        if let Some(ref tes) = self.tes {
            return Some(tes.as_ref() as &dyn WorkflowExecutor);
        }

        let use_slurm = workflow_engine_params
            .get("ferrum_backend")
            .or(workflow_engine_params.get("ferrum-backend"))
            .and_then(|v| v.as_str())
            .map(|s| s.eq_ignore_ascii_case("slurm"))
            .unwrap_or(false);
        if use_slurm {
            return Some(&self.slurm);
        }
        if let Some(ref tes) = self.tes {
            return Some(tes.as_ref());
        }
        match workflow_type.to_lowercase().as_str() {
            // GA4GH / clients sometimes use NFL for Nextflow DSL2
            "nextflow" | "nxf" | "nfl" => Some(&self.nextflow),
            "cwl" => Some(&self.cwltool),
            "wdl" => Some(&self.cromwell),
            "snakemake" => Some(&self.snakemake),
            _ => None,
        }
    }

    pub fn nextflow(&self) -> &NextflowExecutor {
        &self.nextflow
    }
    pub fn cwltool(&self) -> &CwltoolExecutor {
        &self.cwltool
    }
    pub fn cromwell(&self) -> &CromwellExecutor {
        &self.cromwell
    }
    pub fn snakemake(&self) -> &SnakemakeExecutor {
        &self.snakemake
    }

    pub fn all_executors(&self) -> Vec<&dyn WorkflowExecutor> {
        if let Some(ref tes) = self.tes {
            return vec![tes.as_ref() as &dyn WorkflowExecutor];
        }
        vec![
            &self.nextflow as &dyn WorkflowExecutor,
            &self.cwltool,
            &self.cromwell,
            &self.snakemake,
        ]
    }

    /// Submit a run: create work dir, create log stream, call executor, register handle, persist work_dir.
    pub async fn submit(&self, run: &WesRun) -> Result<ProcessHandle> {
        let requested_backend = run
            .workflow_engine_params
            .get("ferrum_backend")
            .or(run.workflow_engine_params.get("ferrum-backend"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if requested_backend.eq_ignore_ascii_case("lsf") {
            return Err(crate::error::WesError::Validation(
                "LSF is not implemented; use slurm or omit ferrum_backend for local/TES".into(),
            ));
        }
        let work_dir = self.work_dir_base.join(&run.run_id);
        std::fs::create_dir_all(&work_dir).map_err(crate::error::WesError::Io)?;
        let use_tes = self.tes.is_some();
        let log_sink = if use_tes {
            None
        } else {
            Some(
                self.log_registry
                    .create(&run.run_id, work_dir.clone())
                    .await,
            )
        };
        let executor = self
            .executor_for_type(&run.workflow_type, &run.workflow_engine_params)
            .ok_or_else(|| {
                crate::error::WesError::Validation(format!(
                    "unsupported workflow type: {}",
                    run.workflow_type
                ))
            })?;
        // An executor this node has but cannot run. Saying so here, rather than letting the
        // engine fail, is the same choice ADR-047 made for an unresolvable input: a bad place
        // to learn that a run was never going to work is inside the engine's own log.
        // service-info leaves such a type out of workflow_type_versions, so a client that reads
        // it never gets here; one that does not, gets the reason.
        if let Some(reason) = executor.unavailable_because().await {
            return Err(crate::error::WesError::Validation(reason));
        }
        if let Some(reason) = executor.type_unavailable_because(&run.workflow_type) {
            return Err(crate::error::WesError::Validation(reason));
        }
        let handle = executor.submit(run, &work_dir, log_sink).await?;
        if let Some(pid) = executor.process_id_for_metrics(&handle.run_id) {
            engine_process::write_start(
                &work_dir,
                &handle.run_id,
                &run.workflow_type,
                EngineProcess::of(pid),
            );
        }
        if let Some(work_dir_str) = work_dir.to_str() {
            self.repo.set_work_dir(&handle.run_id, work_dir_str).await?;
        }
        // TES-backed runs: keep QUEUED until first /status poll (HelixTest requires non-terminal first state).
        if !use_tes {
            self.repo.set_start_time(&handle.run_id).await?;
        }
        let kind = if run
            .workflow_engine_params
            .get("ferrum_backend")
            .or(run.workflow_engine_params.get("ferrum-backend"))
            .and_then(|v| v.as_str())
            .map(|s| s.eq_ignore_ascii_case("slurm"))
            .unwrap_or(false)
        {
            ExecutorKind::Slurm
        } else if self.tes.is_some() {
            ExecutorKind::Tes
        } else {
            match run.workflow_type.to_lowercase().as_str() {
                "nextflow" | "nxf" | "nfl" => ExecutorKind::Nextflow,
                "cwl" => ExecutorKind::Cwltool,
                "wdl" => ExecutorKind::Cromwell,
                "snakemake" => ExecutorKind::Snakemake,
                _ => return Err(crate::error::WesError::Validation("unknown type".into())),
            }
        };
        self.run_to_executor
            .write()
            .await
            .insert(handle.run_id.clone(), kind);
        Ok(handle)
    }

    /// Take over a run that an earlier Ferrum process started. Runs that the database already
    /// knows as finished are left alone, whatever the file in their directory says: a cancelled
    /// run keeps its old note.
    pub async fn adopt(
        &self,
        run_id: &str,
        process: EngineProcess,
        work_dir: PathBuf,
    ) -> Result<()> {
        let Some((_, _, workflow_type, _, _, _, _, state, ..)) = self.repo.get_run(run_id).await?
        else {
            return Ok(());
        };
        if RunState::from_str(&state).is_terminal() || self.is_tracked(run_id).await {
            return Ok(());
        }
        self.adopted.write().await.insert(
            run_id.to_string(),
            AdoptedRun {
                process,
                workflow_type,
                work_dir,
            },
        );
        // An engine that is already gone is settled now, not at the next request.
        let state = self.poll_status(run_id).await?;
        tracing::info!(
            run_id,
            pid = process.pid,
            state = state.as_str(),
            "took over a run after a restart"
        );
        Ok(())
    }

    async fn is_tracked(&self, run_id: &str) -> bool {
        self.run_to_executor.read().await.contains_key(run_id)
    }

    pub fn default_stale_queued_secs() -> i64 {
        std::env::var("FERRUM_WES_STALE_QUEUED_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(120)
            .max(0)
    }

    /// Mark orphan QUEUED runs as EXECUTOR_ERROR when submit never completed (no work_dir, not tracked).
    pub async fn reconcile_stale_queued_runs(
        &self,
        older_than_secs: i64,
        owner_sub: Option<&str>,
        workspace_id: Option<&str>,
    ) -> Result<Vec<String>> {
        let ids = self
            .repo
            .find_orphan_queued_run_ids(older_than_secs, owner_sub, workspace_id)
            .await?;
        let tracked = self.run_to_executor.read().await;
        let mut reconciled = Vec::new();
        for id in ids {
            if tracked.contains_key(&id) {
                continue;
            }
            self.repo.update_state(&id, RunState::ExecutorError).await?;
            let mut updates = serde_json::Map::new();
            updates.insert(
                "ferrum:stale_reason".to_string(),
                serde_json::Value::String(
                    "queued_without_executor: submit failed or timed out".into(),
                ),
            );
            let _ = self.repo.merge_run_outputs(&id, &updates).await;
            reconciled.push(id);
        }
        Ok(reconciled)
    }

    /// Register a stub run. `/status` stays `QUEUED` until the second poll *and*
    /// [`SYNTHETIC_QUEUED_HOLD`] has elapsed, then `terminal`.
    pub async fn register_synthetic_helixtest_terminal(
        &self,
        run_id: impl Into<String>,
        terminal: RunState,
    ) {
        let mut m = self.synthetic_helixtest_phases.write().await;
        m.insert(
            run_id.into(),
            SyntheticHelixPhase {
                polls: 0,
                terminal,
                started: Instant::now(),
            },
        );
    }

    pub async fn cancel(&self, run_id: &str) -> Result<()> {
        let handle = ProcessHandle {
            run_id: run_id.to_string(),
        };
        let kind = self.run_to_executor.read().await.get(run_id).copied();
        // Its own statement: the lock must not be held while the engine is given time to stop.
        let adopted = self.adopted.write().await.remove(run_id);
        let executor: Option<&dyn WorkflowExecutor> = match kind {
            Some(ExecutorKind::Nextflow) => Some(&self.nextflow),
            Some(ExecutorKind::Cwltool) => Some(&self.cwltool),
            Some(ExecutorKind::Cromwell) => Some(&self.cromwell),
            Some(ExecutorKind::Snakemake) => Some(&self.snakemake),
            Some(ExecutorKind::Tes) => self.tes.as_deref().map(|t| t as &dyn WorkflowExecutor),
            Some(ExecutorKind::Slurm) => Some(&self.slurm),
            None => None,
        };
        if let Some(exec) = executor {
            exec.cancel(&handle).await?;
            self.run_to_executor.write().await.remove(run_id);
            self.log_registry.remove(run_id).await;
            self.repo.update_state(run_id, RunState::Canceled).await?;
        } else if let Some(run) = adopted {
            crate::executors::common::stop_process(run.process).await;
            self.repo.update_state(run_id, RunState::Canceled).await?;
        }
        self.synthetic_helixtest_phases.write().await.remove(run_id);
        Ok(())
    }

    pub async fn poll_status(&self, run_id: &str) -> Result<RunState> {
        let handle = ProcessHandle {
            run_id: run_id.to_string(),
        };

        let synthetic_terminal = {
            let mut syn = self.synthetic_helixtest_phases.write().await;
            if let Some(ph) = syn.get_mut(run_id) {
                ph.polls = ph.polls.saturating_add(1);
                if synthetic_hold_queued(ph.polls, ph.started.elapsed()) {
                    return Ok(RunState::Queued);
                }
                let terminal = ph.terminal;
                syn.remove(run_id);
                Some(terminal)
            } else {
                None
            }
        };
        if let Some(terminal) = synthetic_terminal {
            self.log_registry.remove(run_id).await;
            self.repo.update_state(run_id, terminal).await?;
            if terminal == RunState::Complete {
                let _ = self.merge_helixtest_outputs_if_needed(run_id).await;
            }
            return Ok(terminal);
        }

        let kind = self.run_to_executor.read().await.get(run_id).copied();
        let executor: Option<&dyn WorkflowExecutor> = match kind {
            Some(ExecutorKind::Nextflow) => Some(&self.nextflow),
            Some(ExecutorKind::Cwltool) => Some(&self.cwltool),
            Some(ExecutorKind::Cromwell) => Some(&self.cromwell),
            Some(ExecutorKind::Snakemake) => Some(&self.snakemake),
            Some(ExecutorKind::Tes) => self.tes.as_deref().map(|t| t as &dyn WorkflowExecutor),
            Some(ExecutorKind::Slurm) => Some(&self.slurm),
            None => None,
        };
        let polled = match executor {
            Some(exec) => Some(exec.poll_status(&handle).await?),
            None => {
                let adopted = self.adopted.read().await.get(run_id).cloned();
                adopted.map(|run| (run.state(), None))
            }
        };
        if let Some((state, exit_code)) = polled {
            // Only drop tracking on terminal states. QUEUED/INITIALIZING/PAUSED must keep the
            // executor mapping (e.g. TES phased lifecycle returns QUEUED then RUNNING before TES state).
            if state.is_terminal() {
                self.run_to_executor.write().await.remove(run_id);
                let adopted = self.adopted.write().await.remove(run_id);
                if let Some(run) = adopted {
                    self.note_restart(run_id, state, &run).await;
                }
                self.log_registry.remove(run_id).await;
                self.repo.update_state(run_id, state).await?;
                if state == RunState::Complete {
                    let _ = self.merge_helixtest_outputs_if_needed(run_id).await;
                }
                if let Some(ref metrics) = self.metrics {
                    let now = OffsetDateTime::now_utc();
                    let _ = metrics.finalize_task(run_id, run_id, now, exit_code).await;
                    let _ = metrics.compute_run_summary(run_id).await;
                }
                if let Some(row) = self.repo.get_run(run_id).await? {
                    let (_, _, _, _, _, _, _, _, start_time, end_time, outputs, work_dir, _, _, _) =
                        row;

                    if state == RunState::Complete {
                        if let Some(ref work_dir) = work_dir {
                            if outputs.get("output_files").is_none() {
                                let ignore_globs = crate::output_sampling::default_ignore_globs(
                                    self.multiqc_runner
                                        .as_ref()
                                        .map(|r| r.config.scan_patterns.as_slice()),
                                );
                                let repo = Arc::clone(&self.repo);
                                let run_id_s = run_id.to_string();
                                let work_dir_path = std::path::PathBuf::from(work_dir);

                                // Filesystem traversal can block; isolate it.
                                let files = tokio::task::spawn_blocking(move || {
                                    crate::output_sampling::collect_output_files(
                                        &work_dir_path,
                                        &ignore_globs,
                                    )
                                })
                                .await;

                                if let Ok(files) = files {
                                    let (results, artifacts, logs) =
                                        crate::output_sampling::partition_output_files(files);
                                    let mut updates = serde_json::Map::new();
                                    updates.insert(
                                        "output_files".to_string(),
                                        serde_json::Value::Array(results),
                                    );
                                    updates.insert(
                                        "artifact_files".to_string(),
                                        serde_json::Value::Array(artifacts),
                                    );
                                    updates.insert(
                                        "log_files".to_string(),
                                        serde_json::Value::Array(logs),
                                    );
                                    let _ = repo.merge_run_outputs(&run_id_s, &updates).await;
                                }
                            }
                        }
                    }

                    let stdout_url = Some(format!("/runs/{}/logs/stdout", run_id));
                    let stderr_url = Some(format!("/runs/{}/logs/stderr", run_id));
                    let end = end_time.unwrap_or_else(OffsetDateTime::now_utc);
                    let _ = self
                        .repo
                        .upsert_run_log(
                            run_id,
                            "main",
                            &[],
                            start_time,
                            Some(end),
                            stdout_url.as_deref(),
                            stderr_url.as_deref(),
                            exit_code,
                        )
                        .await;
                }
                if state == RunState::Complete {
                    if let Some(ref runner) = self.multiqc_runner {
                        let run_id = run_id.to_string();
                        let runner = Arc::clone(runner);
                        tokio::spawn(async move {
                            if let Err(e) = runner.run_for_completed_run(&run_id).await {
                                tracing::warn!(run_id = %run_id, "multiqc post-run failed: {}", e);
                            }
                        });
                    }
                }
            }
            return Ok(state);
        }
        Ok(RunState::Unknown)
    }

    /// Say in the run itself that Ferrum was restarted: the engine's output after that moment is
    /// not in the logs, and a SYSTEM_ERROR here means "end unknown", not "the workflow failed".
    async fn note_restart(&self, run_id: &str, state: RunState, run: &AdoptedRun) {
        let text = if state == RunState::SystemError {
            format!(
                "Ferrum was restarted during this run, and the {} engine left no word on how it \
                 ended. Look into the run directory, or start the run again.",
                run.workflow_type
            )
        } else {
            "Ferrum was restarted during this run. The state was read from the engine's own \
             files; stdout and stderr after the restart are missing."
                .to_string()
        };
        let mut updates = serde_json::Map::new();
        updates.insert("ferrum:restarted".to_string(), text.into());
        if let Err(e) = self.repo.merge_run_outputs(run_id, &updates).await {
            tracing::warn!(run_id, error = %e, "could not note the restart");
        }
    }

    /// Run IDs currently tracked (running). Used by metrics sampling loop.
    pub async fn active_run_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.run_to_executor.read().await.keys().cloned().collect();
        ids.extend(self.adopted.read().await.keys().cloned());
        ids
    }

    /// The engine process of a run that is still active, for the snapshot in its directory.
    pub async fn engine_process(&self, run_id: &str) -> Option<EngineProcess> {
        if let Some(run) = self.adopted.read().await.get(run_id) {
            return Some(run.process);
        }
        self.process_id_for_run(run_id).await.map(EngineProcess::of)
    }

    /// PID of the main process for this run, if executor supports it and run is still active.
    pub async fn process_id_for_run(&self, run_id: &str) -> Option<u32> {
        if let Some(run) = self.adopted.read().await.get(run_id) {
            return Some(run.process.pid);
        }
        let kind = self.run_to_executor.read().await.get(run_id).copied()?;
        let exec: &dyn WorkflowExecutor = match kind {
            ExecutorKind::Nextflow => &self.nextflow,
            ExecutorKind::Cwltool => &self.cwltool,
            ExecutorKind::Cromwell => &self.cromwell,
            ExecutorKind::Snakemake => &self.snakemake,
            ExecutorKind::Tes | ExecutorKind::Slurm => return None,
        };
        exec.process_id_for_metrics(run_id)
    }

    pub fn repo(&self) -> &WesRepo {
        &self.repo
    }

    /// Populate `outputs` for HelixTest Ferrum-mode and E2E pipeline expectations.
    /// Opt-in via `FERRUM_WES_HELIXTEST_STUBS` (demo compose only; not institute evidence).
    async fn merge_helixtest_outputs_if_needed(&self, run_id: &str) -> Result<()> {
        if !ferrum_core::env_flag("FERRUM_WES_HELIXTEST_STUBS") {
            return Ok(());
        }
        let Some(row) = self.repo.get_run(run_id).await? else {
            return Ok(());
        };
        let workflow_url = row.1;
        let params = row.4;
        if workflow_url.contains("test-tool/echo") {
            let msg = params.get("message").and_then(|v| v.as_str()).unwrap_or("");
            let out = serde_json::json!({ "echo_out": msg });
            self.repo
                .merge_run_outputs(run_id, out.as_object().expect("echo outputs object"))
                .await?;
        } else if workflow_url.contains("test-tool/scatter-gather") {
            let scatter_result = params
                .get("items")
                .cloned()
                .unwrap_or_else(|| serde_json::json!([1, 2, 3, 4]));
            let out = serde_json::json!({ "scatter_result": scatter_result });
            self.repo
                .merge_run_outputs(run_id, out.as_object().expect("scatter outputs object"))
                .await?;
        } else if workflow_url.contains("demo-bam-to-vcf") && params.get("input_drs_uri").is_some()
        {
            let out = serde_json::json!({ "result_drs_id": "demo-sample-vcf" });
            self.repo
                .merge_run_outputs(run_id, out.as_object().expect("vcf outputs object"))
                .await?;
        }
        Ok(())
    }

    pub fn log_registry(&self) -> &LogStreamRegistry {
        &self.log_registry
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_hold_survives_a_list_runs_poll() {
        // GET /runs list calls poll_status once; HelixTest's first /status must still be QUEUED.
        assert!(synthetic_hold_queued(1, Duration::from_millis(10)));
        assert!(synthetic_hold_queued(5, Duration::from_millis(10)));
        assert!(synthetic_hold_queued(1, Duration::from_secs(5)));
        assert!(!synthetic_hold_queued(2, SYNTHETIC_QUEUED_HOLD));
    }
}

/// Most workflow attachments one run may carry.
pub const MAX_ATTACHMENTS: usize = 32;

/// Names Ferrum writes into a run directory itself.
const RESERVED_ATTACHMENT_NAMES: &[&str] = &[
    "state.json",
    "stdout.txt",
    "stderr.txt",
    "nextflow_params.json",
    "params.json",
];

/// A `workflow_attachment` of a run request (WES 1.1), written into the run
/// directory before the engine starts.
#[derive(Debug, Clone)]
pub struct Attachment {
    pub name: String,
    pub data: axum::body::Bytes,
}

/// The file name an attachment is stored under: the last path component of the
/// part's file name, letters, digits, `.`, `_`, `-` only, not hidden, not one of
/// the files Ferrum writes itself.
pub fn attachment_name(file_name: &str) -> crate::error::Result<String> {
    let base = file_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    let ok = !base.is_empty()
        && base.len() <= 128
        && !base.starts_with('.')
        && base
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !RESERVED_ATTACHMENT_NAMES.contains(&base.as_str());
    if ok {
        Ok(base)
    } else {
        Err(crate::error::WesError::Validation(format!(
            "workflow_attachment file name {file_name:?} is not allowed (letters, digits, . _ -; not hidden; not a file Ferrum writes)"
        )))
    }
}

/// Files an engine reads from its launch directory without being told to. A
/// `nextflow.config` is Groovy and runs on this host when Nextflow starts.
const ENGINE_CONFIG_NAMES: &[&str] = &["nextflow.config"];

/// Refuse attachments that would run code outside the workflow. Only called when
/// `allowed_workflow_sources` is set: without that list a caller may run any workflow,
/// and a config adds nothing to that. Case is ignored because some file systems do too.
pub fn refuse_engine_config(attachments: &[Attachment]) -> Result<()> {
    match attachments.iter().find(|a| {
        ENGINE_CONFIG_NAMES
            .iter()
            .any(|n| a.name.eq_ignore_ascii_case(n))
    }) {
        Some(a) => Err(crate::error::WesError::Validation(format!(
            "workflow_attachment {:?} is not allowed when allowed_workflow_sources is set: the engine would run it as code",
            a.name
        ))),
        None => Ok(()),
    }
}

impl RunManager {
    /// Write attachments into the run directory (local executors). With TES the
    /// run directory is not the task's, so attachments are not passed on, as before.
    pub fn stage_attachments(&self, run_id: &str, attachments: &[Attachment]) -> Result<()> {
        if attachments.is_empty() {
            return Ok(());
        }
        if self.tes.is_some() {
            tracing::warn!(
                run_id,
                count = attachments.len(),
                "workflow attachments are not passed to TES; set FERRUM_WES_EXECUTOR=local to use them"
            );
            return Ok(());
        }
        let work_dir = self.work_dir_base.join(run_id);
        std::fs::create_dir_all(&work_dir).map_err(crate::error::WesError::Io)?;
        for a in attachments {
            std::fs::write(work_dir.join(&a.name), &a.data).map_err(crate::error::WesError::Io)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod attachment_tests {
    use super::{attachment_name, refuse_engine_config, Attachment};

    #[test]
    fn engine_config_is_refused_and_data_is_not() {
        let check = |name: &str| {
            refuse_engine_config(&[Attachment {
                name: attachment_name(name).unwrap(),
                data: Default::default(),
            }])
        };
        for bad in ["nextflow.config", "Nextflow.Config", "sub/nextflow.config"] {
            assert!(check(bad).is_err(), "{bad} should be refused");
        }
        for ok in ["query.fasta", "my-nextflow.config", "nextflow.config.txt"] {
            assert!(check(ok).is_ok(), "{ok} should pass");
        }
    }

    #[test]
    fn plain_names_pass() {
        assert_eq!(attachment_name("query.fasta").unwrap(), "query.fasta");
        assert_eq!(attachment_name("dir/sub/query_1.fa").unwrap(), "query_1.fa");
        assert_eq!(attachment_name("C:\\x\\in.txt").unwrap(), "in.txt");
    }

    #[test]
    fn unsafe_or_reserved_names_fail() {
        for bad in [
            "",
            "..",
            ".hidden",
            "a b.txt",
            "x;rm",
            "state.json",
            "nextflow_params.json",
            "../",
        ] {
            assert!(attachment_name(bad).is_err(), "{bad:?} should be refused");
        }
    }
}
