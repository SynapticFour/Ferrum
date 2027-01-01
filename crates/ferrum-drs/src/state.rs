// SPDX-License-Identifier: Apache-2.0
//! App state for DRS (repo, optional storage for ingest, optional S3 presigner, optional provenance).
//!
//! **Crypt4GH integration:** When `storage_references.is_encrypted = true`, bytes are stored in
//! Crypt4GH form. `GET /objects/{id}/stream` can decrypt server-side and stream **plaintext** when
//! `crypt4gh_decrypt_stream` is enabled and a node key is configured. `X-Crypt4GH-Public-Key`
//! on that route re-wraps the header instead. The gateway `Crypt4GHLayer` is not mounted:
//! this handler already chooses plaintext or rewrap.

use crate::presign::S3Presigner;
use crate::repo::DrsRepo;
use ferrum_core::{
    AccessPolicies, AuditSink, BackgroundWork, DeniedAccessSink, IngestConfig, ObjectEventHooks,
    PipelineConfig, Provenance,
};
use ferrum_storage::{BandwidthMonitor, ObjectStorage, TransferQueue};
use std::path::PathBuf;
use std::sync::Arc;

impl AppState {
    /// A state with every optional service off and every flag at its quietest setting,
    /// for tests and fixtures. Override what a test is about and leave the rest:
    ///
    /// ```ignore
    /// AppState { require_passport_for_bytes: true, ..AppState::for_tests(repo) }
    /// ```
    ///
    /// It is `pub` rather than `#[cfg(test)]` because the fixtures that need it live in
    /// other crates' integration tests (`ferrum-drs-policy`, `ferrum-drs-ext`,
    /// `ferrum-htsget`, `ferrum-gateway`), which a `cfg(test)` of this crate never
    /// reaches. A `fixtures` feature would be tidier but Cargo unifies features across a
    /// build graph, so enabling it in dev-dependencies would put this helper into the
    /// production build of anything that also depends on this crate.
    ///
    /// Why it exists: twenty-three fixtures each spelled out all twenty-one fields, so
    /// every new field broke every one of them at once -- `workflow_input_secret`
    /// (ADR-047) was the field that made the cost obvious.
    pub fn for_tests(repo: Arc<DrsRepo>) -> Self {
        Self {
            repo,
            storage: None,
            s3_presigner: None,
            provenance_store: None,
            crypt4gh_key_dir: None,
            crypt4gh_master_key_id: "node".into(),
            crypt4gh_decrypt_stream: false,
            ingest: Default::default(),
            object_storage_backend: "local".into(),
            bandwidth: None,
            transfer_queue: None,
            residency_audit: None,
            denied_audit: None,
            background_gate: None,
            ingest_require_auth: false,
            require_passport_for_bytes: false,
            require_sign_in_for_metadata: false,
            public_base_url: None,
            workflow_input_secret: None,
            workflow_input_local_roots: Vec::new(),
            metadata_store_enabled: false,
            pipeline: PipelineConfig::default(),
            object_events: Default::default(),
            access_policies: Default::default(),
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub repo: Arc<DrsRepo>,
    pub storage: Option<Arc<dyn ObjectStorage>>,
    /// When set, GET .../access/{access_id} for objects with storage_backend s3/minio returns a presigned URL.
    pub s3_presigner: Option<Arc<dyn S3Presigner>>,
    /// When set, provenance/lineage is recorded and GET /objects/{id}/provenance is available.
    pub provenance_store: Option<Arc<dyn Provenance>>,
    /// Directory with `{crypt4gh_master_key_id}.sec` for decrypting at-rest Crypt4GH objects on `/stream`.
    pub crypt4gh_key_dir: Option<PathBuf>,
    pub crypt4gh_master_key_id: String,
    /// When true, encrypted objects are decrypted when using `GET .../objects/{id}/stream`.
    pub crypt4gh_decrypt_stream: bool,
    /// Ingest API defaults and limits.
    pub ingest: IngestConfig,
    /// Value stored in `storage_references.storage_backend` for bytes written via ingest (e.g. `local`, `s3`).
    pub object_storage_backend: String,
    /// Rolling bandwidth estimation for adaptive chunk sizes and compression.
    pub bandwidth: Option<Arc<BandwidthMonitor>>,
    /// Large transfer deferral queue for VeryLow bandwidth links.
    pub transfer_queue: Option<Arc<TransferQueue>>,
    /// Append-only residency audit log (optional; set by gateway).
    pub residency_audit: Option<Arc<dyn AuditSink>>,
    /// ADR-032 sink for `authorization_denied` (missing_bearer / forbidden). Same rate limit as middleware.
    pub denied_audit: Option<Arc<dyn DeniedAccessSink>>,
    /// Solar/battery gate for pausing background checksum/index work (optional; set by gateway).
    pub background_gate: Option<Arc<dyn BackgroundWork>>,
    /// When true, ingest routes require collector/admin role (set by gateway from auth config).
    pub ingest_require_auth: bool,
    /// When true, `/stream` and `/access/*` require a Passport even for unbound objects (ADR-030).
    pub require_passport_for_bytes: bool,
    /// When true, names and details of unbound objects need a sign-in as well (ADR-049).
    /// Only together with `require_passport_for_bytes`.
    pub require_sign_in_for_metadata: bool,
    /// Base URL this node is reached at from outside, without a trailing slash
    /// (`FERRUM_PUBLIC_BASE_URL`, else `https://<drs hostname>`). A workflow input link
    /// is built from this: a node served over plain HTTP, or behind a proxy on another
    /// host or port, would otherwise hand the engine an `https://` URL it cannot open.
    pub public_base_url: Option<String>,
    /// Signs and checks the short-lived per-object capability a workflow engine carries
    /// for a `drs://` input (ADR-047, `drs.workflow_input_secret`). Unset, `drs://`
    /// inputs are refused; a capability is never accepted without it.
    pub workflow_input_secret: Option<String>,
    /// Storage roots a workflow input may be hard-linked from (ADR-048). Empty means never.
    pub workflow_input_local_roots: Vec<std::path::PathBuf>,
    /// When true, `/api/v1/metadata/*` is enabled (set by gateway from `[metadata_store]`).
    pub metadata_store_enabled: bool,
    /// Post-ingest QC / htsget automation (Phase 5).
    pub pipeline: PipelineConfig,
    /// Hooks called after an object is created (ADR-043), e.g. Beacon VCF indexing.
    pub object_events: ObjectEventHooks,
    /// Who may read or create objects (ADR-043): workspaces, dataset grants, Outbreak Mode,
    /// consent. Bound objects are refused when none is registered (fail closed).
    pub access_policies: AccessPolicies,
}
