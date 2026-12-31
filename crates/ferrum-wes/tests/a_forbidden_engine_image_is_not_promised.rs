// SPDX-License-Identifier: Apache-2.0
//! `FERRUM_TES_ALLOWED_IMAGES` names the images that may run. A node whose list lacks the image
//! that starts WDL runs must not offer WDL: on 2026-12-31 a v0.5.21 node did, and every such run
//! ended in a 500. One test in its own file, because it sets the environment of the process.

use ferrum_wes::executor::WorkflowExecutor;
use ferrum_wes::executors::tes::TesExecutorBackend;

#[test]
fn only_types_whose_engine_image_may_run_are_offered() {
    let tes = TesExecutorBackend::new("http://127.0.0.1:1/".to_string());
    let offered = || -> Vec<String> {
        tes.supported_languages()
            .into_iter()
            .map(|(name, _)| name)
            .filter(|name| tes.type_unavailable_because(name).is_none())
            .collect()
    };

    std::env::remove_var("FERRUM_TES_ALLOWED_IMAGES");
    assert_eq!(offered(), ["Nextflow", "CWL", "WDL", "Snakemake"]);

    std::env::set_var(
        "FERRUM_TES_ALLOWED_IMAGES",
        "alpine:3.20,nextflow/nextflow:24.10.3",
    );
    assert_eq!(offered(), ["Nextflow"]);
    let reason = tes.type_unavailable_because("wdl").expect("a reason");
    assert!(reason.contains("broadinstitute/cromwell"), "{reason}");

    // The operator's own engine image counts, not the default.
    std::env::set_var("FERRUM_WES_TES_IMAGE_WDL", "alpine:3.20");
    assert_eq!(offered(), ["Nextflow", "WDL"]);
}
