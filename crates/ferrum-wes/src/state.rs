// SPDX-License-Identifier: Apache-2.0
//! App state for WES.

use crate::checkpoint::CheckpointStore;
use crate::log_stream::LogStreamRegistry;
use crate::metrics::MetricsCollector;
use crate::multiqc::MultiQCRunner;
use crate::repo::WesRepo;
use crate::run_manager::RunManager;
use ferrum_core::Provenance;
use std::sync::Arc;

pub struct AppState {
    pub repo: Arc<WesRepo>,
    pub run_manager: Arc<RunManager>,
    pub log_registry: Arc<LogStreamRegistry>,
    /// When set, POST workflow metadata to this TRS base URL (e.g. http://localhost:8080/ga4gh/trs/v2) on run submit.
    pub trs_register_url: Option<String>,
    /// When set, record WES input/output provenance and serve GET /runs/{id}/provenance and GET /provenance/graph.
    pub provenance_store: Option<Arc<dyn Provenance>>,
    /// When set, collect run metrics and expose cost endpoints.
    pub metrics: Option<Arc<MetricsCollector>>,
    /// Set to true when the metrics sampling loop has been started (lazy init).
    pub metrics_sampler_started: Arc<std::sync::atomic::AtomicBool>,
    /// When set, run MultiQC after each completed run and ingest report into DRS.
    pub multiqc_runner: Option<Arc<MultiQCRunner>>,
    /// A08: Allowed workflow URL prefixes. Empty = allow all (subject to scheme check).
    pub allowed_workflow_sources: Vec<String>,
    /// When set, enable checkpoint/resume and cache stats/evict endpoints.
    pub checkpoint_store: Option<Arc<CheckpointStore>>,
    /// Workspace roles, ADS resource access and Solum consent for runs (ADR-043 hook;
    /// `ferrum-access`). Without one, workspaces grant nothing and no ADS or consent
    /// binding is checked.
    pub run_access: Option<Arc<dyn ferrum_core::RunAccessPolicy>>,
    /// Turns `drs://` URIs in `workflow_params` into URLs the engine fetches itself,
    /// under the submitter's own authorization (ADR-047). Without one, a `drs://` input
    /// is refused rather than passed to an engine that cannot open it -- which is what
    /// happened before this existed, while the documentation said otherwise.
    pub workflow_input_resolver: Option<Arc<dyn ferrum_core::WorkflowInputResolver>>,
    /// Where to hard-link a resolved input whose bytes are on this filesystem (ADR-048): the
    /// run work-directory base, so the link lands in this run's own `inputs/`. None when runs
    /// go to TES, which never sees this filesystem, and the resolver's own checks already make
    /// it None unless the operator declared the roots.
    pub workflow_input_link_base: Option<std::path::PathBuf>,
    /// Asked on POST /runs for warnings (reference mismatch, …), ADR-043.
    pub run_hooks: ferrum_core::RunHooks,
    /// When set (gateway + discovery), POST /runs may forward to a remote WES for federated compute pools.
    #[cfg(feature = "discovery")]
    pub federation_config: Option<Arc<ferrum_core::FerrumConfig>>,
}
