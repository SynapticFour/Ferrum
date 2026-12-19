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
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub reference_bases: Option<String>,
    pub alternate_bases: Option<String>,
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
