// SPDX-License-Identifier: Apache-2.0
//! App state for WES.

use crate::checkpoint::CheckpointStore;
use crate::log_stream::LogStreamRegistry;
use crate::metrics::MetricsCollector;
use crate::multiqc::MultiQCRunner;
use crate::repo::WesRepo;
use crate::run_manager::RunManager;
use ferrum_core::{AdsIntrospectClient, ProvenanceStore, SolumConsentClient};
use std::sync::Arc;

pub struct AppState {
    pub repo: Arc<WesRepo>,
    pub run_manager: Arc<RunManager>,
    pub log_registry: Arc<LogStreamRegistry>,
    /// When set, POST workflow metadata to this TRS base URL (e.g. http://localhost:8080/ga4gh/trs/v2) on run submit.
    pub trs_register_url: Option<String>,
    /// When set, record WES input/output provenance and serve GET /runs/{id}/provenance and GET /provenance/graph.
    pub provenance_store: Option<Arc<ProvenanceStore>>,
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
    /// When set, enforce ADS introspection for runs tagged with ADS resource ids.
    pub ads_introspect: Option<Arc<AdsIntrospectClient>>,
    /// Optional Solum consent status client (H2.1 Teeth) for POST /runs.
    pub solum_consent: Option<Arc<SolumConsentClient>>,
    /// Asked on POST /runs for warnings (reference mismatch, …), ADR-043.
    pub run_hooks: ferrum_core::RunHooks,
    /// When set (gateway + discovery), POST /runs may forward to a remote WES for federated compute pools.
    #[cfg(feature = "discovery")]
    pub federation_config: Option<Arc<ferrum_core::FerrumConfig>>,
}
