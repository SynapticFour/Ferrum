// SPDX-License-Identifier: Apache-2.0
//! Ingest HTTP handlers (`/api/v1/drs/ingest/{file,url,batch}`). The upload
//! engine (spooling, Crypt4GH, checksums, registration) is the library in
//! `ferrum_drs::ingest`.

use axum::{
    extract::{Extension, Multipart, State},
    Json,
};
use ferrum_drs::error::{DrsError, Result};
use ferrum_drs::ingest::*;
use ferrum_drs::state::AppState;
use ferrum_drs::types::{
    CreateObjectRequest, IngestBatchItem, IngestBatchRequest, IngestUrlRequest,
};
use sha2::{Digest, Sha256, Sha512};
use std::sync::Arc;
use tokio::io::AsyncReadExt;
use utoipa::ToSchema;

/// Multipart file upload; computes checksums, stores file, creates DRS object. Optional encrypt=true.
#[utoipa::path(
    post,
    tag = "ingest",
    path = "/ingest/file",
    responses((status = 200, body = IngestFileResponse))
)]
pub async fn ingest_file(
    State(state): State<Arc<AppState>>,
    mut multipart: Multipart,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Json<IngestFileResponse>> {
    let claims = auth.as_ref().map(|e| &e.0);
    // Refuse before reading the body.
    if claims.is_none() {
        reject_anonymous_ingest(&state)?;
    }
    let max_bytes = state.ingest.effective_max_upload_bytes();
    let (parsed, spooled) = parse_multipart_upload_spooled(&mut multipart, max_bytes).await?;
    let spooled = spooled
        .filter(|f| !parsed.nothing_sent(f.size))
        .ok_or_else(|| DrsError::Validation("no file in multipart".into()))?;
    let res = process_upload_from_spooled(
        state,
        claims,
        parsed,
        spooled.path.to_path_buf(),
        spooled.size,
    )
    .await?;
    // The temporary file is removed here, after the object was stored.
    drop(spooled);
    Ok(Json(res))
}

/// Register external URL as DRS object (no local copy).
#[utoipa::path(
    post,
    tag = "ingest",
    path = "/ingest/url",
    request_body = IngestUrlRequest,
    responses((status = 200, body = IngestUrlResponse))
)]
pub async fn ingest_url(
    State(state): State<Arc<AppState>>,
    Json(req): Json<IngestUrlRequest>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Json<IngestUrlResponse>> {
    if auth.is_none() {
        reject_anonymous_ingest(&state)?;
    }
    ferrum_drs::access::check_object_create(
        &state,
        req.workspace_id.as_deref(),
        auth.as_ref().map(|e| &e.0),
    )
    .await?;
    let policy = ferrum_core::SsrfPolicy::default();
    ferrum_core::validate_url_ssrf(&req.url, &policy)
        .map_err(|e| DrsError::Validation(e.to_string()))?;
    if let Some(ref name) = req.name {
        ferrum_core::validate_drs_name(name).map_err(|e| DrsError::Validation(e.to_string()))?;
    }
    if let Some(ref aliases) = req.aliases {
        for a in aliases {
            ferrum_core::validate_drs_name(a).map_err(|e| DrsError::Validation(e.to_string()))?;
        }
    }
    let object_id = ulid::Ulid::new().to_string();
    let req_create = CreateObjectRequest {
        name: req.name.or_else(|| Some(req.url.clone())),
        description: Some(format!("External URL: {}", req.url)),
        mime_type: req.mime_type,
        size: 0,
        checksums: vec![],
        aliases: req.aliases,
        storage_backend: "url".to_string(),
        storage_key: req.url,
        is_encrypted: Some(false),
        crypt4gh_key_id: None,
        workspace_id: req.workspace_id,
        ont_metrics: None,
        gisaid_metadata: None,
        metadata_ref: None,
    };
    state
        .repo
        .create_object_with_id(&req_create, Some(object_id.clone()))
        .await?;
    ferrum_drs::access::record_owner(&state, &object_id, auth.as_ref().map(|e| &e.0)).await?;
    ferrum_drs::access::record_ingest(
        &state,
        &object_id,
        auth.as_ref().map(|e| &e.0),
        ferrum_core::provenance::IngestChannel::UrlRegister,
        |_| {},
    )
    .await;
    if let Some(ref store) = state.provenance_store {
        if let Some(ref uris) = req.derived_from {
            for uri in uris {
                if let Some((_host, from_id)) = ferrum_drs::uri::parse_drs_uri(uri) {
                    if let Ok(Some(canonical)) = state.repo.resolve_id_or_uri(&from_id).await {
                        if let Err(e) = store.record_derived_from(&canonical, &object_id).await {
                            tracing::warn!(error = %e, "provenance record_derived_from failed");
                        }
                    }
                }
            }
        }
    }
    Ok(Json(IngestUrlResponse { id: object_id }))
}

#[derive(serde::Serialize, ToSchema)]
pub struct IngestUrlResponse {
    pub id: String,
}

/// Bulk register URLs (and optionally paths) as DRS objects.
#[utoipa::path(
    post,
    tag = "ingest",
    path = "/ingest/batch",
    request_body = IngestBatchRequest,
    responses((status = 200, body = IngestBatchResponse))
)]
pub async fn ingest_batch(
    State(state): State<Arc<AppState>>,
    Json(req): Json<IngestBatchRequest>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Json<IngestBatchResponse>> {
    if auth.is_none() {
        reject_anonymous_ingest(&state)?;
    }
    ferrum_drs::access::check_object_create(
        &state,
        req.workspace_id.as_deref(),
        auth.as_ref().map(|e| &e.0),
    )
    .await?;
    let mut ids = Vec::new();
    let policy = ferrum_core::SsrfPolicy::default();
    for item in req.items {
        match item {
            IngestBatchItem::Url {
                url,
                name,
                mime_type,
                derived_from,
            } => {
                ferrum_core::validate_url_ssrf(&url, &policy)
                    .map_err(|e| DrsError::Validation(e.to_string()))?;
                if let Some(ref n) = name {
                    ferrum_core::validate_drs_name(n)
                        .map_err(|e| DrsError::Validation(e.to_string()))?;
                }
                let create = CreateObjectRequest {
                    name: name.or_else(|| Some(url.clone())),
                    description: Some(format!("External: {}", url)),
                    mime_type,
                    size: 0,
                    checksums: vec![],
                    aliases: None,
                    storage_backend: "url".to_string(),
                    storage_key: url,
                    is_encrypted: Some(false),
                    crypt4gh_key_id: None,
                    workspace_id: req.workspace_id.clone(),
                    ont_metrics: None,
                    gisaid_metadata: None,
                    metadata_ref: None,
                };
                let id = state.repo.create_object(&create).await?;
                ferrum_drs::access::record_owner(&state, &id, auth.as_ref().map(|e| &e.0)).await?;
                ferrum_drs::access::record_ingest(
                    &state,
                    &id,
                    auth.as_ref().map(|e| &e.0),
                    ferrum_core::provenance::IngestChannel::UrlRegister,
                    |_| {},
                )
                .await;
                if let Some(ref store) = state.provenance_store {
                    if let Some(ref uris) = derived_from {
                        for uri in uris {
                            if let Some((_host, from_id)) = ferrum_drs::uri::parse_drs_uri(uri) {
                                if let Ok(Some(canonical)) =
                                    state.repo.resolve_id_or_uri(&from_id).await
                                {
                                    if let Err(e) = store.record_derived_from(&canonical, &id).await
                                    {
                                        tracing::warn!(error = %e, "provenance record_derived_from failed");
                                    }
                                }
                            }
                        }
                    }
                }
                ids.push(id);
            }
            IngestBatchItem::Path {
                path,
                name,
                derived_from,
            } => {
                if let Some(ref n) = name {
                    ferrum_core::validate_drs_name(n)
                        .map_err(|e| DrsError::Validation(e.to_string()))?;
                }
                let storage = state
                    .storage
                    .as_ref()
                    .ok_or_else(|| DrsError::Validation("batch path requires storage".into()))?;
                // Copy through a temporary file in fixed-size pieces: memory use does not
                // depend on the object size.
                let reader = storage
                    .get(&path)
                    .await
                    .map_err(|e| DrsError::Other(e.into()))?;
                let (copy, sha256_hex) = spool_reader_to_temp(reader).await?;
                if copy.size == 0 {
                    return Err(DrsError::Validation(format!(
                        "empty object at path: {}",
                        path
                    )));
                }
                let size = copy.size as i64;
                let object_name = name.or(Some(path));
                // Q1: the same content check as an upload.
                let head = ferrum_drs::content_check::read_head(&copy.path)
                    .await
                    .map_err(|e| DrsError::Other(e.into()))?;
                let content_record = ferrum_drs::content_check::gate(
                    state.ingest.content_check,
                    &head,
                    object_name.as_deref(),
                    None,
                )?;
                let object_id = ulid::Ulid::new().to_string();
                let storage_key = format!("drs/{}", object_id);
                let create = CreateObjectRequest {
                    name: object_name,
                    description: None,
                    mime_type: None,
                    size,
                    // SHA-256 now (computed while copying); SHA-512 and MD5 follow in the background.
                    checksums: vec![plaintext_sha256(sha256_hex)],
                    aliases: None,
                    storage_backend: state.object_storage_backend.clone(),
                    storage_key: storage_key.clone(),
                    is_encrypted: Some(false),
                    crypt4gh_key_id: None,
                    workspace_id: req.workspace_id.clone(),
                    ont_metrics: None,
                    gisaid_metadata: None,
                    metadata_ref: None,
                };
                register_stored_object(
                    storage,
                    state.repo.as_ref(),
                    &create,
                    &object_id,
                    StoredSource::File(&copy.path),
                )
                .await?;
                drop(copy);
                let id = object_id;
                ferrum_drs::access::record_owner(&state, &id, auth.as_ref().map(|e| &e.0)).await?;
                ferrum_drs::access::record_ingest(
                    &state,
                    &id,
                    auth.as_ref().map(|e| &e.0),
                    ferrum_core::provenance::IngestChannel::PathImport,
                    |_| {},
                )
                .await;
                ferrum_drs::content_check::store_record(
                    state.repo.as_ref(),
                    &id,
                    content_record.as_ref(),
                )
                .await?;

                state.repo.set_checksum_status(&id, "pending").await?;

                // Background task to compute checksums by streaming from storage.
                let repo = Arc::clone(&state.repo);
                let storage_key_bg = storage_key.clone();
                let object_id_bg = id.clone();
                let storage_bg = Arc::clone(storage);
                tokio::spawn(async move {
                    let mut reader = match storage_bg.get(&storage_key_bg).await {
                        Ok(r) => r,
                        Err(e) => {
                            tracing::error!(object_id = %object_id_bg, error = %e, "batch checksum compute: failed to open storage object");
                            let _ = repo
                                .set_checksum_status(&object_id_bg, &format!("failed:{e}"))
                                .await;
                            return;
                        }
                    };

                    let mut buf = vec![0u8; 64 * 1024];
                    let mut sha256 = Sha256::new();
                    let mut sha512 = Sha512::new();
                    let mut md5_hasher = md5::Context::new();

                    loop {
                        let n = match reader.read(&mut buf).await {
                            Ok(n) => n,
                            Err(e) => {
                                tracing::error!(object_id = %object_id_bg, error = %e, "batch checksum compute: read failed");
                                let _ = repo
                                    .set_checksum_status(&object_id_bg, &format!("failed:{e}"))
                                    .await;
                                return;
                            }
                        };
                        if n == 0 {
                            break;
                        }
                        sha256.update(&buf[..n]);
                        sha512.update(&buf[..n]);
                        md5_hasher.consume(&buf[..n]);
                    }

                    let sha256_hex = hex::encode(sha256.finalize());
                    let sha512_hex = hex::encode(sha512.finalize());
                    let md5_hex = format!("{:x}", md5_hasher.compute());

                    let checksum_pairs = vec![
                        ("sha-256", sha256_hex.as_str()),
                        ("sha-512", sha512_hex.as_str()),
                        ("md5", md5_hex.as_str()),
                    ];

                    if let Err(e) = repo.upsert_checksums(&object_id_bg, &checksum_pairs).await {
                        tracing::error!(object_id = %object_id_bg, error = %e, "batch checksum compute: db upsert failed");
                        let _ = repo
                            .set_checksum_status(&object_id_bg, &format!("failed:{e}"))
                            .await;
                        return;
                    }

                    let _ = repo.set_checksum_status(&object_id_bg, "computed").await;
                });
                if let Some(ref store) = state.provenance_store {
                    if let Some(ref uris) = derived_from {
                        for uri in uris {
                            if let Some((_host, from_id)) = ferrum_drs::uri::parse_drs_uri(uri) {
                                if let Ok(Some(canonical)) =
                                    state.repo.resolve_id_or_uri(&from_id).await
                                {
                                    if let Err(e) = store.record_derived_from(&canonical, &id).await
                                    {
                                        tracing::warn!(error = %e, "provenance record_derived_from failed");
                                    }
                                }
                            }
                        }
                    }
                }
                ids.push(id);
            }
        }
    }
    Ok(Json(IngestBatchResponse { ids }))
}

#[derive(serde::Serialize, ToSchema)]
pub struct IngestBatchResponse {
    pub ids: Vec<String>,
}
