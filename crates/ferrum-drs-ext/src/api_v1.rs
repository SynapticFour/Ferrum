// SPDX-License-Identifier: Apache-2.0
//! Lab Kit–oriented versioned ingest API (`/api/v1/ingest/*`).
//! Structured JSON errors: `code`, `message`, optional `details`.

use crate::ingest_chunk::process_chunked_upload_from_parts;
use crate::metadata::{link_object_metadata_ref, provenance_destination, store_ferrum_meta_bundle};
use axum::extract::{DefaultBodyLimit, Extension, Multipart, Path as AxPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Json;
use axum::Router;
use ferrum_drs::error::DrsError;
use ferrum_drs::ingest::{process_upload_from_spooled, ParsedMultipartUpload};
use ferrum_drs::repo::NewObject;
use ferrum_drs::state::AppState;
use ferrum_drs::types::{ChecksumInput, CreateObjectRequest};
use ferrum_drs::uri;
use ferrum_meta_connect::{parse_submission_document, MetaProfile};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::Write;
use std::sync::Arc;
use tempfile::NamedTempFile;

#[derive(Serialize)]
pub struct ApiErrorBody {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

pub struct IngestApiError {
    pub(crate) status: StatusCode,
    pub(crate) code: &'static str,
    pub(crate) message: String,
    details: Option<serde_json::Value>,
}

impl IngestApiError {
    pub fn validation(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: "validation_error",
            message: msg.into(),
            details: None,
        }
    }

    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code: "forbidden",
            message: msg.into(),
            details: None,
        }
    }

    pub fn not_configured(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: "not_configured",
            message: msg.into(),
            details: None,
        }
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: "internal_error",
            message: msg.into(),
            details: None,
        }
    }

    pub fn from_drs(e: DrsError) -> Self {
        match e {
            DrsError::NotFound(m) => Self {
                status: StatusCode::NOT_FOUND,
                code: "not_found",
                message: m,
                details: None,
            },
            DrsError::Unauthorized(m) => Self {
                status: StatusCode::UNAUTHORIZED,
                code: "unauthorized",
                message: m,
                details: None,
            },
            DrsError::Forbidden(m) => Self::forbidden(m),
            DrsError::Validation(m) => Self::validation(m),
            DrsError::Conflict(m) => Self {
                status: StatusCode::CONFLICT,
                code: "conflict",
                message: m,
                details: None,
            },
            DrsError::Changed(m) => Self {
                status: StatusCode::CONFLICT,
                code: "stored_object_changed",
                message: m,
                details: None,
            },
            DrsError::TransferQueued(m) => Self {
                status: StatusCode::TOO_MANY_REQUESTS,
                code: "transfer_queued",
                message: m,
                details: None,
            },
            DrsError::TooLarge(m) => Self {
                status: StatusCode::PAYLOAD_TOO_LARGE,
                code: "too_large",
                message: m,
                details: None,
            },
            DrsError::ContentRejected { message, details } => Self {
                status: StatusCode::UNPROCESSABLE_ENTITY,
                code: "content_check_failed",
                message,
                details: Some(details),
            },
            DrsError::Database(se) => Self {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                code: "database_error",
                message: se.to_string(),
                details: None,
            },
            DrsError::Other(o) => Self {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                code: "internal_error",
                message: o.to_string(),
                details: None,
            },
        }
    }

    fn as_json_value(&self) -> serde_json::Value {
        serde_json::to_value(ApiErrorBody {
            code: self.code.to_string(),
            message: self.message.clone(),
            details: self.details.clone(),
        })
        .unwrap_or_else(|_| json!({}))
    }
}

impl IntoResponse for IngestApiError {
    fn into_response(self) -> Response {
        let body = ApiErrorBody {
            code: self.code.to_string(),
            message: self.message,
            details: self.details,
        };
        let mut res = (self.status, Json(body)).into_response();
        if self.code == "transfer_queued" {
            res.headers_mut().insert(
                axum::http::header::RETRY_AFTER,
                axum::http::HeaderValue::from_static("60"),
            );
        }
        res
    }
}

