// SPDX-License-Identifier: Apache-2.0
//! GA4GH Data Repository Service (DRS) 1.4.

pub mod access;
pub mod access_url;
pub mod api_v1;
pub mod checkpoint;
pub mod error;
pub mod handlers;
pub mod ingest;
pub mod ingest_chunk;
pub mod metadata;
pub mod metadata_api;
pub mod pipeline_hooks;
pub mod plaintext_storage;
pub mod presign;
pub mod repo;
pub mod state;
pub mod sync_api;
pub mod types;
pub mod uri;

use crate::error::{JsonResult, StreamResult, ViewResult};
use crate::types::{CreateObjectRequest, ListObjectsQuery};
pub use api_v1::{ingest_api_v1_router, ingest_api_v1_router_unconfigured};
use axum::{
    extract::{Extension, Multipart, Query, State},
    routing::{get, post, put},
    Json, Router,
};
use ferrum_core::openapi::BearerAuth;
use handlers::{
    delete_object, get_access, get_object, get_object_provenance, get_object_stream,
    get_object_view, get_service_info, list_bundle_contents, list_objects, options_object,
    post_object, put_object,
};
pub use metadata_api::{metadata_api_router, metadata_api_router_disabled};
pub use state::AppState;
use std::sync::Arc;
pub use sync_api::{sync_api_router, sync_api_router_unconfigured};
use utoipa::OpenApi;
use utoipa_swagger_ui::{Config, SwaggerUi};

#[derive(OpenApi)]
#[openapi(
    modifiers(&BearerAuth),
    paths(
        handlers::get_service_info,
        handlers::get_object,
        handlers::get_object_provenance,
        handlers::list_bundle_contents,
        handlers::options_object,
        handlers::get_access,
        handlers::get_object_stream,
        handlers::post_object,
        handlers::put_object,
        handlers::delete_object,
        handlers::list_objects,
        ingest::ingest_file,
        ingest::ingest_url,
        ingest::ingest_batch,
    ),
    components(schemas(
        handlers::ExpandQuery,
        handlers::BundleContentsQuery,
        handlers::BundleContentsPage,
        types::DrsObject,
        types::AccessUrl,
        types::ContentsObject,
        types::CreateObjectRequest,
        types::UpdateObjectRequest,
        types::ListObjectsQuery,
        types::IngestUrlRequest,
        types::IngestBatchRequest,
        types::IngestBatchItem,
        handlers::CreatedResponse,
        handlers::UpdatedResponse,
        handlers::DeletedResponse,
        ingest::IngestFileResponse,
        ingest::IngestUrlResponse,
        ingest::IngestBatchResponse,
        handlers::ProvenanceQuery,
        handlers::ProvenanceResponse,
        handlers::ProvenanceGraphResponse,
        ferrum_core::Checksum,
        ferrum_core::AccessMethod,
        ferrum_core::AccessType,
        ferrum_core::ServiceInfo,
        ferrum_core::ServiceType,
        ferrum_core::Organization,
        types::ChecksumInput,
        ferrum_core::ProvenanceEdge,
        ferrum_core::ProvenanceNode,
        ferrum_core::NodeType,
        ferrum_core::EdgeType,
    ))
)]
pub struct DrsApiDoc;

/// Operations in [`DrsApiDoc`] that are Ferrum-only (served under `/api/v1/drs`, ADR-042).
/// Everything else in the document is defined by the GA4GH specification.
pub const EXT_OPERATIONS: ferrum_core::openapi::ExtOperations = &[
    ("get", "/objects"),
    ("post", "/objects"),
    ("put", "/objects/{object_id}"),
    ("delete", "/objects/{object_id}"),
    ("get", "/objects/{object_id}/stream"),
    ("get", "/objects/{object_id}/contents"),
    ("get", "/objects/{object_id}/provenance"),
    ("post", "/ingest/file"),
    ("post", "/ingest/url"),
    ("post", "/ingest/batch"),
];

/// The GA4GH part of [`DrsApiDoc`], as served at `/ga4gh/.../openapi.json`.
pub fn spec_openapi() -> utoipa::openapi::OpenApi {
    ferrum_core::openapi::spec_only(
        ferrum_core::openapi::publish_openapi(DrsApiDoc::openapi()),
        EXT_OPERATIONS,
    )
}

