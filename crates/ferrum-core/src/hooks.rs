// SPDX-License-Identifier: Apache-2.0
//! Hook traits standard crates call and extensions implement (ADR-043).
//!
//! A standard crate (for example `ferrum-drs`) calls the hooks it is given and
//! knows nothing about who implements them. With no hooks registered it behaves
//! as its specification alone. Cross-standard features (Beacon indexing of new
//! VCF objects, Outbreak Mode, residency audit, …) live in their own code and
//! plug in here, so the standard crate does not depend on them.
//!
//! Keep this module small: a hook is added when a standard crate needs it, not
//! in advance.

use async_trait::async_trait;
use std::sync::Arc;

/// A data object was created (by ingest, upload or registration).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectCreated {
    pub object_id: String,
    pub name: Option<String>,
    pub mime_type: Option<String>,
}

/// Reacts to object lifecycle events. Called after the object is committed;
/// implementations run their own work (spawn it if it is slow) and must not
/// fail the request that created the object.
#[async_trait]
pub trait ObjectEvents: Send + Sync {
    async fn object_created(&self, event: &ObjectCreated);
}

/// Registered object-event hooks, called in order.
#[derive(Clone, Default)]
pub struct ObjectEventHooks(Vec<Arc<dyn ObjectEvents>>);

impl ObjectEventHooks {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, hook: Arc<dyn ObjectEvents>) -> Self {
        self.0.push(hook);
        self
    }

    pub fn push(&mut self, hook: Arc<dyn ObjectEvents>) {
        self.0.push(hook);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub async fn object_created(&self, event: &ObjectCreated) {
        for hook in &self.0 {
            hook.object_created(event).await;
        }
    }
}

impl std::fmt::Debug for ObjectEventHooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ObjectEventHooks({} registered)", self.0.len())
    }
}

/// What a requester wants from an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectAccess {
    /// Object metadata (`GET /objects/{id}`, bundle contents, catalog).
    Metadata,
    /// Object bytes (`/access/*`, stream, view).
    Bytes,
}

/// May `auth` read `object_id`?
#[derive(Debug, Clone, Copy)]
pub struct ReadRequest<'a> {
    pub object_id: &'a str,
    pub access: ObjectAccess,
    pub auth: Option<&'a crate::AuthClaims>,
    /// Federated ADS base URL for dataset checks (today always `None`, see `federated_ads_base`).
    pub federated_ads_base: Option<&'a str>,
}

/// May `auth` create an object bound to `workspace_id`?
#[derive(Debug, Clone, Copy)]
pub struct CreateRequest<'a> {
    pub workspace_id: Option<&'a str>,
    pub auth: Option<&'a crate::AuthClaims>,
}

/// Why a policy refused, or that it could not decide.
#[derive(Debug)]
pub enum AccessDenied {
    /// No bearer token where one is required (401). Audited as `missing_bearer`.
    MissingBearer(String),
    /// Refused (403). `subject` is what the denial audit records.
    Forbidden {
        message: String,
        subject: Option<String>,
    },
    /// The check itself failed (database, upstream service): 500.
    Internal(anyhow::Error),
}

impl AccessDenied {
    /// 403 that the audit records without a subject.
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::Forbidden {
            message: message.into(),
            subject: None,
        }
    }

    /// 403 that the audit records with the requester's subject.
    pub fn forbidden_for(claims: &crate::AuthClaims, message: impl Into<String>) -> Self {
        Self::Forbidden {
            message: message.into(),
            subject: claims.sub().map(str::to_string),
        }
    }

    pub fn internal(e: impl Into<anyhow::Error>) -> Self {
        Self::Internal(e.into())
    }
}

/// Restricts who may read or create objects (workspaces, dataset grants,
/// Outbreak Mode, consent, …). Each policy only refuses; a request passes when
/// every registered policy lets it pass. Both checks default to "no objection".
#[async_trait]
pub trait AccessPolicy: Send + Sync {
    async fn check_read(&self, _req: &ReadRequest<'_>) -> Result<(), AccessDenied> {
        Ok(())
    }

    async fn check_create(&self, _req: &CreateRequest<'_>) -> Result<(), AccessDenied> {
        Ok(())
    }

