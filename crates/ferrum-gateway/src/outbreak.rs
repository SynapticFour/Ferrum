// SPDX-License-Identifier: Apache-2.0
//! Outbreak Mode HTTP API (`/api/v1/outbreak/*`).

use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use ferrum_audit::ResidencyAuditLog;
use ferrum_core::AuthClaims;
use ferrum_outbreak::{
    ActivateRequest, ApproveDownloadRequest, DeactivateRequest, OutbreakService,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone)]
struct OutbreakRouterState {
    service: Arc<OutbreakService>,
    residency_audit: Option<Arc<ResidencyAuditLog>>,
}

#[derive(Serialize)]
struct ApiError {
    code: &'static str,
    message: String,
}

pub fn outbreak_router(
    service: Arc<OutbreakService>,
    residency_audit: Option<Arc<ResidencyAuditLog>>,
    #[cfg(feature = "drs")] drs: Option<Arc<ferrum_drs::state::AppState>>,
) -> Router {
    #[cfg(feature = "drs")]
    let packages = axum::Router::new()
        .route(
            "/packages",
            post(crate::outbreak_package::post_outbreak_package),
        )
        .with_state((service.clone(), drs));
    Router::new()
        .route("/activate", post(post_activate))
        .route("/deactivate", post(post_deactivate))
        .route("/approve-download/:drs_id", post(post_approve_download))
        // Read API (F12): what is active, what was approved, what was done.
        .route("/policies", get(get_policies))
        .route("/activations", get(get_activations))
        .route("/approvals", get(get_approvals))
        .route("/audit", get(get_audit))
        .with_state(OutbreakRouterState {
            service,
            residency_audit,
        })
        // F14: the package endpoint carries its own state, because it needs the node's
        // storage to read the isolates' sequences and the rest of this router does not.
        .merge({
            #[cfg(feature = "drs")]
            {
                packages
            }
            #[cfg(not(feature = "drs"))]
            {
                axum::Router::new()
            }
        })
}

async fn post_activate(
    State(state): State<OutbreakRouterState>,
    auth: Option<Extension<AuthClaims>>,
    Json(body): Json<ActivateRequest>,
) -> Result<Json<serde_json::Value>, Response> {
    require_activator(&auth)?;
    if !state.service.is_enabled() {
        return Err(api_error(
            StatusCode::FORBIDDEN,
            "outbreak_disabled",
            "outbreak mode is disabled in configuration".to_string(),
        ));
    }
    let record = state
        .service
        .activate(&body)
        .await
        .map_err(|e| api_error(StatusCode::BAD_REQUEST, "activation_failed", e.to_string()))?;
    let policy = state
        .service
        .config()
        .policy_by_name(&record.policy_name)
        .ok_or_else(|| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "policy_missing",
                "activated policy not found in config".to_string(),
            )
        })?;
    let gisaid_warnings = state
        .service
        .gisaid_packaging_warnings(policy)
        .await
        .unwrap_or_default();
    if let Some(ref audit) = state.residency_audit {
        let requester = auth.as_ref().and_then(|a| a.0.sub());
        audit
            .append_warn("outbreak_activated", None, requester, None, false, None)
            .await;
    }
    Ok(Json(serde_json::json!({
        "id": record.id,
        "policy": record.policy_name,
        "trigger_pathogen": record.trigger_pathogen,
        "active": record.active,
        "gisaid_warnings": gisaid_warnings,
    })))
}

async fn post_deactivate(
    State(state): State<OutbreakRouterState>,
    auth: Option<Extension<AuthClaims>>,
    Json(body): Json<DeactivateRequest>,
) -> Result<Json<serde_json::Value>, Response> {
    let actor = activator_sub(auth.as_ref())?;
    state.service.deactivate(&body, &actor).await.map_err(|e| {
        api_error(
            StatusCode::BAD_REQUEST,
            "deactivation_failed",
            e.to_string(),
        )
    })?;
    if let Some(ref audit) = state.residency_audit {
        let requester = auth.as_ref().and_then(|a| a.0.sub());
        audit
            .append_warn("outbreak_deactivated", None, requester, None, false, None)
            .await;
    }
    Ok(Json(serde_json::json!({
        "policy": body.policy,
        "active": false,
        "reason": body.reason,
    })))
}

async fn post_approve_download(
    State(state): State<OutbreakRouterState>,
    auth: Option<Extension<AuthClaims>>,
    Path(drs_id): Path<String>,
    Json(body): Json<ApproveDownloadRequest>,
) -> Result<Json<serde_json::Value>, Response> {
    require_activator(&auth)?;
    let active = state.service.active_policies().await.map_err(|e| {
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            e.to_string(),
        )
    })?;
    let policy = active.into_iter().next().ok_or_else(|| {
        api_error(
            StatusCode::BAD_REQUEST,
            "no_active_policy",
            "no active outbreak policy".to_string(),
        )
    })?;
    state
        .service
        .approve_download(&policy, &drs_id, &body)
        .await
        .map_err(|e| api_error(StatusCode::BAD_REQUEST, "approval_failed", e.to_string()))?;
    Ok(Json(serde_json::json!({
        "drs_id": drs_id,
        "policy": policy,
        "recipient": body.recipient,
        "approved": true,
    })))
}

