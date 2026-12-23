// SPDX-License-Identifier: Apache-2.0
//! HTTP API for field sync queue (`/api/v1/sync/*`).

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use ferrum_core::{FerrumConfig, SyncConfig};
use ferrum_drs::state::AppState;
use ferrum_sync::{enqueue_all_local, enqueue_object, list_queue_items};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Deserialize)]
pub struct EnqueueQuery {
    pub object_id: Option<String>,
    #[serde(default)]
    pub all_local: bool,
    pub target: Option<String>,
}

#[derive(Serialize)]
pub struct SyncStatusResponse {
    items: Vec<ferrum_sync::SyncQueueItem>,
    count: usize,
}

#[derive(Serialize)]
pub struct EnqueueResponse {
    enqueued: usize,
    items: Vec<ferrum_sync::SyncQueueItem>,
}

fn sync_policy_from_env() -> SyncConfig {
    FerrumConfig::load().map(|c| c.sync).unwrap_or_default()
}

/// Same resolution for the push endpoint next door (F14), which lives in its own module.
pub(crate) fn resolve_target_public(
    target: Option<String>,
) -> Result<String, (StatusCode, String)> {
    resolve_target(target)
}

fn resolve_target(target: Option<String>) -> Result<String, (StatusCode, String)> {
    target
        .or_else(|| {
            FerrumConfig::load()
                .ok()
                .and_then(|c| c.sync.default_target_url)
        })
        .map(|t| ferrum_sync::normalize_target_url(&t))
        .ok_or((
            StatusCode::BAD_REQUEST,
            "target required (query param or [sync] default_target_url)".into(),
        ))
}

pub async fn get_sync_status(
    State(state): State<Arc<AppState>>,
) -> Result<Json<SyncStatusResponse>, (StatusCode, String)> {
    let items = list_queue_items(state.repo.pool(), None)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let count = items.len();
    Ok(Json(SyncStatusResponse { items, count }))
}

pub async fn post_sync_enqueue(
    State(state): State<Arc<AppState>>,
    Query(q): Query<EnqueueQuery>,
) -> Result<Json<EnqueueResponse>, (StatusCode, String)> {
    let target = resolve_target(q.target)?;
    let policy = sync_policy_from_env();
    let pool = state.repo.pool();

    if q.all_local {
        let items = enqueue_all_local(pool, &target, &policy)
            .await
            .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
        let enqueued = items.len();
        return Ok(Json(EnqueueResponse { enqueued, items }));
    }
    let oid = q.object_id.ok_or((
        StatusCode::BAD_REQUEST,
        "object_id or all_local=true required".into(),
    ))?;
    let item = enqueue_object(pool, &oid, &target, &policy)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(EnqueueResponse {
        enqueued: 1,
        items: vec![item],
    }))
}

pub fn sync_api_router(state: Arc<AppState>) -> Router {
    sync_api_router_configured(state, None)
}

/// Settings for `GET /api/v1/sync/export` (A8), taken from the node's config.
#[derive(Clone)]
pub struct ExportSettings {
    pub objects_root: std::path::PathBuf,
    /// Re-wraps Crypt4GH objects for the hub (`[sync] hub_public_key`, pinned for offline use).
    pub hub_rewrap: Option<Arc<dyn ferrum_core::HubRewrap>>,
}

impl ExportSettings {
    /// From the node config: objects root, and a hub re-wrapper when `[sync] hub_public_key`
    /// is set. A key that does not parse is logged and leaves encrypted objects unexportable.
    pub fn from_config(cfg: &ferrum_core::FerrumConfig) -> Self {
        let hub_rewrap = cfg.sync.hub_public_key.as_ref().and_then(|v| {
            let dir = ferrum_core::crypt4gh_key_dir(cfg)?;
            let raw = ferrum_crypt4gh::parse_hub_public_key(v)
                .map_err(|e| tracing::warn!(error = %e, "[sync] hub_public_key does not parse"))
                .ok()?;
            let key_id = cfg.sync.hub_key_id.clone().unwrap_or_else(|| "node".into());
            ferrum_crypt4gh::HubRewrapper::new(
                dir,
                cfg.encryption.crypt4gh_master_key_id.clone(),
                &raw,
                key_id,
            )
            .map_err(|e| tracing::warn!(error = %e, "hub re-wrapper"))
            .ok()
            .map(|r| Arc::new(r) as Arc<dyn ferrum_core::HubRewrap>)
        });
        Self {
            objects_root: ferrum_core::resolve_objects_root(cfg),
            hub_rewrap,
        }
    }
}

/// The sync API; with `export` the node also writes sneakernet bundles over HTTP.
pub fn sync_api_router_configured(state: Arc<AppState>, export: Option<ExportSettings>) -> Router {
    Router::new()
        .route("/status", get(get_sync_status))
        .route("/enqueue", post(post_sync_enqueue))
        .route("/import", post(crate::sync_import::post_sync_import))
        // F14: push over HTTP. The POST starts it and answers 202; the GET reports the run.
        .route(
            "/push",
            post({
                let export = export.clone();
                move |st: State<Arc<AppState>>,
                      auth: Option<axum::Extension<ferrum_core::AuthClaims>>,
                      q: Query<crate::sync_push_api::PushQuery>| {
                    crate::sync_push_api::post_sync_push(st, auth, q, export.clone())
                }
            })
            .get(crate::sync_push_api::get_sync_push),
        )
        .route(
            "/export",
            get(
                move |st: State<Arc<AppState>>,
                      auth: Option<axum::Extension<ferrum_core::AuthClaims>>| {
                    crate::sync_import::get_sync_export(st, auth, export.clone())
                },
            ),
        )
        .with_state(state)
}

pub fn sync_api_router_unconfigured() -> Router {
    async fn no() -> impl IntoResponse {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({
                "code": "not_configured",
                "message": "sync API requires DRS database state"
            })),
        )
    }
    Router::new()
        .route("/status", get(no))
        .route("/enqueue", post(no))
        .route("/import", post(no))
        .route("/push", post(no).get(no))
        .route("/export", get(no))
}
