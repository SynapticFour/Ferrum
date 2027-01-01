// SPDX-License-Identifier: Apache-2.0
//! GA4GH Data Repository Service (DRS) 1.4.

pub mod access;
pub mod access_url;
pub mod anonymous_read;
pub mod catalog;
pub mod checkpoint;
pub mod content_check;
pub mod error;
pub mod fasta;
pub mod handlers;
pub mod ingest;
pub mod pipeline_hooks;
/// Moved to `ferrum-crypt4gh` (ADR-043): htsget uses it without the DRS crate.
pub use ferrum_crypt4gh::plaintext_storage;
pub mod input_token;
pub mod presign;
pub mod repo;
pub mod state;
pub mod types;
pub mod unchanged;
pub mod uri;

use crate::error::JsonResult;
use axum::{routing::get, Router};
use handlers::{get_access, get_object, get_service_info, options_object};
pub use state::AppState;
use std::sync::Arc;
use utoipa::OpenApi;

#[derive(OpenApi)]
#[openapi()]
struct InfoDoc;

/// OpenAPI `info` of the DRS service (name, version, licence from this crate).
pub fn openapi_info() -> utoipa::openapi::Info {
    InfoDoc::openapi().info
}

/// GA4GH DRS 1.4 routes only (ADR-042/043): service-info, object metadata and
/// access URLs, mounted at `/ga4gh/drs/v1`. Ferrum routes around DRS (object list
/// and writes, stream, view, ingest) live in `ferrum-drs-ext`.
pub fn spec_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/service-info", get(get_service_info))
        .route(
            "/objects/:object_id/access/:access_id",
            get(|s, p, q, h, auth| async move { JsonResult(get_access(s, p, q, h, auth).await) }),
        )
        .route(
            "/objects/:object_id",
            get(get_object).options(options_object),
        )
        .with_state(state)
}

/// [`spec_router`] when DRS is enabled but not configured: 503 for every route.
pub fn spec_router_unconfigured() -> Router {
    use axum::response::IntoResponse;
    async fn unconfigured() -> impl IntoResponse {
        (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "DRS not configured",
        )
    }
    Router::new()
        .route("/service-info", get(unconfigured))
        .route("/objects/:object_id", get(unconfigured))
        .route("/objects/:object_id/access/:access_id", get(unconfigured))
        .fallback(get(unconfigured))
}

/// This crate's migrations after the v0.5.3 baseline (ADR-043 point 3); the gateway
/// runs them when this crate is built in.
pub fn migrations() -> ferrum_core::migrate::CrateMigrations {
    ferrum_core::crate_migrations!("ferrum-drs")
}