#[derive(Deserialize)]
pub struct RegisterRequest {
    #[serde(default)]
    pub client_request_id: Option<String>,
    #[serde(default)]
    pub workspace_id: Option<String>,
    /// Optional GISAID metadata applied to all registered objects unless overridden per item.
    #[serde(default)]
    pub gisaid_metadata: Option<serde_json::Value>,
    /// Optional ferrum-meta submission bundle (validated and stored; alias linked as metadata_ref).
    #[serde(default)]
    pub ferrum_meta: Option<serde_json::Value>,
    /// Optional profile hint when validating ferrum_meta: core, pathogen, h3africa.
    #[serde(default)]
    pub metadata_profile: Option<String>,
    /// Link existing stored submission by alias without inline bundle.
    #[serde(default)]
    pub metadata_ref: Option<String>,
    pub items: Vec<RegisterItem>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RegisterItem {
    Url {
        url: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        mime_type: Option<String>,
        #[serde(default)]
        derived_from: Option<Vec<String>>,
    },
    ExistingObject {
        storage_backend: String,
        storage_key: String,
        size: i64,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        mime_type: Option<String>,
        #[serde(default)]
        is_encrypted: Option<bool>,
        /// Server key basename for this already-encrypted file. One file, one key.
        #[serde(default)]
        crypt4gh_key_id: Option<String>,
        #[serde(default)]
        checksums: Option<Vec<ChecksumInput>>,
        /// Optional ONT metadata (stored as `ont_metrics`; tags pathogen for Beacon).
        #[serde(default)]
        ont_metadata: Option<serde_json::Value>,
        /// Optional GISAID submission metadata (stored on `drs_objects.gisaid_metadata`).
        #[serde(default)]
        gisaid_metadata: Option<serde_json::Value>,
    },
}

#[derive(Serialize)]
pub struct IngestJobResponse {
    pub job_id: String,
    pub status: String,
    pub job_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<serde_json::Value>,
}

fn job_row_to_response(row: &ferrum_drs::repo::DrsIngestJobRow) -> IngestJobResponse {
    IngestJobResponse {
        job_id: row.id.clone(),
        status: row.status.clone(),
        job_type: row.job_type.clone(),
        result: row.result_json.clone(),
        error: row.error_json.clone(),
    }
}

fn is_unique_violation(e: &DrsError) -> bool {
    match e {
        DrsError::Database(se) => se
            .as_database_error()
            .and_then(|d| d.code())
            .map(|c| c.as_ref() == "23505")
            .unwrap_or(false),
        _ => false,
    }
}

pub async fn post_register(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    Json(body): Json<RegisterRequest>,
) -> impl IntoResponse {
    match do_register(state, auth, body).await {
        Ok(j) => Json(j).into_response(),
        Err(e) => e.into_response(),
    }
}

/// A refused create (`ferrum_drs::access::check_object_create`) as this API's error.
fn create_api_error(e: DrsError) -> IngestApiError {
    match e {
        DrsError::Forbidden(m) | DrsError::Unauthorized(m) => IngestApiError::forbidden(m),
        other => IngestApiError::internal(other.to_string()),
    }
}

async fn do_register(
    state: Arc<AppState>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    body: RegisterRequest,
) -> Result<IngestJobResponse, IngestApiError> {
    ensure_ingest_allowed(&state, auth.as_ref())?;
    if body.items.is_empty() {
        return Err(IngestApiError::validation("items must be non-empty"));
    }
    if let Some(ref cid) = body.client_request_id {
        if let Ok(Some(existing)) = state.repo.ingest_job_by_client_request_id(cid).await {
            return Ok(job_row_to_response(&existing));
        }
    }

    ferrum_drs::access::check_object_create(
        &state,
        body.workspace_id.as_deref(),
        auth.as_ref().map(|e| &e.0),
    )
    .await
    .map_err(create_api_error)?;

    let job_id = ulid::Ulid::new().to_string();
    let client_id = body.client_request_id.as_deref();
    if let Err(e) = state
        .repo
        .ingest_job_insert(&job_id, client_id, "register", "running")
        .await
    {
        if is_unique_violation(&e) {
            if let Some(cid) = client_id {
                if let Ok(Some(row)) = state.repo.ingest_job_by_client_request_id(cid).await {
                    return Ok(job_row_to_response(&row));
                }
            }
        }
        return Err(IngestApiError::internal(e.to_string()));
    }

    let mut object_ids = Vec::new();
    let mut self_uris = Vec::new();
    let claims = auth.as_ref().map(|e| &e.0);
    let r = process_register_items(&state, &body, claims, &mut object_ids, &mut self_uris).await;
    if !object_ids.is_empty() {
        ferrum_drs::access::record_ingests(
            &state,
            &object_ids,
            claims,
            ferrum_core::provenance::IngestChannel::UrlRegister,
        )
        .await;
    }
    match r {
        Ok(()) => {
            let result = json!({
                "object_ids": object_ids,
                "self_uris": self_uris,
            });
            state
                .repo
                .ingest_job_finish_success(&job_id, &result)
                .await
                .map_err(|e| IngestApiError::internal(e.to_string()))?;
            Ok(IngestJobResponse {
                job_id,
                status: "succeeded".into(),
                job_type: "register".into(),
                result: Some(result),
                error: None,
            })
        }
        Err(e) => {
            let err_body = e.as_json_value();
            let _ = state
                .repo
                .ingest_job_finish_failed(&job_id, &err_body)
                .await;
            Err(e)
        }
    }
}

/// Requests to the storage that run side by side while a batch is checked.
const REGISTER_CHECKS_AT_ONCE: usize = 16;

/// Look at every file of a batch before the first object is created: is it there, has it the
/// size the caller gave, and what is its version mark? A wrong entry used to be accepted and
/// failed only when somebody read it.
///
/// `None` for an item that this node cannot look at: a URL, another storage, or a backend
/// without a mark.
async fn look_at_stored_files(
    state: &AppState,
    items: &[RegisterItem],
) -> Result<Vec<Option<String>>, IngestApiError> {
    let Some(storage) = state.storage.as_ref() else {
        return Ok(vec![None; items.len()]);
    };
    let kind = |s: &str| match s.to_lowercase().as_str() {
        "minio" => "s3".to_string(),
        other => other.to_string(),
    };
    let here = kind(&state.object_storage_backend);
    let mut looks = Vec::with_capacity(items.len());
    for item in items {
        // A key that is not allowed gets its own message further down.
        let file = match item {
            RegisterItem::ExistingObject {
                storage_backend,
                storage_key,
                size,
                is_encrypted,
                ..
            } if kind(storage_backend) == here
                && ferrum_core::validate_object_key(storage_key).is_ok() =>
            {
                // For a Crypt4GH file the caller gives the plaintext size, not the stored one.
                let size = u64::try_from(*size)
                    .ok()
                    .filter(|s| *s > 0 && !is_encrypted.unwrap_or(false));
                Some((storage_key.clone(), size))
            }
            _ => None,
        };
        let storage = Arc::clone(storage);
        looks.push(async move {
            match file {
                Some((key, size)) => look_at_stored_file(storage, key, size).await,
                None => Ok(None),
            }
        });
    }
    futures_util::stream::iter(looks)
        .buffered(REGISTER_CHECKS_AT_ONCE)
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect()
}

async fn look_at_stored_file(
    storage: Arc<dyn ferrum_storage::ObjectStorage>,
    key: String,
    size: Option<u64>,
) -> Result<Option<String>, IngestApiError> {
    use ferrum_core::FerrumError::NotFound;
    let missing = || {
        IngestApiError::validation(format!(
            "{key} is not in this node's storage; nothing was registered"
        ))
    };
    // The mark first: a change between the two looks is then noticed at the first read.
    let mark = match storage.version_mark(&key).await {
        Ok(mark) => mark,
        Err(NotFound(_)) => return Err(missing()),
        Err(e) => {
            tracing::warn!(error = %e, "register: the storage gives no version mark");
            None
        }
    };
    if let Some(size) = size {
        match storage.size(&key).await {
            Ok(actual) if actual != size => {
                return Err(IngestApiError::validation(format!(
                    "{key} has {actual} bytes, the request says {size}; nothing was registered"
                )))
            }
            Err(NotFound(_)) => return Err(missing()),
            _ => {}
        }
    }
    Ok(mark)
}

#[derive(Deserialize)]
pub struct ConfirmRequest {
    pub object_ids: Vec<String>,
    /// Accept a file that has no SHA-256 in the catalogue, on the caller's word.
    #[serde(default)]
    pub accept_without_checksum: bool,
}

/// POST /register/confirm: a registered file was written again on purpose, for example restored
/// from a backup or moved to a new disk, and is still the same data.
///
/// With a recorded SHA-256 the content is read and compared. Without one Ferrum cannot tell, so
/// the caller has to say `accept_without_checksum`. A different size is never accepted: that is
/// another file, and it needs its own registration.
pub async fn post_register_confirm(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    Json(body): Json<ConfirmRequest>,
) -> Result<Json<serde_json::Value>, IngestApiError> {
    ensure_ingest_allowed(&state, auth.as_ref())?;
    if body.object_ids.is_empty() {
        return Err(IngestApiError::validation("object_ids must be non-empty"));
    }
    let claims = auth.as_ref().map(|e| &e.0);
    let mut confirmed = Vec::new();
    for id in &body.object_ids {
        let (canonical, how) =
            confirm_one(&state, id, claims, body.accept_without_checksum).await?;
        if let Some(audit) = state.residency_audit.as_ref() {
            audit
                .append(
                    "registration_confirmed",
                    Some(&canonical),
                    claims.and_then(|c| c.sub()),
                    Some(how),
                    false,
                    None,
                )
                .await
                .map_err(|e| {
                    IngestApiError::internal(format!("residency audit append failed: {e}"))
                })?;
        }
        confirmed.push(json!({"object_id": canonical, "confirmed_by": how}));
    }
    Ok(Json(json!({ "confirmed": confirmed })))
}

async fn confirm_one(
    state: &AppState,
    id: &str,
    claims: Option<&ferrum_core::AuthClaims>,
    accept_without_checksum: bool,
) -> Result<(String, &'static str), IngestApiError> {
    let from_storage = |e: ferrum_core::FerrumError| match e {
        ferrum_core::FerrumError::NotFound(m) => {
            IngestApiError::from_drs(DrsError::NotFound(format!("storage object missing: {m}")))
        }
        other => IngestApiError::internal(other.to_string()),
    };
    let unknown = || IngestApiError::from_drs(DrsError::NotFound(format!("no object {id}")));
    let canonical = state
        .repo
        .resolve_id(id)
        .await
        .map_err(IngestApiError::from_drs)?
        .ok_or_else(unknown)?;
    ferrum_drs::access::check_object_byte_access(state, &canonical, claims, None)
        .await
        .map_err(IngestApiError::from_drs)?;
    let object = state
        .repo
        .get_object(&canonical, false)
        .await
        .map_err(IngestApiError::from_drs)?
        .ok_or_else(unknown)?;
    let (_, key, encrypted) = state
        .repo
        .get_storage_ref(&canonical)
        .await
        .map_err(IngestApiError::from_drs)?
        .ok_or_else(unknown)?;
    let registered = state
        .repo
        .get_version_mark(&canonical)
        .await
        .map_err(IngestApiError::from_drs)?
        .is_some();
    let storage = state
        .storage
        .as_ref()
        .filter(|_| registered)
        .ok_or_else(|| {
            IngestApiError::validation(format!(
                "{canonical} has no recorded version of its file, so there is nothing to confirm"
            ))
        })?;
    // Read before the content: a change while it is being hashed is noticed at the next read.
    let mark = storage
        .version_mark(&key)
        .await
        .map_err(from_storage)?
        .ok_or_else(|| IngestApiError::validation("the storage gives no version mark"))?;
    if !encrypted && object.size > 0 {
        let actual = storage.size(&key).await.map_err(from_storage)?;
        if actual != object.size as u64 {
            return Err(IngestApiError::from_drs(
                ferrum_drs::unchanged::size_changed(&canonical, actual, object.size as u64),
            ));
        }
    }
    let expected = object
        .checksums
        .iter()
        .find(|c| c.r#type.eq_ignore_ascii_case("sha-256"))
        .map(|c| c.checksum.clone())
        // The recorded value may be that of the plaintext, which is not what is stored.
        .filter(|_| !encrypted);
    let how = match expected {
        Some(expected) => {
            let reader = storage.get(&key).await.map_err(from_storage)?;
            let actual = sha256_of(reader)
                .await
                .map_err(|e| IngestApiError::internal(format!("read {canonical}: {e}")))?;
            if !actual.eq_ignore_ascii_case(expected.trim()) {
                return Err(IngestApiError::from_drs(DrsError::Changed(format!(
                    "{canonical} has other content than registered: SHA-256 {actual}, recorded \
                     {expected}. Register it as a new object"
                ))));
            }
            "sha-256"
        }
        None if accept_without_checksum => "accepted without checksum",
        None => {
            return Err(IngestApiError::validation(format!(
                "no SHA-256 to compare for {canonical}, so Ferrum cannot tell whether its content \
                 is the same. Set accept_without_checksum to true if you know that it is"
            )))
        }
    };
    state
        .repo
        .set_version_mark(&canonical, &mark)
        .await
        .map_err(IngestApiError::from_drs)?;
    Ok((canonical, how))
}

async fn sha256_of(
    mut reader: Box<dyn tokio::io::AsyncRead + Send + Unpin>,
) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use tokio::io::AsyncReadExt;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            return Ok(hex::encode(hash.finalize()));
        }
        hash.update(&buf[..n]);
    }
}

