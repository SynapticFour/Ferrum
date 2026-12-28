// SPDX-License-Identifier: Apache-2.0
//! Which WDL engine runs a workflow when WES starts it itself (local or Slurm), and how.
//!
//! Most published WDL collections are many files: a workflow imports its tasks by
//! relative path (`import "../../tasks/task_x.wdl"`). An engine can only follow those
//! imports from where the workflow came from, so it is always given the original
//! location (URL or path), never a lone copy.

use crate::error::{Result, WesError};
use std::path::{Path, PathBuf};

/// `cromwell` (default) or `miniwdl`.
pub const ENV_WDL_ENGINE: &str = "FERRUM_WES_WDL_ENGINE";
/// Absolute path of the Cromwell JAR. Required for Cromwell outside TES.
pub const ENV_CROMWELL_JAR: &str = "FERRUM_WES_CROMWELL_JAR";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WdlEngine {
    Cromwell { jar: PathBuf },
    Miniwdl,
}

impl WdlEngine {
    pub fn from_env() -> Result<Self> {
        Self::resolve(
            std::env::var(ENV_WDL_ENGINE).ok().as_deref(),
            std::env::var(ENV_CROMWELL_JAR).ok().as_deref(),
        )
    }

    /// The JAR has to be an absolute path. A relative one would be looked up in the run
    /// directory, where a caller's `workflow_attachment` files are written: an attachment
    /// named `cromwell.jar` would then run as code on this host.
    fn resolve(engine: Option<&str>, jar: Option<&str>) -> Result<Self> {
        let engine = engine.map(str::trim).unwrap_or("");
        if engine.eq_ignore_ascii_case("miniwdl") {
            return Ok(Self::Miniwdl);
        }
        if !engine.is_empty() && !engine.eq_ignore_ascii_case("cromwell") {
            return Err(WesError::Executor(format!(
                "{ENV_WDL_ENGINE}={engine:?} is not known; use cromwell or miniwdl"
            )));
        }
        let jar = PathBuf::from(jar.map(str::trim).unwrap_or(""));
        if !jar.is_absolute() {
            return Err(WesError::Executor(format!(
                "running WDL with Cromwell needs {ENV_CROMWELL_JAR} set to the absolute path of the Cromwell JAR (or set {ENV_WDL_ENGINE}=miniwdl)"
            )));
        }
        Ok(Self::Cromwell { jar })
    }

    /// Whether this engine can actually be run here.
    ///
    /// `resolve` only checks the name and that a Cromwell JAR path is absolute, and it runs
    /// when a workflow starts. So a node configured for miniwdl started happily and failed at
    /// the first run -- and no published Ferrum image contains a WDL engine at all, which is
    /// how 2026-12-28's `full-infra` surprise happened. Checked at startup instead.
    pub fn ensure_usable(&self) -> Result<()> {
        match self {
            Self::Miniwdl => {
                if on_path("miniwdl") {
                    Ok(())
                } else {
                    Err(WesError::Executor(format!(
                        "{ENV_WDL_ENGINE}=miniwdl, but miniwdl is not on PATH. No published \
                         Ferrum image carries a WDL engine: put one in the image or mount it in, \
                         or use {ENV_WDL_ENGINE}=cromwell with {ENV_CROMWELL_JAR}"
                    )))
                }
            }
            Self::Cromwell { jar } => {
                if !jar.is_file() {
                    return Err(WesError::Executor(format!(
                        "{ENV_CROMWELL_JAR}={} is not a file. No published Ferrum image carries \
                         a WDL engine: mount the Cromwell JAR in at that path",
                        jar.display()
                    )));
                }
                if !on_path("java") {
                    return Err(WesError::Executor(format!(
                        "{ENV_CROMWELL_JAR} is set but java is not on PATH. Cromwell needs a JRE; \
                         only the compute and wes image variants carry one"
                    )));
                }
                Ok(())
            }
        }
    }

    /// Program and arguments. `inputs` is the file [`write_inputs`] wrote.
    pub fn command(
        &self,
        workflow_url: &str,
        inputs: &Path,
        work_dir: &Path,
    ) -> Result<Vec<String>> {
        let workflow = super::common::engine_workflow_ref(workflow_url);
        if workflow.starts_with('-') {
            return Err(WesError::Validation(
                "workflow_url must not start with '-'".into(),
            ));
        }
        let inputs = inputs.display().to_string();
        Ok(match self {
            Self::Cromwell { jar } => vec![
                "java".into(),
                // Cromwell asks the registry for every image's digest first, which fails
                // without a network even when the image is present. The TES launcher turns
                // this off as well.
                "-Ddocker.hash-lookup.enabled=false".into(),
                "-jar".into(),
                jar.display().to_string(),
                "run".into(),
                workflow,
                "--inputs".into(),
                inputs,
            ],
            Self::Miniwdl => vec![
                "miniwdl".into(),
                "run".into(),
                workflow,
                "--input".into(),
                inputs,
                "--dir".into(),
                // The trailing `/.` makes miniwdl use this directory itself instead of a
                // timestamped one below it.
                format!("{}/.", work_dir.join("miniwdl").display()),
            ],
        })
    }
}

