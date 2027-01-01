// SPDX-License-Identifier: Apache-2.0
//! DRS HTTP handlers.

use crate::access::{check_object_byte_access, check_object_metadata_access};
use crate::checkpoint::{create_checkpoint, load_checkpoint, update_checkpoint_progress};
use crate::error::{DrsError, Result};
use crate::state::AppState;
use crate::types::*;
use axum::{
    body::Body,
    extract::{Extension, Path, Query, State},
    http::{header::CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use bytes::Bytes;
use ferrum_core::timefmt::WireTime;
use ferrum_core::{FerrumError, Organization, ServiceInfo, ServiceType};
use ferrum_crypt4gh::{
    recipient_keys_from_pubkey, stream_decrypt, stream_reencrypt, KeyStore, LocalKeyStore,
};
use ferrum_storage::{ObjectStorage, TransferDirection};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use time::OffsetDateTime;
use tokio::io::{AsyncReadExt, AsyncWrite};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

pub fn federated_ads_base(_headers: &HeaderMap) -> Option<&str> {
    // Client-supplied X-ADS-Base-URL is ignored (SSRF / credential forwarding).
    // Dataset ADS checks use the operator-configured AdsIntrospectClient only.
    None
}
use utoipa::ToSchema;

#[derive(Debug, Deserialize, ToSchema)]
pub struct AccessQuery {
    pub resume_token: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct StreamQuery {
    pub resume_token: Option<String>,
    /// `raw=true`: send the stored bytes as they are (for Crypt4GH objects: the ciphertext
    /// encrypted to the node key, with HTTP `Range` support). htsget Crypt4GH tickets use this
    /// for the data segments; the client gets a header re-wrapped for its own key separately.
    pub raw: Option<bool>,
    /// A workflow engine's capability for this one object (ADR-047). It carries the
    /// decision already taken when the run was submitted, under the submitter's claims,
    /// because an engine has no Passport and a file parameter is a bare URL.
    pub input_token: Option<String>,
}

/// GA4GH service-info (DRS).
#[utoipa::path(get, path = "/service-info", tag = "handlers", responses((status = 200, body = ferrum_core::ServiceInfo)))]
pub async fn get_service_info() -> Json<ServiceInfo> {
    Json(ServiceInfo {
        id: "ferrum-drs".to_string(),
        name: "Ferrum DRS".to_string(),
        service_type: ServiceType {
            group: "org.ga4gh".to_string(),
            artifact: "drs".to_string(),
            version: "1.4.0".to_string(),
        },
        description: Some("GA4GH Data Repository Service 1.4".to_string()),
        organization: Some(Organization {
            name: "Ferrum".to_string(),
            url: None,
        }),
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

/// Get DRS object by id, alias, or drs://hostname/id URI. Use ?expand=true for bundle contents.
#[utoipa::path(
    get,
    tag = "handlers",
    path = "/objects/{object_id}",
    params(ExpandQuery),
    responses((status = 200, body = DrsObject, description = "Object metadata and access methods"), (status = 404, description = "Not found"))
)]
pub async fn get_object(
    State(state): State<Arc<AppState>>,
    Path(object_id): Path<String>,
    Query(params): Query<ExpandQuery>,
    headers: HeaderMap,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Response> {
    tracing::info!(object_id = %object_id, "DRS get_object");
    let resolved = state.repo.resolve_id_or_uri(&object_id).await?;
    tracing::info!(object_id = %object_id, resolved = ?resolved, "DRS resolve_id_or_uri");
    let canonical =
        resolved.ok_or_else(|| DrsError::NotFound(format!("object not found: {}", object_id)))?;
    check_object_metadata_access(
        &state,
        &canonical,
        auth.as_ref().map(|e| &e.0),
        federated_ads_base(&headers),
    )
    .await?;
    let obj = state
        .repo
        .get_object(&canonical, params.expand.unwrap_or(false))
        .await?
        .ok_or_else(|| DrsError::NotFound(format!("object not found: {}", object_id)))?;

    // Async checksum model: when metadata is `pending`, DRS must not leak partially computed checksums.
    // Learned from Broad Terra production behavior (DRS scaling issues).
    let checksum_status = state.repo.get_checksum_status(&canonical).await?;
    let mut obj = obj;
    obj.checksum_status = checksum_status.clone();
    if checksum_status.as_deref() == Some("pending") {
        obj.checksums = vec![];
        let mut res = Json(obj).into_response();
        res.headers_mut().insert(
            "X-Ferrum-Checksum-Status",
            HeaderValue::from_static("pending"),
        );
        return Ok(res);
    }
    if let Some(ref status) = checksum_status {
        if status.starts_with("failed:") || status == "deferred_low_power" {
            let mut res = Json(obj).into_response();
            if let Ok(v) = HeaderValue::from_str(status) {
                res.headers_mut().insert("X-Ferrum-Checksum-Status", v);
            }
            return Ok(res);
        }
    }

    let client_ip = headers
        .get("x-forwarded-for")
        .or_else(|| headers.get("x-real-ip"))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(',').next().unwrap_or(s).trim().to_string());
    let _ = state
        .repo
        .log_access(&canonical, None, "GET", 200, client_ip.as_deref())
        .await;
    Ok(Json(obj).into_response())
}

/// Query params for GET /objects/{object_id}. expand=true returns bundle contents recursively.
#[derive(Debug, serde::Deserialize, utoipa::IntoParams, ToSchema)]
pub struct ExpandQuery {
    /// If true, expand bundle contents (and nested bundles).
    pub expand: Option<bool>,
}

/// OPTIONS /objects/{object_id}: authorization discovery (DRS 1.4). Returns 204 when not supported.
#[utoipa::path(
    get,
    tag = "handlers",
    path = "/objects/{object_id}",
    responses((status = 204, description = "Authorizations not supported"))
)]
pub async fn options_object() -> impl IntoResponse {
    StatusCode::NO_CONTENT
}

/// Get access URL for an access_id (e.g. presigned URL).
///
/// Returns **`application/json`** body [`AccessUrl`]: a **URL string** (`url`), optional `headers`,
/// optional `expires_at` — **not** the object bytes. For raw octets Ferrum also offers **`GET /api/v1/drs/objects/{id}/stream`**
/// (binary stream; Ferrum API, not part of DRS).
///
/// **Storage:** `access_url` in the database may be a JSON string or `{"url":"…"}`; both are accepted.
///
/// **S3 / MinIO:** When a presigner is configured, `url` is replaced with a **presigned** HTTPS URL.
/// If presigning fails, the request returns an error (fail-closed).
#[utoipa::path(
    get,
    tag = "handlers",
    path = "/objects/{object_id}/access/{access_id}",
    responses((
        status = 200,
        body = AccessUrl,
        description = "JSON AccessUrl (url, optional headers, optional expires_at); not object bytes"
    ), (status = 404, description = "Not found"))
)]
pub async fn get_access(
    State(state): State<Arc<AppState>>,
    Path((object_id, access_id)): Path<(String, String)>,
    Query(access_query): Query<AccessQuery>,
    headers: HeaderMap,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Json<AccessUrl>> {
    let canonical = state
        .repo
        .resolve_id_or_uri(&object_id)
        .await?
        .ok_or_else(|| DrsError::NotFound(format!("object not found: {}", object_id)))?;
    check_object_byte_access(
        &state,
        &canonical,
        auth.as_ref().map(|e| &e.0),
        federated_ads_base(&headers),
    )
    .await?;
    let mut url = state
        .repo
        .get_access_url(&canonical, &access_id)
        .await?
        .ok_or_else(|| DrsError::NotFound(format!("access_id not found: {}", access_id)))?;

    let range = parse_range_header(headers.get("range"), 0);
    let storage_ref = state.repo.get_storage_ref(&canonical).await?;
    let rewrap_requested = headers
        .get("x-crypt4gh-public-key")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| !v.trim().is_empty());
    let encrypted_at_rest = storage_ref
        .as_ref()
        .map(|(_, _, encrypted)| *encrypted)
        .unwrap_or(false);
    // A presigned bucket URL is node-key ciphertext and never sees this header.
    // A rewrap request stays on Ferrum /stream, where the header is applied.
    if rewrap_requested && encrypted_at_rest {
        url.url = format!(
            "https://{}/api/v1/drs/objects/{canonical}/stream",
            state.repo.hostname()
        );
    } else if let (Some((backend, key, _)), Some(presigner)) =
        (storage_ref, state.s3_presigner.as_ref())
    {
        if backend.eq_ignore_ascii_case("s3") || backend.eq_ignore_ascii_case("minio") {
            // The bucket answers this URL without asking Ferrum again.
            crate::unchanged::check_unchanged(&state, &canonical, &key, None).await?;
            let expires_secs: i64 = 3600;
            url.expires_at = Some(
                (OffsetDateTime::now_utc() + time::Duration::seconds(expires_secs)).wire_rfc3339(),
            );
            let expires = std::time::Duration::from_secs(expires_secs as u64);
            match presigner.presign(key.as_str(), range, expires).await {
                Ok(presigned) => url.url = presigned,
                Err(e) => {
                    tracing::error!(?e, "presign failed");
                    return Err(DrsError::Other(anyhow::anyhow!(
                        "failed to generate presigned access URL"
                    )));
                }
            }
        }
    }

    let client_ip = headers
        .get("x-forwarded-for")
        .or_else(|| headers.get("x-real-ip"))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(',').next().unwrap_or(s).trim().to_string());
    let _ = state
        .repo
        .log_access(
            &canonical,
            Some(access_id.as_str()),
            "GET",
            200,
            client_ip.as_deref(),
        )
        .await;

    let mut resume_token = access_query.resume_token.clone();
    let mut bytes_completed = None;
    if let Some(ref token) = access_query.resume_token {
        if let Some(cp) = load_checkpoint(state.repo.pool(), token).await? {
            bytes_completed = Some(cp.completed_bytes);
            resume_token = Some(cp.resume_token);
        }
    } else if let (Some(bw), Some(obj)) = (
        &state.bandwidth,
        state.repo.get_object(&canonical, false).await?,
    ) {
        let class = bw.classify();
        let cp =
            create_checkpoint(state.repo.pool(), &canonical, "download", obj.size, class).await?;
        resume_token = Some(cp.resume_token);
        bytes_completed = Some(0);
    }

    if let Some(ref audit) = state.residency_audit {
        let requester = auth
            .as_ref()
            .and_then(|a| a.0.sub())
            .or(client_ip.as_deref());
        audit
            .append_warn(
                "data_accessed",
                Some(&canonical),
                requester,
                client_ip.as_deref(),
                false,
                None,
            )
            .await;
    }

    url.resume_token = resume_token;
    url.bytes_completed = bytes_completed;
    Ok(Json(url))
}

