// SPDX-License-Identifier: Apache-2.0
//! Ferrum object API on DRS objects (`/api/v1/drs/objects…`): list, create,
//! update, delete, bundle pages, provenance. Byte streaming and views live in
//! `ferrum_drs::handlers` as library functions shared with htsget.

use axum::{
    extract::{Extension, Path, Query, State},
    http::HeaderMap,
    Json,
};
use ferrum_drs::access::check_object_metadata_access;
use ferrum_drs::error::{DrsError, Result};
use ferrum_drs::state::AppState;
use ferrum_drs::types::*;
use std::sync::Arc;
use utoipa::ToSchema;

/// Query params for GET /objects/{object_id}/contents.
/// Returns direct bundle members with cursor pagination.
#[derive(Debug, serde::Deserialize, utoipa::IntoParams, ToSchema)]
pub struct BundleContentsQuery {
    /// Opaque cursor (base64) for pagination.
    pub page_token: Option<String>,
    /// Max items per page.
    pub page_size: Option<u32>,
}

/// Paginated list of direct bundle members.
#[derive(Debug, serde::Serialize, ToSchema)]
pub struct BundleContentsPage {
    pub contents: Vec<ContentsObject>,
    pub next_page_token: Option<String>,
}

/// GET /objects/{object_id}/contents — list direct bundle contents with cursor pagination.
#[utoipa::path(
    get,
    tag = "handlers",
    path = "/objects/{object_id}/contents",
    params(BundleContentsQuery),
    responses((status = 200, body = BundleContentsPage, description = "Bundle contents page"), (status = 404, description = "Not found"))
)]
pub async fn list_bundle_contents(
    State(state): State<Arc<AppState>>,
    Path(object_id): Path<String>,
    Query(params): Query<BundleContentsQuery>,
    headers: HeaderMap,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Json<BundleContentsPage>> {
    tracing::info!(object_id = %object_id, "DRS list_bundle_contents");
    let resolved = state.repo.resolve_id_or_uri(&object_id).await?;
    let canonical =
        resolved.ok_or_else(|| DrsError::NotFound(format!("object not found: {}", object_id)))?;

    check_object_metadata_access(
        &state,
        &canonical,
        auth.as_ref().map(|e| &e.0),
        ferrum_drs::handlers::federated_ads_base(&headers),
    )
    .await?;

    let page_size = params.page_size.unwrap_or(100);
    let (contents, next_page_token) = state
        .repo
        .list_bundle_contents_page(&canonical, params.page_token.as_deref(), page_size)
        .await?;

    let client_ip = headers
        .get("x-forwarded-for")
        .or_else(|| headers.get("x-real-ip"))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(',').next().unwrap_or(s).trim().to_string());
    let _ = state
        .repo
        .log_access(&canonical, None, "GET/contents", 200, client_ip.as_deref())
        .await;

    Ok(Json(BundleContentsPage {
        contents,
        next_page_token,
    }))
}

