// SPDX-License-Identifier: Apache-2.0
//! Runs that outlive the Ferrum process that started them.
//!
//! A local engine is a child process. When Ferrum is killed, the engine goes on, finishes, and
//! nobody notices: the run stayed RUNNING, and one more start made it SYSTEM_ERROR although the
//! results were there (found 2026-12-28). So the process is written down when it starts, a
//! restarted Ferrum watches it again, and the end is read from what the engine left on disk.

use crate::types::RunState;
use serde_json::json;
use std::path::{Path, PathBuf};
use sysinfo::{Pid, ProcessStatus, ProcessesToUpdate, System};

/// A process id alone is not enough: after a reboot, or in a new container, the same number
/// belongs to some other program. Its start time tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineProcess {
    pub pid: u32,
    /// Seconds since 1970, as the operating system reports it. `None` in files from v0.5.19 and
    /// earlier.
    pub started: Option<u64>,
}

impl EngineProcess {
    pub fn of(pid: u32) -> Self {
        Self {
            pid,
            started: start_time(pid),
        }
    }

    pub fn is_alive(&self) -> bool {
        match (start_time(self.pid), self.started) {
            (None, _) => false,
            (Some(now), Some(then)) => now == then,
            (Some(_), None) => true,
        }
    }
}

/// Start time of a running process. A finished one that nobody has collected yet counts as gone.
fn start_time(pid: u32) -> Option<u64> {
    let pid = Pid::from_u32(pid);
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::Some(&[pid]));
    sys.process(pid)
        .filter(|p| !matches!(p.status(), ProcessStatus::Zombie | ProcessStatus::Dead))
        .map(|p| p.start_time())
}

/// A run that an earlier Ferrum process started and this one watches.
#[derive(Debug, Clone)]
pub struct AdoptedRun {
    pub process: EngineProcess,
    pub workflow_type: String,
    pub work_dir: PathBuf,
}

impl AdoptedRun {
    /// `Running` while the engine lives, then what it left behind. An engine whose files do not
    /// tell how it ended is a SYSTEM_ERROR: guessing COMPLETE would be worse.
    pub fn state(&self) -> RunState {
        if self.process.is_alive() {
            return RunState::Running;
        }
        end_on_disk(&self.workflow_type, &self.work_dir).unwrap_or(RunState::SystemError)
    }
}