/// GET /objects/{object_id}/view — serve object body as HTML for browser viewing. Only for mime_type text/html; same auth as normal access.
/// Query of `GET /api/v1/drs/objects/{object_id}/sequence` (F4).
#[derive(Debug, Deserialize, ToSchema)]
pub struct SequenceQuery {
    /// Sequence name as it stands on the FASTA header line. Left out, the answer is the
    /// index of this object: every sequence with its length.
    pub name: Option<String>,
    /// First base, 0-based, as in htsget and refget. Default 0.
    pub start: Option<u64>,
    /// One past the last base. Default: the end of the sequence.
    pub end: Option<u64>,
    /// Bases per line in the answer; 0 keeps the sequence on one line. Default 60.
    pub line_width: Option<usize>,
}

/// A FASTA object read whole for a slice is capped: this endpoint has no random access
/// into the stored bytes, so the object is decompressed in memory.
pub const SEQUENCE_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// A single answer stays small enough to hold in memory on both sides.
pub const SEQUENCE_MAX_BASES: u64 = 10 * 1024 * 1024;

/// Read an object's plaintext bytes, with everything that has to happen on the way: the
/// Crypt4GH view where it is encrypted at rest, a cap so a node cannot be asked to hold a
/// genome in memory, the stored SHA-256 verified rather than assumed (A08, which also
/// proves the decryption), and gzip unpacked because the catalogue holds assemblies as
/// INSDC publishes them and plain gzip has no random access.
///
/// Extracted from the sequence endpoint so the GISAID package builder (F14) reads objects
/// the same way, checksum included. A submission package is the last place to serve bytes
/// nobody verified.
pub async fn read_object_plaintext(
    state: &AppState,
    canonical: &str,
    obj: &crate::types::DrsObject,
) -> Result<Vec<u8>> {
    let (_backend, key, is_encrypted) = state
        .repo
        .get_storage_ref(canonical)
        .await?
        .ok_or_else(|| DrsError::NotFound("no storage reference".into()))?;
    let storage = state
        .storage
        .as_ref()
        .ok_or_else(|| DrsError::Other(anyhow::anyhow!("storage not configured")))?;
    // Objects here are Crypt4GH at rest by default (ADR-041), and a pathogen assembly is
    // no exception: the slice is read through the same plaintext view that `/stream` and
    // htsget use, so encryption at rest costs the caller nothing.
    let reading: Arc<dyn ferrum_storage::ObjectStorage> = if is_encrypted {
        if !state.crypt4gh_decrypt_stream {
            return Err(DrsError::Validation(
                "this node does not decrypt Crypt4GH objects server-side (encryption.crypt4gh_decrypt_stream = false), so it cannot cut a sequence out of one; fetch the object and slice it where its key is"
                    .into(),
            ));
        }
        let keys = load_node_keys(state, canonical).await?;
        Arc::new(
            ferrum_crypt4gh::plaintext_storage::PlaintextStorage::new(Arc::clone(storage))
                .with_encrypted(&key, keys),
        )
    } else {
        Arc::clone(storage)
    };
    let mut reader = reading
        .get(&key)
        .await
        .map_err(|e| DrsError::Other(e.into()))?
        .take(SEQUENCE_MAX_BYTES + 1);
    let mut stored = Vec::new();
    reader
        .read_to_end(&mut stored)
        .await
        .map_err(|e| DrsError::Other(e.into()))?;
    if stored.len() as u64 > SEQUENCE_MAX_BYTES {
        return Err(DrsError::TooLarge(format!(
            "sequence slices read the object in memory, which is capped at {} MiB",
            SEQUENCE_MAX_BYTES / (1024 * 1024)
        )));
    }
    // A08, as on every other serve of stored bytes: the checksum is checked, not assumed.
    // The stored SHA-256 is the plaintext's, so this also proves the decryption above.
    if let Some(expected) = obj
        .checksums
        .iter()
        .find(|c| c.r#type.eq_ignore_ascii_case("sha-256"))
        .map(|c| c.checksum.as_str())
    {
        let actual = hex::encode(Sha256::digest(&stored));
        if !expected.eq_ignore_ascii_case(&actual) {
            tracing::error!(object_id = %canonical, "checksum_mismatch on serve");
            return Err(DrsError::Other(anyhow::anyhow!(
                "checksum verification failed"
            )));
        }
    }
    // The catalog holds assemblies as INSDC publishes them: gzip. Plain gzip has no
    // random access, which is why the whole object is read above.
    let plain = if stored.starts_with(&[0x1f, 0x8b]) {
        use std::io::Read;
        let mut out = Vec::new();
        flate2::read::MultiGzDecoder::new(&stored[..])
            .take(SEQUENCE_MAX_BYTES + 1)
            .read_to_end(&mut out)
            .map_err(|e| DrsError::Validation(format!("not readable as gzip FASTA: {e}")))?;
        if out.len() as u64 > SEQUENCE_MAX_BYTES {
            return Err(DrsError::TooLarge(format!(
                "the unpacked FASTA is larger than {} MiB",
                SEQUENCE_MAX_BYTES / (1024 * 1024)
            )));
        }
        out
    } else {
        stored
    };
    Ok(plain)
}

/// F4: a region of a FASTA object, or the object's sequence index.
///
/// htsget covers reads and variants; FASTA is not an htsget format, so this is a Ferrum
/// endpoint (ADR-042). Coordinates are 0-based and half-open, as in htsget and refget:
/// `?name=contig1&start=0&end=100` is the first hundred bases. The access check is the
/// one that guards the bytes themselves, the read is logged like a download, and an object
/// that is Crypt4GH at rest (the default, ADR-041) is decrypted server-side as `/stream`
/// does it.
#[utoipa::path(
    get,
    tag = "handlers",
    path = "/objects/{object_id}/sequence",
    params(
        ("object_id" = String, Path, description = "DRS object id, alias or drs:// URI"),
        ("name" = Option<String>, Query, description = "Sequence name; omitted, the answer is the index"),
        ("start" = Option<u64>, Query, description = "First base, 0-based (default 0)"),
        ("end" = Option<u64>, Query, description = "One past the last base (default: end of sequence)"),
        ("line_width" = Option<usize>, Query, description = "Bases per line, 0 for one line (default 60)")
    ),
    responses(
        (status = 200, description = "FASTA slice, or the sequence index as JSON"),
        (status = 400, description = "Not a FASTA object, unknown sequence, or a range past its end"),
        (status = 403, description = "The caller may not read these bytes"),
        (status = 404, description = "No such object"),
        (status = 413, description = "The object is larger than this endpoint reads")
    )
)]
pub async fn get_object_sequence(
    State(state): State<Arc<AppState>>,
    Path(object_id): Path<String>,
    Query(q): Query<SequenceQuery>,
    headers: HeaderMap,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<axum::response::Response> {
    let canonical = state
        .repo
        .resolve_id_or_uri(&object_id)
        .await?
        .ok_or_else(|| DrsError::NotFound(format!("object not found: {}", object_id)))?;
    check_object_byte_access(
        &state,
        &canonical,
        auth.as_ref().map(|e| &e.0),
        federated_ads_base(&headers),
    )
    .await?;
    let obj = state
        .repo
        .get_object(&canonical, false)
        .await?
        .ok_or_else(|| DrsError::NotFound(format!("object not found: {}", object_id)))?;
    // An object's name here is whatever the catalog calls it, which need not carry an
    // extension, so a name or mime that says FASTA is taken as a yes and anything else is
    // decided on the bytes below, once the size cap has been applied.
    let named_fasta = crate::fasta::looks_like_fasta(obj.name.as_deref(), obj.mime_type.as_deref());
    if obj.size > 0 && obj.size as u64 > SEQUENCE_MAX_BYTES {
        return Err(DrsError::TooLarge(format!(
            "sequence slices read the object in memory, which is capped at {} MiB; this object is {} bytes",
            SEQUENCE_MAX_BYTES / (1024 * 1024),
            obj.size
        )));
    }
    let plain = read_object_plaintext(&state, &canonical, &obj).await?;
    if !named_fasta && !crate::fasta::starts_like_fasta(&plain) {
        return Err(DrsError::Validation(
            "this object is not FASTA; reads and variants have htsget tickets instead".into(),
        ));
    }
    let index =
        crate::fasta::index_fasta(&plain).map_err(|e| DrsError::Validation(e.to_string()))?;
    let _ = state
        .repo
        .log_access(&canonical, None, "GET/sequence", 200, None)
        .await;
    let Some(name) = q.name.as_deref() else {
        let listed: Vec<serde_json::Value> = index
            .iter()
            .map(|c| {
                serde_json::json!({
                    "name": c.name,
                    "length": c.length,
                    "description": c.description,
                })
            })
            .collect();
        return Ok(Json(serde_json::json!({
            "object_id": canonical,
            "coordinates": "0-based, half-open",
            "sequences": listed,
        }))
        .into_response());
    };
    let contig =
        crate::fasta::find(&index, name).map_err(|e| DrsError::Validation(e.to_string()))?;
    let start = q.start.unwrap_or(0);
    let end = q.end.unwrap_or(contig.length);
    if end.saturating_sub(start) > SEQUENCE_MAX_BASES {
        return Err(DrsError::TooLarge(format!(
            "one slice is at most {} bases",
            SEQUENCE_MAX_BASES
        )));
    }
    let line_width = q.line_width.unwrap_or(60).min(10_000);
    let bases = crate::fasta::bases(&plain, contig, start, end)
        .map_err(|e| DrsError::Validation(e.to_string()))?;
    let body = crate::fasta::slice_document(contig, start, end, &bases, line_width);
    let mut res = body.into_response();
    res.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("text/x-fasta; charset=utf-8"),
    );
    Ok(res)
}

