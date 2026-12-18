// SPDX-License-Identifier: Apache-2.0
//! GA4GH Tool Registry Service (TRS) 2.0.1.

pub mod error;
pub mod handlers;
pub mod repo;
pub mod types;

use axum::routing::get;
use axum::Router;
use ferrum_core::openapi::BearerAuth;
use std::sync::Arc;
use utoipa::OpenApi;
use utoipa_swagger_ui::{Config, SwaggerUi};

use crate::handlers::{
    get_descriptor, get_descriptor_query, get_service_info, get_tool, get_tool_versions,
    list_tools, register_tool, ListToolsQuery,
};
use crate::repo::TrsRepo;
use crate::types::*;

#[derive(OpenApi)]
#[openapi(
    modifiers(&BearerAuth),
    paths(
        handlers::get_service_info,
        handlers::list_tools,
        handlers::get_tool,
        handlers::get_tool_versions,
        handlers::get_descriptor,
        handlers::register_tool,
    ),
    components(schemas(
        TrsServiceInfo,
        Tool,
        ToolClass,
        ToolVersion,
        ToolVersionsResponse,
        ToolListResponse,
        ListToolsQuery,
        RegisterToolRequest,
    ))
)]
pub struct TrsApiDoc;

/// Operations in [`TrsApiDoc`] that are Ferrum-only (served under `/api/v1/trs`, ADR-042).
/// Everything else in the document is defined by the GA4GH specification.
pub const EXT_OPERATIONS: ferrum_core::openapi::ExtOperations = &[("post", "/internal/register")];

/// The GA4GH part of [`TrsApiDoc`], as served at `/ga4gh/.../openapi.json`.
pub fn spec_openapi() -> utoipa::openapi::OpenApi {
    ferrum_core::openapi::spec_only(
        ferrum_core::openapi::publish_openapi(TrsApiDoc::openapi()),
        EXT_OPERATIONS,
    )
}

/// Returns a router that responds 503 for all TRS routes when not configured.
pub fn routers_unconfigured() -> ferrum_core::ServiceRouters {
    let unconfigured = || {
        Router::new().fallback(|| async {
            (
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "TRS not configured",
            )
        })
    };
    ferrum_core::ServiceRouters::unconfigured(unconfigured(), unconfigured())
}

/// Returns the TRS routers (ADR-042). `spec` (TRS 2.0) is mounted at `/ga4gh/trs/v2`;
/// `ext` (tool registration and the non-standard descriptor URL forms) at `/api/v1/trs`.
/// Requires a PostgreSQL pool.
pub fn routers(pool: sqlx::PgPool) -> ferrum_core::ServiceRouters {
    let state = Arc::new(handlers::AppState {
        repo: Arc::new(TrsRepo::new(pool)),
    });
    let spec = Router::new()
        .route("/service-info", get(get_service_info))
        .route("/tools", get(list_tools))
        .route("/tools/:id", get(get_tool))
        .route("/tools/:id/versions", get(get_tool_versions))
        // GA4GH TRS OpenAPI: /tools/{id}/versions/{version_id}/{type}/descriptor
        .route(
            "/tools/:id/versions/:version_id/:descriptor_type/descriptor",
            get(get_descriptor),
        )
        .merge(
            SwaggerUi::new("/swagger-ui")
                .url("/openapi.json", spec_openapi())
                .config(Config::new(["/ga4gh/trs/v2/openapi.json"])),
        )
        .with_state(state.clone());
    let ext = Router::new()
        // Non-standard descriptor forms some clients use.
        .route(
            "/tools/:id/versions/:version_id/descriptor/:descriptor_type",
            get(get_descriptor),
        )
        .route(
            "/tools/:id/versions/:version_id/descriptor",
            get(get_descriptor_query),
        )
        .route("/internal/register", axum::routing::post(register_tool))
        .with_state(state);
    ferrum_core::ServiceRouters::new(spec, ext)
}

/// This crate's migrations after the v0.5.3 baseline (ADR-043 point 3); the gateway
/// runs them when this crate is built in.
pub fn migrations() -> ferrum_core::migrate::CrateMigrations {
    ferrum_core::crate_migrations!("ferrum-trs")
}
