// SPDX-License-Identifier: Apache-2.0
//! Ferrum core: config, database, errors, auth, GA4GH types, provenance.

pub mod ads;
pub mod api_paths;
pub mod auth;
pub mod clock;
pub mod config;
pub mod db;
pub mod denied_audit;
pub mod dialect;
pub mod disk;
mod durable;
#[cfg(feature = "openapi")]
pub mod openapi;
pub use durable::{
    publish_staged_file, stage_bytes_beside, stage_file_beside, sweep_stale_partials,
    STALE_PARTIAL_MAX_AGE,
};
pub mod edge_accounts;
pub mod error;
pub mod gisaid;
pub mod health;
pub mod io;
pub mod pool;
pub mod userinfo_visas;
#[cfg(feature = "libdeflate")]
pub use noodles_bgzf;
pub mod hooks;
pub mod ops;
pub mod organism;
pub mod outbreak;
pub mod pipeline;
pub mod power;
pub mod provenance;
pub mod residency;
pub mod security;
pub mod solum_consent;
pub mod ssrf;
pub mod sync_export;
pub mod sync_push;
pub mod sync_queue;
pub mod timefmt;
pub mod types;
pub mod workspace;

pub use ads::{AdsIntrospectClient, AdsIntrospectError};
pub use api_paths::{mount_service, ServiceRouters};
pub use auth::{
    auth_layer, auth_middleware, auth_middleware_with_config, require_auth_enabled,
    require_auth_from_env_or, require_passport_for_bytes_from_env_or, set_require_auth_runtime,
    warm_jwks_cache, AuthClaims, AuthMiddlewareConfig, PassportClaims, RevocationCheck,
    RevokedTokensChecker, VisaObject,
};
pub use clock::{clock_status, ClockStatus, DEFAULT_MAX_SKEW_SECS, DEFAULT_NTP_HOST};
pub use config::{
    crypt4gh_key_dir, crypt4gh_key_dir_for, default_bind_for_profile, AfricaProfile,
    AggregateStrategy, AppConfig, AuditConfig, AuthConfig, AuthMode, BandwidthConfig,
    DatabaseConfig, DiscoveryConfig, DrsConfig, DrsIsolationConfig, DrsIsolationMode, EmailConfig,
    EncryptionConfig, FederationConfig, FerrumConfig, FerrumPeerConfig, IngestConfig,
    MetadataStoreConfig, MultiQCConfig, OperationsConfig, OutbreakConfig, OutbreakPolicy,
    PowerConfig, PricingConfig, PricingTier, SecurityConfig, ServicesConfig, SolumConfig,
    StorageConfig, SyncConfig, WesServiceConfig, DEFAULT_BIND, EDGE_DEFAULT_BIND,
};
pub use db::DatabasePool;
pub use denied_audit::{
    minimize_client_ip, record_authorization_denied, ClientIpMode, DeniedAuditSink,
    DeniedRateLimiter, DeniedReason, EVENT_AUTHORIZATION_DENIED,
};
pub use dialect::{
    chromosomes_json, empty_json_array, now, sql_alias_lookup, sql_beacon_variant_count_coord,
    sql_beacon_variant_count_exact, sql_beacon_variant_exists_coord,
    sql_beacon_variant_exists_exact, sql_beacon_variant_match_ids, sql_ingest_job_failed,
    sql_ingest_job_succeeded, sql_insert_access_method, sql_insert_drs_object,
    sql_list_bundle_contents_page, sql_list_objects, sql_pathogen_count, sql_pathogen_exists,
    sql_update_drs_object,
};
pub use edge_accounts::{
    create_account, list_accounts, mint_local_token, normalize_role, verify_account_pin,
    visa_for_role, EdgeOperatorAccount, ROLE_ANALYST, ROLE_COLLECTOR, ROLE_SYNC_OPERATOR,
};
pub use error::{FerrumError, Result};
pub use gisaid::{missing_gisaid_fields, validate_gisaid_metadata, GISAID_REQUIRED_FIELDS};
pub use health::{health_router, set_health_clock_config, set_health_data_path};
pub use hooks::{
    AccessDenied, AccessPolicies, AccessPolicy, BeaconFederation, BeaconQueryParams, CatalogObject,
    CatalogStorageRef, CreateRequest, FederatedBeaconAnswer, ObjectAccess, ObjectCatalog,
    ObjectCreated, ObjectEventHooks, ObjectEvents, ReadRequest, ReferenceLookup, RunHooks,
    RunSubmission, RunSubmitHooks, RunWarning,
};
pub use ops::{
    create_field_backup, resolve_sqlite_path, restore_field_backup, verify_local_checksums,
    BackupManifest, IntegrityReport, PlaintextOpener,
};
pub use organism::{
    normalize_organism, organism_key, organisms_match, parse_taxon_id, OrganismFilter,
};
pub use outbreak::{
    build_gisaid_package, ActivateRequest, ActivationView, ApproveDownloadRequest,
    DeactivateRequest, DownloadApprovalView, EmergencyMatch, GisaidEntry, OutbreakAuditView,
    OutbreakService, PathogenPackageRow, RecipientIdentity,
};
pub use pipeline::{
    classify_htsget_file, is_htsget_supported, is_vcf_like, HtsgetFileKind, PipelineConfig,
};
pub use pool::{postgres_pool_from_config, DbDialect, FerrumPool};
pub use power::{
    allows_background_work, checkpoint_path, default_power_monitor, max_concurrent_requests,
    parse_power_status_json, power_monitor_for, resolve_power_mode, write_emergency_checkpoint,
    AcpiPowerMonitor, BackgroundWorkGate, FerrumPowerMode, FilePowerMonitor, FilePowerReading,
    LinuxPowerMonitor, MacOsPowerMonitor, PowerLevel, PowerMonitor, PowerSource, StubPowerMonitor,
};
pub use provenance::{
    EdgeType, NodeType, ProvenanceEdge, ProvenanceGraph, ProvenanceNode, ProvenanceStore,
};
pub use residency::{
    last_transaction_id, residency_delete_blocked, verify_chain, ResidencyAuditEntry,
    ResidencyAuditLog, ResidencyAuditQueryResult, ResidencyVerifyResult, GENESIS_HASH,
};
pub use security::{
    safe_join, validate_drs_name, validate_object_key, ResourceAuthorizer, SecurityEvent,
    SecurityEventLogger,
};
pub use solum_consent::{
    enforce_solum_consent, SolumConsentClient, SolumConsentError, SolumConsentStatus,
    SOLUM_SIDECAR_TOKEN_HEADER,
};
pub use ssrf::{
    is_private_ip, validate_url_ssrf, validate_url_ssrf_resolved, SafeHttpClient, SsrfPolicy,
};
pub use sync_export::{build_sneakernet_bundle, resolve_objects_root, SneakernetManifest};
pub use sync_push::{push_pending_items, HubRewrap, PushItemResult, PushOptions};
pub use sync_queue::{
    consent_allows_sync, enqueue_all_local, enqueue_object, hub_push_error_message,
    list_local_object_ids, list_pending_for_target, list_queue_items, load_metadata_document,
    load_object_sync_info, mark_completed, mark_failed, mark_in_progress, normalize_target_url,
    submission_passes_policy, SyncObjectInfo, SyncQueueItem, STATE_COMPLETED, STATE_FAILED,
    STATE_IN_PROGRESS, STATE_PENDING,
};
pub use types::{
    AccessMethod, AccessType, AccessUrl, Checksum, DrsObject, Organization, ServiceInfo,
    ServiceType,
};
pub use workspace::{get_workspace_member_role, is_workspace_editor_or_owner, is_workspace_member};

/// True when `name` is set to `1`, `true`, `yes`, or `on` (case-insensitive).
/// Unset or any other value is false. Use this for explicit opt-in of demo/stub behaviour.
pub fn env_flag(name: &str) -> bool {
    std::env::var(name)
        .map(|s| {
            matches!(
                s.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}