async fn process_register_items(
    state: &AppState,
    body: &RegisterRequest,
    claims: Option<&ferrum_core::AuthClaims>,
    object_ids: &mut Vec<String>,
    self_uris: &mut Vec<String>,
) -> Result<(), IngestApiError> {
    let policy = ferrum_core::SsrfPolicy::default();
    let metadata_ref = resolve_register_metadata_ref(state, body).await?;
    if let Some(ref gm) = body.gisaid_metadata {
        ferrum_outbreak::validate_gisaid_metadata(gm)
            .map_err(|e| IngestApiError::validation(e.to_string()))?;
    }
    let keys: Vec<String> = body
        .items
        .iter()
        .filter_map(|item| match item {
            RegisterItem::ExistingObject {
                storage_backend,
                storage_key,
                ..
            } if !storage_backend.eq_ignore_ascii_case("url") => Some(storage_key.clone()),
            _ => None,
        })
        .collect();
    ferrum_drs::access::check_stored_files(state, &keys, claims)
        .await
        .map_err(IngestApiError::from_drs)?;
    let marks = look_at_stored_files(state, &body.items).await?;
    // Everything is checked first, then written in one step. A wrong item in the middle used to
    // leave the ones before it registered, and each object cost several commits.
    let mut objects = Vec::with_capacity(body.items.len());
    for (item, mark) in body.items.iter().zip(marks) {
        let gisaid_metadata = resolve_gisaid_metadata(body, item);
        if let Some(ref gm) = gisaid_metadata {
            ferrum_outbreak::validate_gisaid_metadata(gm)
                .map_err(|e| IngestApiError::validation(e.to_string()))?;
        }
        match item {
            RegisterItem::Url {
                url,
                name,
                mime_type,
                derived_from: _,
            } => {
                ferrum_core::validate_url_ssrf(url, &policy)
                    .map_err(|e| IngestApiError::validation(e.to_string()))?;
                if let Some(ref n) = name {
                    ferrum_core::validate_drs_name(n)
                        .map_err(|e| IngestApiError::validation(e.to_string()))?;
                }
                let object_id = ulid::Ulid::new().to_string();
                let req_create = CreateObjectRequest {
                    name: name.clone().or_else(|| Some(url.clone())),
                    description: Some(format!("External URL: {}", url)),
                    mime_type: mime_type.clone(),
                    size: 0,
                    checksums: vec![],
                    aliases: None,
                    storage_backend: "url".to_string(),
                    storage_key: url.clone(),
                    is_encrypted: Some(false),
                    crypt4gh_key_id: None,
                    workspace_id: body.workspace_id.clone(),
                    ont_metrics: None,
                    gisaid_metadata: gisaid_metadata.clone(),
                    metadata_ref: metadata_ref.clone(),
                };
                objects.push(NewObject {
                    id: object_id,
                    request: req_create,
                    version_mark: None,
                });
            }
            RegisterItem::ExistingObject {
                storage_backend,
                storage_key,
                size,
                name,
                description,
                mime_type,
                is_encrypted,
                crypt4gh_key_id,
                checksums,
                ont_metadata,
                gisaid_metadata: item_gisaid,
            } => {
                if storage_backend.eq_ignore_ascii_case("url") {
                    return Err(IngestApiError::validation(
                        "use kind \"url\" for URL registration, not existing_object",
                    ));
                }
                if *size < 0 {
                    return Err(IngestApiError::validation("size must be >= 0"));
                }
                if ferrum_core::validate_object_key(storage_key).is_err() {
                    return Err(IngestApiError::validation(
                        "storage_key must be a relative object key without '..' or absolute paths",
                    ));
                }
                if let Some(id) = crypt4gh_key_id.as_deref() {
                    ferrum_crypt4gh::require_key_id(id)
                        .map_err(|e| IngestApiError::validation(e.to_string()))?;
                }
                let object_id = ulid::Ulid::new().to_string();
                let ch: Vec<ChecksumInput> = checksums.clone().unwrap_or_default();
                let obj_name = name
                    .clone()
                    .or_else(|| Some(storage_key.clone()))
                    .or_else(|| Some(object_id.clone()));
                let req_create = CreateObjectRequest {
                    name: obj_name,
                    description: description.clone(),
                    mime_type: mime_type.clone(),
                    size: *size,
                    checksums: ch,
                    aliases: None,
                    storage_backend: storage_backend.clone(),
                    storage_key: storage_key.clone(),
                    is_encrypted: Some(is_encrypted.unwrap_or(false)),
                    crypt4gh_key_id: crypt4gh_key_id.clone().filter(|id| !id.trim().is_empty()),
                    workspace_id: body.workspace_id.clone(),
                    ont_metrics: ont_metadata.clone(),
                    gisaid_metadata: item_gisaid.clone().or(gisaid_metadata),
                    metadata_ref: metadata_ref.clone(),
                };
                objects.push(NewObject {
                    id: object_id,
                    request: req_create,
                    version_mark: mark,
                });
            }
        }
    }
    let owner = ferrum_drs::access::owner_of(state, claims);
    state
        .repo
        .create_registered_objects(
            &objects,
            owner
                .as_ref()
                .map(|(sub, team)| (sub.as_str(), team.as_deref())),
        )
        .await
        .map_err(|e| IngestApiError::internal(e.to_string()))?;
    append_register_audit(state, &objects, claims.and_then(|c| c.sub())).await?;
    for object in &objects {
        self_uris.push(format!("drs://{}/{}", state.repo.hostname(), object.id));
        object_ids.push(object.id.clone());
    }
    for (item, object) in body.items.iter().zip(&objects) {
        match item {
            RegisterItem::Url {
                derived_from: Some(uris),
                ..
            } => record_derived_from(state, uris, &object.id).await,
            RegisterItem::ExistingObject {
                ont_metadata: Some(om),
                ..
            } => apply_ont_side_effects(state, &object.id, om).await?,
            _ => {}
        }
    }
    Ok(())
}

async fn record_derived_from(state: &AppState, uris: &[String], object_id: &str) {
    let Some(store) = state.provenance_store.as_ref() else {
        return;
    };
    for uri in uris {
        let Some((_host, from_id)) = uri::parse_drs_uri(uri) else {
            continue;
        };
        if let Ok(Some(canonical)) = state.repo.resolve_id_or_uri(&from_id).await {
            if let Err(e) = store.record_derived_from(&canonical, object_id).await {
                tracing::warn!(error = %e, "provenance record_derived_from failed");
            }
        }
    }
}

/// Record `data_uploaded` for every registered object.
///
/// When a residency log is configured, a failed insert fails the request
/// (fail closed). The object rows are then deleted. If that delete also fails,
/// the request is still an error and objects may remain. When no residency
/// log is configured, register does not invent one. This path does not use
/// `append_warn`.
async fn append_register_audit(
    state: &AppState,
    objects: &[NewObject],
    requester: Option<&str>,
) -> Result<(), IngestApiError> {
    let Some(audit) = state.residency_audit.as_ref() else {
        return Ok(());
    };
    let events: Vec<_> = objects
        .iter()
        .map(|o| ferrum_core::AuditEvent {
            event_type: "data_uploaded",
            object_id: Some(&o.id),
            requester,
            destination: None,
            data_left_node: false,
            bytes_transferred: Some(o.request.size),
        })
        .collect();
    if let Err(err) = audit.append_all(&events).await {
        for object in objects {
            if let Err(delete_err) = state.repo.delete_object(&object.id).await {
                tracing::error!(
                    object_id = %object.id,
                    error = %delete_err,
                    "residency audit append failed and the object row could not be removed"
                );
            }
        }
        return Err(IngestApiError::internal(format!(
            "residency audit append failed: {err}"
        )));
    }
    Ok(())
}