/// Fail closed when `require_auth` is on and the request has no bearer claims.
/// `workspace_id` does not skip this check. ADR-032: records `missing_bearer`.
fn reject_anonymous_mutation(
    state: &AppState,
    auth: &Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<()> {
    if ferrum_core::require_auth_enabled() && auth.is_none() {
        if let Some(sink) = state.denied_audit.as_ref() {
            std::sync::Arc::clone(sink).record_spawn(
                ferrum_core::DeniedReason::MissingBearer,
                None,
                None,
                None,
            );
        }
        return Err(DrsError::Unauthorized(
            "Bearer authentication required when require_auth is enabled".into(),
        ));
    }
    Ok(())
}

/// Register a stored file as an object (collector or admin).
#[utoipa::path(
    post,
    tag = "handlers",
    path = "/objects",
    request_body = CreateObjectRequest,
    responses((status = 200, body = CreatedResponse))
)]
pub async fn post_object(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateObjectRequest>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Json<CreatedResponse>> {
    reject_anonymous_mutation(&state, &auth)?;
    ferrum_drs::access::check_object_create(
        &state,
        req.workspace_id.as_deref(),
        auth.as_ref().map(|e| &e.0),
    )
    .await?;
    let claims = auth.as_ref().map(|e| &e.0);
    // The entry says which stored file it stands for, as `/api/v1/ingest/register` does, so it
    // needs the same role.
    if ferrum_core::require_auth_enabled() && !claims.is_some_and(|c| c.can_ingest()) {
        return Err(DrsError::Forbidden(
            "registering a stored file requires ferrum:collector or ferrum:admin; to add a file \
             of your own, upload it"
                .into(),
        ));
    }
    if req.storage_backend.eq_ignore_ascii_case("url") {
        ferrum_core::validate_url_ssrf(&req.storage_key, &ferrum_core::SsrfPolicy::default())
            .map_err(|e| DrsError::Validation(e.to_string()))?;
    } else {
        ferrum_drs::access::check_stored_files(
            &state,
            std::slice::from_ref(&req.storage_key),
            claims,
        )
        .await?;
    }
    if let Some(ref name) = req.name {
        ferrum_core::validate_drs_name(name).map_err(|e| DrsError::Validation(e.to_string()))?;
    }
    if let Some(ref aliases) = req.aliases {
        for a in aliases {
            ferrum_core::validate_drs_name(a).map_err(|e| DrsError::Validation(e.to_string()))?;
        }
    }
    let id = state.repo.create_object(&req).await?;
    ferrum_drs::access::record_owner(&state, &id, auth.as_ref().map(|e| &e.0)).await?;
    ferrum_drs::access::record_ingest(
        &state,
        &id,
        auth.as_ref().map(|e| &e.0),
        ferrum_core::provenance::IngestChannel::ApiRegister,
        |_| {},
    )
    .await;
    // JSON create must trigger the same Beacon/htsget hooks as multipart ingest (N4 / UPSTREAM).
    ferrum_drs::pipeline_hooks::schedule_post_ingest_hooks(
        state.clone(),
        id.clone(),
        req.name.clone(),
        req.mime_type.clone(),
    );
    Ok(Json(CreatedResponse { id }))
}

#[derive(serde::Serialize, ToSchema)]
pub struct CreatedResponse {
    pub id: String,
}

/// Update object (its owner, an editor of its workspace, or an admin).
#[utoipa::path(
    put,
    tag = "handlers",
    path = "/objects/{object_id}",
    request_body = UpdateObjectRequest,
    responses((status = 200, body = UpdatedResponse), (status = 404, description = "Not found"))
)]
pub async fn put_object(
    State(state): State<Arc<AppState>>,
    Path(object_id): Path<String>,
    Json(req): Json<UpdateObjectRequest>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Json<UpdatedResponse>> {
    reject_anonymous_mutation(&state, &auth)?;
    if let Some(ref name) = req.name {
        ferrum_core::validate_drs_name(name).map_err(|e| DrsError::Validation(e.to_string()))?;
    }
    if let Some(ref aliases) = req.aliases {
        for a in aliases {
            ferrum_core::validate_drs_name(a).map_err(|e| DrsError::Validation(e.to_string()))?;
        }
    }
    let canonical = state
        .repo
        .resolve_id_or_uri(&object_id)
        .await?
        .ok_or_else(|| DrsError::NotFound(format!("object not found: {}", object_id)))?;
    // Only an object the caller may see can be changed (owner isolation, workspaces, …).
    check_object_metadata_access(&state, &canonical, auth.as_ref().map(|e| &e.0), None).await?;
    ferrum_drs::access::check_object_change(&state, &canonical, auth.as_ref().map(|e| &e.0))
        .await?;
    let updated = state.repo.update_object(&canonical, &req).await?;
    Ok(Json(UpdatedResponse { updated }))
}

#[derive(serde::Serialize, ToSchema)]
pub struct UpdatedResponse {
    pub updated: bool,
}

/// Delete object (its owner, an editor of its workspace, or an admin).
#[utoipa::path(
    delete,
    tag = "handlers",
    path = "/objects/{object_id}",
    responses((status = 200, body = DeletedResponse), (status = 404, description = "Not found"))
)]
pub async fn delete_object(
    State(state): State<Arc<AppState>>,
    Path(object_id): Path<String>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Json<DeletedResponse>> {
    reject_anonymous_mutation(&state, &auth)?;
    let canonical = state
        .repo
        .resolve_id_or_uri(&object_id)
        .await?
        .ok_or_else(|| DrsError::NotFound(format!("object not found: {}", object_id)))?;
    // Only an object the caller may see can be deleted (owner isolation, workspaces, …).
    check_object_metadata_access(&state, &canonical, auth.as_ref().map(|e| &e.0), None).await?;
    ferrum_drs::access::check_object_change(&state, &canonical, auth.as_ref().map(|e| &e.0))
        .await?;
    let deleted = state.repo.delete_object(&canonical).await?;
    Ok(Json(DeletedResponse { deleted }))
}

#[derive(serde::Serialize, ToSchema)]
pub struct DeletedResponse {
    pub deleted: bool,
}

/// Owner of an object (owner isolation, `[drs.isolation]`).
#[derive(Debug, serde::Deserialize, serde::Serialize, ToSchema)]
pub struct ObjectOwner {
    pub owner_sub: Option<String>,
    pub owner_team: Option<String>,
}

/// Set an object's owner (admin). For imports from another DRS, where the
/// importing admin is not the owner (e.g. BRA standalone's local DRS).
#[utoipa::path(
    put,
    tag = "handlers",
    path = "/objects/{object_id}/owner",
    request_body = ObjectOwner,
    responses(
        (status = 200, body = ObjectOwner),
        (status = 403, description = "Not an admin"),
        (status = 404, description = "Not found")
    )
)]
pub async fn put_object_owner(
    State(state): State<Arc<AppState>>,
    Path(object_id): Path<String>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    Json(owner): Json<ObjectOwner>,
) -> Result<Json<ObjectOwner>> {
    let is_admin = auth.as_ref().is_some_and(|e| e.0.is_admin());
    if !is_admin {
        return Err(DrsError::Forbidden(
            "setting an owner requires ferrum:admin".into(),
        ));
    }
    let canonical = state
        .repo
        .resolve_id_or_uri(&object_id)
        .await?
        .ok_or_else(|| DrsError::NotFound(format!("object not found: {}", object_id)))?;
    state
        .repo
        .set_owner(
            &canonical,
            owner.owner_sub.as_deref(),
            owner.owner_team.as_deref(),
        )
        .await?;
    let (owner_sub, owner_team) = state.repo.get_owner(&canonical).await?;
    Ok(Json(ObjectOwner {
        owner_sub,
        owner_team,
    }))
}