    /// The team a new object of this caller belongs to, recorded with the object
    /// (owner isolation). `None`: this policy has no notion of teams.
    fn owner_team(&self, _claims: &crate::AuthClaims) -> Option<String> {
        None
    }
}

/// The byte-access decision for one object, as the DRS layer makes it.
///
/// Anything that hands out object bytes asks this, so that the answer is one answer.
/// htsget used to decide for itself and decided differently from DRS in three ways
/// (ADR-030's passport rule for unbound objects, what counts as bound, and the proxy
/// gate it sidestepped by inlining bytes); this trait exists so there is one
/// implementation to disagree with rather than two to keep in step. Implemented by
/// the DRS state and injected where it is needed, which keeps the byte-serving
/// crates free of a dependency on DRS itself.
#[async_trait]
pub trait ObjectByteAccess: Send + Sync {
    async fn check_object_bytes(
        &self,
        canonical_object_id: &str,
        auth: Option<&crate::AuthClaims>,
    ) -> Result<(), AccessDenied>;
}

/// A `drs://` workflow input, resolved to something a workflow engine can open.
#[derive(Debug, Clone)]
pub struct ResolvedWorkflowInput {
    /// URL the engine fetches. Short-lived where the backend can presign.
    pub url: String,
    /// The same bytes under an address that ends in the object's file name. `url` ends in a
    /// signature or a capability, and nf-core pipelines refuse an address that does not end in
    /// ".fastq.gz". None if the object has no name, or this node may not issue such a link.
    pub named_url: Option<String>,
    /// The object's size, where the catalogue knows it. CWL workflows ask for it to choose memory
    /// and disk, and cwltool does not know it for a file behind an address.
    pub size: Option<u64>,
    /// RFC3339 expiry of `url`, when it has one.
    pub expires_at: Option<String>,
    /// Where the object's bytes are on this host, when an engine sharing this filesystem may
    /// be given them directly (ADR-048). Set only after the authorization check, only for an
    /// unencrypted object on local storage, and only inside a root the operator declared. The
    /// caller hard-links it into the run's input directory; `url` always works and stays the
    /// fallback.
    pub local_path: Option<std::path::PathBuf>,
}

/// Why a `drs://` workflow input could not be turned into a URL.
#[derive(Debug)]
pub enum ResolveInputError {
    /// Not a `drs://` URI, or its host is not this node. Resolving a foreign DRS needs
    /// an outbound client with its own credentials and an allowlist of hosts; until that
    /// exists this is refused rather than passed through (ADR-047).
    NotThisHost(String),
    /// No object of that id here.
    NotFound(String),
    /// The submitter may not read these bytes. Carries the same refusal DRS and htsget
    /// give, because it comes from the same check.
    Denied(AccessDenied),
    /// Nothing safe to hand over. The stored access method is deliberately NOT used as a
    /// fallback -- its `headers` can carry an Authorization, and that credential would
    /// end up in the engine's configuration, its logs and its container.
    NoShareableUrl(String),
}

/// Turns a `drs://` URI in `workflow_params` into a URL an engine can open, under the
/// submitter's own authorization.
///
/// The documentation promised this for Nextflow, CWL, Snakemake and WDL; no code did it,
/// and WDL's own page said plainly that `drs://` reached Cromwell and miniwdl unchanged.
/// So a workflow could not read the objects stored beside it.
///
/// The authorization is the point. Without it, naming an object id in `workflow_params`
/// would have Ferrum fetch bytes for a caller who may not read them -- so this resolves
/// through `ObjectByteAccess`, the same check DRS `/stream` and an htsget ticket pass.
/// One policy, now three doors.
#[async_trait]
pub trait WorkflowInputResolver: Send + Sync {
    /// `run_id` is recorded in the capability a Crypt4GH object's URL carries, so a
    /// stream opened by an engine can be traced back to the run that asked for it.
    async fn resolve_drs_uri(
        &self,
        uri: &str,
        run_id: &str,
        auth: Option<&crate::AuthClaims>,
    ) -> std::result::Result<ResolvedWorkflowInput, ResolveInputError>;