fn resolve_gisaid_metadata(
    body: &RegisterRequest,
    item: &RegisterItem,
) -> Option<serde_json::Value> {
    match item {
        RegisterItem::Url { .. } => body.gisaid_metadata.clone(),
        RegisterItem::ExistingObject {
            gisaid_metadata, ..
        } => gisaid_metadata
            .clone()
            .or_else(|| body.gisaid_metadata.clone()),
    }
}

async fn resolve_register_metadata_ref(
    state: &AppState,
    body: &RegisterRequest,
) -> Result<Option<String>, IngestApiError> {
    if let Some(ref alias) = body.metadata_ref {
        if alias.trim().is_empty() {
            return Err(IngestApiError::validation(
                "metadata_ref must be non-empty".to_string(),
            ));
        }
        return Ok(Some(alias.clone()));
    }
    if let Some(ref bundle) = body.ferrum_meta {
        let profile = body
            .metadata_profile
            .as_deref()
            .and_then(MetaProfile::parse);
        let stored = store_ferrum_meta_bundle(&state.repo, bundle, profile)
            .await
            .map_err(|e| IngestApiError::validation(e.to_string()))?;
        return Ok(Some(stored.metadata_ref));
    }
    Ok(None)
}

fn parse_ferrum_meta_text(raw: &str) -> Result<serde_json::Value, IngestApiError> {
    let trimmed = raw.trim();
    let is_yaml = trimmed.starts_with("ferrum_meta_version:")
        || trimmed.starts_with("studies:")
        || trimmed.starts_with("---");
    parse_submission_document(trimmed, is_yaml)
        .map_err(|e| IngestApiError::validation(format!("invalid ferrum_meta: {e}")))
}

async fn append_ont_residency_audit(
    state: &AppState,
    object_id: &str,
    auth: Option<&ferrum_core::AuthClaims>,
    ont_req: &ferrum_ont::OntIngestRequest,
    metadata_ref: Option<&str>,
    bytes: i64,
) {
    if let Some(ref audit) = state.residency_audit {
        let requester = auth.and_then(|c| c.sub()).or(ont_req.collector.as_deref());
        audit
            .append_warn(
                "data_uploaded",
                Some(object_id),
                requester,
                None,
                false,
                Some(bytes),
            )
            .await;
        if ont_req.collector.is_some()
            || ont_req.collected_at.is_some()
            || ont_req.location_label.is_some()
            || ont_req.latitude.is_some()
            || metadata_ref.is_some()
        {
            let destination = provenance_destination(
                metadata_ref,
                ont_req.collector.as_deref(),
                ont_req.collected_at.as_deref(),
                ont_req.location_label.as_deref(),
                ont_req.latitude,
                ont_req.longitude,
            );
            audit
                .append_warn(
                    "collection_recorded",
                    Some(object_id),
                    requester,
                    Some(&destination),
                    false,
                    None,
                )
                .await;
        }
    }
}

pub async fn post_upload_chunk(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    mut multipart: Multipart,
) -> impl IntoResponse {
    match do_upload_chunk(state, auth, &mut multipart).await {
        Ok(j) => Json(j).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn do_upload_chunk(
    state: Arc<AppState>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    multipart: &mut Multipart,
) -> Result<crate::ingest_chunk::ChunkUploadResponse, IngestApiError> {
    ensure_ingest_allowed(&state, auth.as_ref())?;
    let max_bytes = state.ingest.effective_max_upload_bytes();
    let mut parsed = ParsedMultipartUpload::default();
    let mut chunk_spooled: Option<SpooledUpload> = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| IngestApiError::validation(e.body_text()))?
    {
        match field.name().unwrap_or("") {
            "workspace_id" => {
                if let Ok(t) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    let t = t.trim().to_string();
                    if !t.is_empty() {
                        parsed.workspace_id = Some(t);
                    }
                }
            }
            "client_request_id" => {
                if let Ok(t) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    let t = t.trim().to_string();
                    if !t.is_empty() {
                        parsed.client_request_id = Some(t);
                    }
                }
            }
            "file" => {
                parsed.file_name = field.file_name().map(str::to_string);
                if let Some(mime) = field.content_type().map(|c| c.to_string()) {
                    parsed.mime_type = Some(mime);
                }
                chunk_spooled = Some(spool_multipart_field(field, max_bytes, 0).await?);
            }
            "name" => {
                if let Ok(t) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    let t = t.trim().to_string();
                    if !t.is_empty() {
                        parsed.explicit_name = Some(t);
                    }
                }
            }
            "encrypt" => {
                if let Ok(v) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    parsed.encrypt = Some(v.eq_ignore_ascii_case("true") || v == "1");
                }
            }
            "already_encrypted" => {
                if let Ok(v) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    parsed.already_encrypted = Some(v.eq_ignore_ascii_case("true") || v == "1");
                }
            }
            "crypt4gh_key_id" => {
                if let Ok(v) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    let id = v.trim().to_string();
                    if !id.is_empty() {
                        parsed.crypt4gh_key_id = Some(id);
                    }
                }
            }
            "expected_sha256" => {
                if let Ok(v) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    parsed.expected_sha256 = Some(v.trim().to_string());
                }
            }
            "upload_token" | "resume_token" => {
                if let Ok(v) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    let t = v.trim().to_string();
                    if !t.is_empty() {
                        parsed.upload_token = Some(t);
                    }
                }
            }
            "chunk_offset" => {
                if let Ok(v) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    if let Ok(n) = v.trim().parse::<i64>() {
                        parsed.chunk_offset = Some(n);
                    }
                }
            }
            "total_bytes" => {
                if let Ok(v) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    if let Ok(n) = v.trim().parse::<i64>() {
                        parsed.total_bytes = Some(n);
                    }
                }
            }
            "ferrum_meta" | "metadata_ref" | "metadata_conflict" => {
                let name = field.name().unwrap_or("").to_string();
                let v =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                        .map_err(|e| IngestApiError::validation(e.to_string()))?;
                match name.as_str() {
                    "ferrum_meta" => parsed.ferrum_meta = Some(v),
                    "metadata_ref" => parsed.metadata_ref = Some(v),
                    _ => parsed.metadata_conflict = Some(v),
                }
            }
            _ => {}
        }
    }

    let spooled =
        chunk_spooled.ok_or_else(|| IngestApiError::validation("no chunk data in multipart"))?;
    parsed.chunk_path = Some(spooled.path);

    let claims = auth.as_ref().map(|e| &e.0);
    process_chunked_upload_from_parts(state, claims, parsed)
        .await
        .map_err(IngestApiError::from_drs)
}

