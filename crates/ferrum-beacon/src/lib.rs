// SPDX-License-Identifier: Apache-2.0
//! GA4GH Beacon v2 API.

pub mod error;
pub mod federation;
pub mod handlers;
pub mod pathogen;
pub mod query;
pub mod repo;
pub mod vcf_index;

use axum::routing::{get, post};
use axum::Router;
use ferrum_core::openapi::BearerAuth;
use std::sync::Arc;
use utoipa::OpenApi;
use utoipa_swagger_ui::{Config, SwaggerUi};

use crate::repo::BeaconRepo;

#[derive(OpenApi)]
#[openapi(
    modifiers(&BearerAuth),
    paths(
        handlers::get_service_info,
        handlers::get_info,
        handlers::get_map,
        handlers::get_configuration,
        handlers::get_entry_types,
        handlers::get_filtering_terms,
        handlers::query_variants,
        handlers::query_individuals,
        handlers::query_biosamples,
        handlers::list_dataset_access,
        handlers::set_dataset_access,
    ),
    components(schemas(
        handlers::DatasetAccessUpdate,
        repo::DatasetAccess,
        repo::AccessLevel,
        handlers::VariantQueryRequest,
        handlers::VariantQueryResponse,
        handlers::BeaconBooleanSummary,
        handlers::VariantQueryResult,
    ))
)]
pub struct BeaconApiDoc;

/// Operations in [`BeaconApiDoc`] that are Ferrum-only (served under `/api/v1/beacon`, ADR-042).
/// Everything else in the document is defined by the GA4GH specification.
pub const EXT_OPERATIONS: ferrum_core::openapi::ExtOperations =
    &[("get", "/datasets"), ("put", "/datasets/{id}/access")];

/// The GA4GH part of [`BeaconApiDoc`], as served at `/ga4gh/.../openapi.json`.
pub fn spec_openapi() -> utoipa::openapi::OpenApi {
    ferrum_core::openapi::spec_only(
        ferrum_core::openapi::publish_openapi(BeaconApiDoc::openapi()),
        EXT_OPERATIONS,
    )
}

/// Returns routers that respond 503 when Beacon is not configured.
pub fn routers_unconfigured() -> ferrum_core::ServiceRouters {
    let unconfigured = || {
        Router::new().fallback(|| async {
            (
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "Beacon not configured",
            )
        })
    };
    ferrum_core::ServiceRouters::unconfigured(unconfigured(), unconfigured())
}

/// Spec and Ferrum-only routes in one router at the root (standalone binary and tests).
pub fn router(pool: ferrum_core::FerrumPool) -> Router {
    router_with_services(pool, None, None, None, None)
}

/// Same as [`router`], with Outbreak Mode integration for emergency access audit.
pub fn router_with_outbreak(
    pool: ferrum_core::FerrumPool,
    outbreak: Option<std::sync::Arc<dyn ferrum_core::EmergencyAccess>>,
) -> Router {
    router_with_services(pool, outbreak, None, None, None)
}

/// Spec and Ferrum-only routes in one router at the root, with all integrations.
pub fn router_with_services(
    pool: ferrum_core::FerrumPool,
    outbreak: Option<std::sync::Arc<dyn ferrum_core::EmergencyAccess>>,
    federation: Option<std::sync::Arc<dyn ferrum_core::BeaconFederation>>,
    residency_audit: Option<std::sync::Arc<dyn ferrum_core::AuditSink>>,
    reference: Option<std::sync::Arc<dyn ferrum_core::ReferenceLookup>>,
) -> Router {
    routers_with_services(pool, outbreak, federation, residency_audit, reference).combined()
}

/// Beacon routers (ADR-042). `spec` (Beacon v2 framework: root, info, service-info,
/// configuration, entry_types, map, filtering_terms, GET/POST g_variants, POST individuals
/// and biosamples) is mounted at `/ga4gh/beacon/v2`; `ext` (`POST /query` and the older
/// `POST /g_variants/query`, `/individuals/query`, `/biosamples/query`) at `/api/v1/beacon`.
pub fn routers_with_services(
    pool: ferrum_core::FerrumPool,
    outbreak: Option<std::sync::Arc<dyn ferrum_core::EmergencyAccess>>,
    federation: Option<std::sync::Arc<dyn ferrum_core::BeaconFederation>>,
    residency_audit: Option<std::sync::Arc<dyn ferrum_core::AuditSink>>,
    reference: Option<std::sync::Arc<dyn ferrum_core::ReferenceLookup>>,
) -> ferrum_core::ServiceRouters {
    routers_with_options(
        pool,
        outbreak,
        federation,
        residency_audit,
        reference,
        false,
    )
}

/// [`routers_with_services`], and whether callers who are not signed in get nothing beyond
/// public datasets (`handlers::AppState::anonymous_closed`).
pub fn routers_with_options(
    pool: ferrum_core::FerrumPool,
    outbreak: Option<std::sync::Arc<dyn ferrum_core::EmergencyAccess>>,
    federation: Option<std::sync::Arc<dyn ferrum_core::BeaconFederation>>,
    residency_audit: Option<std::sync::Arc<dyn ferrum_core::AuditSink>>,
    reference: Option<std::sync::Arc<dyn ferrum_core::ReferenceLookup>>,
    anonymous_closed: bool,
) -> ferrum_core::ServiceRouters {
    let state = Arc::new(handlers::AppState {
        anonymous_closed,
        repo: Arc::new(BeaconRepo::new(pool)),
        outbreak,
        federation,
        residency_audit,
        reference,
    });
    let spec = Router::new()
        .route("/", get(handlers::get_info))
        .route("/service-info", get(handlers::get_service_info))
        .route("/info", get(handlers::get_info))
        .route("/configuration", get(handlers::get_configuration))
        .route("/entry_types", get(handlers::get_entry_types))
        .route("/map", get(handlers::get_map))
        .route("/filtering_terms", get(handlers::get_filtering_terms))
        // Beacon v2: GET with query parameters, POST with a request body, same path.
        .route(
            "/g_variants",
            get(handlers::get_g_variants).post(handlers::query_variants),
        )
        .route("/individuals", post(handlers::query_individuals))
        .route("/biosamples", post(handlers::query_biosamples))
        .merge(
            SwaggerUi::new("/swagger-ui")
                .url("/openapi.json", spec_openapi())
                .config(Config::new(["/ga4gh/beacon/v2/openapi.json"])),
        )
        .with_state(state.clone());
    // Not Beacon framework paths: the generic POST /query and the older `/…/query` forms.
    let ext = Router::new()
        .route("/query", post(handlers::query_variants))
        // Ferrum P2P federation (ADR-014): Beacon GET /g_variants fanned out to peers.
        .route(
            "/federated/g_variants",
            get(handlers::get_federated_g_variants).post(handlers::post_federated_g_variants),
        )
        .route("/g_variants/query", post(handlers::query_variants))
        .route("/individuals/query", post(handlers::query_individuals))
        .route("/biosamples/query", post(handlers::query_biosamples))
        // Dataset access levels (F11, admin).
        .route("/datasets", get(handlers::list_dataset_access))
        .route(
            "/datasets/:id/access",
            axum::routing::put(handlers::set_dataset_access),
        )
        .with_state(state);
    ferrum_core::ServiceRouters::new(spec, ext)
}

/// This crate's migrations after the v0.5.3 baseline (ADR-043 point 3); the gateway
/// runs them when this crate is built in.
pub fn migrations() -> ferrum_core::migrate::CrateMigrations {
    ferrum_core::crate_migrations!("ferrum-beacon")
}