/// Write `workflow_params` to `inputs.json` in the run directory. No params is `{}`:
/// both engines refuse a file that holds `null`.
pub fn write_inputs(work_dir: &Path, params: &serde_json::Value) -> Result<PathBuf> {
    let path = work_dir.join("inputs.json");
    let json = if params.is_null() {
        "{}".to_string()
    } else {
        serde_json::to_string_pretty(params)
            .map_err(|e| WesError::Executor(format!("serialize workflow_params: {e}")))?
    };
    std::fs::write(&path, json).map_err(WesError::Io)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_and_jar_are_resolved() {
        let jar = Some("/opt/cromwell.jar");
        let cromwell = WdlEngine::Cromwell {
            jar: "/opt/cromwell.jar".into(),
        };
        assert_eq!(WdlEngine::resolve(None, jar).unwrap(), cromwell);
        assert_eq!(WdlEngine::resolve(Some("Cromwell"), jar).unwrap(), cromwell);
        assert_eq!(
            WdlEngine::resolve(Some(" miniwdl "), None).unwrap(),
            WdlEngine::Miniwdl
        );
        assert!(WdlEngine::resolve(Some("toil"), jar).is_err());
    }

    #[test]
    fn a_jar_from_the_run_directory_is_never_used() {
        for jar in [None, Some(""), Some("cromwell.jar"), Some("./cromwell.jar")] {
            let err = WdlEngine::resolve(None, jar).unwrap_err().to_string();
            assert!(err.contains(ENV_CROMWELL_JAR), "{jar:?}: {err}");
        }
    }

    #[test]
    fn the_engine_gets_the_original_location() {
        let work = Path::new("/runs/r1");
        let inputs = work.join("inputs.json");
        let url = "https://example.org/wf/workflows/main.wdl";
        let miniwdl = WdlEngine::Miniwdl.command(url, &inputs, work).unwrap();
        assert_eq!(miniwdl[..3], ["miniwdl", "run", url]);
        assert_eq!(miniwdl.last().unwrap(), "/runs/r1/miniwdl/.");

        let cromwell = WdlEngine::Cromwell {
            jar: "/opt/cromwell.jar".into(),
        };
        let from_file = cromwell
            .command("file:///opt/wf/workflows/main.wdl", &inputs, work)
            .unwrap();
        assert_eq!(from_file[5], "/opt/wf/workflows/main.wdl");
    }

    #[test]
    fn a_workflow_url_is_not_an_option() {
        let r = WdlEngine::Miniwdl.command("--cfg=/x", Path::new("i"), Path::new("w"));
        assert!(r.is_err());
    }

    #[test]
    fn missing_params_become_an_empty_object() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_inputs(dir.path(), &serde_json::Value::Null).unwrap();
        assert_eq!(std::fs::read_to_string(p).unwrap(), "{}");
    }
}

/// True if `program` is an executable file in a `PATH` directory.
fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| is_executable(&dir.join(program)))
    })
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Startup check: refuse to start rather than fail at the first run.
///
/// Only when the operator declared an intent by setting either variable. Unset, nothing is
/// promised about WDL and `resolve`'s run-time error already names the setting to set.
pub fn preflight() -> Result<()> {
    preflight_with(
        std::env::var(ENV_WDL_ENGINE).ok().as_deref(),
        std::env::var(ENV_CROMWELL_JAR).ok().as_deref(),
    )
}

/// The body of [`preflight`], without reading the environment, so tests do not race over it.
pub fn preflight_with(engine: Option<&str>, jar: Option<&str>) -> Result<()> {
    if engine.is_none() && jar.is_none() {
        return Ok(());
    }
    WdlEngine::resolve(engine, jar)?.ensure_usable()
}

#[cfg(test)]
mod preflight_tests {
    use super::*;

    /// Unset means nothing was promised about WDL, and a run-time error already names the
    /// setting. Starting must not be refused for a node that never asked for WDL.
    #[test]
    fn an_unconfigured_node_still_starts() {
        assert!(preflight_with(None, None).is_ok());
    }

    #[test]
    fn miniwdl_that_is_not_installed_stops_the_start() {
        let err = preflight_with(Some("miniwdl"), None)
            .expect_err("miniwdl is not on PATH in this test environment");
        let err = err.to_string();
        assert!(err.contains(ENV_WDL_ENGINE), "names no setting: {err}");
        assert!(err.contains("miniwdl"), "names no engine: {err}");
        assert!(
            err.contains("no published Ferrum image") || err.contains("No published Ferrum image"),
            "does not say where to get one: {err}"
        );
    }

    #[test]
    fn a_cromwell_jar_that_is_not_there_stops_the_start() {
        let missing = "/nonexistent/cromwell.jar";
        let err =
            preflight_with(Some("cromwell"), Some(missing)).expect_err("the JAR does not exist");
        let err = err.to_string();
        assert!(err.contains(ENV_CROMWELL_JAR), "names no setting: {err}");
        assert!(err.contains(missing), "names no path: {err}");
    }

    /// The old behaviour: an absolute path passed, whether or not anything was there.
    #[test]
    fn an_absolute_path_alone_is_no_longer_enough() {
        let dir = tempfile::tempdir().unwrap();
        let jar = dir.path().join("cromwell.jar");
        assert!(WdlEngine::resolve(Some("cromwell"), jar.to_str()).is_ok());
        assert!(
            preflight_with(Some("cromwell"), jar.to_str()).is_err(),
            "a JAR that is not there must stop the start"
        );
    }

    /// `on_path` must find something that is really there, or the checks above would pass
    /// for the wrong reason.
    #[test]
    fn on_path_finds_a_program_that_exists() {
        assert!(on_path("sh"), "sh was not found on PATH");
        assert!(
            !on_path("ferrum-no-such-program"),
            "found a program that does not exist"
        );
    }
}