pub async fn post_upload(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    mut multipart: Multipart,
) -> impl IntoResponse {
    match do_upload(state, auth, &mut multipart).await {
        Ok(j) => Json(j).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn do_upload(
    state: Arc<AppState>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    multipart: &mut Multipart,
) -> Result<IngestJobResponse, IngestApiError> {
    ensure_ingest_allowed(&state, auth.as_ref())?;
    let max_bytes = state.ingest.effective_max_upload_bytes();
    let mut parsed = ParsedMultipartUpload::default();
    let mut spooled: Option<SpooledUpload> = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| IngestApiError::validation(e.body_text()))?
    {
        let name_h = field.name().unwrap_or("").to_string();
        match name_h.as_str() {
            "workspace_id" => {
                if let Ok(t) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    let t = t.trim().to_string();
                    if !t.is_empty() {
                        parsed.workspace_id = Some(t);
                    }
                }
            }
            "client_request_id" => {
                if let Ok(t) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    let t = t.trim().to_string();
                    if !t.is_empty() {
                        parsed.client_request_id = Some(t);
                    }
                }
            }
            "file" => {
                parsed.file_name = field.file_name().map(str::to_string);
                if let Some(mime) = field.content_type().map(|c| c.to_string()) {
                    parsed.mime_type = Some(mime);
                }
                let chunk = spool_multipart_field(field, max_bytes, 0).await?;
                spooled = Some(chunk);
            }
            "name" => {
                if let Ok(t) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    let t = t.trim().to_string();
                    if !t.is_empty() {
                        parsed.explicit_name = Some(t);
                    }
                }
            }
            "encrypt" => {
                if let Ok(v) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    parsed.encrypt = Some(v.eq_ignore_ascii_case("true") || v == "1");
                }
            }
            "already_encrypted" => {
                if let Ok(v) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    parsed.already_encrypted = Some(v.eq_ignore_ascii_case("true") || v == "1");
                }
            }
            "crypt4gh_key_id" => {
                if let Ok(v) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    let id = v.trim().to_string();
                    if !id.is_empty() {
                        parsed.crypt4gh_key_id = Some(id);
                    }
                }
            }
            "expected_sha256" => {
                if let Ok(v) =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                {
                    parsed.expected_sha256 = Some(v.trim().to_string());
                }
            }
            "ferrum_meta" | "metadata_ref" | "metadata_conflict" => {
                let name = field.name().unwrap_or("").to_string();
                let v =
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                        .map_err(|e| IngestApiError::validation(e.to_string()))?;
                match name.as_str() {
                    "ferrum_meta" => parsed.ferrum_meta = Some(v),
                    "metadata_ref" => parsed.metadata_ref = Some(v),
                    _ => parsed.metadata_conflict = Some(v),
                }
            }
            _ => {}
        }
    }

    let spooled = spooled.ok_or_else(|| IngestApiError::validation("no file in multipart"))?;
    if parsed.nothing_sent(spooled.size) {
        return Err(IngestApiError::validation("no file in multipart"));
    }

    if let Some(ref cid) = parsed.client_request_id {
        if let Ok(Some(existing)) = state.repo.ingest_job_by_client_request_id(cid).await {
            return Ok(job_row_to_response(&existing));
        }
    }
    let upload_meta = crate::metadata::parse_upload_metadata(
        parsed.ferrum_meta.as_deref(),
        parsed.metadata_ref.as_deref(),
        parsed.metadata_conflict.as_deref(),
    )
    .map_err(IngestApiError::from_drs)?;
    crate::metadata::precheck_upload_metadata(&state.repo, &upload_meta)
        .await
        .map_err(IngestApiError::from_drs)?;

    let job_id = ulid::Ulid::new().to_string();
    let client_id = parsed.client_request_id.as_deref();
    if let Err(e) = state
        .repo
        .ingest_job_insert(&job_id, client_id, "upload", "running")
        .await
    {
        if is_unique_violation(&e) {
            if let Some(cid) = client_id {
                if let Ok(Some(row)) = state.repo.ingest_job_by_client_request_id(cid).await {
                    return Ok(job_row_to_response(&row));
                }
            }
        }
        return Err(IngestApiError::internal(e.to_string()));
    }

    let claims = auth.as_ref().map(|e| &e.0);
    let spool_path = spooled.path.to_path_buf();
    let spool_size = spooled.size;
    match process_upload_from_spooled(Arc::clone(&state), claims, parsed, spool_path, spool_size)
        .await
    {
        Ok(upload) => {
            let linked = if upload_meta.is_empty() {
                None
            } else {
                match crate::metadata::apply_upload_metadata(&state.repo, &upload.id, &upload_meta)
                    .await
                {
                    Ok(alias) => alias,
                    Err(e) => {
                        let api_err = IngestApiError::from_drs(e);
                        let _ = state
                            .repo
                            .ingest_job_finish_failed(&job_id, &api_err.as_json_value())
                            .await;
                        return Err(api_err);
                    }
                }
            };
            let mut result = json!({
                "object_ids": vec![upload.id.clone()],
                "self_uris": vec![format!("drs://{}/{}", state.repo.hostname(), upload.id)],
                "size": upload.size,
            });
            if let Some(alias) = linked {
                result["metadata_ref"] = json!(alias);
            }
            state
                .repo
                .ingest_job_finish_success(&job_id, &result)
                .await
                .map_err(|e| IngestApiError::internal(e.to_string()))?;
            Ok(IngestJobResponse {
                job_id,
                status: "succeeded".into(),
                job_type: "upload".into(),
                result: Some(result),
                error: None,
            })
        }
        Err(drs_err) => {
            let api_err = IngestApiError::from_drs(drs_err);
            let err_body = api_err.as_json_value();
            let _ = state
                .repo
                .ingest_job_finish_failed(&job_id, &err_body)
                .await;
            Err(api_err)
        }
    }
}

fn sign_in_to_see_jobs(
    state: &AppState,
    auth: Option<&Extension<ferrum_core::AuthClaims>>,
) -> Option<axum::response::Response> {
    (state.ingest_require_auth && auth.is_none()).then(|| {
        IngestApiError {
            status: StatusCode::UNAUTHORIZED,
            code: "unauthorized",
            message: "sign-in required to see uploads".into(),
            details: None,
        }
        .into_response()
    })
}

pub async fn get_job(
    State(state): State<Arc<AppState>>,
    AxPath(job_id): AxPath<String>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> axum::response::Response {
    if let Some(refusal) = sign_in_to_see_jobs(&state, auth.as_ref()) {
        return refusal;
    }
    match state.repo.ingest_job_get(&job_id).await {
        Ok(Some(row)) => Json(job_row_to_response(&row)).into_response(),
        Ok(None) => IngestApiError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "unknown job_id".into(),
            details: None,
        }
        .into_response(),
        Err(e) => IngestApiError::internal(e.to_string()).into_response(),
    }
}

