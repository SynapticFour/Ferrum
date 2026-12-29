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

fn advertised(exec: &dyn WorkflowExecutor) -> Vec<String> {
    if exec.unavailable_because().is_some() {
        return Vec::new();
    }
    exec.supported_languages()
        .into_iter()
        .map(|(n, _)| n)
        .collect()
}

#[test]
fn an_engine_that_is_not_installed_is_not_advertised() {
    let engines: Vec<(&str, Box<dyn WorkflowExecutor>)> = vec![
        ("nextflow", Box::new(NextflowExecutor::new())),
        ("cwltool", Box::new(CwltoolExecutor::new())),
        ("snakemake", Box::new(SnakemakeExecutor::new())),
    ];
    for (program, exec) in engines {
        let present = std::env::var_os("PATH")
            .is_some_and(|paths| std::env::split_paths(&paths).any(|d| d.join(program).is_file()));
        let names = advertised(exec.as_ref());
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
            let reason = exec.unavailable_because().expect("a reason");
            assert!(
                reason.contains(program),
                "the reason should name the program: {reason}"
            );
        }
    }
}

/// A TES backend runs the workflow somewhere else, so nothing has to be installed here. This is
/// the one executor whose languages are advertised on a node with no engine at all.
#[test]
fn a_tes_backend_needs_nothing_on_this_host() {
    let tes = TesExecutorBackend::new("https://tes.example.org".to_string());
    assert_eq!(
        tes.unavailable_because(),
        None,
        "a TES backend must not be ruled out for a missing local engine"
    );
    assert!(
        !advertised(&tes).is_empty(),
        "a TES backend advertises the types it can send on"
    );
}
