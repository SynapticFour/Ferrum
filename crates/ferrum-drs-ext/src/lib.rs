// SPDX-License-Identifier: Apache-2.0
//! Ferrum API around DRS (ADR-043): ingest jobs and chunked uploads
//! (`/api/v1/ingest`), ONT ingest and metrics, the metadata store
//! (`/api/v1/metadata`) and field sync (`/api/v1/sync`). Built only on the
//! public library API of `ferrum-drs`; DRS itself does not depend on this crate,
//! on ONT or on metadata profiles.

pub mod api_v1;
pub mod ingest_chunk;
pub mod ingest_routes;
pub mod metadata;
pub mod metadata_api;
pub mod objects;
pub mod sync_api;
pub mod sync_import;
pub mod sync_push_api;

pub use api_v1::{ingest_api_v1_router, ingest_api_v1_router_unconfigured};
pub use metadata_api::{metadata_api_router, metadata_api_router_disabled};
pub use sync_api::{
    sync_api_router, sync_api_router_configured, sync_api_router_unconfigured, ExportSettings,
};

use axum::{
    extract::{Extension, Multipart, Query, State},
    routing::{get, post, put},
    Json, Router,
};
use ferrum_core::openapi::BearerAuth;
use ferrum_drs::error::{JsonResult, StreamResult, ViewResult};
use ferrum_drs::handlers::{get_object_sequence, get_object_stream, get_object_view};
use ferrum_drs::types::{CreateObjectRequest, ListObjectsQuery};
use ferrum_drs::AppState;
use objects::{
    delete_object, get_object_provenance, list_bundle_contents, list_objects, post_object,
    put_object,
};
use std::sync::Arc;
use utoipa::OpenApi;
use utoipa_swagger_ui::{Config, SwaggerUi};

#[derive(OpenApi)]
#[openapi(
    modifiers(&BearerAuth),
    paths(
        ferrum_drs::handlers::get_service_info,
        ferrum_drs::handlers::get_object,
        objects::get_object_provenance,
        objects::list_bundle_contents,
        ferrum_drs::handlers::options_object,
        ferrum_drs::handlers::get_access,
        ferrum_drs::handlers::get_object_stream,
        ferrum_drs::handlers::get_object_sequence,
        objects::post_object,
        objects::put_object,
        objects::put_object_owner,
        objects::get_object_content_check,
        objects::release_object_content_check,
        objects::delete_object,
        objects::list_objects,
        ingest_routes::ingest_file,
        ingest_routes::ingest_url,
        ingest_routes::ingest_batch,
    ),
    components(schemas(
        ferrum_drs::handlers::ExpandQuery,
        ferrum_drs::handlers::SequenceQuery,
        objects::BundleContentsQuery,
        objects::BundleContentsPage,
        ferrum_drs::types::DrsObject,
        ferrum_drs::types::AccessUrl,
        ferrum_drs::types::ContentsObject,
        ferrum_drs::types::CreateObjectRequest,
        ferrum_drs::types::UpdateObjectRequest,
        ferrum_drs::types::ListObjectsQuery,
        ferrum_drs::types::IngestUrlRequest,
        ferrum_drs::types::IngestBatchRequest,
        ferrum_drs::types::IngestBatchItem,
        objects::CreatedResponse,
        objects::UpdatedResponse,
        objects::ObjectOwner,
        objects::ContentCheckResponse,
        objects::DeletedResponse,
        ferrum_drs::ingest::IngestFileResponse,
        ingest_routes::IngestUrlResponse,
        ingest_routes::IngestBatchResponse,
        objects::ProvenanceQuery,
        objects::ProvenanceResponse,
        objects::ProvenanceGraphResponse,
        ferrum_core::Checksum,
        ferrum_core::AccessMethod,
        ferrum_core::AccessType,
        ferrum_core::ServiceInfo,
        ferrum_core::ServiceType,
        ferrum_core::Organization,
        ferrum_drs::types::ChecksumInput,
        ferrum_core::ProvenanceEdge,
        ferrum_core::ProvenanceNode,
        ferrum_core::NodeType,
        ferrum_core::EdgeType,
    ))
)]
struct DrsApiDocInner;

/// Full DRS document (GA4GH spec plus Ferrum extension), with the `info` of
/// `ferrum-drs` so the served documents stay unchanged.
pub struct DrsApiDoc;

impl OpenApi for DrsApiDoc {
    fn openapi() -> utoipa::openapi::OpenApi {
        let mut doc = DrsApiDocInner::openapi();
        doc.info = ferrum_drs::openapi_info();
        doc
    }
}

/// Operations in [`DrsApiDoc`] that are Ferrum-only (served under `/api/v1/drs`, ADR-042).
/// Everything else in the document is defined by the GA4GH specification.
pub const EXT_OPERATIONS: ferrum_core::openapi::ExtOperations = &[
    ("get", "/objects"),
    ("post", "/objects"),
    ("put", "/objects/{object_id}"),
    ("delete", "/objects/{object_id}"),
    ("put", "/objects/{object_id}/owner"),
    ("get", "/objects/{object_id}/content-check"),
    ("post", "/objects/{object_id}/content-check/release"),
    ("get", "/objects/{object_id}/stream"),
    ("get", "/objects/{object_id}/sequence"),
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
    req: Json<ferrum_drs::types::UpdateObjectRequest>,
) -> impl axum::response::IntoResponse {
    JsonResult(put_object(state, path, req, auth).await)
}

