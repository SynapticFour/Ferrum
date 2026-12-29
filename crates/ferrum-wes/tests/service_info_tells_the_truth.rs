// SPDX-License-Identifier: Apache-2.0
//! `service-info` must advertise only what this node can actually run.
//!
//! A client reads `workflow_type_versions` to decide what to submit. Until 2026-12-29 those
//! lists were fixed per executor, so every node promised Nextflow, CWL, Snakemake and WDL --
//! and no published Ferrum image carries a workflow engine at all, which is how a `full-infra`
//! node accepted a WDL run on 2026-12-28 and failed it afterwards. A promise a node cannot keep
//! is worse than a short list.
//!
//! These tests use the executors' own availability, so they say what this machine has rather
//! than asserting a fixed set: on a machine with none of the engines the advertised set is
//! empty, and on one with Nextflow it contains Nextflow. Either way, nothing is advertised that
//! `unavailable_because` has ruled out -- that is the invariant, and it holds anywhere.

use ferrum_wes::executor::WorkflowExecutor;
use ferrum_wes::executors::{cwltool::CwltoolExecutor, nextflow::NextflowExecutor};
use ferrum_wes::executors::{snakemake::SnakemakeExecutor, tes::TesExecutorBackend};

async fn advertised(exec: &dyn WorkflowExecutor) -> Vec<String> {
    if exec.unavailable_because().await.is_some() {
        return Vec::new();
    }
    exec.supported_languages()
        .into_iter()
        .map(|(n, _)| n)
        .collect()
}

#[tokio::test]
async fn an_engine_that_is_not_installed_is_not_advertised() {
    let engines: Vec<(&str, Box<dyn WorkflowExecutor>)> = vec![
        ("nextflow", Box::new(NextflowExecutor::new())),
        ("cwltool", Box::new(CwltoolExecutor::new())),
        ("snakemake", Box::new(SnakemakeExecutor::new())),
    ];
    for (program, exec) in engines {
        let present = std::env::var_os("PATH")
            .is_some_and(|paths| std::env::split_paths(&paths).any(|d| d.join(program).is_file()));
        let names = advertised(exec.as_ref()).await;
        if present {
            assert!(
                !names.is_empty(),
                "{program} is installed here but nothing was advertised"
            );
        } else {
            assert!(
                names.is_empty(),
                "{program} is not installed here, yet {names:?} was advertised"
            );
            let reason = exec.unavailable_because().await.expect("a reason");
            assert!(
                reason.contains(program),
                "the reason should name the program: {reason}"
            );
        }
    }
}

/// A TES backend runs the workflow somewhere else, so nothing has to be installed here. This is
/// the one executor whose languages are advertised on a node with no engine at all.
/// A TES backend needs nothing installed here, so a missing local engine must never rule it
/// out. What *can* rule it out is not answering, which is the next test.
#[tokio::test]
async fn a_tes_backend_is_not_ruled_out_by_a_missing_local_engine() {
    let tes = TesExecutorBackend::new("http://127.0.0.1:1/".to_string());
    let reason = tes
        .unavailable_because()
        .await
        .expect("nothing listens on port 1, so this must be unreachable");
    assert!(
        reason.contains("cannot be reached") || reason.contains("answered"),
        "the reason should be about reaching the TES, not about a local engine: {reason}"
    );
    assert!(
        !reason.contains("PATH"),
        "a TES backend must not be judged by what is installed here: {reason}"
    );
    assert!(
        !tes.supported_languages().is_empty(),
        "a TES backend knows the types it can send on"
    );
}

/// The verdict stands for a short while: service-info is read often enough that asking on every
/// request would be a cost of its own.
#[tokio::test]
async fn an_unreachable_tes_is_not_asked_again_at_once() {
    let tes = TesExecutorBackend::new("http://127.0.0.1:1/".to_string());
    let first = std::time::Instant::now();
    tes.unavailable_because().await;
    let cold = first.elapsed();
    let again = std::time::Instant::now();
    tes.unavailable_because().await;
    assert!(
        again.elapsed() * 2 < cold.max(std::time::Duration::from_millis(2)),
        "the second look took {:?} against {cold:?}: the verdict was not remembered",
        again.elapsed()
    );
}