    /// May this caller see that the object exists, and its name? For graphs of a run, which
    /// name the files it read and wrote. `false` unless the object store says otherwise.
    async fn object_visible(&self, _object_id: &str, _auth: Option<&crate::AuthClaims>) -> bool {
        false
    }
}

/// Registered access policies, checked in order; the first refusal wins.
#[derive(Clone, Default)]
pub struct AccessPolicies(Vec<Arc<dyn AccessPolicy>>);

impl AccessPolicies {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, policy: Arc<dyn AccessPolicy>) -> Self {
        self.0.push(policy);
        self
    }

    pub fn push(&mut self, policy: Arc<dyn AccessPolicy>) {
        self.0.push(policy);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub async fn check_read(&self, req: &ReadRequest<'_>) -> Result<(), AccessDenied> {
        for policy in &self.0 {
            policy.check_read(req).await?;
        }
        Ok(())
    }

    pub async fn check_create(&self, req: &CreateRequest<'_>) -> Result<(), AccessDenied> {
        for policy in &self.0 {
            policy.check_create(req).await?;
        }
        Ok(())
    }

    /// The first team a registered policy derives for this caller.
    pub fn owner_team(&self, claims: &crate::AuthClaims) -> Option<String> {
        self.0.iter().find_map(|p| p.owner_team(claims))
    }
}

impl std::fmt::Debug for AccessPolicies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AccessPolicies({} registered)", self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Recorder(Mutex<Vec<String>>);

    #[async_trait]
    impl ObjectEvents for Recorder {
        async fn object_created(&self, event: &ObjectCreated) {
            self.0.lock().unwrap().push(event.object_id.clone());
        }
    }

    struct Deny;

    #[async_trait]
    impl AccessPolicy for Deny {
        async fn check_read(&self, _req: &ReadRequest<'_>) -> Result<(), AccessDenied> {
            Err(AccessDenied::forbidden("no"))
        }
    }

    struct Pass;

    #[async_trait]
    impl AccessPolicy for Pass {}

    #[tokio::test]
    async fn access_policies_pass_when_none_registered_and_first_refusal_wins() {
        let read = ReadRequest {
            object_id: "o1",
            access: ObjectAccess::Bytes,
            auth: None,
            federated_ads_base: None,
        };
        let create = CreateRequest {
            workspace_id: Some("ws"),
            auth: None,
        };
        assert!(AccessPolicies::new().check_read(&read).await.is_ok());
        let p = AccessPolicies::new()
            .with(Arc::new(Pass))
            .with(Arc::new(Deny));
        assert!(matches!(
            p.check_read(&read).await,
            Err(AccessDenied::Forbidden { ref message, subject: None }) if message == "no"
        ));
        assert!(p.check_create(&create).await.is_ok());
    }

    #[tokio::test]
    async fn hooks_are_called_in_order_and_empty_is_a_no_op() {
        let ev = ObjectCreated {
            object_id: "o1".into(),
            name: Some("a.vcf".into()),
            mime_type: None,
        };
        ObjectEventHooks::new().object_created(&ev).await;

        let a = Arc::new(Recorder(Mutex::new(vec![])));
        let b = Arc::new(Recorder(Mutex::new(vec![])));
        let hooks = ObjectEventHooks::new().with(a.clone()).with(b.clone());
        hooks.object_created(&ev).await;
        assert_eq!(*a.0.lock().unwrap(), vec!["o1".to_string()]);
        assert_eq!(*b.0.lock().unwrap(), vec!["o1".to_string()]);
    }
}

/// A workflow run is about to be created (WES `POST /runs`).
#[derive(Debug, Clone, Copy)]
pub struct RunSubmission<'a> {
    /// `reference_genome` from the request, if any.
    pub reference_genome: Option<&'a str>,
    pub workflow_params: &'a serde_json::Value,
}

// A note returned with the new run id (WES `warnings`). It does not stop the run.
// The JSON shape and schema name are the ones Ferrum published as
// `ferrum_reference.WesReferenceWarning`; a doc comment here would add a
// description to the published OpenAPI documents, so this is a plain comment.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "openapi", schema(as = ferrum_reference::WesReferenceWarning))]
pub struct RunWarning {
    pub code: String,
    pub message: String,
    pub reference_used: String,
    pub suggested_alternatives: Vec<String>,
}

