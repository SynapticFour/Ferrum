// SPDX-License-Identifier: Apache-2.0
//! WDL executor: Cromwell (Java JAR) or miniwdl, see [`super::wdl`].

use crate::error::Result;
use crate::executor::{ProcessHandle, WesRun, WorkflowExecutor};
use crate::log_stream;
use crate::types::RunState;
use async_trait::async_trait;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::RwLock;

struct Tracker {
    child: tokio::process::Child,
}

#[derive(Default)]
pub struct CromwellExecutor {
    processes: RwLock<HashMap<String, Tracker>>,
}

impl CromwellExecutor {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl WorkflowExecutor for CromwellExecutor {
    fn supported_languages(&self) -> Vec<(String, Vec<String>)> {
        vec![(
            "WDL".to_string(),
            vec!["1.0".to_string(), "1.1".to_string(), "draft-2".to_string()],
        )]
    }

    /// WDL here means whichever engine the operator configured, so this asks that engine
    /// rather than looking for one fixed program: Cromwell needs its JAR and a JRE, miniwdl
    /// needs to be on PATH. Unconfigured, the default is Cromwell, which needs the JAR.
    async fn unavailable_because(&self) -> Option<String> {
        match super::wdl::WdlEngine::from_env() {
            Ok(engine) => engine.ensure_usable().err().map(|e| e.to_string()),
            Err(e) => Some(e.to_string()),
        }
    }

    async fn submit(
        &self,
        run: &WesRun,
        work_dir: &Path,
        log_sink: Option<Arc<log_stream::LogSink>>,
    ) -> Result<ProcessHandle> {
        let run_id = run.run_id.clone();
        let inputs = super::wdl::write_inputs(work_dir, &run.workflow_params)?;
        let argv =
            super::wdl::WdlEngine::from_env()?.command(&run.workflow_url, &inputs, work_dir)?;
        let mut cmd = tokio::process::Command::new(&argv[0]);
        cmd.args(&argv[1..])
            .current_dir(work_dir)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .map_err(|e| crate::error::WesError::Executor(format!("start {}: {}", argv[0], e)))?;
        if let Some(ref sink) = log_sink {
            log_stream::pipe_child_logs(child.stdout.take(), child.stderr.take(), Arc::clone(sink));
        }
        self.processes
            .write()
            .map_err(|e| crate::error::WesError::Executor(format!("lock poisoned: {}", e)))?
            .insert(run_id.clone(), Tracker { child });
        Ok(ProcessHandle { run_id })
    }

    async fn cancel(&self, handle: &ProcessHandle) -> Result<()> {
        let child = if let Some(t) = self
            .processes
            .write()
            .map_err(|e| crate::error::WesError::Executor(format!("lock poisoned: {}", e)))?
            .remove(&handle.run_id)
        {
            Some(t.child)
        } else {
            None
        };

        if let Some(child) = child {
            // Learned from Sapporo: SIGTERM -> wait -> SIGKILL.
            super::common::cancel_child_gracefully(child).await;
        }
        Ok(())
    }

    async fn poll_status(&self, handle: &ProcessHandle) -> Result<(RunState, Option<i32>)> {
        let mut guard = self
            .processes
            .write()
            .map_err(|e| crate::error::WesError::Executor(format!("lock poisoned: {}", e)))?;
        if let Some(t) = guard.get_mut(&handle.run_id) {
            match t.child.try_wait().map_err(crate::error::WesError::Io)? {
                Some(s) => {
                    let code = s.code();
                    guard.remove(&handle.run_id);
                    let state = if s.success() {
                        RunState::Complete
                    } else {
                        RunState::ExecutorError
                    };
                    return Ok((state, code));
                }
                None => return Ok((RunState::Running, None)),
            }
        }
        Ok((RunState::Unknown, None))
    }

    fn process_id_for_metrics(&self, run_id: &str) -> Option<u32> {
        self.processes
            .read()
            .ok()?
            .get(run_id)
            .and_then(|t| t.child.id())
    }
}
