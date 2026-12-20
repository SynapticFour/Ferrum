// SPDX-License-Identifier: Apache-2.0
//! Data residency audit HTTP API (`/api/v1/audit/residency`).

use axum::extract::{Extension, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use ferrum_audit::{residency_delete_blocked, ResidencyAuditLog};
use ferrum_core::timefmt::parse_rfc3339;
use ferrum_core::{AuthClaims, DeniedReason};
use serde::Deserialize;
use std::sync::Arc;
use time::OffsetDateTime;

#[derive(Deserialize)]
pub struct ProofQuery {
    pub drs_id: Option<String>,
}

#[derive(Deserialize)]
pub struct ResidencyQuery {
    pub from: Option<String>,
    pub to: Option<String>,
}

#[derive(Clone)]
struct AuditRouterState {
    audit: Arc<ResidencyAuditLog>,
    denied_audit: Option<Arc<dyn ferrum_core::DeniedAccessSink>>,
}

pub fn audit_router(
    audit: Arc<ResidencyAuditLog>,
    denied_audit: Option<Arc<dyn ferrum_core::DeniedAccessSink>>,
) -> Router {
    Router::new()
        .route(
            "/residency",
            get(get_residency)
                .delete(method_not_allowed)
                .put(method_not_allowed)
                .post(method_not_allowed),
        )
        .route("/residency/verify", get(verify_residency))
        // R1: names no requester and no client address, but shows when an object was read,
        // so it needs a bearer when require_auth is on, like the listing (ADR-031).
        .route("/residency/proof", get(residency_proof))
        .with_state(AuditRouterState {
            audit,
            denied_audit,
        })
}

async fn get_residency(
    State(state): State<AuditRouterState>,
    auth: Option<Extension<AuthClaims>>,
    Query(q): Query<ResidencyQuery>,
) -> Result<Json<serde_json::Value>, Response> {
    // ADR-031: listing requires a bearer when require_auth is on. `/residency/verify` stays open.
    if ferrum_core::require_auth_enabled() && auth.is_none() {
        if let Some(sink) = state.denied_audit.as_ref() {
            Arc::clone(sink).record_spawn(DeniedReason::MissingBearer, None, None, None);
        }
        return Err(unauthorized(
            "Bearer authentication required to list residency audit entries",
        ));
    }
    let from = parse_ts(q.from.as_deref())?;
    let to = parse_ts(q.to.as_deref())?;
    let is_admin = auth.as_ref().is_some_and(|c| c.0.is_admin());
    let requester = auth.as_ref().and_then(|c| c.0.sub());
    let result = state
        .audit
        .query_range_for_requester(from, to, requester, is_admin)
        .await
        .map_err(internal)?;
    Ok(Json(serde_json::json!({
        "entries": result.entries,
        "chain_valid": result.chain_valid,
    })))
}

async fn verify_residency(
    State(state): State<AuditRouterState>,
) -> Result<Json<serde_json::Value>, Response> {
    let result = state.audit.verify().await.map_err(internal)?;
    Ok(Json(serde_json::json!({
        "chain_valid": result.chain_valid,
        "entry_count": result.entry_count,
        "first_timestamp": result.first_timestamp,
        "last_timestamp": result.last_timestamp,
        "last_hash": result.last_hash,
    })))
}

async fn residency_proof(
    State(state): State<AuditRouterState>,
    auth: Option<Extension<AuthClaims>>,
    Query(q): Query<ProofQuery>,
) -> Result<Json<ferrum_audit::ResidencyProof>, Response> {
    if ferrum_core::require_auth_enabled() && auth.is_none() {
        if let Some(sink) = state.denied_audit.as_ref() {
            Arc::clone(sink).record_spawn(DeniedReason::MissingBearer, None, None, None);
        }
        return Err(unauthorized(
            "Bearer authentication required for a residency proof",
        ));
    }
    let drs_id = q
        .drs_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .ok_or_else(|| bad_request("drs_id is required (the object's DRS id)".into()))?;
    let entries = state
        .audit
        .entries_for_drs(drs_id)
        .await
        .map_err(internal)?;
    let chain = state.audit.verify().await.map_err(internal)?;
    Ok(Json(ferrum_audit::ResidencyProof::build(
        ferrum_core::residency_node::node_identity(),
        drs_id,
        &entries,
        chain,
        OffsetDateTime::now_utc(),
    )))
}

async fn method_not_allowed() -> Response {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        Json(serde_json::json!({
            "code": "method_not_allowed",
            "message": residency_delete_blocked().to_string(),
        })),
    )
        .into_response()
}

#[allow(clippy::result_large_err)]
fn parse_ts(s: Option<&str>) -> Result<Option<OffsetDateTime>, Response> {
    match s {
        None => Ok(None),
        Some(v) => parse_rfc3339(v)
            .map(Some)
            .map_err(|e| bad_request(e.to_string())),
    }
}

fn unauthorized(msg: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(serde_json::json!({ "error": "unauthorized", "message": msg })),
    )
        .into_response()
}

fn bad_request(msg: String) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({ "code": "validation_error", "message": msg })),
    )
        .into_response()
}

fn internal(e: ferrum_core::FerrumError) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(serde_json::json!({ "code": "internal_error", "message": e.to_string() })),
    )
        .into_response()
}