async fn list_objects_json(
    state: State<Arc<AppState>>,
    query: Query<ListObjectsQuery>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> impl axum::response::IntoResponse {
    JsonResult(list_objects(state, query, auth).await)
}

async fn put_object_json(
    state: State<Arc<AppState>>,
    path: axum::extract::Path<String>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    req: Json<crate::types::UpdateObjectRequest>,
) -> impl axum::response::IntoResponse {
    JsonResult(put_object(state, path, req, auth).await)
}

async fn delete_object_json(
    state: State<Arc<AppState>>,
    path: axum::extract::Path<String>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> impl axum::response::IntoResponse {
    JsonResult(delete_object(state, path, auth).await)
}

async fn post_object_json(
    state: State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    req: Json<CreateObjectRequest>,
) -> impl axum::response::IntoResponse {
    JsonResult(post_object(state, req, auth).await)
}

async fn ingest_file_json(
    state: State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    m: Multipart,
) -> impl axum::response::IntoResponse {
    JsonResult(ingest::ingest_file(state, m, auth).await)
}

async fn ingest_url_json(
    state: State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    req: Json<crate::types::IngestUrlRequest>,
) -> impl axum::response::IntoResponse {
    JsonResult(ingest::ingest_url(state, req, auth).await)
}

async fn ingest_batch_json(
    state: State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    req: Json<crate::types::IngestBatchRequest>,
) -> impl axum::response::IntoResponse {
    JsonResult(ingest::ingest_batch(state, req, auth).await)
}

/// Build the DRS routers (ADR-042). `spec` carries what DRS defines (service-info, object
/// metadata, access URLs) and is mounted at `/ga4gh/drs/v1`; `ext` carries Ferrum-only
/// routes (object list and writes, byte stream, view, bundle contents, provenance, ingest)
/// and is mounted at `/api/v1/drs`.
/// Requires AppState with repo (and optional storage for ingest).
pub fn routers(state: AppState) -> ferrum_core::ServiceRouters {
    let state = Arc::new(state);
    let spec = Router::new()
        .route("/service-info", get(get_service_info))
        .route(
            "/objects/:object_id/access/:access_id",
            get(|s, p, q, h, auth| async move { JsonResult(get_access(s, p, q, h, auth).await) }),
        )
        .route(
            "/objects/:object_id",
            get(get_object).options(options_object),
        )
        .merge(
            SwaggerUi::new("/swagger-ui")
                .url("/openapi.json", spec_openapi())
                .config(Config::new(["/ga4gh/drs/v1/openapi.json"])),
        )
        .with_state(state.clone());
    let ext = Router::new()
        .route("/objects", get(list_objects_json).post(post_object_json))
        // Register specific `/objects/:id/...` routes before `/objects/:object_id` so matchers stay unambiguous.
        .route(
            "/objects/:object_id/stream",
            get(|s, p, q, h, auth| async move {
                StreamResult(get_object_stream(s, p, q, h, auth).await)
            }),
        )
        .route(
            "/objects/:object_id/contents",
            get(|s, p, q, h, auth| async move {
                JsonResult(list_bundle_contents(s, p, q, h, auth).await)
            }),
        )
        .route(
            "/objects/:object_id/provenance",
            get(|s, p, q| async move { JsonResult(get_object_provenance(s, p, q).await) }),
        )
        .route(
            "/objects/:object_id/view",
            get(|s, p, h, auth| async move { ViewResult(get_object_view(s, p, h, auth).await) }),
        )
        .route(
            "/objects/:object_id",
            put(put_object_json).delete(delete_object_json),
        )
        // Streamed to disk and capped by ingest.max_upload_bytes: no body limit here.
        .route(
            "/ingest/file",
            post(ingest_file_json).layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .route("/ingest/url", post(ingest_url_json))
        .route("/ingest/batch", post(ingest_batch_json))
        .with_state(state);
    ferrum_core::ServiceRouters::new(spec, ext)
}

/// Router that returns 503 for all routes when DRS is enabled but not configured (no DB/storage).
pub fn routers_unconfigured() -> ferrum_core::ServiceRouters {
    use axum::response::IntoResponse;
    async fn unconfigured() -> impl IntoResponse {
        (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "DRS not configured",
        )
    }
    let spec = Router::new()
        .route("/service-info", get(unconfigured))
        .route("/objects/:object_id", get(unconfigured))
        .route("/objects/:object_id/access/:access_id", get(unconfigured))
        .fallback(get(unconfigured));
    let ext = Router::new()
        .route("/objects", get(unconfigured).post(unconfigured))
        .route(
            "/objects/:object_id",
            put(unconfigured).delete(unconfigured),
        )
        .route("/objects/:object_id/view", get(unconfigured))
        .route("/objects/:object_id/stream", get(unconfigured))
        .route("/ingest/file", post(unconfigured))
        .route("/ingest/url", post(unconfigured))
        .route("/ingest/batch", post(unconfigured))
        .fallback(get(unconfigured));
    ferrum_core::ServiceRouters::unconfigured(spec, ext)
}