/// List objects (admin) with pagination and filters.
#[utoipa::path(
    get,
    tag = "handlers",
    path = "/objects",
    responses((status = 200, body = [DrsObject]))
)]
pub async fn list_objects(
    State(state): State<Arc<AppState>>,
    Query(q): Query<ListObjectsQuery>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Json<Vec<DrsObject>>> {
    let require_auth = matches!(
        std::env::var("FERRUM_AUTH__REQUIRE_AUTH").as_deref(),
        Ok("true")
    );
    let workspace_id = if let Some(ref ws_id) = q.workspace_id {
        if require_auth {
            let sub = auth.as_ref().and_then(|c| c.sub()).ok_or_else(|| {
                DrsError::Forbidden("workspace_id requires authentication".into())
            })?;
            let is_member = ferrum_access::get_workspace_member_role(state.repo.pool(), ws_id, sub)
                .await
                .map_err(|e| DrsError::Other(e.into()))?
                .is_some();
            if !is_member {
                return Err(DrsError::Forbidden("not a member of this workspace".into()));
            }
        }
        q.workspace_id.as_deref()
    } else {
        None
    };
    let limit = q.limit.unwrap_or(100).min(1000) as usize;
    let offset = q.offset.unwrap_or(0) as usize;
    // Only objects the caller may see, by the same rules as GET /objects/{id}
    // (dataset and workspace binding, Outbreak Mode, consent, …). `offset` and
    // `limit` count visible objects, so pages stay full.
    let claims = auth.as_ref().map(|e| &e.0);
    ferrum_drs::access::check_may_list(&state, claims)?;
    let mut visible = Vec::new();
    let mut skipped = 0usize;
    let mut raw_offset = 0u32;
    while visible.len() < limit {
        let batch = state
            .repo
            .list_objects(
                LIST_BATCH,
                raw_offset,
                q.mime_type.as_deref(),
                q.min_size,
                q.max_size,
                workspace_id,
            )
            .await?;
        if batch.is_empty() {
            break;
        }
        raw_offset += LIST_BATCH;
        for obj in batch {
            if !ferrum_drs::access::is_object_visible(&state, &obj.id, claims).await? {
                continue;
            }
            if skipped < offset {
                skipped += 1;
                continue;
            }
            visible.push(obj);
            if visible.len() == limit {
                break;
            }
        }
    }
    Ok(Json(visible))
}

/// Rows read per round while filling a page of visible objects.
const LIST_BATCH: u32 = 200;

/// Query params for GET /objects/{object_id}/provenance
#[derive(Debug, serde::Deserialize, utoipa::IntoParams, ToSchema)]
pub struct ProvenanceQuery {
    /// upstream | downstream | both
    #[serde(default = "default_direction")]
    pub direction: String,
    #[serde(default = "default_depth")]
    pub depth: Option<u32>,
}

fn default_direction() -> String {
    "upstream".to_string()
}
fn default_depth() -> Option<u32> {
    Some(10)
}

/// GET /objects/{object_id}/provenance — lineage graph (upstream/downstream/both).
#[utoipa::path(
    get,
    tag = "handlers",
    path = "/objects/{object_id}/provenance",
    params(ProvenanceQuery),
    responses((status = 200, description = "Provenance graph"), (status = 404, description = "Not found"), (status = 503, description = "Provenance not configured"))
)]
pub async fn get_object_provenance(
    State(state): State<Arc<AppState>>,
    Path(object_id): Path<String>,
    Query(q): Query<ProvenanceQuery>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Json<ProvenanceResponse>> {
    let store = state
        .provenance_store
        .as_ref()
        .ok_or_else(|| DrsError::Other(anyhow::anyhow!("provenance not configured")))?;
    let canonical = state
        .repo
        .resolve_id_or_uri(&object_id)
        .await?
        .ok_or_else(|| DrsError::NotFound(format!("object not found: {}", object_id)))?;
    let claims = auth.as_ref().map(|e| &e.0);
    // Until v0.5.23 the graph, with file names, was given to anyone who knew the id.
    check_object_metadata_access(&state, &canonical, claims, None).await?;
    let depth = q.depth.unwrap_or(10).clamp(1, 20);
    let mut graph = match q.direction.as_str() {
        "downstream" => store.downstream(&canonical, depth).await?,
        "both" => store.both(&canonical, depth).await?,
        _ => store.upstream(&canonical, depth).await?,
    };
    let mut hidden = std::collections::HashSet::new();
    for id in graph.object_ids() {
        if !ferrum_drs::access::is_object_visible(&state, &id, claims).await? {
            hidden.insert(id);
        }
    }
    graph.remove_objects(&hidden);
    graph.redact_people(
        claims.and_then(|c| c.sub()),
        claims.is_some_and(|c| c.is_admin()),
    );
    Ok(Json(ProvenanceResponse {
        object_id: canonical,
        direction: q.direction.clone(),
        graph: ProvenanceGraphResponse {
            nodes: graph.nodes.clone(),
            edges: graph.edges.clone(),
            mermaid: graph.to_mermaid(),
        },
    }))
}

#[derive(serde::Serialize, ToSchema)]
pub struct ProvenanceResponse {
    pub object_id: String,
    pub direction: String,
    pub graph: ProvenanceGraphResponse,
}

#[derive(serde::Serialize, ToSchema)]
pub struct ProvenanceGraphResponse {
    pub nodes: Vec<ferrum_core::ProvenanceNode>,
    pub edges: Vec<ferrum_core::ProvenanceEdge>,
    pub mermaid: String,
}

/// What the ingest content check (Q1) found for an object.
#[derive(Debug, serde::Serialize, ToSchema)]
pub struct ContentCheckResponse {
    pub object_id: String,
    /// The stored record (`declared`, `detected`, `verdict`, `outcome`, `message`), or
    /// null when the object was stored without a check (check off, sync upload, or stored
    /// before the check existed).
    #[schema(value_type = Option<Object>)]
    pub content_check: Option<serde_json::Value>,
}

async fn content_check_of(state: &AppState, canonical: &str) -> Result<ContentCheckResponse> {
    let record = ferrum_drs::content_check::load_record(&state.repo, canonical).await?;
    Ok(ContentCheckResponse {
        object_id: canonical.to_string(),
        content_check: record.and_then(|r| serde_json::from_str(&r).ok()),
    })
}

/// Read the ingest content check of an object (same access as its metadata).
#[utoipa::path(
    get,
    tag = "handlers",
    path = "/objects/{object_id}/content-check",
    responses(
        (status = 200, body = ContentCheckResponse),
        (status = 404, description = "Not found")
    )
)]
pub async fn get_object_content_check(
    State(state): State<Arc<AppState>>,
    Path(object_id): Path<String>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Json<ContentCheckResponse>> {
    let canonical = state
        .repo
        .resolve_id_or_uri(&object_id)
        .await?
        .ok_or_else(|| DrsError::NotFound(format!("object not found: {}", object_id)))?;
    check_object_metadata_access(&state, &canonical, auth.as_ref().map(|e| &e.0), None).await?;
    Ok(Json(content_check_of(&state, &canonical).await?))
}

/// Release an object the ingest content check quarantined (admin). Its bytes become
/// readable under the usual access rules, and the post-ingest work it was held back
/// from (htsget flag, object events) runs now.
#[utoipa::path(
    post,
    tag = "handlers",
    path = "/objects/{object_id}/content-check/release",
    responses(
        (status = 200, body = ContentCheckResponse),
        (status = 403, description = "Not an admin"),
        (status = 404, description = "Not found"),
        (status = 400, description = "Not quarantined")
    )
)]
pub async fn release_object_content_check(
    State(state): State<Arc<AppState>>,
    Path(object_id): Path<String>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Json<ContentCheckResponse>> {
    let claims = auth.as_ref().map(|e| &e.0);
    if !claims.is_some_and(|c| c.is_admin()) {
        return Err(DrsError::Forbidden(
            "releasing a quarantined object requires ferrum:admin".into(),
        ));
    }
    let canonical = state
        .repo
        .resolve_id_or_uri(&object_id)
        .await?
        .ok_or_else(|| DrsError::NotFound(format!("object not found: {}", object_id)))?;
    let record = ferrum_drs::content_check::load_record(&state.repo, &canonical)
        .await?
        .ok_or_else(|| DrsError::Conflict(format!("object {canonical} is not quarantined")))?;
    let at = ferrum_core::timefmt::WireTime::wire_rfc3339(&time::OffsetDateTime::now_utc());
    let released = ferrum_drs::content_check::released(&record, claims.and_then(|c| c.sub()), &at)
        .ok_or_else(|| DrsError::Conflict(format!("object {canonical} is not quarantined")))?;
    ferrum_drs::content_check::store_record(state.repo.as_ref(), &canonical, Some(&released))
        .await?;
    if let Some(sink) = state.residency_audit.as_ref() {
        sink.append_warn(
            "content_check_released",
            Some(&canonical),
            claims.and_then(|c| c.sub()),
            None,
            false,
            None,
        )
        .await;
    }
    if let Some(obj) = state.repo.get_object(&canonical, false).await? {
        ferrum_drs::pipeline_hooks::schedule_post_ingest_hooks(
            Arc::clone(&state),
            canonical.clone(),
            obj.name,
            obj.mime_type,
        );
    }
    Ok(Json(content_check_of(&state, &canonical).await?))
}