pub async fn list_jobs(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> axum::response::Response {
    if let Some(refusal) = sign_in_to_see_jobs(&state, auth.as_ref()) {
        return refusal;
    }
    let result = if let Some(sub) = auth.as_ref().and_then(|e| e.0.sub()) {
        state.repo.ingest_job_list_for_subject(sub, 50).await
    } else {
        state.repo.ingest_job_list_recent(50).await
    };
    match result {
        Ok(rows) => {
            let jobs: Vec<IngestJobResponse> = rows.iter().map(job_row_to_response).collect();
            Json(serde_json::json!({ "jobs": jobs })).into_response()
        }
        Err(e) => IngestApiError::internal(e.to_string()).into_response(),
    }
}

async fn apply_ont_side_effects(
    state: &AppState,
    object_id: &str,
    ont_metadata: &serde_json::Value,
) -> Result<(), IngestApiError> {
    if let Some(org) = ont_metadata.get("organism").and_then(|v| v.as_str()) {
        let qscore = ont_metadata
            .get("quality")
            .and_then(|q| q.get("mean_qscore"))
            .and_then(|v| v.as_f64())
            .map(|f| f as f32);
        state
            .repo
            .insert_pathogen_annotation(object_id, org, &[], None, &[], qscore, None)
            .await
            .map_err(IngestApiError::from_drs)?;
    }
    Ok(())
}

async fn store_uploaded_object(
    state: &Arc<AppState>,
    storage: &Arc<dyn ferrum_storage::ObjectStorage>,
    file_path: &std::path::Path,
    size: i64,
    mime_type: Option<String>,
    fields: ferrum_ont::OntCreateFields,
    metadata_ref: Option<String>,
) -> Result<(String, i64), IngestApiError> {
    // Q1: the same content check as the plain upload, before anything is stored.
    let mime_type = mime_type.or(fields.mime_type.clone());
    let head = ferrum_drs::content_check::read_head(file_path)
        .await
        .map_err(|e| IngestApiError::internal(e.to_string()))?;
    let content_record = ferrum_drs::content_check::gate(
        state.ingest.content_check,
        &head,
        fields.name.as_deref(),
        mime_type.as_deref(),
    )
    .map_err(IngestApiError::from_drs)?;
    let object_id = ulid::Ulid::new().to_string();
    let storage_key = format!("drs/{}", object_id);
    // DRS needs a checksum from the start (G9): SHA-256 of the uploaded plaintext.
    let sha256 = ferrum_drs::ingest::streaming_sha256_hex(file_path)
        .await
        .map_err(|e| IngestApiError::validation(e.to_string()))?;
    let create = CreateObjectRequest {
        name: fields.name,
        description: fields.description,
        mime_type,
        size,
        checksums: vec![ferrum_drs::ingest::plaintext_sha256(sha256)],
        aliases: None,
        storage_backend: fields.storage_backend,
        storage_key: storage_key.clone(),
        is_encrypted: Some(false),
        crypt4gh_key_id: None,
        workspace_id: None,
        ont_metrics: None,
        gisaid_metadata: None,
        metadata_ref,
    };
    if let Some(root) = storage.local_root() {
        state
            .repo
            .create_local_object_from_file(root, file_path, &create, Some(object_id.clone()))
            .await
            .map_err(IngestApiError::from_drs)?;
    } else {
        // S3 is not in the SQL transaction. Process death can leave a remote
        // object without a row.
        storage
            .put_file(&storage_key, file_path)
            .await
            .map_err(|e| IngestApiError::internal(e.to_string()))?;
        state
            .repo
            .create_object_with_id(&create, Some(object_id.clone()))
            .await
            .map_err(IngestApiError::from_drs)?;
    }
    ferrum_drs::content_check::store_record(
        state.repo.as_ref(),
        &object_id,
        content_record.as_ref(),
    )
    .await
    .map_err(IngestApiError::from_drs)?;
    state
        .repo
        .set_checksum_status(&object_id, "pending")
        .await
        .map_err(IngestApiError::from_drs)?;
    // As in the plain upload: the background job re-reads the stored object, sets the full
    // checksum set and marks it computed. Without it the status stayed pending and DRS
    // hid the object's checksums for good (ONT ingest, found in the demo's A3 run).
    ferrum_drs::ingest::spawn_checksum_job(
        Arc::clone(state),
        Arc::clone(&state.repo),
        Arc::clone(storage),
        object_id.clone(),
        storage_key,
    );
    Ok((object_id, size))
}

pub(crate) struct SpooledUpload {
    pub(crate) path: tempfile::TempPath,
    pub(crate) size: u64,
    pub(crate) mime_type: Option<String>,
}

/// Stream a multipart file field to disk without buffering the entire payload in RAM.
pub(crate) async fn spool_multipart_field(
    mut field: axum::extract::multipart::Field<'_>,
    max_bytes: u64,
    bytes_already: u64,
) -> Result<SpooledUpload, IngestApiError> {
    let mime_type = field.content_type().map(|c| c.to_string());
    let mut temp = NamedTempFile::new().map_err(|e| IngestApiError::internal(e.to_string()))?;
    let mut written: u64 = 0;
    while let Some(chunk) = field.next().await {
        let chunk = chunk.map_err(|e| {
            let detail = e.body_text();
            let msg = if detail.contains("failed to read stream") {
                "upload stream interrupted before the full file was received — retry the upload"
            } else {
                detail.as_str()
            };
            IngestApiError::validation(msg)
        })?;
        written += chunk.len() as u64;
        if bytes_already.saturating_add(written) > max_bytes {
            return Err(IngestApiError::validation(format!(
                "upload exceeds ingest.max_upload_bytes ({max_bytes})"
            )));
        }
        temp.as_file_mut()
            .write_all(&chunk)
            .map_err(|e| IngestApiError::internal(e.to_string()))?;
    }
    temp.as_file()
        .sync_all()
        .map_err(|e| IngestApiError::internal(e.to_string()))?;
    Ok(SpooledUpload {
        path: temp.into_temp_path(),
        size: written,
        mime_type,
    })
}

/// POST /api/v1/ingest/ont-metrics — update QC metrics from ont-qc WES workflow.
#[derive(Deserialize)]
pub struct OntMetricsUpdateRequest {
    pub drs_object_id: String,
    pub quality_metrics: ferrum_ont::OntQualityMetrics,
}

pub async fn post_ont_metrics(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    Json(body): Json<OntMetricsUpdateRequest>,
) -> impl IntoResponse {
    if let Err(e) = ensure_ingest_allowed(&state, auth.as_ref()) {
        return e.into_response();
    }
    match do_ont_metrics_update(state, body).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn do_ont_metrics_update(
    state: Arc<AppState>,
    body: OntMetricsUpdateRequest,
) -> Result<serde_json::Value, IngestApiError> {
    let mut metrics = serde_json::Map::new();
    metrics.insert(
        "quality".into(),
        serde_json::to_value(&body.quality_metrics).unwrap_or_default(),
    );
    metrics.insert(
        "updated_by".into(),
        serde_json::Value::String("ont-qc".into()),
    );
    let value = serde_json::Value::Object(metrics);
    let ok = state
        .repo
        .update_ont_metrics(&body.drs_object_id, &value)
        .await
        .map_err(IngestApiError::from_drs)?;
    if !ok {
        return Err(IngestApiError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: format!("unknown drs_object_id {}", body.drs_object_id),
            details: None,
        });
    }
    Ok(json!({
        "drs_object_id": body.drs_object_id,
        "updated": true,
    }))
}

/// POST /api/v1/ingest/pathogen-annotations — set organism, AMR genes, serotype and
/// virulence factors of a DRS object, e.g. after an AMRFinderPlus or serotyping run, and
/// the sample metadata (collection date, country, host, sample type; F1).
/// The Beacon pathogen filters (`organism`, `amrGene`, `serotype`, `qScore`,
/// `collectionDate`, `country`, `host`, `sampleType`) read these.
#[derive(Debug, Deserialize)]
pub struct PathogenAnnotationRequest {
    pub drs_object_id: String,
    pub organism: String,
    #[serde(default)]
    pub amr_genes: Vec<String>,
    #[serde(default)]
    pub serotype: Option<String>,
    #[serde(default)]
    pub virulence_factors: Vec<String>,
    #[serde(default)]
    pub ont_qscore_min: Option<f32>,
    #[serde(default)]
    pub dataset_id: Option<String>,
    /// NCBI Taxonomy ID (e.g. `666` for *Vibrio cholerae*). Beacon `organism` filters of the
    /// form `NCBITaxon:666` match it.
    #[serde(default)]
    pub taxon_id: Option<i64>,
    /// Collection date, ISO 8601 day `YYYY-MM-DD` (partial dates are refused).
    #[serde(default)]
    pub collection_date: Option<String>,
    /// Country of collection, ISO 3166-1 alpha-2 (e.g. `KE`).
    #[serde(default)]
    pub country: Option<String>,
    /// Host organism name, e.g. `Homo sapiens`.
    #[serde(default)]
    pub host: Option<String>,
    /// Host NCBI Taxonomy ID, e.g. `9606`.
    #[serde(default)]
    pub host_taxon_id: Option<i64>,
    /// Sample type, e.g. `stool`, `blood`, `environmental water`.
    #[serde(default)]
    pub sample_type: Option<String>,
}

const PATHOGEN_MAX_TERMS: usize = 500;
const PATHOGEN_MAX_TERM_LEN: usize = 128;

/// Trimmed, de-duplicated, non-empty list in input order.
fn normalize_pathogen_terms(field: &str, raw: &[String]) -> Result<Vec<String>, IngestApiError> {
    let mut out: Vec<String> = Vec::new();
    for t in raw {
        let t = t.trim();
        if t.is_empty() {
            continue;
        }
        if t.len() > PATHOGEN_MAX_TERM_LEN {
            return Err(IngestApiError::validation(format!(
                "{field}: entry longer than {PATHOGEN_MAX_TERM_LEN} characters"
            )));
        }
        if !out.iter().any(|o| o == t) {
            out.push(t.to_string());
        }
    }
    if out.len() > PATHOGEN_MAX_TERMS {
        return Err(IngestApiError::validation(format!(
            "{field}: at most {PATHOGEN_MAX_TERMS} entries"
        )));
    }
    Ok(out)
}

/// Validated, normalized pathogen annotation fields.
struct PathogenAnnotationFields {
    organism: String,
    amr_genes: Vec<String>,
    serotype: Option<String>,
    virulence_factors: Vec<String>,
    sample: ferrum_drs::types::PathogenSampleMetadata,
}

/// Normalized sample metadata (F1); `None` input fields stay `None`.
fn validate_pathogen_sample(
    body: &PathogenAnnotationRequest,
) -> Result<ferrum_drs::types::PathogenSampleMetadata, IngestApiError> {
    let given = |v: &Option<String>| {
        v.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let collection_date = match given(&body.collection_date) {
        Some(raw) => Some(ferrum_core::format_collection_date(
            ferrum_core::parse_collection_date(&raw).ok_or_else(|| {
                IngestApiError::validation(
                    "collection_date must be a full ISO 8601 date YYYY-MM-DD",
                )
            })?,
        )),
        None => None,
    };
    let country = match given(&body.country) {
        Some(raw) => Some(ferrum_core::normalize_country(&raw).ok_or_else(|| {
            IngestApiError::validation("country must be an ISO 3166-1 alpha-2 code, e.g. KE")
        })?),
        None => None,
    };
    let host = given(&body.host).map(|h| ferrum_core::normalize_organism(&h));
    if host
        .as_ref()
        .is_some_and(|h| h.len() > PATHOGEN_MAX_TERM_LEN)
    {
        return Err(IngestApiError::validation(format!(
            "host longer than {PATHOGEN_MAX_TERM_LEN} characters"
        )));
    }
    if body.host_taxon_id.is_some_and(|t| t <= 0) {
        return Err(IngestApiError::validation(
            "host_taxon_id must be a positive NCBI Taxonomy ID",
        ));
    }
    let sample_type = match given(&body.sample_type) {
        Some(raw) => Some(ferrum_core::normalize_sample_type(&raw).ok_or_else(|| {
            IngestApiError::validation(format!(
                "sample_type must be 1 to {} characters without control characters",
                ferrum_core::SAMPLE_TYPE_MAX_LEN
            ))
        })?),
        None => None,
    };
    Ok(ferrum_drs::types::PathogenSampleMetadata {
        collection_date,
        country,
        host,
        host_taxon_id: body.host_taxon_id,
        sample_type,
    })
}

fn validate_pathogen_annotation(
    body: &PathogenAnnotationRequest,
) -> Result<PathogenAnnotationFields, IngestApiError> {
    let organism = ferrum_core::normalize_organism(&body.organism);
    let organism = organism.as_str();
    if organism.is_empty() {
        return Err(IngestApiError::validation("organism is required"));
    }
    if organism.len() > PATHOGEN_MAX_TERM_LEN {
        return Err(IngestApiError::validation(format!(
            "organism longer than {PATHOGEN_MAX_TERM_LEN} characters"
        )));
    }
    if body.taxon_id.is_some_and(|t| t <= 0) {
        return Err(IngestApiError::validation(
            "taxon_id must be a positive NCBI Taxonomy ID",
        ));
    }
    if let Some(q) = body.ont_qscore_min {
        if !q.is_finite() || !(0.0..=100.0).contains(&q) {
            return Err(IngestApiError::validation(
                "ont_qscore_min must be between 0 and 100",
            ));
        }
    }
    let amr = normalize_pathogen_terms("amr_genes", &body.amr_genes)?;
    let vf = normalize_pathogen_terms("virulence_factors", &body.virulence_factors)?;
    let serotype = body
        .serotype
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if serotype
        .as_ref()
        .is_some_and(|s| s.len() > PATHOGEN_MAX_TERM_LEN)
    {
        return Err(IngestApiError::validation(format!(
            "serotype longer than {PATHOGEN_MAX_TERM_LEN} characters"
        )));
    }
    let sample = validate_pathogen_sample(body)?;
    Ok(PathogenAnnotationFields {
        organism: organism.to_string(),
        amr_genes: amr,
        serotype,
        virulence_factors: vf,
        sample,
    })
}

pub async fn post_pathogen_annotation(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    Json(body): Json<PathogenAnnotationRequest>,
) -> impl IntoResponse {
    match do_pathogen_annotation(state, auth, body).await {
        Ok((status, v)) => (status, Json(v)).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn do_pathogen_annotation(
    state: Arc<AppState>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    body: PathogenAnnotationRequest,
) -> Result<(StatusCode, serde_json::Value), IngestApiError> {
    ensure_ingest_allowed(&state, auth.as_ref())?;
    let PathogenAnnotationFields {
        organism,
        amr_genes: amr,
        serotype,
        virulence_factors: vf,
        sample,
    } = validate_pathogen_annotation(&body)?;
    let exists = state
        .repo
        .get_object(&body.drs_object_id, false)
        .await
        .map_err(IngestApiError::from_drs)?
        .is_some();
    if !exists {
        return Err(IngestApiError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: format!("unknown drs_object_id {}", body.drs_object_id),
            details: None,
        });
    }
    let (annotation_id, created) = state
        .repo
        .upsert_pathogen_annotation(
            &body.drs_object_id,
            &organism,
            &amr,
            serotype.as_deref(),
            &vf,
            body.ont_qscore_min,
            body.dataset_id.as_deref(),
            body.taxon_id,
        )
        .await
        .map_err(IngestApiError::from_drs)?;
    state
        .repo
        .set_pathogen_sample_metadata(&annotation_id, &sample)
        .await
        .map_err(IngestApiError::from_drs)?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((
        status,
        json!({
            "annotation_id": annotation_id,
            "drs_object_id": body.drs_object_id,
            "created": created,
            "organism": organism,
            "taxon_id": body.taxon_id,
            "amr_genes": amr,
            "serotype": serotype,
            "virulence_factors": vf,
            "collection_date": sample.collection_date,
            "country": sample.country,
            "host": sample.host,
            "host_taxon_id": sample.host_taxon_id,
            "sample_type": sample.sample_type,
        }),
    ))
}

/// POST /api/v1/ingest/ont — multipart: `ont_metadata` (JSON) + `file` (binary).
pub async fn post_ont(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    mut multipart: Multipart,
) -> impl IntoResponse {
    match do_ont_ingest(state, &mut multipart, auth).await {
        Ok(j) => Json(j).into_response(),
        Err(e) => e.into_response(),
    }
}

fn ensure_ingest_allowed(
    state: &AppState,
    auth: Option<&Extension<ferrum_core::AuthClaims>>,
) -> Result<(), IngestApiError> {
    if !state.ingest_require_auth {
        return Ok(());
    }
    let Some(Extension(claims)) = auth else {
        return Err(IngestApiError {
            status: StatusCode::FORBIDDEN,
            code: "forbidden",
            message: "ingest requires authentication".into(),
            details: None,
        });
    };
    if claims.can_ingest() {
        Ok(())
    } else {
        Err(IngestApiError {
            status: StatusCode::FORBIDDEN,
            code: "forbidden",
            message: "ingest requires ferrum:collector or admin role".into(),
            details: None,
        })
    }
}

async fn do_ont_ingest(
    state: Arc<AppState>,
    multipart: &mut Multipart,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<serde_json::Value, IngestApiError> {
    ensure_ingest_allowed(&state, auth.as_ref())?;
    ferrum_drs::access::check_object_create(&state, None, auth.as_ref().map(|e| &e.0))
        .await
        .map_err(create_api_error)?;
    let storage = state
        .storage
        .clone()
        .ok_or_else(|| IngestApiError::not_configured("ingest not configured: no storage"))?;

    let max_bytes = state.ingest.effective_max_upload_bytes();

    let mut ont_metadata: Option<String> = None;
    let mut ferrum_meta_raw: Option<String> = None;
    let mut file_upload: Option<SpooledUpload> = None;
    let mut fastq_upload: Option<SpooledUpload> = None;
    let mut total_bytes: u64 = 0;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| IngestApiError::validation(e.to_string()))?
    {
        match field.name().unwrap_or("") {
            "ont_metadata" => {
                ont_metadata = Some(
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                        .map_err(|e| IngestApiError::validation(e.to_string()))?,
                );
            }
            "ferrum_meta" => {
                ferrum_meta_raw = Some(
                    ferrum_drs::ingest::read_small_text(field, ferrum_drs::ingest::FORM_TEXT_MAX)
                        .await
                        .map_err(|e| IngestApiError::validation(e.to_string()))?,
                );
            }
            "file" => {
                let spooled = spool_multipart_field(field, max_bytes, total_bytes).await?;
                total_bytes += spooled.size;
                file_upload = Some(spooled);
            }
            "fastq_file" => {
                let spooled = spool_multipart_field(field, max_bytes, total_bytes).await?;
                total_bytes += spooled.size;
                fastq_upload = Some(spooled);
            }
            _ => {}
        }
    }

    let meta_str = ont_metadata
        .ok_or_else(|| IngestApiError::validation("ont_metadata field is required".to_string()))?;
    let file_upload = file_upload
        .ok_or_else(|| IngestApiError::validation("file field is required".to_string()))?;
    if file_upload.size == 0 {
        return Err(IngestApiError::validation(
            "file field is required".to_string(),
        ));
    }

    let ont_req: ferrum_ont::OntIngestRequest = serde_json::from_str(&meta_str)
        .map_err(|e| IngestApiError::validation(format!("invalid ont_metadata JSON: {e}")))?;
    ferrum_ont::validate_ingest_request(&ont_req)
        .map_err(|e| IngestApiError::validation(e.to_string()))?;

    let metadata_ref = if let Some(ref raw) = ferrum_meta_raw {
        let bundle = parse_ferrum_meta_text(raw)?;
        let stored = store_ferrum_meta_bundle(&state.repo, &bundle, None)
            .await
            .map_err(|e| IngestApiError::validation(e.to_string()))?;
        Some(stored.metadata_ref)
    } else {
        None
    };
    let metadata_ref_for_objects = metadata_ref.clone();

    let backend = state.object_storage_backend.clone();
    let raw_fields =
        ferrum_ont::build_create_request(&ont_req, file_upload.size as i64, &backend, "pending");
    let file_mime = file_upload.mime_type;
    let (raw_id, raw_size) = store_uploaded_object(
        &state,
        &storage,
        file_upload.path.as_ref(),
        file_upload.size as i64,
        file_mime,
        raw_fields,
        metadata_ref_for_objects.clone(),
    )
    .await?;

    let mut members: Vec<(String, String, i64)> = vec![(raw_id.clone(), "raw".into(), raw_size)];
    if let Some(fq) = fastq_upload {
        if fq.size > 0 {
            let mut fastq_req = ont_req.clone();
            fastq_req.format = ferrum_ont::OntFormat::Fastq;
            fastq_req.dorado_basecalled = true;
            let fq_fields =
                ferrum_ont::build_create_request(&fastq_req, fq.size as i64, &backend, "pending");
            let (fq_id, fq_size) = store_uploaded_object(
                &state,
                &storage,
                fq.path.as_ref(),
                fq.size as i64,
                fq.mime_type.or(Some("application/x-fastq".into())),
                fq_fields,
                metadata_ref_for_objects.clone(),
            )
            .await?;
            members.push((fq_id, "fastq".into(), fq_size));
        }
    }

    let bundle_fields = ferrum_ont::build_create_request(
        &ont_req,
        members.iter().map(|(_, _, s)| s).sum(),
        &backend,
        "bundle",
    );
    let qscore = ont_req.quality_metrics.as_ref().map(|q| q.mean_qscore);

    let canonical_id = if members.len() > 1 {
        let bundle_id = ulid::Ulid::new().to_string();
        state
            .repo
            .create_ont_bundle(
                &bundle_id,
                bundle_fields.name,
                bundle_fields.description,
                bundle_fields.ont_metrics,
                metadata_ref_for_objects.clone(),
                &members,
            )
            .await
            .map_err(IngestApiError::from_drs)?;
        bundle_id
    } else {
        if let Some(ref metrics) = bundle_fields.ont_metrics {
            state
                .repo
                .update_ont_metrics(&raw_id, metrics)
                .await
                .map_err(IngestApiError::from_drs)?;
        }
        if let Some(ref mref) = metadata_ref_for_objects {
            link_object_metadata_ref(&state.repo, &raw_id, mref)
                .await
                .map_err(IngestApiError::from_drs)?;
        }
        raw_id
    };

    let claims = auth.as_ref().map(|e| &e.0);
    for id in members
        .iter()
        .map(|(id, _, _)| id)
        .chain(std::iter::once(&canonical_id))
    {
        ferrum_drs::access::record_owner(&state, id, claims)
            .await
            .map_err(IngestApiError::from_drs)?;
    }
    // P2: one ingest node per stored file, with the run's collection data as origin.
    let ont_origin = serde_json::json!({
        "sample_id": ont_req.sample_id,
        "collected_by": ont_req.collector,
        "collected_at": ont_req.collected_at,
        "location": ont_req.location_label,
        "source": format!("ONT run {}", ont_req.run_id),
    });
    for (id, _, _) in &members {
        let origin = ont_origin.clone();
        ferrum_drs::access::record_ingest(
            &state,
            id,
            claims,
            ferrum_core::provenance::IngestChannel::Ont,
            |r| {
                r.source_name = ont_req
                    .source_path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned());
                r.sample_origin = Some(origin);
            },
        )
        .await;
    }

    let total_bytes: i64 = members.iter().map(|(_, _, s)| s).sum();
    append_ont_residency_audit(
        &state,
        &canonical_id,
        auth.as_ref().map(|e| &e.0),
        &ont_req,
        metadata_ref.as_deref(),
        total_bytes,
    )
    .await;

    state
        .repo
        .insert_pathogen_annotation(
            &canonical_id,
            &ont_req.organism,
            &[],
            None,
            &[],
            qscore,
            None,
        )
        .await
        .map_err(IngestApiError::from_drs)?;

    let _ = auth;

    for (id, name, _) in &members {
        ferrum_drs::pipeline_hooks::schedule_post_ingest_hooks(
            Arc::clone(&state),
            id.clone(),
            Some(name.clone()),
            Some("application/octet-stream".into()),
        );
    }

    let mut response = json!({
        "object_id": canonical_id,
        "drs_object_id": canonical_id,
        "self_uri": format!("drs://{}/{}", state.repo.hostname(), canonical_id),
        "organism": ont_req.organism,
        "format": ont_req.format,
        "bundle": members.len() > 1,
        "member_ids": members.iter().map(|(id, name, _)| json!({"name": name, "id": id})).collect::<Vec<_>>(),
        "size": total_bytes,
    });
    if let Some(mref) = metadata_ref {
        response["metadata_ref"] = json!(mref);
    }
    Ok(response)
}

/// `GET /api/v1/ingest/crypt4gh-public-key`: this node's Crypt4GH public key, so an
/// edge node can re-wrap objects for it before sync (ADR-041, decision A). A public
/// key is public; no bearer is needed. Compare `fingerprint_sha256` with the hub
/// operator's value, or pin the key in `[sync] hub_public_key`.
async fn get_crypt4gh_public_key(State(state): State<Arc<AppState>>) -> Response {
    use ferrum_crypt4gh::KeyStore;
    let Some(dir) = state.crypt4gh_key_dir.as_ref() else {
        return IngestApiError::not_configured("this node has no Crypt4GH key directory")
            .into_response();
    };
    let key_id = state.crypt4gh_master_key_id.clone();
    match ferrum_crypt4gh::LocalKeyStore::new(dir.as_path())
        .get_public_key_bytes(&key_id)
        .await
    {
        Ok(Some(pk)) => {
            use base64::Engine;
            let fingerprint = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&pk));
            Json(json!({
                "key_id": key_id,
                "public_key": base64::engine::general_purpose::STANDARD.encode(&pk),
                "fingerprint_sha256": fingerprint,
            }))
            .into_response()
        }
        _ => IngestApiError::not_configured("this node's Crypt4GH public key is not available")
            .into_response(),
    }
}