#[derive(Deserialize)]
struct ActivationsQuery {
    #[serde(default)]
    active: Option<bool>,
    #[serde(default)]
    limit: Option<i64>,
}

#[derive(Deserialize)]
struct PolicyListQuery {
    #[serde(default)]
    policy: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    before_id: Option<i64>,
}

fn internal(e: impl std::fmt::Display) -> Response {
    api_error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal_error",
        e.to_string(),
    )
}

/// `GET /api/v1/outbreak/policies`: configured policies with their current activation.
async fn get_policies(
    State(state): State<OutbreakRouterState>,
    auth: Option<Extension<AuthClaims>>,
) -> Result<Json<serde_json::Value>, Response> {
    require_activator(&auth)?;
    let active = state
        .service
        .list_activations(true, 500)
        .await
        .map_err(internal)?;
    let policies: Vec<serde_json::Value> = state
        .service
        .config()
        .policies
        .iter()
        .map(|p| {
            let activation = active.iter().find(|a| a.policy_name == p.name);
            serde_json::json!({
                "name": p.name,
                "trigger_pathogen": p.trigger_pathogen,
                "emergency_recipients": p.emergency_recipients,
                "access_level": p.access_level,
                "gisaid_auto_package": p.gisaid_auto_package,
                "active": activation.is_some(),
                "activation": activation,
            })
        })
        .collect();
    Ok(Json(serde_json::json!({
        "enabled": state.service.is_enabled(),
        "policies": policies,
    })))
}

/// `GET /api/v1/outbreak/activations?active=true&limit=50`: activation history.
async fn get_activations(
    State(state): State<OutbreakRouterState>,
    auth: Option<Extension<AuthClaims>>,
    Query(q): Query<ActivationsQuery>,
) -> Result<Json<serde_json::Value>, Response> {
    require_activator(&auth)?;
    let rows = state
        .service
        .list_activations(q.active.unwrap_or(false), q.limit.unwrap_or(50))
        .await
        .map_err(internal)?;
    Ok(Json(serde_json::json!({ "activations": rows })))
}

/// `GET /api/v1/outbreak/approvals?policy=…&limit=50`: download approvals.
async fn get_approvals(
    State(state): State<OutbreakRouterState>,
    auth: Option<Extension<AuthClaims>>,
    Query(q): Query<PolicyListQuery>,
) -> Result<Json<serde_json::Value>, Response> {
    require_activator(&auth)?;
    let rows = state
        .service
        .list_download_approvals(q.policy.as_deref(), q.limit.unwrap_or(50))
        .await
        .map_err(internal)?;
    Ok(Json(serde_json::json!({ "approvals": rows })))
}

/// `GET /api/v1/outbreak/audit?policy=…&limit=50&before_id=…`: the append-only
/// `outbreak_audit` trail, newest first. `next_before_id` pages further back.
async fn get_audit(
    State(state): State<OutbreakRouterState>,
    auth: Option<Extension<AuthClaims>>,
    Query(q): Query<PolicyListQuery>,
) -> Result<Json<serde_json::Value>, Response> {
    require_activator(&auth)?;
    let limit = q.limit.unwrap_or(50);
    let rows = state
        .service
        .list_audit(q.policy.as_deref(), q.before_id, limit)
        .await
        .map_err(internal)?;
    let next = if rows.len() as i64 >= limit.clamp(1, 500) {
        rows.last().map(|r| r.id)
    } else {
        None
    };
    Ok(Json(
        serde_json::json!({ "entries": rows, "next_before_id": next }),
    ))
}

#[allow(clippy::result_large_err)]
fn require_activator(auth: &Option<Extension<AuthClaims>>) -> Result<(), Response> {
    let claims = auth.as_ref().ok_or_else(|| {
        api_error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "authentication required".to_string(),
        )
    })?;
    if !claims.0.is_outbreak_activator() && !claims.0.is_admin() {
        return Err(api_error(
            StatusCode::FORBIDDEN,
            "forbidden",
            "outbreak_activator role required".to_string(),
        ));
    }
    Ok(())
}

#[allow(clippy::result_large_err)]
fn activator_sub(auth: Option<&Extension<AuthClaims>>) -> Result<String, Response> {
    let claims = auth.ok_or_else(|| {
        api_error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "authentication required".to_string(),
        )
    })?;
    if !claims.0.is_outbreak_activator() && !claims.0.is_admin() {
        return Err(api_error(
            StatusCode::FORBIDDEN,
            "forbidden",
            "outbreak_activator role required".to_string(),
        ));
    }
    Ok(claims.0.sub().unwrap_or("unknown").to_string())
}

fn api_error(status: StatusCode, code: &'static str, message: String) -> Response {
    (status, Json(ApiError { code, message })).into_response()
}
