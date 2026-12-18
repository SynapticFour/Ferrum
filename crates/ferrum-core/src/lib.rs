// SPDX-License-Identifier: Apache-2.0
//! Ferrum core: config, database, errors, auth, GA4GH types, provenance.

pub mod ads;
pub mod api_paths;
pub mod auth;
pub mod clock;
pub mod config;
pub mod db;
pub mod dialect;
pub mod disk;
mod durable;
#[cfg(feature = "openapi")]
pub mod openapi;
pub use durable::{
    durable_write, publish_staged_file, stage_bytes_beside, stage_file_beside,
    sweep_stale_partials, STALE_PARTIAL_MAX_AGE,
};
pub mod error;
pub mod health;
pub mod io;
pub mod pool;
pub mod userinfo_visas;
#[cfg(feature = "libdeflate")]
pub use noodles_bgzf;
pub mod hooks;
pub mod ops;
pub mod organism;
pub mod pipeline;
pub mod provenance;
pub mod security;
pub mod solum_consent;
pub mod ssrf;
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
    crypt4gh_key_dir, crypt4gh_key_dir_for, default_bind_for_profile, resolve_objects_root,
    AfricaProfile, AggregateStrategy, AppConfig, AuditConfig, AuthConfig, AuthMode,
    BandwidthConfig, DatabaseConfig, DiscoveryConfig, DrsConfig, DrsIsolationConfig,
    DrsIsolationMode, EmailConfig, EncryptionConfig, FederationConfig, FerrumConfig,
    FerrumPeerConfig, IngestConfig, MetadataStoreConfig, MultiQCConfig, OperationsConfig,
    OutbreakConfig, OutbreakPolicy, PowerConfig, PricingConfig, PricingTier, SecurityConfig,
    ServicesConfig, SolumConfig, StorageConfig, SyncConfig, WesServiceConfig, DEFAULT_BIND,
    EDGE_DEFAULT_BIND,
};
pub use db::DatabasePool;
pub use dialect::{
    chromosomes_json, empty_json_array, now, sql_alias_lookup, sql_beacon_variant_count_coord,
    sql_beacon_variant_count_exact, sql_beacon_variant_exists_coord,
    sql_beacon_variant_exists_exact, sql_beacon_variant_match_ids, sql_ingest_job_failed,
    sql_ingest_job_succeeded, sql_insert_access_method, sql_insert_drs_object,
    sql_list_bundle_contents_page, sql_list_objects, sql_pathogen_count, sql_pathogen_exists,
    sql_update_drs_object,
};
pub use error::{FerrumError, Result};
pub use health::{health_router, set_health_clock_config, set_health_data_path};
pub use hooks::{
    AccessDenied, AccessPolicies, AccessPolicy, AuditSink, BackgroundWork, BeaconFederation,
    BeaconQueryParams, CatalogObject, CatalogStorageRef, CreateRequest, DeniedAccessSink,
    DeniedReason, EmergencyAccess, FederatedBeaconAnswer, HubRewrap, ObjectAccess, ObjectCatalog,
    ObjectCreated, ObjectEventHooks, ObjectEvents, ReadRequest, RecipientIdentity, ReferenceLookup,
    RunHooks, RunSubmission, RunSubmitHooks, RunWarning,
};
pub use ops::{
    create_field_backup, resolve_sqlite_path, restore_field_backup, verify_local_checksums,
    BackupManifest, IntegrityReport, PlaintextOpener,
};
pub use organism::{
    normalize_organism, organism_key, organisms_match, parse_taxon_id, OrganismFilter,
};
pub use pipeline::{
    classify_htsget_file, is_htsget_supported, is_vcf_like, HtsgetFileKind, PipelineConfig,
};
pub use pool::{postgres_pool_from_config, DbDialect, FerrumPool};
pub use provenance::{
    EdgeType, NodeType, ProvenanceEdge, ProvenanceGraph, ProvenanceNode, ProvenanceStore,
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