/// Looks at a run before it is created and may return warnings (for example
/// reference data that does not match the samples). A hook that fails is
/// logged and skipped: it must not stop the run.
#[async_trait]
pub trait RunSubmitHooks: Send + Sync {
    async fn warnings(&self, run: &RunSubmission<'_>) -> anyhow::Result<Vec<RunWarning>>;
}

/// Registered run-submission hooks, asked in order.
#[derive(Clone, Default)]
pub struct RunHooks(Vec<Arc<dyn RunSubmitHooks>>);

impl RunHooks {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, hook: Arc<dyn RunSubmitHooks>) -> Self {
        self.0.push(hook);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// All warnings of all hooks. `None` when there are none.
    pub async fn warnings(&self, run: &RunSubmission<'_>) -> Option<Vec<RunWarning>> {
        let mut out = Vec::new();
        for hook in &self.0 {
            match hook.warnings(run).await {
                Ok(w) => out.extend(w),
                Err(e) => tracing::warn!(error = %e, "run-submission hook failed; skipped"),
            }
        }
        (!out.is_empty()).then_some(out)
    }
}

impl std::fmt::Debug for RunHooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RunHooks({} registered)", self.0.len())
    }
}

// --- Beacon: reference data and federation (ADR-043 phase 3) ---------------------------

/// Reference genome id for a Beacon answer (`info.referenceGenome`). `ferrum-reference`
/// implements it; Beacon without one answers without a reference id.
#[async_trait]
pub trait ReferenceLookup: Send + Sync {
    /// The reference for an assembly id or, when none is given, an organism name.
    async fn reference_id(
        &self,
        assembly_id: Option<&str>,
        organism: Option<&str>,
    ) -> Option<String>;
}

/// A Beacon `g_variants` query as sent to federation peers (ADR-014).
#[derive(Debug, Clone, Default)]
pub struct BeaconQueryParams {
    pub assembly_id: Option<String>,
    pub reference_name: Option<String>,
    /// First value of Beacon v2 `start` (0-based).
    pub start: Option<i64>,
    /// First value of Beacon v2 `end`.
    pub end: Option<i64>,
    /// Second value of a bracket `start` (`start: [from, to]`).
    pub start_max: Option<i64>,
    /// Second value of a bracket `end` (`end: [from, to]`).
    pub end_max: Option<i64>,
    pub reference_bases: Option<String>,
    pub alternate_bases: Option<String>,
    /// Beacon v2 `variantType` (e.g. `EFO:0030067` or `DEL`).
    pub variant_type: Option<String>,
    pub granularity: Option<String>,
    pub organism: Option<String>,
    pub amr_gene: Option<String>,
    pub serotype: Option<String>,
    pub min_qscore: Option<f32>,
    /// Sample metadata filters (F1): inclusive collection-day range `YYYY-MM-DD`, ISO 3166-1
    /// alpha-2 country, host name or `NCBITaxon:<id>`, sample type.
    pub collection_date_from: Option<String>,
    pub collection_date_to: Option<String>,
    pub country: Option<String>,
    pub host: Option<String>,
    pub sample_type: Option<String>,
}

/// Local result combined with the peers' answers.
#[derive(Debug, Clone, Default)]
pub struct FederatedBeaconAnswer {
    pub exists: Option<bool>,
    pub count: Option<i64>,
    /// Goes to the response's `info.federation` (warnings, per-peer results).
    pub info: serde_json::Map<String, serde_json::Value>,
}

/// Fans a Beacon query out to peers. `ferrum-federation` implements it; Beacon without
/// one answers locally only.
#[async_trait]
pub trait BeaconFederation: Send + Sync {
    /// `None` when federation is switched off: the caller answers locally.
    async fn federate(
        &self,
        query: &BeaconQueryParams,
        local_exists: Option<bool>,
        local_count: Option<i64>,
        requester: Option<&str>,
    ) -> Option<FederatedBeaconAnswer>;
}

// --- Object catalog: htsget over DRS objects (ADR-043 phase 3) ---------------------------