#[utoipa::path(
    get,
    tag = "handlers",
    path = "/objects/{object_id}/view",
    responses((status = 200, description = "HTML body"), (status = 400, description = "Not text/html"), (status = 404), (status = 501, description = "View not supported (e.g. encrypted or remote storage)"))
)]
pub async fn get_object_view(
    State(state): State<Arc<AppState>>,
    Path(object_id): Path<String>,
    headers: HeaderMap,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> crate::error::Result<axum::response::Response> {
    let canonical = state
        .repo
        .resolve_id_or_uri(&object_id)
        .await?
        .ok_or_else(|| DrsError::NotFound(format!("object not found: {}", object_id)))?;
    check_object_byte_access(
        &state,
        &canonical,
        auth.as_ref().map(|e| &e.0),
        federated_ads_base(&headers),
    )
    .await?;
    let obj = state
        .repo
        .get_object(&canonical, false)
        .await?
        .ok_or_else(|| DrsError::NotFound(format!("object not found: {}", object_id)))?;
    let mime = obj.mime_type.as_deref().unwrap_or("").trim().to_lowercase();
    if mime != "text/html" {
        return Err(DrsError::Validation(
            "view only allowed for mime_type text/html".into(),
        ));
    }
    let storage_ref = state
        .repo
        .get_storage_ref(&canonical)
        .await?
        .ok_or_else(|| DrsError::NotFound("no storage reference".into()))?;
    let (backend, key, is_encrypted) = storage_ref;
    if is_encrypted {
        return Err(DrsError::Other(anyhow::anyhow!(
            "view not available for encrypted objects; use access URL with Crypt4GH"
        )));
    }
    let storage = state
        .storage
        .as_ref()
        .ok_or_else(|| DrsError::Other(anyhow::anyhow!("storage not configured")))?;
    if !backend.eq_ignore_ascii_case("local") {
        return Err(DrsError::Other(anyhow::anyhow!(
            "view only supported for local storage"
        )));
    }
    const VIEW_MAX_BYTES: u64 = 2 * 1024 * 1024;
    if obj.size > 0 && obj.size as u64 > VIEW_MAX_BYTES {
        return Err(DrsError::Validation(
            "view is limited to HTML objects of at most 2 MiB".into(),
        ));
    }
    let mut reader = storage
        .get(&key)
        .await
        .map_err(|e| DrsError::Other(e.into()))?
        .take(VIEW_MAX_BYTES + 1);
    let mut body = Vec::new();
    reader
        .read_to_end(&mut body)
        .await
        .map_err(|e| DrsError::Other(e.into()))?;
    if body.len() as u64 > VIEW_MAX_BYTES {
        return Err(DrsError::Validation(
            "view is limited to HTML objects of at most 2 MiB".into(),
        ));
    }
    // A08: Verify stored sha-256 on serve; on mismatch return 500 and log.
    if let Some(expected) = obj
        .checksums
        .iter()
        .find(|c| c.r#type.eq_ignore_ascii_case("sha-256"))
        .map(|c| c.checksum.as_str())
    {
        let actual = hex::encode(Sha256::digest(&body));
        if !expected.eq_ignore_ascii_case(&actual) {
            tracing::error!(object_id = %canonical, "checksum_mismatch on serve");
            return Err(DrsError::Other(anyhow::anyhow!(
                "checksum verification failed"
            )));
        }
    }
    let _ = state
        .repo
        .log_access(&canonical, None, "GET/view", 200, None)
        .await;
    let res = axum::response::Response::builder()
        .status(StatusCode::OK)
        .header(
            "Content-Type",
            HeaderValue::from_static("text/html; charset=utf-8"),
        )
        // Somebody uploaded this page. `sandbox` gives it an address of its own, so its
        // scripts (reports need theirs) reach neither Ferrum nor a signed-in session.
        .header(
            "Content-Security-Policy",
            HeaderValue::from_static(
                "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; \
                 style-src 'unsafe-inline'; img-src data:; font-src data:",
            ),
        )
        .body(axum::body::Body::from(body))
        .map_err(|e| DrsError::Other(e.into()))?;
    Ok(res)
}

/// One piece of a response body, or the failure that ended it.
///
/// An `Err` reaches hyper, which abandons the body without writing the terminating chunk,
/// so the client sees a truncated message instead of a complete one. That distinction is
/// the whole reason this is a `Result`: all three streaming paths used to map every item
/// to `Ok`, run the producer in a detached task, and merely log its failure -- so a
/// decryption error, a storage read error and a read timeout each ended the response with
/// a clean HTTP 200. A caller received a prefix of the object and no way to tell. On
/// 2026-12-28 a single flipped bit in an encrypted object delivered 131,072 of 324,003
/// bytes and reported success; a workflow would have analysed that truncated genome.
type StreamItem = std::result::Result<Bytes, std::io::Error>;

/// The failure a client must be able to see. Nothing about the cause: a caller learns
/// that the object did not arrive whole, and the server logs why.
fn truncated(reason: &'static str) -> std::io::Error {
    std::io::Error::other(format!("object stream ended early: {reason}"))
}

/// AsyncWrite adapter: decrypted Crypt4GH bytes into a bounded channel for HTTP streaming.
///
/// Lesson 4: bounded channels provide backpressure and prevent OOM on slow/dead clients.
/// Source: production postmortems (OOM due to unbounded buffering) + Tokio mpsc bounded design.
struct BoundedBodyWriter {
    tx: mpsc::Sender<StreamItem>,
    pending_send: Option<PendingSendFut>,
    pending_timeout: Option<Pin<Box<tokio::time::Sleep>>>,
    pending_len: usize,
    send_timeout: Duration,
    /// Optional bytes accepted from decrypt and handed to the HTTP channel (observability).
    byte_counter: Option<Arc<AtomicU64>>,
}

type PendingSendFut = Pin<
    Box<
        dyn Future<Output = std::result::Result<(), mpsc::error::SendError<StreamItem>>>
            + Send
            + 'static,
    >,
>;

impl AsyncWrite for BoundedBodyWriter {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.as_mut().get_mut();

        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }

        // If a previous send is still in-flight, poll it. `AsyncWrite::write_all` ensures
        // we won't see a new `buf` until the previous one is complete.
        if this.pending_send.is_none() {
            let chunk = Bytes::copy_from_slice(buf);
            this.pending_len = buf.len();
            let tx = this.tx.clone();
            this.pending_send = Some(Box::pin(async move { tx.send(Ok(chunk)).await }));
            this.pending_timeout = Some(Box::pin(tokio::time::sleep(this.send_timeout)));
        }

        // Timeout: if the client doesn't drain the HTTP stream fast enough, the bounded
        // channel stays full and we fail fast to avoid resource leaks.
        if let Some(t) = this.pending_timeout.as_mut() {
            if t.as_mut().poll(cx).is_ready() {
                this.pending_send.take();
                this.pending_timeout.take();
                return Poll::Ready(Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "client timeout while sending response bytes",
                )));
            }
        }

        let fut = this
            .pending_send
            .as_mut()
            .expect("pending_send must exist when poll_write is called");

        match fut.as_mut().poll(cx) {
            Poll::Ready(Ok(())) => {
                this.pending_send.take();
                this.pending_timeout.take();
                if let Some(c) = &this.byte_counter {
                    c.fetch_add(this.pending_len as u64, Ordering::Relaxed);
                }
                Poll::Ready(Ok(this.pending_len))
            }
            Poll::Ready(Err(_)) => {
                this.pending_send.take();
                this.pending_timeout.take();
                Poll::Ready(Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "stream receiver dropped",
                )))
            }
            Poll::Pending => Poll::Pending,
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// GET /objects/{object_id}/stream — stream object bytes. Unencrypted objects pass through from
/// storage; Crypt4GH at-rest objects are decrypted server-side when `crypt4gh_decrypt_stream` is
/// enabled and `crypt4gh_key_dir` contains the node key (`{crypt4gh_master_key_id}.sec`).
///
/// Response is a **binary octet stream** (`Content-Type` from object `mime_type` or
/// `application/octet-stream`), **not** JSON. Contrast with **`GET .../access/{access_id}`**, which
/// returns JSON with a **URL** to fetch bytes (and may use presigned URLs for S3/MinIO).
///
/// **Ferrum extension header:** `X-Ferrum-DRS-Stream-Path: plaintext | crypt4gh_decrypt` identifies
/// the server path for benchmarks (not a GA4GH standard field). Structured logs: target
/// `ferrum_drs::stream`, events `drs.stream.started` / `drs.stream.finished`.
#[utoipa::path(
    get,
    tag = "handlers",
    path = "/objects/{object_id}/stream",
    responses(
        (status = 200, description = "Binary body: object bytes (plaintext after Crypt4GH decrypt when applicable); not JSON. Response may include X-Ferrum-DRS-Stream-Path."),
        (status = 404, description = "Not found"),
        (status = 501, description = "Stream not supported for this storage backend")
    )
)]
pub async fn get_object_stream(
    State(state): State<Arc<AppState>>,
    Path(object_id): Path<String>,
    Query(stream_query): Query<StreamQuery>,
    headers: HeaderMap,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Response> {
    tracing::info!(object_id = %object_id, "DRS get_object_stream");
    let resolved = state.repo.resolve_id_or_uri(&object_id).await?;
    let canonical =
        resolved.ok_or_else(|| DrsError::NotFound(format!("object not found: {}", object_id)))?;

    // A workflow engine's capability (ADR-047) stands in for the identity check, and for
    // that check only. It was minted when the run was submitted, after this very
    // function's `check_object_byte_access` passed under the submitter's claims, so
    // re-deciding here would ask a caller that has no Passport a question that was
    // already answered. What it does NOT stand in for is quarantine: an object can be
    // quarantined after a run was submitted, and withholding those bytes at once is the
    // whole point of quarantine, so that check still runs.
    let capability = match stream_query.input_token.as_deref() {
        Some(raw) => {
            let secret = state.workflow_input_secret.as_deref().ok_or_else(|| {
                DrsError::Forbidden(
                    "this node does not issue workflow input links (drs.workflow_input_secret                      is unset), so it accepts none"
                        .into(),
                )
            })?;
            let now = time::OffsetDateTime::now_utc().unix_timestamp();
            let token =
                crate::input_token::verify_for_object(secret.as_bytes(), raw, &canonical, now)
                    .map_err(|e| DrsError::Forbidden(e.to_string()))?;
            tracing::info!(
                object_id = %canonical,
                run_id = %token.run_id,
                "DRS stream opened with a workflow input capability"
            );
            Some(token)
        }
        None => None,
    };
    if capability.is_some() {
        crate::access::check_not_quarantined(&state, &canonical, auth.as_ref().map(|e| &e.0))
            .await?;
    } else {
        check_object_byte_access(
            &state,
            &canonical,
            auth.as_ref().map(|e| &e.0),
            federated_ads_base(&headers),
        )
        .await?;
    }

    let storage = state.storage.as_ref().ok_or_else(|| {
        DrsError::Validation("object streaming requires configured storage (S3/local)".into())
    })?;

    let storage_ref = state
        .repo
        .get_storage_ref(&canonical)
        .await?
        .ok_or_else(|| DrsError::NotFound("no storage reference for object".into()))?;

    let (backend, key, is_encrypted) = storage_ref;
    let key = key.trim().trim_start_matches('/').to_string();
    let backend_lower = backend.to_lowercase();
    if !(backend_lower == "local" || backend_lower == "s3" || backend_lower == "minio") {
        return Err(DrsError::Validation(format!(
            "stream not supported for storage backend '{}'; use local, s3, or minio",
            backend
        )));
    }

    let obj = state
        .repo
        .get_object(&canonical, false)
        .await?
        .ok_or_else(|| DrsError::NotFound(format!("object not found: {}", object_id)))?;
    let mime = obj
        .mime_type
        .as_deref()
        .unwrap_or("application/octet-stream");

    if let (Some(ref tq), Some(ref bw)) = (&state.transfer_queue, &state.bandwidth) {
        if tq.should_queue(obj.size as u64, bw.as_ref()) {
            tq.enqueue(
                canonical.clone(),
                obj.size as u64,
                TransferDirection::Download,
            );
            return Err(DrsError::TransferQueued(format!(
                "large download deferred on very low bandwidth (object={}, size={} bytes)",
                canonical, obj.size
            )));
        }
    }

    let map_storage_err = |e: FerrumError| match e {
        FerrumError::NotFound(msg) => DrsError::NotFound(format!(
            "storage object missing (backend={} key={}): {msg}",
            backend_lower, key
        )),
        FerrumError::ValidationError(msg) => DrsError::Validation(msg),
        other => DrsError::Other(other.into()),
    };

    // Before the raw path too: it hands out the same stored bytes.
    crate::unchanged::check_unchanged(&state, &canonical, &key, None).await?;

    if stream_query.raw == Some(true) {
        return stream_raw_stored_bytes(
            storage.as_ref(),
            &key,
            &canonical,
            &headers,
            is_encrypted,
            map_storage_err,
        )
        .await;
    }

    let client_ip = headers
        .get("x-forwarded-for")
        .or_else(|| headers.get("x-real-ip"))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(',').next().unwrap_or(s).trim().to_string());

    let skip_bytes = if let Some(ref token) = stream_query.resume_token {
        load_checkpoint(state.repo.pool(), token)
            .await?
            .map(|cp| cp.completed_bytes as u64)
            .unwrap_or(0)
    } else {
        0
    };

    // ADR-041: a Range or resume request on an encrypted object returns plaintext bytes
    // through a read-only view that decrypts only the 64 KiB segments it touches. A
    // client that sends its own Crypt4GH key gets the re-wrapped object instead.
    let client_wants_rewrap = headers
        .get("x-crypt4gh-public-key")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| !v.trim().is_empty());
    let plaintext_view = if is_encrypted
        && !client_wants_rewrap
        && state.crypt4gh_decrypt_stream
        && (headers.get("range").is_some() || skip_bytes > 0)
    {
        let keys = load_node_keys(&state, &canonical).await?;
        Some(
            crate::plaintext_storage::PlaintextStorage::new(Arc::clone(storage))
                .with_encrypted(&key, keys),
        )
    } else {
        None
    };
    // The size that bounds this response must come from the storage, not from the catalogue.
    // A registered object (`POST /ingest/register`, kind `existing_object`) is never copied, so
    // the file can change under us: when it grew, bounding the stream by the recorded size sent
    // a prefix and ended the response cleanly, and the caller had no way to tell. That is the
    // failure v0.5.19 closed for a corrupted Crypt4GH object, with the opposite behaviour.
    // Found 2026-12-28 by extending a registered file: the download was cut to the old size.
    // An encrypted object already asks the plaintext view, which reads the real size.
    let object_size = match plaintext_view {
        Some(ref view) => view.size(&key).await.map_err(map_storage_err)?,
        // A whole Crypt4GH object: the catalogue holds the plaintext size, the storage reports
        // the longer ciphertext. Comparing them refused every full download (2026-12-29). The
        // Crypt4GH segments themselves show a cut or altered file.
        None if is_encrypted => obj.size.max(0) as u64,
        None => {
            let recorded = obj.size.max(0) as u64;
            match storage.size(&key).await {
                Ok(actual) if recorded > 0 && actual != recorded => {
                    return Err(crate::unchanged::size_changed(&canonical, actual, recorded));
                }
                Ok(actual) => actual,
                Err(FerrumError::NotFound(m)) => {
                    return Err(map_storage_err(FerrumError::NotFound(m)))
                }
                Err(e) => {
                    // Some backends cannot report a size. Then the recorded size is all there is,
                    // and this response is unverified: say so rather than failing a download that
                    // worked before.
                    tracing::warn!(
                        target: "ferrum_drs::stream",
                        object_id = %canonical,
                        error = %e,
                        recorded_size = recorded,
                        "storage cannot report a size; streaming on the catalogue's size unverified"
                    );
                    recorded
                }
            }
        }
    };
    // An empty object has no range to send. It is sent whole, as HTTP allows.
    let http_range =
        parse_range_header(headers.get("range"), object_size).filter(|_| object_size > 0);
    if is_encrypted && http_range.is_some() && plaintext_view.is_none() {
        return Err(DrsError::Validation(
            "HTTP Range on a Crypt4GH-encrypted object needs plaintext streaming (encryption.crypt4gh_decrypt_stream) and no X-Crypt4GH-Public-Key"
                .into(),
        ));
    }
    let (range_start, range_end) = http_range.unwrap_or((0, object_size.saturating_sub(1)));
    let stream_start = skip_bytes.max(range_start);
    let stream_end = range_end.min(object_size.saturating_sub(1));
    if object_size > 0 && stream_start > stream_end {
        return Err(DrsError::Validation(format!(
            "range not satisfiable: bytes={range_start}-{range_end}"
        )));
    }
    let max_send_bytes = if object_size == 0 {
        0
    } else {
        stream_end.saturating_sub(stream_start).saturating_add(1)
    };
    let is_partial = http_range.is_some();

    if let Some(ref audit) = state.residency_audit {
        let requester = auth
            .as_ref()
            .and_then(|a| a.0.sub())
            .or(client_ip.as_deref());
        // R1: the configured in-node compute reader (execution gate, TES worker) reads for a
        // run on this node; the bytes do not leave it.
        let compute_run = ferrum_core::residency_node::compute_read_run(
            headers
                .get(ferrum_core::residency_node::COMPUTE_RUN_HEADER)
                .and_then(|v| v.to_str().ok()),
            headers
                .get(ferrum_core::residency_node::COMPUTE_TOKEN_HEADER)
                .and_then(|v| v.to_str().ok()),
        );
        match compute_run {
            Some(run) => {
                let destination = format!("compute:{run}");
                audit
                    .append_warn(
                        "compute_input_read",
                        Some(&canonical),
                        requester,
                        Some(&destination),
                        false,
                        Some(obj.size),
                    )
                    .await;
            }
            None => {
                audit
                    .append_warn(
                        "data_downloaded",
                        Some(&canonical),
                        requester,
                        client_ip.as_deref(),
                        true,
                        Some(obj.size),
                    )
                    .await;
            }
        }
    }

    let _ = state
        .repo
        .log_access(&canonical, None, "GET/stream", 200, client_ip.as_deref())
        .await;

    tracing::info!(
        target: "ferrum_drs::stream",
        object_id = %canonical,
        encrypted = is_encrypted,
        declared_size = obj.size,
        storage_backend = %backend_lower,
        event = "drs.stream.started",
    );

    let client_accepts_zstd = headers
        .get("accept-encoding")
        .and_then(|v| v.to_str().ok())
        .map(|s| {
            s.split(',').any(|part| {
                let part = part.trim();
                part.eq_ignore_ascii_case("zstd") || part.starts_with("zstd;q=")
            })
        })
        .unwrap_or(false);

    let use_zstd = !is_encrypted
        && client_accepts_zstd
        && state
            .bandwidth
            .as_ref()
            .map(|b| b.classify().use_zstd_compression())
            .unwrap_or(false);

    let zstd_whole_object =
        !is_encrypted && use_zstd && obj.size > 0 && (obj.size as u64) <= 8 * 1024 * 1024;
    // A plain HTTP Range (no resume token, not the small-object zstd path) reads only the
    // requested bytes from storage. Everything else reads from the start and skips.
    let native_range = !is_encrypted && !zstd_whole_object && is_partial && skip_bytes == 0;
    let reader = if let Some(ref view) = plaintext_view {
        if object_size == 0 {
            Box::new(tokio::io::empty()) as Box<dyn tokio::io::AsyncRead + Send + Unpin>
        } else {
            view.get_range(key.as_str(), stream_start, stream_end)
                .await
                .map_err(map_storage_err)?
        }
    } else if native_range {
        storage
            .get_range(key.as_str(), stream_start, stream_end)
            .await
            .map_err(map_storage_err)?
    } else {
        storage.get(key.as_str()).await.map_err(map_storage_err)?
    };
    let skip_in_reader = if native_range || plaintext_view.is_some() {
        0
    } else {
        stream_start
    };

    if zstd_whole_object {
        // Compressed while it is sent: memory use does not depend on the object size.
        let bw_t0 = Instant::now();
        let mut reader = reader;
        let skip = skip_bytes.max(stream_start);
        if skip > 0 {
            tokio::io::copy(&mut (&mut reader).take(skip), &mut tokio::io::sink())
                .await
                .map_err(|e| DrsError::Other(e.into()))?;
        }
        let encoder = async_compression::tokio::bufread::ZstdEncoder::with_quality(
            tokio::io::BufReader::new(reader.take(max_send_bytes)),
            async_compression::Level::Precise(3),
        );
        let sent = Arc::new(AtomicU64::new(0));
        let bandwidth = state.bandwidth.clone();
        let chunks = tokio_util::io::ReaderStream::with_capacity(encoder, 64 * 1024);
        let body_stream = futures_util::stream::unfold(
            (chunks, sent, bandwidth, bw_t0, false),
            |(mut chunks, sent, bandwidth, t0, done)| async move {
                if done {
                    return None;
                }
                match futures_util::StreamExt::next(&mut chunks).await {
                    Some(Ok(b)) => {
                        sent.fetch_add(b.len() as u64, Ordering::Relaxed);
                        Some((Ok(b), (chunks, sent, bandwidth, t0, false)))
                    }
                    Some(Err(e)) => Some((Err(e), (chunks, sent, bandwidth, t0, true))),
                    None => {
                        let n = sent.load(Ordering::Relaxed);
                        if let Some(bw) = bandwidth.as_ref() {
                            if n >= ferrum_storage::MIN_BANDWIDTH_SAMPLE_BYTES {
                                bw.record_transfer(n, t0.elapsed().as_millis().max(1) as u64);
                            }
                        }
                        None
                    }
                }
            },
        );
        if let Some(ref token) = stream_query.resume_token {
            let _ = update_checkpoint_progress(state.repo.pool(), token, obj.size).await;
        }
        return Response::builder()
            .status(if is_partial {
                StatusCode::PARTIAL_CONTENT
            } else {
                StatusCode::OK
            })
            .header(
                CONTENT_TYPE,
                HeaderValue::from_str(mime)
                    .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
            )
            .header(
                HeaderName::from_static("content-encoding"),
                HeaderValue::from_static("zstd"),
            )
            .header(
                HeaderName::from_static("x-ferrum-drs-stream-path"),
                HeaderValue::from_static("plaintext_zstd"),
            )
            .body(Body::from_stream(body_stream))
            .map_err(|e| DrsError::Other(e.into()));
    }

    if !is_encrypted || plaintext_view.is_some() {
        // Lesson 4: bounded channel between storage read and HTTP body — backpressure on slow clients.
        // Source: Zellij/OneUptime postmortems; unbounded buffering can OOM on TB-scale streams.
        const STORAGE_TO_HTTP_CAP: usize = 8;
        const READ_CHUNK: usize = 64 * 1024;
        const STORAGE_READ_TIMEOUT: Duration = Duration::from_secs(120);

        let (tx, rx) = mpsc::channel::<StreamItem>(STORAGE_TO_HTTP_CAP);
        let bytes_from_storage = Arc::new(AtomicU64::new(0));
        let bytes_counter = bytes_from_storage.clone();
        let oid_plain = canonical.clone();
        let resume_for_task = stream_query.resume_token.clone();
        let pool_for_task = state.repo.pool().clone();
        let bw_for_task = state.bandwidth.clone();
        let stream_start_task = stream_start;
        let skip_task = skip_in_reader;
        let max_send_task = max_send_bytes;
        tokio::spawn(async move {
            let bw_t0 = Instant::now();
            let mut reader = reader;
            if skip_task > 0 {
                let mut remaining = skip_task;
                let mut scratch = vec![0u8; READ_CHUNK];
                while remaining > 0 {
                    let to_read = scratch.len().min(remaining as usize);
                    match reader.read(&mut scratch[..to_read]).await {
                        Ok(0) => break,
                        Ok(n) => remaining -= n as u64,
                        Err(e) => {
                            tracing::error!(error = %e, "stream skip read failed");
                            break;
                        }
                    }
                }
            }
            let mut buf = vec![0u8; READ_CHUNK];
            let mut sent = 0u64;
            loop {
                if sent >= max_send_task {
                    break;
                }
                let read_fut = reader.read(&mut buf);
                let n = match tokio::time::timeout(STORAGE_READ_TIMEOUT, read_fut).await {
                    Ok(Ok(0)) => break,
                    Ok(Ok(n)) => n,
                    Ok(Err(e)) => {
                        tracing::error!(error = %e, "plaintext stream read from storage failed");
                        // Tell the client, do not just stop: a bare break ends the body
                        // cleanly and the caller keeps a prefix believing it is the object.
                        let _ = tx.send(Err(truncated("read from storage failed"))).await;
                        break;
                    }
                    Err(_) => {
                        tracing::error!("plaintext stream read from storage timed out");
                        let _ = tx.send(Err(truncated("read from storage timed out"))).await;
                        break;
                    }
                };
                let take = n.min((max_send_task.saturating_sub(sent)) as usize);
                if take == 0 {
                    break;
                }
                sent += take as u64;
                bytes_counter.fetch_add(take as u64, Ordering::Relaxed);
                if tx
                    .send(Ok(Bytes::copy_from_slice(&buf[..take])))
                    .await
                    .is_err()
                {
                    // The receiver is gone: the client hung up. Nothing to report to.
                    break;
                }
            }
            let transferred = stream_start_task + bytes_counter.load(Ordering::Relaxed);
            if let Some(ref bw) = bw_for_task {
                if transferred >= ferrum_storage::MIN_BANDWIDTH_SAMPLE_BYTES {
                    bw.record_transfer(transferred, bw_t0.elapsed().as_millis().max(1) as u64);
                }
            }
            if let Some(token) = resume_for_task {
                let _ =
                    update_checkpoint_progress(&pool_for_task, &token, transferred as i64).await;
            }
            tracing::info!(
                target: "ferrum_drs::stream",
                object_id = %oid_plain,
                event = "drs.stream.finished",
                stream_path = "plaintext",
                bytes_from_storage = bytes_counter.load(Ordering::Relaxed),
            );
        });

        let stream = ReceiverStream::new(rx);
        let body = Body::from_stream(stream);
        let mut builder = Response::builder().status(if is_partial {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        });
        if is_partial && object_size > 0 {
            builder = builder.header(
                HeaderName::from_static("content-range"),
                HeaderValue::from_str(&format!("bytes {stream_start}-{stream_end}/{object_size}"))
                    .unwrap_or_else(|_| HeaderValue::from_static("bytes */*")),
            );
        }
        return builder
            .header(
                CONTENT_TYPE,
                HeaderValue::from_str(mime)
                    .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
            )
            .header(
                HeaderName::from_static("x-ferrum-drs-stream-path"),
                HeaderValue::from_static(if plaintext_view.is_some() {
                    "crypt4gh_decrypt_range"
                } else {
                    "plaintext"
                }),
            )
            .body(body)
            .map_err(|e| DrsError::Other(e.into()));
    }

    if is_encrypted {
        if let Some(header_value) = headers
            .get("x-crypt4gh-public-key")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            if skip_bytes > 0 {
                return Err(DrsError::Validation(
                    "resume is not supported for a Crypt4GH rewrap; request the whole object"
                        .into(),
                ));
            }
            return stream_crypt4gh_rewrap(&state, reader, &canonical, header_value).await;
        }
    }

    if !state.crypt4gh_decrypt_stream {
        return Err(DrsError::Validation(
            "object is Crypt4GH-encrypted; plaintext streaming is disabled (encryption.crypt4gh_decrypt_stream=false)"
                .into(),
        ));
    }

    let key_dir = state
        .crypt4gh_key_dir
        .as_ref()
        .ok_or_else(|| {
            DrsError::Validation(
                "Crypt4GH encrypted object: set encryption.crypt4gh_key_dir (or FERRUM_ENCRYPTION__CRYPT4GH_KEY_DIR) to the directory containing the node .sec key"
                    .into(),
            )
        })?;

    let ks = LocalKeyStore::new(key_dir.as_path());
    let key_id = state
        .repo
        .crypt4gh_key_id_or_default(&canonical, &state.crypt4gh_master_key_id)
        .await?;
    let keys = ks
        .get_private_key(&key_id)
        .await
        .map_err(|e| DrsError::Other(anyhow::anyhow!("Crypt4GH key store: {}", e)))?
        .ok_or_else(|| {
            DrsError::Validation(format!(
                "no Crypt4GH private key for id '{key_id}' under {key_dir:?}"
            ))
        })?;

    const CLIENT_SEND_TIMEOUT: Duration = Duration::from_secs(30);
    const DECRYPT_TO_HTTP_CHANNEL_CAPACITY: usize = 4;

    let (tx, rx) = mpsc::channel::<StreamItem>(DECRYPT_TO_HTTP_CHANNEL_CAPACITY);
    // The writer's own sender is dropped inside stream_decrypt, so the task keeps a clone:
    // a failure then travels the same channel, in order, behind the bytes already sent.
    // A flag set after the fact would race the receiver reaching end-of-stream.
    let tx_fail = tx.clone();
    let bytes_to_client = Arc::new(AtomicU64::new(0));
    let bytes_counter = bytes_to_client.clone();
    let writer = BoundedBodyWriter {
        tx,
        pending_send: None,
        pending_timeout: None,
        pending_len: 0,
        send_timeout: CLIENT_SEND_TIMEOUT,
        byte_counter: Some(bytes_counter),
    };
    let oid_for_log = canonical.clone();
    tokio::spawn(async move {
        let r = stream_decrypt(&keys, reader, writer, None).await;
        let n = bytes_to_client.load(Ordering::Relaxed);
        tracing::info!(
            target: "ferrum_drs::stream",
            object_id = %oid_for_log,
            event = "drs.stream.finished",
            stream_path = "crypt4gh_decrypt",
            bytes_to_client = n,
            decrypt_ok = r.is_ok(),
        );
        if let Err(e) = r {
            tracing::error!(object_id = %oid_for_log, error = %e, "Crypt4GH stream_decrypt failed");
            let _ = tx_fail.send(Err(truncated("decryption failed"))).await;
        }
    });

    let stream = ReceiverStream::new(rx);
    let body = Body::from_stream(stream);
    Response::builder()
        .status(StatusCode::OK)
        .header(
            CONTENT_TYPE,
            HeaderValue::from_str(mime)
                .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
        )
        .header(
            HeaderName::from_static("x-ferrum-drs-stream-path"),
            HeaderValue::from_static("crypt4gh_decrypt"),
        )
        .body(body)
        .map_err(|e| DrsError::Other(e.into()))
}