async fn get_content_check_json(
    state: State<Arc<AppState>>,
    path: axum::extract::Path<String>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> impl axum::response::IntoResponse {
    JsonResult(objects::get_object_content_check(state, path, auth).await)
}

async fn release_content_check_json(
    state: State<Arc<AppState>>,
    path: axum::extract::Path<String>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> impl axum::response::IntoResponse {
    JsonResult(objects::release_object_content_check(state, path, auth).await)
}

async fn put_object_owner_json(
    state: State<Arc<AppState>>,
    path: axum::extract::Path<String>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    req: Json<objects::ObjectOwner>,
) -> impl axum::response::IntoResponse {
    JsonResult(objects::put_object_owner(state, path, auth, req).await)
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
    JsonResult(ingest_routes::ingest_file(state, m, auth).await)
}

async fn ingest_url_json(
    state: State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    req: Json<ferrum_drs::types::IngestUrlRequest>,
) -> impl axum::response::IntoResponse {
    JsonResult(ingest_routes::ingest_url(state, req, auth).await)
}

async fn ingest_batch_json(
    state: State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    req: Json<ferrum_drs::types::IngestBatchRequest>,
) -> impl axum::response::IntoResponse {
    JsonResult(ingest_routes::ingest_batch(state, req, auth).await)
}

/// Build the DRS routers (ADR-042). `spec` carries what DRS defines (service-info, object
/// metadata, access URLs) and is mounted at `/ga4gh/drs/v1`; `ext` carries Ferrum-only
/// routes (object list and writes, byte stream, view, bundle contents, provenance, ingest)
/// and is mounted at `/api/v1/drs`.
/// Requires AppState with repo (and optional storage for ingest).
pub fn routers(state: AppState) -> ferrum_core::ServiceRouters {
    let state = Arc::new(state);
    let spec = ferrum_drs::spec_router(state.clone()).merge(
        SwaggerUi::new("/swagger-ui")
            .url("/openapi.json", spec_openapi())
            .config(Config::new(["/ga4gh/drs/v1/openapi.json"])),
    );
    let ext = Router::new()
        .route("/objects", get(list_objects_json).post(post_object_json))
        // Register specific `/objects/:id/...` routes before `/objects/:object_id` so matchers stay unambiguous.
        .route(
            "/objects/:object_id/stream",
            get(|s, p, q, h, auth| async move {
                StreamResult(get_object_stream(s, p, q, h, auth).await)
            }),
        )
        // The same stream, with the object's file name as the last path segment. A
        // workflow engine takes the file name from the URL, and `/stream` alone named
        // every input "stream" -- a step that keys on ".fastq.gz" or ".bam" sees the
        // wrong thing. The segment is ignored here; it exists so the name is in the URL.
        .route(
            "/objects/:object_id/stream/:file_name",
            get(
                |s,
                 axum::extract::Path((object_id, _file_name)): axum::extract::Path<(
                    String,
                    String,
                )>,
                 q,
                 h,
                 auth| async move {
                    StreamResult(
                        get_object_stream(s, axum::extract::Path(object_id), q, h, auth).await,
                    )
                },
            ),
        )
        // A workflow input link: the capability, then the name, so that the address ends as the
        // file does. The capability is checked as when it comes in the query.
        .route(
            "/objects/:object_id/stream/:input_token/:file_name",
            get(
                |s,
                 axum::extract::Path((object_id, input_token, _file_name)): axum::extract::Path<
                    (String, String, String),
                >,
                 axum::extract::Query(mut q): axum::extract::Query<
                    ferrum_drs::handlers::StreamQuery,
                >,
                 h,
                 auth| async move {
                    q.input_token = Some(input_token);
                    StreamResult(
                        get_object_stream(
                            s,
                            axum::extract::Path(object_id),
                            axum::extract::Query(q),
                            h,
                            auth,
                        )
                        .await,
                    )
                },
            ),
        )
        .route(
            "/objects/:object_id/contents",
            get(|s, p, q, h, auth| async move {
                JsonResult(list_bundle_contents(s, p, q, h, auth).await)
            }),
        )
        .route(
            "/objects/:object_id/provenance",
            get(|s, p, q, a| async move { JsonResult(get_object_provenance(s, p, q, a).await) }),
        )
        // F4: a region of a FASTA object, or its sequence index.
        .route(
            "/objects/:object_id/sequence",
            get(|s, p, q, h, auth| async move {
                ViewResult(get_object_sequence(s, p, q, h, auth).await)
            }),
        )
        .route(
            "/objects/:object_id/view",
            get(|s, p, h, auth| async move { ViewResult(get_object_view(s, p, h, auth).await) }),
        )
        .route(
            "/objects/:object_id",
            put(put_object_json).delete(delete_object_json),
        )
        .route("/objects/:object_id/owner", put(put_object_owner_json))
        .route(
            "/objects/:object_id/content-check",
            get(get_content_check_json),
        )
        .route(
            "/objects/:object_id/content-check/release",
            post(release_content_check_json),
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
    let spec = ferrum_drs::spec_router_unconfigured();
    let ext = Router::new()
        .route("/objects", get(unconfigured).post(unconfigured))
        .route(
            "/objects/:object_id",
            put(unconfigured).delete(unconfigured),
        )
        .route("/objects/:object_id/view", get(unconfigured))
        .route("/objects/:object_id/sequence", get(unconfigured))
        .route("/objects/:object_id/stream", get(unconfigured))
        .route("/ingest/file", post(unconfigured))
        .route("/ingest/url", post(unconfigured))
        .route("/ingest/batch", post(unconfigured))
        .fallback(get(unconfigured));
    ferrum_core::ServiceRouters::unconfigured(spec, ext)
}

/// This crate's migrations after the v0.5.3 baseline (ADR-043 point 3); the gateway
/// runs them when this crate is built in.
pub fn migrations() -> ferrum_core::migrate::CrateMigrations {
    ferrum_core::crate_migrations!("ferrum-drs-ext")
}