/// Name and media type of a stored object.
#[derive(Debug, Clone, Default)]
pub struct CatalogObject {
    pub name: Option<String>,
    pub mime_type: Option<String>,
}

/// Where an object's bytes are.
#[derive(Debug, Clone)]
pub struct CatalogStorageRef {
    pub backend: String,
    pub key: String,
    /// Stored Crypt4GH-encrypted (ADR-041).
    pub encrypted: bool,
}

/// Read-only object lookups that services built on stored objects need (htsget).
/// `ferrum-drs` implements it for its repository; htsget needs no DRS crate.
#[async_trait]
pub trait ObjectCatalog: Send + Sync {
    /// Canonical id for an id, an alias or a `drs://` URI of this node.
    async fn resolve_id_or_uri(&self, id_or_uri: &str) -> crate::Result<Option<String>>;
    /// Canonical id for an id or alias.
    async fn resolve_id(&self, id_or_alias: &str) -> crate::Result<Option<String>>;
    async fn dataset_id(&self, object_id: &str) -> crate::Result<Option<String>>;
    async fn object(&self, object_id: &str) -> crate::Result<Option<CatalogObject>>;
    async fn storage_ref(&self, object_id: &str) -> crate::Result<Option<CatalogStorageRef>>;
    async fn metadata(&self, object_id: &str) -> crate::Result<Vec<(String, String)>>;
    /// Ids of objects with exactly this name (oldest first, at most 20).
    async fn ids_by_name(&self, name: &str) -> crate::Result<Vec<String>>;
    /// Crypt4GH key id the object was encrypted to, or `default_id`.
    async fn crypt4gh_key_id(&self, object_id: &str, default_id: &str) -> crate::Result<String>;
}

// --- Field sync (ADR-041 sync decision A) -------------------------------------------

/// Re-wraps the header of a Crypt4GH object for the hub's public key; the body is
/// copied unchanged (ADR-041, sync decision A). Implemented in `ferrum-crypt4gh`
/// (`HubRewrapper`); `ferrum-sync` calls it; neither depends on the other.
pub trait HubRewrap: Send + Sync {
    /// Key id the hub records for re-wrapped objects (its own node key id).
    fn hub_key_id(&self) -> &str;
    /// Write `src` (encrypted to this node's key `key_id`, `None` = master key) to
    /// `dest` with a header for the hub's key.
    fn rewrap(
        &self,
        src: &std::path::Path,
        key_id: Option<&str>,
        dest: &std::path::Path,
    ) -> std::io::Result<()>;
}

// --- Audit, power and Outbreak Mode (ADR-043 phase 3) ------------------------------------

/// One line of the data-residency audit, see [`AuditSink::append_all`].
#[derive(Debug, Clone, Copy)]
pub struct AuditEvent<'a> {
    pub event_type: &'a str,
    pub object_id: Option<&'a str>,
    pub requester: Option<&'a str>,
    pub destination: Option<&'a str>,
    pub data_left_node: bool,
    pub bytes_transferred: Option<i64>,
}

/// Data-residency audit (ADR-032): DRS and Beacon record who read, uploaded or sent what.
/// `ferrum-audit`'s `ResidencyAuditLog` implements it; without one nothing is recorded.
#[async_trait]
pub trait AuditSink: Send + Sync {
    /// Append one event and report a failure, for callers that must fail closed.
    #[allow(clippy::too_many_arguments)]
    async fn append(
        &self,
        event_type: &str,
        object_id: Option<&str>,
        requester: Option<&str>,
        destination: Option<&str>,
        data_left_node: bool,
        bytes_transferred: Option<i64>,
    ) -> crate::Result<()>;

    /// Append the events of one request, in their order, and report a failure.
    ///
    /// A log that every write has to queue for should write them in one step, all or none:
    /// that is what makes registering many files fast. This default writes one after another.
    async fn append_all(&self, events: &[AuditEvent<'_>]) -> crate::Result<()> {
        for e in events {
            self.append(
                e.event_type,
                e.object_id,
                e.requester,
                e.destination,
                e.data_left_node,
                e.bytes_transferred,
            )
            .await?;
        }
        Ok(())
    }

    /// Append one event. Failures are logged by the sink, never returned to the caller.
    #[allow(clippy::too_many_arguments)]
    async fn append_warn(
        &self,
        event_type: &str,
        object_id: Option<&str>,
        requester: Option<&str>,
        destination: Option<&str>,
        data_left_node: bool,
        bytes_transferred: Option<i64>,
    );
}

/// Why authorization was denied (ADR-032).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeniedReason {
    MissingBearer,
    InvalidToken,
    WrongAudience,
    Forbidden,
}