/// Mount at `/api/v1/ingest` (gateway nests this router).
pub fn ingest_api_v1_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/crypt4gh-public-key", get(get_crypt4gh_public_key))
        .route("/register", post(post_register))
        .route("/register/confirm", post(post_register_confirm))
        // Files are streamed to disk and capped by ingest.max_upload_bytes, so these
        // routes carry no body limit of their own.
        .route(
            "/upload",
            post(post_upload).layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/upload/chunk",
            post(post_upload_chunk).layer(DefaultBodyLimit::disable()),
        )
        .route("/ont", post(post_ont).layer(DefaultBodyLimit::disable()))
        .route("/ont-metrics", post(post_ont_metrics))
        .route("/pathogen-annotations", post(post_pathogen_annotation))
        .route("/jobs", get(list_jobs))
        .route("/jobs/:job_id", get(get_job))
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .with_state(state)
}

pub fn ingest_api_v1_router_unconfigured() -> Router {
    async fn no() -> impl IntoResponse {
        IngestApiError::not_configured("DRS ingest not configured (no database state)")
    }
    Router::new()
        .route("/register", post(no))
        .route("/register/confirm", post(no))
        .route("/upload", post(no))
        .route("/upload/chunk", post(no))
        .route("/ont", post(no))
        .route("/ont-metrics", post(no))
        .route("/pathogen-annotations", post(no))
        .route("/jobs", get(no))
        .route("/jobs/:job_id", get(no))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_error_body_json_shape() {
        let b = ApiErrorBody {
            code: "validation_error".into(),
            message: "items must be non-empty".into(),
            details: Some(json!({"hint": "add items"})),
        };
        let v = serde_json::to_value(&b).unwrap();
        assert_eq!(v["code"], "validation_error");
        assert_eq!(v["message"], "items must be non-empty");
        assert!(v.get("details").is_some());
    }

    #[test]
    fn register_request_deserializes_url_and_existing_object() {
        let j = r#"{
            "client_request_id": "c1",
            "items": [
                {"kind": "url", "url": "https://example.com/x"},
                {"kind": "existing_object", "storage_backend": "s3", "storage_key": "b/k", "size": 0, "name": "n"}
            ]
        }"#;
        let r: RegisterRequest = serde_json::from_str(j).unwrap();
        assert_eq!(r.client_request_id.as_deref(), Some("c1"));
        assert_eq!(r.items.len(), 2);
    }
}