/// Base64 of a raw 32-byte X25519 key, or base64 of a Crypt4GH public-key file.
fn client_x25519_public_key(value: &str) -> std::result::Result<Vec<u8>, &'static str> {
    use base64::Engine;
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(value.trim())
        .map_err(|_| "X-Crypt4GH-Public-Key is not base64")?;
    if decoded.len() == 32 {
        return Ok(decoded);
    }
    let text =
        String::from_utf8(decoded).map_err(|_| "X-Crypt4GH-Public-Key is not a 32-byte key")?;
    let inner: String = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("-----"))
        .collect();
    let raw = base64::engine::general_purpose::STANDARD
        .decode(inner)
        .map_err(|_| "X-Crypt4GH-Public-Key is not a 32-byte key")?;
    if raw.len() == 32 {
        Ok(raw)
    } else {
        Err("X-Crypt4GH-Public-Key is not a 32-byte key")
    }
}

/// Header rewrap for a download. The body ciphertext is copied. Analysis without
/// this header still uses the plaintext `/stream` path.
async fn stream_crypt4gh_rewrap(
    state: &AppState,
    reader: Box<dyn tokio::io::AsyncRead + Send + Unpin>,
    canonical: &str,
    header_value: &str,
) -> Result<Response> {
    let pubkey =
        client_x25519_public_key(header_value).map_err(|msg| DrsError::Validation(msg.into()))?;
    let key_dir = state.crypt4gh_key_dir.as_ref().ok_or_else(|| {
        DrsError::Validation(
            "Crypt4GH rewrap needs encryption.crypt4gh_key_dir (or FERRUM_ENCRYPTION__CRYPT4GH_KEY_DIR)"
                .into(),
        )
    })?;
    let ks = LocalKeyStore::new(key_dir.as_path());
    let key_id = state
        .repo
        .crypt4gh_key_id_or_default(canonical, &state.crypt4gh_master_key_id)
        .await?;
    let keys = ks
        .get_private_key(&key_id)
        .await
        .map_err(|e| DrsError::Other(anyhow::anyhow!("Crypt4GH key store: {}", e)))?
        .ok_or_else(|| {
            DrsError::Validation(format!(
                "no Crypt4GH private key for id '{key_id}' under {key_dir:?}"
            ))
        })?;
    let recipients = HashSet::from([recipient_keys_from_pubkey(&pubkey)]);

    const CLIENT_SEND_TIMEOUT: Duration = Duration::from_secs(30);
    const DECRYPT_TO_HTTP_CHANNEL_CAPACITY: usize = 4;
    let (tx, rx) = mpsc::channel::<StreamItem>(DECRYPT_TO_HTTP_CHANNEL_CAPACITY);
    // As on the decrypt path: the task's own sender carries the failure after the bytes.
    let tx_fail = tx.clone();
    let bytes_to_client = Arc::new(AtomicU64::new(0));
    let bytes_counter = bytes_to_client.clone();
    let writer = BoundedBodyWriter {
        tx,
        pending_send: None,
        pending_timeout: None,
        pending_len: 0,
        send_timeout: CLIENT_SEND_TIMEOUT,
        byte_counter: Some(bytes_counter),
    };
    let oid_for_log = canonical.to_string();
    tokio::spawn(async move {
        let r = stream_reencrypt(&keys, &recipients, reader, writer, true).await;
        let n = bytes_to_client.load(Ordering::Relaxed);
        tracing::info!(
            target: "ferrum_drs::stream",
            object_id = %oid_for_log,
            event = "drs.stream.finished",
            stream_path = "crypt4gh_rewrap",
            bytes_to_client = n,
            rewrap_ok = r.is_ok(),
        );
        if let Err(e) = r {
            tracing::error!(object_id = %oid_for_log, error = %e, "Crypt4GH rewrap failed");
            let _ = tx_fail.send(Err(truncated("re-encryption failed"))).await;
        }
    });
    let stream = ReceiverStream::new(rx);
    let body = Body::from_stream(stream);
    Response::builder()
        .status(StatusCode::OK)
        .header(
            CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        )
        .header(
            HeaderName::from_static("x-ferrum-drs-stream-path"),
            HeaderValue::from_static("crypt4gh_rewrap"),
        )
        .body(body)
        .map_err(|e| DrsError::Other(e.into()))
}