impl DeniedReason {
    pub fn as_str(self) -> &'static str {
        match self {
            DeniedReason::MissingBearer => "missing_bearer",
            DeniedReason::InvalidToken => "invalid_token",
            DeniedReason::WrongAudience => "wrong_audience",
            DeniedReason::Forbidden => "forbidden",
        }
    }
}

/// Records denied authorization attempts (ADR-032): rate-limited, never blocks the request.
/// `ferrum-audit`'s `DeniedAuditSink` implements it.
pub trait DeniedAccessSink: Send + Sync {
    fn record_spawn(
        self: Arc<Self>,
        reason: DeniedReason,
        subject: Option<String>,
        audience: Option<String>,
        raw_client_ip: Option<String>,
    );
}

/// Whether background work (indexing, checksums) may run now. `ferrum-power`'s
/// `BackgroundWorkGate` implements it from the node's power state.
pub trait BackgroundWork: Send + Sync {
    fn allows_background_work(&self) -> bool;
}

/// One identity of a requester, for matching `emergency_recipients`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecipientIdentity<'a> {
    /// Token issuer (`iss`). A domain entry matches its host or a subdomain.
    Issuer(&'a str),
    /// Subject (`sub`). Only an equal entry matches: anyone can choose a subject string.
    Subject(&'a str),
    /// A verified affiliation (`AffiliationAndRole` visa value or broker group), GA4GH form
    /// `role@institution`. A domain entry matches the institution or a subdomain of it.
    Affiliation(&'a str),
}

impl RecipientIdentity<'_> {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Issuer(s) | Self::Subject(s) | Self::Affiliation(s) => s,
        }
    }
}

/// Outbreak Mode emergency access for Beacon (ADR-015). `ferrum-outbreak`'s
/// `OutbreakService` implements it; without one Beacon applies dataset access only.
#[async_trait]
pub trait EmergencyAccess: Send + Sync {
    /// True when an active policy lets one of `identities` query `pathogen`. Each match
    /// is written to the Outbreak audit with `actor` and `summary`.
    async fn beacon_emergency(
        &self,
        actor: &str,
        identities: &[RecipientIdentity<'_>],
        pathogen: &str,
        summary: &str,
    ) -> bool;
}

// --- Provenance (ADR-043 phase 3) ---------------------------------------------------------

/// The provenance graph between DRS objects and WES runs. `ferrum-provenance`'s
/// `ProvenanceStore` (Postgres) implements it; without one nothing is recorded and the
/// provenance endpoints answer that it is not configured.
#[async_trait]
pub trait Provenance: Send + Sync {
    async fn record_wes_input(&self, run_id: &str, object_id: &str) -> crate::Result<()>;
    async fn record_wes_output(&self, run_id: &str, object_id: &str) -> crate::Result<()>;
    async fn record_derived_from(
        &self,
        from_object_id: &str,
        to_object_id: &str,
    ) -> crate::Result<()>;
    /// Record one upload as an ingest node with an `ingested` edge to the object (P2).
    /// A store that does not keep ingest nodes records nothing.
    async fn record_ingest(
        &self,
        _object_id: &str,
        _record: &crate::provenance::IngestRecord,
    ) -> crate::Result<()> {
        Ok(())
    }
    /// [`Self::record_ingest`] for all objects of one request. This default records one after
    /// another.
    async fn record_ingests(
        &self,
        records: &[(String, crate::provenance::IngestRecord)],
    ) -> crate::Result<()> {
        for (object_id, record) in records {
            self.record_ingest(object_id, record).await?;
        }
        Ok(())
    }
    async fn upstream(
        &self,
        object_id: &str,
        max_depth: u32,
    ) -> crate::Result<crate::provenance::ProvenanceGraph>;
    async fn downstream(
        &self,
        object_id: &str,
        max_depth: u32,
    ) -> crate::Result<crate::provenance::ProvenanceGraph>;
    async fn both(
        &self,
        object_id: &str,
        max_depth: u32,
    ) -> crate::Result<crate::provenance::ProvenanceGraph>;
    async fn run_lineage(&self, run_id: &str) -> crate::Result<crate::provenance::ProvenanceGraph>;
    /// Subgraph around a DRS object or (`root_type` `wes_run`) a WES run, `direction`
    /// `upstream`, `downstream` or `both`.
    async fn subgraph(
        &self,
        root_id: &str,
        root_type: &str,
        direction: &str,
        max_depth: u32,
    ) -> crate::Result<crate::provenance::ProvenanceGraph>;
}

// --- WES run access (ADR-043 phase 3) -------------------------------------------------------

/// What a run submission carries that access rules look at.
pub struct RunSubmitAccess<'a> {
    pub claims: Option<&'a crate::AuthClaims>,
    /// The run's `tags` (ADS resource ids, Solum consent binding, …).
    pub tags: &'a serde_json::Value,
}