/// How a run ended, from the engine's own files. `None` when they do not say: Cromwell, cwltool
/// and Snakemake report the end only through the exit code, which went to a parent that is gone.
pub fn end_on_disk(workflow_type: &str, work_dir: &Path) -> Option<RunState> {
    match workflow_type.to_lowercase().as_str() {
        // miniwdl writes exactly one of the two, as its last step.
        "wdl" => {
            let dir = work_dir.join("miniwdl");
            if dir.join("outputs.json").is_file() {
                Some(RunState::Complete)
            } else if dir.join("error.json").is_file() {
                Some(RunState::ExecutorError)
            } else {
                None
            }
        }
        // One line per run: time, duration, name, status, ... The status is `-` until the end.
        "nextflow" | "nxf" | "nfl" => {
            let history = std::fs::read_to_string(work_dir.join(".nextflow/history")).ok()?;
            let last = history.lines().rfind(|l| !l.trim().is_empty())?;
            match last.split('\t').nth(3)?.trim() {
                "OK" => Some(RunState::Complete),
                "ERR" => Some(RunState::ExecutorError),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Written when the engine starts, not at the first status request: a run nobody asked about
/// must survive a restart too. The status handler replaces it with a fuller snapshot.
pub fn write_start(work_dir: &Path, run_id: &str, workflow_type: &str, process: EngineProcess) {
    let note = json!({
        "run_id": run_id,
        "state": RunState::Running.as_str(),
        "engine": workflow_type.to_lowercase(),
        "engine_pid": process.pid,
        "engine_started": process.started,
    });
    if let Err(e) = std::fs::write(work_dir.join("state.json"), note.to_string()) {
        tracing::warn!(run_id, error = %e, "could not note the engine process; a restart will not find this run");
    }
}

/// The process noted in a run directory, if there is one.
pub fn read_note(work_dir: &Path) -> Option<EngineProcess> {
    let note: serde_json::Value =
        serde_json::from_slice(&std::fs::read(work_dir.join("state.json")).ok()?).ok()?;
    Some(EngineProcess {
        pid: note.get("engine_pid")?.as_u64()?.try_into().ok()?,
        started: note.get("engine_started").and_then(|s| s.as_u64()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adopted(process: EngineProcess, workflow_type: &str, dir: &Path) -> AdoptedRun {
        AdoptedRun {
            process,
            workflow_type: workflow_type.into(),
            work_dir: dir.into(),
        }
    }

    fn gone() -> EngineProcess {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let process = EngineProcess {
            pid: child.id(),
            started: Some(1),
        };
        child.wait().unwrap();
        process
    }

    #[test]
    fn a_living_engine_is_running_whatever_is_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let process = EngineProcess::of(child.id());
        assert!(process.started.is_some());
        let run = adopted(process, "WDL", dir.path());
        assert_eq!(run.state(), RunState::Running);
        child.kill().unwrap();
        // Not collected yet: a zombie is not a running engine.
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(run.state(), RunState::SystemError);
        child.wait().unwrap();
    }

    #[test]
    fn a_reused_process_id_is_not_the_engine() {
        let me = EngineProcess::of(std::process::id());
        assert!(me.is_alive());
        let other = EngineProcess {
            started: me.started.map(|s| s - 100),
            ..me
        };
        assert!(!other.is_alive());
    }

    #[test]
    fn the_end_of_a_wdl_run_is_read_from_miniwdl() {
        let dir = tempfile::tempdir().unwrap();
        let run = adopted(gone(), "WDL", dir.path());
        assert_eq!(run.state(), RunState::SystemError, "no file, no claim");
        std::fs::create_dir(dir.path().join("miniwdl")).unwrap();
        std::fs::write(dir.path().join("miniwdl/error.json"), "{}").unwrap();
        assert_eq!(run.state(), RunState::ExecutorError);
        std::fs::remove_file(dir.path().join("miniwdl/error.json")).unwrap();
        std::fs::write(dir.path().join("miniwdl/outputs.json"), "{}").unwrap();
        assert_eq!(run.state(), RunState::Complete);
    }

    #[test]
    fn the_end_of_a_nextflow_run_is_the_last_line_of_its_history() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".nextflow")).unwrap();
        let line = |status: &str| {
            format!("2026-12-29 07:00:00\t2.1s\tsad_turing\t{status}\tabc\tuuid\tnextflow run x\n")
        };
        for (status, end) in [
            ("OK", Some(RunState::Complete)),
            ("ERR", Some(RunState::ExecutorError)),
            ("-", None),
        ] {
            std::fs::write(
                dir.path().join(".nextflow/history"),
                line("OK") + &line(status),
            )
            .unwrap();
            assert_eq!(end_on_disk("nextflow", dir.path()), end, "{status}");
        }
    }

    #[test]
    fn an_engine_that_leaves_no_word_is_not_called_complete() {
        let dir = tempfile::tempdir().unwrap();
        for engine in ["cwl", "snakemake"] {
            assert_eq!(end_on_disk(engine, dir.path()), None);
        }
    }

    #[test]
    fn the_note_can_be_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let me = EngineProcess::of(std::process::id());
        write_start(dir.path(), "r1", "WDL", me);
        assert_eq!(read_note(dir.path()), Some(me));
        // As v0.5.19 wrote it, and as a TES run leaves it.
        std::fs::write(dir.path().join("state.json"), r#"{"engine_pid": 7}"#).unwrap();
        assert_eq!(
            read_note(dir.path()),
            Some(EngineProcess {
                pid: 7,
                started: None
            })
        );
        std::fs::write(dir.path().join("state.json"), r#"{"engine_pid": null}"#).unwrap();
        assert_eq!(read_note(dir.path()), None);
    }
}