/// `GET .../stream?raw=true`: the stored bytes as they are, with HTTP `Range` against the
/// stored size. For Crypt4GH objects these are ciphertext segments for the node key; they are
/// useless without a header re-wrapped for the requester (htsget Crypt4GH tickets add that).
/// Node secret key(s) that open `object_id` (its recorded key id, else the master key).
async fn load_node_keys(
    state: &AppState,
    object_id: &str,
) -> Result<Vec<ferrum_crypt4gh::C4ghKeys>> {
    let key_dir = state.crypt4gh_key_dir.as_ref().ok_or_else(|| {
        DrsError::Validation(
            "Crypt4GH encrypted object: set encryption.crypt4gh_key_dir (or FERRUM_ENCRYPTION__CRYPT4GH_KEY_DIR) to the directory containing the node .sec key"
                .into(),
        )
    })?;
    let key_id = state
        .repo
        .crypt4gh_key_id_or_default(object_id, &state.crypt4gh_master_key_id)
        .await?;
    LocalKeyStore::new(key_dir.as_path())
        .get_private_key(&key_id)
        .await
        .map_err(|e| DrsError::Other(anyhow::anyhow!("Crypt4GH key store: {}", e)))?
        .ok_or_else(|| {
            DrsError::Validation(format!(
                "no Crypt4GH private key for id '{key_id}' under {key_dir:?}"
            ))
        })
}