/// Access rules for WES runs beyond owner and admin: workspace roles, ADS resource
/// access, Solum consent. `ferrum-access`'s `WesAccess` implements it. Without one,
/// WES grants nothing through workspaces and checks no ADS or consent binding.
#[async_trait]
pub trait RunAccessPolicy: Send + Sync {
    /// Refuse a submission; `Forbidden.message` is the 403 text.
    async fn check_submit(&self, req: &RunSubmitAccess<'_>) -> Result<(), AccessDenied>;
    /// Any role in the workspace (read runs, list a workspace's runs).
    async fn workspace_member(&self, workspace_id: &str, sub: &str) -> crate::Result<bool>;
    /// Editor or owner of the workspace (submit runs into it).
    async fn workspace_editor(&self, workspace_id: &str, sub: &str) -> crate::Result<bool>;
}

// --- Field operations ------------------------------------------------------------------

/// Opens the plaintext of a stored Crypt4GH object, for checks that compare it with
/// the DRS checksums (ADR-041: uploads are encrypted by default). Implemented in
/// `ferrum-crypt4gh` (`NodeKeyOpener`), called by `ferrum-ops`; neither depends on the other.
pub trait PlaintextOpener: Send + Sync {
    /// `key_id` is the key recorded on the object; `None` means the node master key.
    fn open(
        &self,
        path: &std::path::Path,
        key_id: Option<&str>,
    ) -> std::io::Result<Box<dyn std::io::Read + Send>>;
}

pub mod residency_node {
    //! Node identity and in-node compute reads for the residency audit (R1). Part of the
    //! residency audit hook (`AuditSink`), so it lives here and not in a module of its own
    //! (ADR-043 (1)).
    //!
    //! A compute reader on the same node (an execution gate or a TES worker) fetches DRS bytes
    //! over `/stream` like any client. Without a marker that read would be logged as
    //! `data_downloaded` with `data_left_node = true`, although the bytes never left the node.
    //! The reader proves it is the configured in-node consumer with a shared token
    //! (`[audit] compute_token_env`) and names its run in `X-Ferrum-Compute-Run`; the read is then
    //! logged as `compute_input_read` with `data_left_node = false` and destination `compute:<run>`.

    use sha2::{Digest, Sha256};
    use std::sync::RwLock;

    /// Header naming the compute run that reads the bytes.
    pub const COMPUTE_RUN_HEADER: &str = "x-ferrum-compute-run";
    /// Header carrying the shared in-node compute token.
    pub const COMPUTE_TOKEN_HEADER: &str = "x-ferrum-compute-token";
    /// Shortest token accepted (bytes); shorter values leave the feature off.
    pub const MIN_TOKEN_LEN: usize = 32;

    static COMPUTE_TOKEN: RwLock<Option<[u8; 32]>> = RwLock::new(None);
    static NODE: RwLock<Option<NodeIdentity>> = RwLock::new(None);

    /// What a node says about itself in a residency proof.
    #[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
    pub struct NodeIdentity {
        pub name: Option<String>,
        pub jurisdiction: Option<String>,
    }

