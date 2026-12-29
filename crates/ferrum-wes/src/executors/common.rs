// SPDX-License-Identifier: Apache-2.0
//! Shared helpers for executors.

use std::path::Path;
use std::time::Duration;

/// Sanitize path for use in command (no parent dir escape).
#[allow(dead_code)]
pub fn sanitize_work_dir(p: &Path) -> Option<std::path::PathBuf> {
    let canonical = p.canonicalize().ok()?;
    if canonical
        .components()
        .any(|c| c == std::path::Component::ParentDir)
    {
        return None;
    }
    Some(canonical)
}

/// Learned from Sapporo: cancel should attempt graceful shutdown first.
/// 1) Send SIGTERM (best-effort)
/// 2) Wait up to 30s
/// 3) Escalate to SIGKILL
pub async fn cancel_child_gracefully(mut child: tokio::process::Child) {
    // tokio::process::Child doesn't expose a SIGTERM-specific helper, so we send it
    // directly on Unix.
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        // SAFETY: `pid` is from `Child::id()` of a process this runtime spawned.
        // SIGTERM is a valid signal. We target the process, not a process group
        // (executors that need group kill should call `process_group(0)` at spawn).
        let _ = unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    }
    match tokio::time::timeout(Duration::from_secs(30), child.wait()).await {
        Ok(Ok(_)) => {}
        _ => {
            let _ = child.start_kill();
            let _ = child.wait().await;
        }
    }
}

/// The same for a process that is not a child of this one: a run taken over after a restart.
/// Nothing can be waited for, so its end is looked up.
pub async fn stop_process(process: crate::engine_process::EngineProcess) {
    let signal = |s: i32| {
        // The start time was just compared, so the number still belongs to the engine.
        if process.is_alive() {
            #[cfg(unix)]
            // SAFETY: a valid signal to one process id, checked in the line above.
            let _ = unsafe { libc::kill(process.pid as i32, s) };
            #[cfg(not(unix))]
            let _ = s;
        }
    };
    signal(15);
    for _ in 0..60 {
        if !process.is_alive() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    signal(9);
}

/// What a local engine is given for `workflow_url`: a `file:` URL becomes the
/// path (engines such as Nextflow do not read `file://` URLs); anything else is
/// passed on unchanged (https, a registry name, …).
pub fn engine_workflow_ref(workflow_url: &str) -> String {
    if let Some(rest) = workflow_url.strip_prefix("file://") {
        // file:///opt/x.nf and file://localhost/opt/x.nf
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        return rest.to_string();
    }
    if let Some(rest) = workflow_url.strip_prefix("file:") {
        return rest.to_string();
    }
    workflow_url.to_string()
}

/// True if `program` is an executable file in a `PATH` directory.
pub fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| {
            let path = dir.join(program);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::metadata(&path)
                    .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                    .unwrap_or(false)
            }
            #[cfg(not(unix))]
            {
                path.is_file()
            }
        })
    })
}

/// The same sentence for every engine, so an operator reading `service-info` tags or a refused
/// submission is told the same thing either way.
pub fn missing_program(program: &str, workflow_type: &str) -> String {
    format!(
        "{program} is not on PATH, so this node cannot run {workflow_type}. No published Ferrum \
         image carries a workflow engine; install it in the deployment or send runs to a TES \
         backend"
    )
}

#[cfg(test)]
mod engine_ref_tests {
    use super::engine_workflow_ref;

    #[test]
    fn file_urls_become_paths() {
        assert_eq!(
            engine_workflow_ref("file:///opt/wf/blast.nf"),
            "/opt/wf/blast.nf"
        );
        assert_eq!(
            engine_workflow_ref("file://localhost/opt/wf/blast.nf"),
            "/opt/wf/blast.nf"
        );
        assert_eq!(
            engine_workflow_ref("file:/opt/wf/blast.nf"),
            "/opt/wf/blast.nf"
        );
    }

    #[test]
    fn other_urls_unchanged() {
        assert_eq!(
            engine_workflow_ref("https://github.com/nf-core/rnaseq"),
            "https://github.com/nf-core/rnaseq"
        );
        assert_eq!(engine_workflow_ref("nf-core/rnaseq"), "nf-core/rnaseq");
    }
}