async fn stream_raw_stored_bytes(
    storage: &dyn ObjectStorage,
    key: &str,
    canonical: &str,
    headers: &HeaderMap,
    is_encrypted: bool,
    map_storage_err: impl Fn(FerrumError) -> DrsError,
) -> Result<Response> {
    let stored_size = storage.size(key).await.map_err(&map_storage_err)?;
    let range = parse_range_header(headers.get("range"), stored_size);
    if headers.get("range").is_some() && range.is_none() {
        return Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(
                HeaderName::from_static("content-range"),
                HeaderValue::from_str(&format!("bytes */{stored_size}"))
                    .unwrap_or_else(|_| HeaderValue::from_static("bytes */*")),
            )
            .body(Body::empty())
            .map_err(|e| DrsError::Other(e.into()));
    }
    let reader = match range {
        Some((a, b)) => storage.get_range(key, a, b).await,
        None => storage.get(key).await,
    }
    .map_err(&map_storage_err)?;
    tracing::info!(
        target: "ferrum_drs::stream",
        object_id = %canonical,
        encrypted = is_encrypted,
        event = "drs.stream.started",
        stream_path = "raw",
    );
    let mut builder = Response::builder()
        .status(if range.is_some() {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        })
        .header(
            CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        )
        .header(
            HeaderName::from_static("x-ferrum-drs-stream-path"),
            HeaderValue::from_static(if is_encrypted { "crypt4gh_raw" } else { "raw" }),
        )
        .header(
            HeaderName::from_static("accept-ranges"),
            HeaderValue::from_static("bytes"),
        );
    if let Some((a, b)) = range {
        builder = builder.header(
            HeaderName::from_static("content-range"),
            HeaderValue::from_str(&format!("bytes {a}-{b}/{stored_size}"))
                .unwrap_or_else(|_| HeaderValue::from_static("bytes */*")),
        );
    }
    let stream = tokio_util::io::ReaderStream::new(reader);
    builder
        .body(Body::from_stream(stream))
        .map_err(|e| DrsError::Other(e.into()))
}

/// Parse Range header (e.g. "bytes=0-1023", "bytes=1024-", "bytes=-500") into (start, end) inclusive.
fn parse_range_header(
    value: Option<&axum::http::HeaderValue>,
    total_size: u64,
) -> Option<(u64, u64)> {
    let s = value?.to_str().ok()?.strip_prefix("bytes=")?;
    if let Some(suffix) = s.strip_prefix('-') {
        if total_size == 0 {
            return None;
        }
        let n: u64 = suffix.parse().ok()?;
        if n == 0 {
            return None;
        }
        let start = total_size.saturating_sub(n);
        return Some((start, total_size - 1));
    }
    let (start_s, end_s) = s.split_once('-')?;
    let start: u64 = start_s.parse().ok()?;
    let mut end: u64 = if end_s.is_empty() {
        if total_size == 0 {
            u64::MAX
        } else {
            total_size - 1
        }
    } else {
        end_s.parse().ok()?
    };
    if total_size > 0 && end >= total_size {
        end = total_size - 1;
    }
    if start <= end {
        Some((start, end))
    } else {
        None
    }
}