    fn digest(s: &str) -> [u8; 32] {
        Sha256::digest(s.as_bytes()).into()
    }

    /// Set (or clear with `None`) the in-node compute token. Returns false and clears it when the
    /// token is shorter than [`MIN_TOKEN_LEN`].
    pub fn set_compute_token(token: Option<&str>) -> bool {
        let value = token
            .map(str::trim)
            .filter(|t| t.len() >= MIN_TOKEN_LEN)
            .map(digest);
        let ok = value.is_some();
        if let Ok(mut g) = COMPUTE_TOKEN.write() {
            *g = value;
        }
        ok
    }

    /// Read the token from the environment variable named in config and install it.
    pub fn install_compute_token_from_env(var: &str) -> bool {
        if var.trim().is_empty() {
            return set_compute_token(None);
        }
        let v = std::env::var(var).ok();
        let ok = set_compute_token(v.as_deref());
        if v.as_deref().is_some_and(|t| !t.trim().is_empty()) && !ok {
            tracing::warn!(
                "{var} is shorter than {MIN_TOKEN_LEN} characters; in-node compute reads are logged as downloads"
            );
        }
        ok
    }

    /// Whether in-node compute reads are configured.
    pub fn compute_token_configured() -> bool {
        COMPUTE_TOKEN.read().map(|g| g.is_some()).unwrap_or(false)
    }

    fn valid_run_id(run: &str) -> bool {
        !run.is_empty()
            && run.len() <= 128
            && run
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
    }

    /// The run id of a read made by the configured in-node compute reader, if `run` and `token`
    /// carry one. Any mismatch (no token configured, wrong token, malformed run) returns `None`,
    /// and the read is logged as an ordinary download.
    pub fn compute_read_run(run: Option<&str>, token: Option<&str>) -> Option<String> {
        let run = run?.trim();
        let token = token?.trim();
        let expected = (*COMPUTE_TOKEN.read().ok()?)?;
        // Compare digests: equal length, and a digest leaks nothing about the token.
        if digest(token) != expected || !valid_run_id(run) {
            return None;
        }
        Some(run.to_string())
    }

    /// Set the node identity shown in residency proofs.
    pub fn set_node_identity(name: Option<&str>, jurisdiction: Option<&str>) {
        let clean = |v: Option<&str>| v.map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        let id = NodeIdentity {
            name: clean(name),
            jurisdiction: clean(jurisdiction).map(|j| j.to_ascii_uppercase()),
        };
        if let Ok(mut g) = NODE.write() {
            *g = Some(id);
        }
    }

    /// The node identity shown in residency proofs (empty when not configured).
    pub fn node_identity() -> NodeIdentity {
        NODE.read().ok().and_then(|g| g.clone()).unwrap_or_default()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        // One test touches the process-wide state, so the cases run in order.
        #[test]
        fn compute_reads_need_the_configured_token_and_a_clean_run_id() {
            set_compute_token(None);
            assert!(!compute_token_configured());
            assert_eq!(
                compute_read_run(Some("run-1"), Some("x".repeat(40).as_str())),
                None
            );

            assert!(
                !set_compute_token(Some("short")),
                "short tokens leave it off"
            );
            assert!(!compute_token_configured());

            let token = "t".repeat(40);
            assert!(set_compute_token(Some(&token)));
            assert_eq!(
                compute_read_run(Some("tes:task-1"), Some(&token)),
                Some("tes:task-1".into())
            );
            assert_eq!(
                compute_read_run(Some("tes:task-1"), Some("u".repeat(40).as_str())),
                None
            );
            assert_eq!(compute_read_run(None, Some(&token)), None);
            assert_eq!(compute_read_run(Some("a b"), Some(&token)), None);
            assert_eq!(compute_read_run(Some(&"r".repeat(129)), Some(&token)), None);
            set_compute_token(None);

            set_node_identity(Some(" demo "), Some("de"));
            assert_eq!(
                node_identity(),
                NodeIdentity {
                    name: Some("demo".into()),
                    jurisdiction: Some("DE".into())
                }
            );
            set_node_identity(None, None);
            assert_eq!(node_identity(), NodeIdentity::default());
        }
    }
}
