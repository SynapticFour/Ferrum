// SPDX-License-Identifier: Apache-2.0
//! Ingest API: file upload, URL registration, batch.

use crate::error::{DrsError, Result};
use crate::state::AppState;
use crate::types::{CreateObjectRequest, IngestBatchItem, IngestBatchRequest, IngestUrlRequest};
use axum::{
    extract::{multipart::MultipartError, Extension, Multipart, State},
    Json,
};

fn multipart_err(e: MultipartError) -> DrsError {
    let detail = e.body_text();
    let message = if detail.contains("failed to read stream") {
        "upload stream interrupted before the full file was received — retry the upload; \
         if this persists, check network/proxy limits or use a smaller chunk size"
            .to_string()
    } else {
        detail
    };
    DrsError::Validation(message)
}
use ferrum_crypt4gh::{
    recipient_keys_from_pubkey, stream_decrypt, stream_encrypt, C4ghKeys, KeyStore, LocalKeyStore,
};
use ferrum_storage::TransferDirection;
use sha2::{Digest, Sha256, Sha512};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use utoipa::ToSchema;

/// Parsed multipart fields for file ingest (GA4GH `/ingest/file` and `/api/v1/ingest/upload`).
#[derive(Debug, Default)]
pub struct ParsedMultipartUpload {
    pub file_name: Option<String>,
    pub explicit_name: Option<String>,
    pub mime_type: Option<String>,
    /// When absent, callers should apply [`ferrum_core::IngestConfig::default_encrypt_upload`].
    pub encrypt: Option<bool>,
    pub expected_sha256: Option<String>,
    /// Basename of the server key for this file. Empty uses the configured master key.
    pub crypt4gh_key_id: Option<String>,
    /// The file is already Crypt4GH, encrypted for this node's key `crypt4gh_key_id`
    /// (sync from an edge node re-wraps the header for the hub, ADR-041). Stored as
    /// sent after the node opens it; `expected_sha256` is checked on the plaintext.
    pub already_encrypted: Option<bool>,
    pub workspace_id: Option<String>,
    pub client_request_id: Option<String>,
    /// Resumable chunked upload: token from the first chunk response.
    pub upload_token: Option<String>,
    /// Byte offset for this chunk (must match checkpoint `completed_bytes`).
    pub chunk_offset: Option<i64>,
    /// Total file size for chunked upload sessions.
    pub total_bytes: Option<i64>,
    pub data: Vec<u8>,
    /// When set, chunk bytes live on disk (avoid a second full-buffer read after spool).
    pub chunk_path: Option<tempfile::TempPath>,
}

/// Text fields of an ingest multipart form. Unknown names are ignored.
fn apply_text_field(out: &mut ParsedMultipartUpload, name: &str, value: &str) {
    let v = value.trim();
    let flag = || v.eq_ignore_ascii_case("true") || v == "1";
    let non_empty = || (!v.is_empty()).then(|| v.to_string());
    match name {
        "workspace_id" => out.workspace_id = non_empty().or(out.workspace_id.take()),
        "client_request_id" => out.client_request_id = non_empty().or(out.client_request_id.take()),
        "name" => out.explicit_name = non_empty().or(out.explicit_name.take()),
        "encrypt" => out.encrypt = Some(flag()),
        "already_encrypted" => out.already_encrypted = Some(flag()),
        "expected_sha256" => out.expected_sha256 = Some(v.to_string()),
        "crypt4gh_key_id" => out.crypt4gh_key_id = non_empty().or(out.crypt4gh_key_id.take()),
        "upload_token" | "resume_token" => {
            out.upload_token = non_empty().or(out.upload_token.take())
        }
        "chunk_offset" => {
            if let Ok(n) = v.parse::<i64>() {
                out.chunk_offset = Some(n);
            }
        }
        "total_bytes" => {
            if let Ok(n) = v.parse::<i64>() {
                out.total_bytes = Some(n);
            }
        }
        _ => {}
    }
}

/// Largest text field accepted in an ingest form (metadata JSON included).
pub const FORM_TEXT_MAX: usize = 1024 * 1024;

/// Read a text field of a multipart form, refusing more than `max` bytes. Ingest routes
/// have no global body limit (the file is streamed to disk), so text fields need their own.
pub async fn read_small_text(
    mut field: axum::extract::multipart::Field<'_>,
    max: usize,
) -> Result<String> {
    let mut buf = Vec::new();
    while let Some(chunk) = field.chunk().await.map_err(multipart_err)? {
        if buf.len() + chunk.len() > max {
            return Err(DrsError::Validation(format!(
                "form field '{}' is larger than {max} bytes",
                field.name().unwrap_or("")
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    String::from_utf8(buf).map_err(|_| DrsError::Validation("form field is not UTF-8".into()))
}

/// Parse an ingest form with the file in memory (`data`). Only for small payloads and
/// tests: HTTP handlers use [`parse_multipart_upload_spooled`].
pub async fn parse_multipart_upload(multipart: &mut Multipart) -> Result<ParsedMultipartUpload> {
    let mut out = ParsedMultipartUpload::default();
    while let Some(field) = multipart.next_field().await.map_err(multipart_err)? {
        let name = field.name().unwrap_or("").to_string();
        if name == "file" {
            out.file_name = field.file_name().map(str::to_string);
            if let Some(mime) = field.content_type().map(|c| c.to_string()) {
                out.mime_type = Some(mime);
            }
            let buf = field.bytes().await.map_err(multipart_err)?;
            out.data = buf.to_vec();
        } else if let Ok(t) = field.text().await {
            apply_text_field(&mut out, &name, &t);
        }
    }
    Ok(out)
}

/// A file field written to a temporary file while it arrives.
pub struct SpooledFile {
    /// Deleted when dropped.
    pub path: tempfile::TempPath,
    pub size: u64,
}

/// Write an async byte stream to a temporary file in fixed-size pieces, so memory use
/// does not grow with the payload. Fails once more than `max_bytes` arrived.
pub async fn spool_stream_to_temp<S, E>(mut stream: S, max_bytes: u64) -> Result<SpooledFile>
where
    S: futures_util::Stream<Item = std::result::Result<bytes::Bytes, E>> + Unpin,
    E: std::fmt::Display,
{
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    let temp = tempfile::NamedTempFile::new().map_err(|e| DrsError::Other(e.into()))?;
    let (std_file, path) = temp.into_parts();
    let mut file = tokio::io::BufWriter::new(tokio::fs::File::from_std(std_file));
    let mut size: u64 = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| {
            let detail = e.to_string();
            DrsError::Validation(if detail.contains("failed to read stream") {
                "upload stream interrupted before the full file was received; retry the upload"
                    .into()
            } else {
                detail
            })
        })?;
        size += chunk.len() as u64;
        if size > max_bytes {
            return Err(DrsError::Validation(format!(
                "upload exceeds ingest.max_upload_bytes ({max_bytes})"
            )));
        }
        file.write_all(&chunk)
            .await
            .map_err(|e| DrsError::Other(e.into()))?;
    }
    file.flush().await.map_err(|e| DrsError::Other(e.into()))?;
    file.into_inner()
        .sync_all()
        .await
        .map_err(|e| DrsError::Other(e.into()))?;
    Ok(SpooledFile { path, size })
}

/// Copy a reader to a temporary file in fixed-size pieces, hashing (SHA-256) on the way.
pub async fn spool_reader_to_temp(
    mut reader: Box<dyn tokio::io::AsyncRead + Send + Unpin>,
) -> Result<(SpooledFile, String)> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let temp = tempfile::NamedTempFile::new().map_err(|e| DrsError::Other(e.into()))?;
    let (std_file, path) = temp.into_parts();
    let mut file = tokio::io::BufWriter::new(tokio::fs::File::from_std(std_file));
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut size: u64 = 0;
    loop {
        let n = reader
            .read(&mut buf)
            .await
            .map_err(|e| DrsError::Other(e.into()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n])
            .await
            .map_err(|e| DrsError::Other(e.into()))?;
        size += n as u64;
    }
    file.flush().await.map_err(|e| DrsError::Other(e.into()))?;
    file.into_inner()
        .sync_all()
        .await
        .map_err(|e| DrsError::Other(e.into()))?;
    Ok((SpooledFile { path, size }, hex::encode(hasher.finalize())))
}

/// Parse an ingest form and stream the `file` field to disk. Memory use is the same for a
/// 5 MB and a 5 GB file.
pub async fn parse_multipart_upload_spooled(
    multipart: &mut Multipart,
    max_bytes: u64,
) -> Result<(ParsedMultipartUpload, Option<SpooledFile>)> {
    let mut out = ParsedMultipartUpload::default();
    let mut spooled = None;
    while let Some(field) = multipart.next_field().await.map_err(multipart_err)? {
        let name = field.name().unwrap_or("").to_string();
        if name == "file" {
            out.file_name = field.file_name().map(str::to_string);
            if let Some(mime) = field.content_type().map(|c| c.to_string()) {
                out.mime_type = Some(mime);
            }
            spooled = Some(spool_stream_to_temp(field, max_bytes).await?);
        } else {
            let t = read_small_text(field, FORM_TEXT_MAX).await?;
            apply_text_field(&mut out, &name, &t);
        }
    }
    Ok((out, spooled))
}

/// Returns Ok when the default server key is present for ingest encryption.
pub async fn ensure_crypt4gh_ingest_ready(state: &AppState) -> Result<()> {
    ensure_crypt4gh_key(state, &state.crypt4gh_master_key_id).await
}

/// The key id written on the object. Encryption uses this one public key.
fn recorded_crypt4gh_key_id(
    state: &AppState,
    encrypt: bool,
    requested: Option<&str>,
) -> Result<Option<String>> {
    let requested = requested.map(str::trim).filter(|id| !id.is_empty());
    let id = match requested {
        Some(id) => id.to_string(),
        None if encrypt => state.crypt4gh_master_key_id.clone(),
        None => return Ok(None),
    };
    ferrum_crypt4gh::require_key_id(&id).map_err(|e| DrsError::Validation(e.to_string()))?;
    Ok(Some(id))
}

/// What [`prepare_node_key`] found or did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeKeyStatus {
    /// `{id}.sec` and `{id}.pub` were already in the key directory.
    Present { dir: PathBuf },
    /// A new pair was written (first start). The operator must back up `{id}.sec`.
    Generated { dir: PathBuf, secret_key: PathBuf },
}

/// Make sure the node key pair exists before the gateway accepts encrypted uploads
/// (ADR-041). Fails closed: never stores plaintext because a key is missing.
///
/// A pair is generated only when `generate` is true, the directory holds neither
/// file, and no stored object is encrypted to that key id. If objects exist, a
/// missing key means a lost or unmounted key directory, and a new key would hide
/// that: the error asks to restore the key instead.
pub async fn prepare_node_key(state: &AppState, generate: bool) -> Result<NodeKeyStatus> {
    let key_id = state.crypt4gh_master_key_id.as_str();
    ferrum_crypt4gh::require_key_id(key_id).map_err(|e| DrsError::Validation(e.to_string()))?;
    let dir = state.crypt4gh_key_dir.clone().ok_or_else(|| {
        DrsError::Validation(
            "no Crypt4GH key directory: set FERRUM_ENCRYPTION__CRYPT4GH_KEY_DIR (or \
             [encryption].crypt4gh_key_dir) to a persistent path; S3 storage has no default. \
             To store uploads as plaintext instead, set [ingest].default_encrypt_upload = false"
                .into(),
        )
    })?;
    let (sec, public) = ferrum_crypt4gh::node_key_paths(&dir, key_id);
    match (sec.exists(), public.exists()) {
        (true, true) => return Ok(NodeKeyStatus::Present { dir }),
        (true, false) | (false, true) => {
            return Err(DrsError::Validation(format!(
                "Crypt4GH key directory {} has only one of {key_id}.sec / {key_id}.pub; restore the missing file from backup",
                dir.display()
            )))
        }
        (false, false) => {}
    }
    let encrypted = state
        .repo
        .count_encrypted_objects_for_key(key_id, &state.crypt4gh_master_key_id)
        .await?;
    if encrypted > 0 {
        return Err(DrsError::Validation(format!(
            "{encrypted} stored object(s) are encrypted to Crypt4GH key '{key_id}', but {} has no {key_id}.sec / {key_id}.pub. \
             Restore the key from backup or mount the key directory; a new key would not open those objects",
            dir.display()
        )));
    }
    if !generate {
        return Err(DrsError::Validation(format!(
            "no Crypt4GH node key '{key_id}' in {} and [encryption].generate_node_key = false",
            dir.display()
        )));
    }
    let (secret_key, _) = tokio::task::spawn_blocking({
        let dir = dir.clone();
        let key_id = key_id.to_string();
        move || ferrum_crypt4gh::generate_node_keypair(&dir, &key_id)
    })
    .await
    .map_err(|e| DrsError::Other(e.into()))?
    .map_err(|e| DrsError::Validation(format!("generate Crypt4GH node key: {e}")))?;
    Ok(NodeKeyStatus::Generated { dir, secret_key })
}

async fn ensure_crypt4gh_key(state: &AppState, key_id: &str) -> Result<()> {
    let key_dir = state.crypt4gh_key_dir.as_ref().ok_or_else(|| {
        DrsError::Validation(
            "encrypt=true requires FERRUM_ENCRYPTION__CRYPT4GH_KEY_DIR (or [encryption].crypt4gh_key_dir)"
                .into(),
        )
    })?;
    let ks = LocalKeyStore::new(key_dir.as_path());
    let pk = ks
        .get_public_key_bytes(key_id)
        .await
        .map_err(|e| DrsError::Validation(format!("crypt4gh key store: {e}")))?;
    if pk.is_none() {
        return Err(DrsError::Validation(format!(
            "no public key for crypt4gh key id '{key_id}' under CRYPT4GH_KEY_DIR"
        )));
    }
    Ok(())
}

/// Open an uploaded Crypt4GH file with this node's key `key_id`: every segment's tag
/// is checked while the plaintext is hashed. Returns (plaintext size, sha-256 hex).
async fn verify_already_encrypted(
    state: &AppState,
    path: &Path,
    key_id: &str,
) -> Result<(u64, String)> {
    let key_dir = state.crypt4gh_key_dir.as_ref().ok_or_else(|| {
        DrsError::Validation(
            "already_encrypted upload needs this node's Crypt4GH key directory".into(),
        )
    })?;
    let keys = LocalKeyStore::new(key_dir.as_path())
        .get_private_key(key_id)
        .await
        .map_err(|e| DrsError::Validation(format!("crypt4gh key store: {e}")))?
        .ok_or_else(|| {
            DrsError::Validation(format!("no Crypt4GH private key '{key_id}' on this node"))
        })?;
    let path = path.to_path_buf();
    let key_id = key_id.to_string();
    tokio::task::spawn_blocking(move || {
        use std::io::Read;
        let mut reader = ferrum_crypt4gh::DecryptingReader::open(&path, keys)
            .map_err(|e| DrsError::Validation(format!("not Crypt4GH for this node: {e}")))?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let n = reader.read(&mut buf).map_err(|e| {
                DrsError::Validation(format!(
                    "already_encrypted upload does not open with this node's key '{key_id}' or is damaged: {e}"
                ))
            })?;
            if n == 0 {
                break;
            }
            total += n as u64;
            hasher.update(&buf[..n]);
        }
        Ok((total, hex::encode(hasher.finalize())))
    })
    .await
    .map_err(|e| DrsError::Other(e.into()))?
}

/// DRS `checksums` entry for a plaintext SHA-256 (hex). DRS requires at least one
/// checksum, so objects carry this from the moment they exist; the background job adds
/// SHA-512 and MD5 later (G9).
pub(crate) fn plaintext_sha256(hex: String) -> crate::types::ChecksumInput {
    crate::types::ChecksumInput {
        r#type: "sha-256".into(),
        checksum: hex,
    }
}

fn response_sha256(hex: String) -> ferrum_core::Checksum {
    ferrum_core::Checksum {
        r#type: "sha-256".into(),
        checksum: hex,
    }
}

pub(crate) async fn streaming_sha256_hex(path: &Path) -> Result<String> {
    tokio::task::spawn_blocking({
        let path = path.to_path_buf();
        move || {
            use std::io::Read;
            let mut file = std::fs::File::open(path).map_err(|e| DrsError::Other(e.into()))?;
            let mut hasher = Sha256::new();
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = file.read(&mut buf).map_err(|e| DrsError::Other(e.into()))?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            Ok(hex::encode(hasher.finalize()))
        }
    })
    .await
    .map_err(|e| DrsError::Other(e.into()))?
}

fn check_expected_sha256(expected: &str, digest: &str) -> Result<()> {
    if !expected.eq_ignore_ascii_case(digest) {
        return Err(DrsError::Validation(format!(
            "checksum mismatch: expected sha-256 {expected}"
        )));
    }
    Ok(())
}

async fn encrypt_spool_to_temp(
    state: &AppState,
    spool_path: &Path,
    key_id: &str,
) -> Result<(tempfile::NamedTempFile, i64)> {
    ensure_crypt4gh_key(state, key_id).await?;
    let key_dir = state.crypt4gh_key_dir.as_ref().expect("checked above");
    let ks = LocalKeyStore::new(key_dir.as_path());
    let pk = ks
        .get_public_key_bytes(key_id)
        .await
        .map_err(|e| DrsError::Validation(format!("crypt4gh key store: {e}")))?
        .expect("checked above");
    let mut recipients = HashSet::new();
    recipients.insert(recipient_keys_from_pubkey(&pk));

    let enc_temp = tempfile::NamedTempFile::new().map_err(|e| DrsError::Other(e.into()))?;
    let enc_path = enc_temp.path().to_path_buf();
    let in_file = tokio::fs::File::open(spool_path)
        .await
        .map_err(|e| DrsError::Validation(format!("read spooled upload: {e}")))?;
    let out_file = tokio::fs::File::create(&enc_path)
        .await
        .map_err(|e| DrsError::Other(e.into()))?;
    stream_encrypt(&recipients, in_file, out_file)
        .await
        .map_err(|e| DrsError::Validation(format!("crypt4gh encrypt: {e}")))?;
    let size = tokio::fs::metadata(&enc_path)
        .await
        .map_err(|e| DrsError::Other(e.into()))?
        .len() as i64;
    Ok((enc_temp, size))
}

enum StoredSource<'a> {
    File(&'a Path),
    Bytes(&'a [u8]),
}

/// Local backends commit the DRS row before the final file name exists.
/// S3 and other non-local backends stay put-then-insert: those bytes are not
/// in the SQL transaction, so process death can still leave a remote object
/// without a row.
async fn register_stored_object(
    storage: &Arc<dyn ferrum_storage::ObjectStorage>,
    repo: &crate::repo::DrsRepo,
    req: &CreateObjectRequest,
    object_id: &str,
    source: StoredSource<'_>,
) -> Result<()> {
    if let Some(root) = storage.local_root() {
        match source {
            StoredSource::File(path) => {
                repo.create_local_object_from_file(root, path, req, Some(object_id.to_string()))
                    .await?;
            }
            StoredSource::Bytes(bytes) => {
                repo.create_local_object_from_bytes(root, bytes, req, Some(object_id.to_string()))
                    .await?;
            }
        }
        return Ok(());
    }
    match source {
        StoredSource::File(path) => {
            storage
                .put_file(&req.storage_key, path)
                .await
                .map_err(|e| DrsError::Other(e.into()))?;
        }
        StoredSource::Bytes(bytes) => {
            storage
                .put_bytes(&req.storage_key, bytes)
                .await
                .map_err(|e| DrsError::Other(e.into()))?;
        }
    }
    repo.create_object_with_id(req, Some(object_id.to_string()))
        .await?;
    Ok(())
}

fn reject_anonymous_ingest(state: &AppState) -> Result<()> {
    if ferrum_core::require_auth_enabled() {
        if let Some(sink) = state.denied_audit.as_ref() {
            sink.record_spawn(ferrum_core::DeniedReason::MissingBearer, None, None, None);
        }
        return Err(DrsError::Unauthorized(
            "Bearer authentication required when require_auth is enabled".into(),
        ));
    }
    Ok(())
}

/// Store bytes (optionally Crypt4GH-encrypted with Ferrum node public key), create DRS object, async checksums.
pub async fn process_upload_from_parts(
    state: Arc<AppState>,
    auth: Option<&ferrum_core::AuthClaims>,
    parsed: ParsedMultipartUpload,
) -> Result<IngestFileResponse> {
    if auth.is_none() {
        reject_anonymous_ingest(&state)?;
    }
    let storage = state
        .storage
        .clone()
        .ok_or_else(|| DrsError::Validation("ingest not configured: no storage".into()))?;
    if let (Some(ref tq), Some(ref bw)) = (&state.transfer_queue, &state.bandwidth) {
        if tq.should_queue(parsed.data.len() as u64, bw.as_ref()) {
            tq.enqueue(
                parsed
                    .explicit_name
                    .clone()
                    .or(parsed.file_name.clone())
                    .unwrap_or_else(|| "pending-upload".into()),
                parsed.data.len() as u64,
                TransferDirection::Upload,
            );
            return Err(DrsError::TransferQueued(format!(
                "large upload deferred on very low bandwidth (size={} bytes)",
                parsed.data.len()
            )));
        }
    }
    let object_name = parsed.explicit_name.or(parsed.file_name);
    if parsed.data.is_empty() {
        return Err(DrsError::Validation("no file in multipart".into()));
    }
    let max_bytes = state.ingest.effective_max_upload_bytes();
    if parsed.data.len() as u64 > max_bytes {
        return Err(DrsError::Validation(format!(
            "upload exceeds ingest.max_upload_bytes ({max_bytes})"
        )));
    }
    let mut data = parsed.data;
    let encrypt = parsed
        .encrypt
        .unwrap_or(state.ingest.default_encrypt_upload);
    let plaintext_sha256_hex = hex::encode(Sha256::digest(&data));
    if let Some(ref expected) = parsed.expected_sha256 {
        let sha256 = &plaintext_sha256_hex;
        if expected.to_lowercase() != *sha256 {
            return Err(DrsError::Validation(format!(
                "checksum mismatch: expected sha-256 {}",
                expected
            )));
        }
    }
    if let Some(ref ws_id) = parsed.workspace_id {
        let sub = auth
            .and_then(|c| c.sub())
            .ok_or_else(|| DrsError::Forbidden("workspace_id requires authentication".into()))?;
        let ok = ferrum_core::is_workspace_editor_or_owner(state.repo.pool(), ws_id, sub)
            .await
            .map_err(|e| DrsError::Other(e.into()))?;
        if !ok {
            return Err(DrsError::Forbidden(
                "not a workspace editor or owner".into(),
            ));
        }
    }
    let crypt4gh_key_id =
        recorded_crypt4gh_key_id(&state, encrypt, parsed.crypt4gh_key_id.as_deref())?;
    // DRS `size` is the size of the bytes a client downloads from /stream, which
    // decrypts: the plaintext, matching the plaintext checksums.
    let mut plaintext_len = data.len();
    if encrypt {
        let key_id = crypt4gh_key_id
            .as_deref()
            .expect("encrypt records a key id");
        ensure_crypt4gh_key(state.as_ref(), key_id).await?;
        let key_dir = state.crypt4gh_key_dir.as_ref().expect("checked above");
        let ks = ferrum_crypt4gh::LocalKeyStore::new(key_dir.as_path());
        let pk = ks
            .get_public_key_bytes(key_id)
            .await
            .map_err(|e| DrsError::Validation(format!("crypt4gh key store: {e}")))?;
        let pubkey = pk.ok_or_else(|| {
            DrsError::Validation(format!(
                "no public key for crypt4gh key id '{key_id}' under CRYPT4GH_KEY_DIR"
            ))
        })?;
        let plaintext = std::mem::take(&mut data);
        plaintext_len = plaintext.len();
        data = tokio::task::spawn_blocking(move || {
            ferrum_crypt4gh::encrypt_bytes_for_pubkey(&pubkey, &plaintext)
        })
        .await
        .map_err(|e| DrsError::Other(e.into()))?
        .map_err(|e| DrsError::Validation(format!("crypt4gh encrypt: {e}")))?;
    }
    let size = plaintext_len as i64;
    let object_id = ulid::Ulid::new().to_string();
    let storage_key = format!("drs/{}", object_id);
    let backend = state.object_storage_backend.clone();
    let req = CreateObjectRequest {
        name: object_name.or_else(|| Some(storage_key.clone())),
        description: None,
        mime_type: parsed.mime_type,
        size,
        checksums: vec![plaintext_sha256(plaintext_sha256_hex.clone())],
        aliases: None,
        storage_backend: backend,
        storage_key: storage_key.clone(),
        is_encrypted: Some(encrypt),
        crypt4gh_key_id,
        workspace_id: parsed.workspace_id,
        ont_metrics: None,
        gisaid_metadata: None,
        metadata_ref: None,
    };
    register_stored_object(
        &storage,
        state.repo.as_ref(),
        &req,
        &object_id,
        StoredSource::Bytes(&data),
    )
    .await?;

    if let Some(ref audit) = state.residency_audit {
        let requester = auth.and_then(|c| c.sub());
        audit
            .append_warn(
                "data_uploaded",
                Some(&object_id),
                requester,
                None,
                false,
                Some(size),
            )
            .await;
    }

    state
        .repo
        .set_checksum_status(&object_id, "pending")
        .await?;

    spawn_checksum_job(
        Arc::clone(&state),
        Arc::clone(&state.repo),
        storage,
        object_id.clone(),
        storage_key,
    );

    let hook_name = req.name.clone();
    let hook_mime = req.mime_type.clone();
    crate::pipeline_hooks::schedule_post_ingest_hooks(
        Arc::clone(&state),
        object_id.clone(),
        hook_name,
        hook_mime,
    );

    Ok(IngestFileResponse {
        id: object_id,
        size,
        checksums: vec![response_sha256(plaintext_sha256_hex)],
    })
}

/// Streamed upload: file already spooled to disk (avoids buffering large multipart bodies in RAM).
pub async fn process_upload_from_spooled(
    state: Arc<AppState>,
    auth: Option<&ferrum_core::AuthClaims>,
    mut parsed: ParsedMultipartUpload,
    spool_path: std::path::PathBuf,
    spool_size: u64,
) -> Result<IngestFileResponse> {
    if auth.is_none() {
        reject_anonymous_ingest(&state)?;
    }
    let storage = state
        .storage
        .clone()
        .ok_or_else(|| DrsError::Validation("ingest not configured: no storage".into()))?;
    if spool_size == 0 {
        return Err(DrsError::Validation("no file in multipart".into()));
    }
    let max_bytes = state.ingest.effective_max_upload_bytes();
    if spool_size > max_bytes {
        return Err(DrsError::Validation(format!(
            "upload exceeds ingest.max_upload_bytes ({max_bytes})"
        )));
    }
    if let (Some(ref tq), Some(ref bw)) = (&state.transfer_queue, &state.bandwidth) {
        if tq.should_queue(spool_size, bw.as_ref()) {
            tq.enqueue(
                parsed
                    .explicit_name
                    .clone()
                    .or(parsed.file_name.clone())
                    .unwrap_or_else(|| "pending-upload".into()),
                spool_size,
                TransferDirection::Upload,
            );
            return Err(DrsError::TransferQueued(format!(
                "large upload deferred on very low bandwidth (size={spool_size} bytes)"
            )));
        }
    }
    let object_name = parsed.explicit_name.or(parsed.file_name);
    let encrypt = parsed
        .encrypt
        .unwrap_or(state.ingest.default_encrypt_upload);

    if let Some(ref ws_id) = parsed.workspace_id {
        let sub = auth
            .and_then(|c| c.sub())
            .ok_or_else(|| DrsError::Forbidden("workspace_id requires authentication".into()))?;
        let ok = ferrum_core::is_workspace_editor_or_owner(state.repo.pool(), ws_id, sub)
            .await
            .map_err(|e| DrsError::Other(e.into()))?;
        if !ok {
            return Err(DrsError::Forbidden(
                "not a workspace editor or owner".into(),
            ));
        }
    }

    let object_id = ulid::Ulid::new().to_string();
    let storage_key = format!("drs/{}", object_id);
    let backend = state.object_storage_backend.clone();
    let already_encrypted = parsed.already_encrypted == Some(true);
    let crypt4gh_key_id = recorded_crypt4gh_key_id(
        &state,
        encrypt || already_encrypted,
        parsed.crypt4gh_key_id.as_deref(),
    )?;

    // Sync from an edge node (ADR-041, decision A): the sender re-wrapped the header
    // for this node's key. Open it here, check every segment and the plaintext
    // checksum, and store the bytes as sent.
    let verified_plaintext_size = if already_encrypted {
        let key_id = crypt4gh_key_id
            .as_deref()
            .expect("already_encrypted records a key id");
        let (size, sha256) = verify_already_encrypted(state.as_ref(), &spool_path, key_id).await?;
        if let Some(ref expected) = parsed.expected_sha256 {
            if !expected.eq_ignore_ascii_case(&sha256) {
                return Err(DrsError::Validation(format!(
                    "checksum mismatch: expected sha-256 {expected} of the plaintext"
                )));
            }
        }
        Some((size, sha256))
    } else {
        None
    };
    // Plaintext SHA-256 before the object exists (G9): from the verified sync blob, or one
    // sequential read of the spooled plaintext.
    let plaintext_sha256_hex = match verified_plaintext_size {
        Some((_, ref sha256)) => sha256.clone(),
        None => streaming_sha256_hex(&spool_path).await?,
    };
    let verified_plaintext_size = verified_plaintext_size.map(|(size, _)| size);

    let encrypted = if already_encrypted {
        None
    } else if encrypt {
        if let Some(ref expected) = parsed.expected_sha256 {
            check_expected_sha256(expected, &plaintext_sha256_hex)?;
        }
        let key_id = crypt4gh_key_id
            .as_deref()
            .expect("encrypt records a key id");
        Some(encrypt_spool_to_temp(state.as_ref(), &spool_path, key_id).await?)
    } else {
        if let Some(ref expected) = parsed.expected_sha256 {
            check_expected_sha256(expected, &plaintext_sha256_hex)?;
        }
        None
    };
    // DRS `size` is the plaintext size: /stream decrypts, and the checksums are
    // of the plaintext. The stored Crypt4GH blob is larger (header + 28 bytes per
    // 64 KiB segment); storage reports that size where it is needed.
    let stored_size: i64 = verified_plaintext_size.unwrap_or(spool_size) as i64;
    let source_path = encrypted
        .as_ref()
        .map(|(file, _)| file.path())
        .unwrap_or(spool_path.as_path());

    parsed.data.clear();
    let req = CreateObjectRequest {
        name: object_name.or_else(|| Some(storage_key.clone())),
        description: None,
        mime_type: parsed.mime_type,
        size: stored_size,
        checksums: vec![plaintext_sha256(plaintext_sha256_hex.clone())],
        aliases: None,
        storage_backend: backend,
        storage_key: storage_key.clone(),
        is_encrypted: Some(encrypt || already_encrypted),
        crypt4gh_key_id,
        workspace_id: parsed.workspace_id,
        ont_metrics: None,
        gisaid_metadata: None,
        metadata_ref: None,
    };
    register_stored_object(
        &storage,
        state.repo.as_ref(),
        &req,
        &object_id,
        StoredSource::File(source_path),
    )
    .await?;

    if let Some(ref audit) = state.residency_audit {
        let requester = auth.and_then(|c| c.sub());
        audit
            .append_warn(
                "data_uploaded",
                Some(&object_id),
                requester,
                None,
                false,
                Some(stored_size),
            )
            .await;
    }

    state
        .repo
        .set_checksum_status(&object_id, "pending")
        .await?;

    spawn_checksum_job(
        Arc::clone(&state),
        Arc::clone(&state.repo),
        storage,
        object_id.clone(),
        storage_key,
    );

    let hook_name = req.name.clone();
    let hook_mime = req.mime_type.clone();
    crate::pipeline_hooks::schedule_post_ingest_hooks(
        Arc::clone(&state),
        object_id.clone(),
        hook_name,
        hook_mime,
    );

    Ok(IngestFileResponse {
        id: object_id,
        size: stored_size,
        checksums: vec![response_sha256(plaintext_sha256_hex)],
    })
}

struct RunningDigests {
    sha256: Sha256,
    sha512: Sha512,
    md5: md5::Context,
}

struct DigestWriter {
    digests: std::sync::Arc<std::sync::Mutex<RunningDigests>>,
}

impl AsyncWrite for DigestWriter {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        let mut guard = match self.digests.lock() {
            Ok(guard) => guard,
            Err(_) => {
                return std::task::Poll::Ready(Err(std::io::Error::other(
                    "checksum digest lock poisoned",
                )));
            }
        };
        guard.sha256.update(buf);
        guard.sha512.update(buf);
        guard.md5.consume(buf);
        std::task::Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
}

fn finish_digests(digests: &mut RunningDigests) -> (String, String, String) {
    let sha256 = hex::encode(std::mem::replace(&mut digests.sha256, Sha256::new()).finalize());
    let sha512 = hex::encode(std::mem::replace(&mut digests.sha512, Sha512::new()).finalize());
    let md5_hex = format!(
        "{:x}",
        std::mem::replace(&mut digests.md5, md5::Context::new()).compute()
    );
    (sha256, sha512, md5_hex)
}

/// SHA-256, SHA-512, and MD5 of the logical file.
/// Encrypted objects are decrypted with the node key first, so the advertised checksum
/// matches the plaintext `/stream` returns. Plain objects are hashed as stored.
async fn digest_stored_or_plaintext<R>(
    mut reader: R,
    decrypt_keys: Option<Vec<C4ghKeys>>,
) -> std::result::Result<(String, String, String), String>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    if let Some(keys) = decrypt_keys {
        let digests = std::sync::Arc::new(std::sync::Mutex::new(RunningDigests {
            sha256: Sha256::new(),
            sha512: Sha512::new(),
            md5: md5::Context::new(),
        }));
        let writer = DigestWriter {
            digests: std::sync::Arc::clone(&digests),
        };
        stream_decrypt(&keys, reader, writer, None)
            .await
            .map_err(|e| e.to_string())?;
        let mut guard = digests.lock().map_err(|e| e.to_string())?;
        return Ok(finish_digests(&mut guard));
    }

    let mut buf = vec![0u8; 64 * 1024];
    let mut running = RunningDigests {
        sha256: Sha256::new(),
        sha512: Sha512::new(),
        md5: md5::Context::new(),
    };
    loop {
        let n = reader.read(&mut buf).await.map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        running.sha256.update(&buf[..n]);
        running.sha512.update(&buf[..n]);
        running.md5.consume(&buf[..n]);
    }
    Ok(finish_digests(&mut running))
}

pub fn spawn_checksum_job(
    state: Arc<AppState>,
    repo: Arc<crate::repo::DrsRepo>,
    storage: Arc<dyn ferrum_storage::ObjectStorage>,
    object_id: String,
    storage_key: String,
) {
    if state
        .background_gate
        .as_ref()
        .is_some_and(|g| !g.allows_background_work())
    {
        tracing::info!(
            object_id = %object_id,
            "deferring checksum computation while Ferrum is in low-power mode"
        );
        let repo_bg = repo.clone();
        let object_id_bg = object_id.clone();
        tokio::spawn(async move {
            let _ = repo_bg
                .set_checksum_status(&object_id_bg, "deferred_low_power")
                .await;
        });
        return;
    }

    let storage_key_bg = storage_key.clone();
    let object_id_bg = object_id.clone();
    let storage_bg = storage;
    let key_dir = state.crypt4gh_key_dir.clone();
    let master_key_id = state.crypt4gh_master_key_id.clone();
    tokio::spawn(async move {
        let encrypted = match repo.get_storage_ref(&object_id_bg).await {
            Ok(Some((_, _, enc))) => enc,
            Ok(None) => false,
            Err(e) => {
                tracing::error!(object_id = %object_id_bg, error = %e, "checksum compute: storage ref lookup failed");
                let _ = repo
                    .set_checksum_status(&object_id_bg, &format!("failed:{e}"))
                    .await;
                return;
            }
        };

        let reader = match storage_bg.get(&storage_key_bg).await {
            Ok(r) => r,
            Err(e) => {
                tracing::error!(object_id = %object_id_bg, error = %e, "checksum compute: failed to open storage object");
                let _ = repo
                    .set_checksum_status(&object_id_bg, &format!("failed:{e}"))
                    .await;
                return;
            }
        };

        let decrypt_keys = if encrypted {
            let Some(dir) = key_dir else {
                tracing::error!(object_id = %object_id_bg, "checksum compute: encrypted object and no Crypt4GH key dir");
                let _ = repo
                    .set_checksum_status(&object_id_bg, "failed:crypt4gh key dir unset")
                    .await;
                return;
            };
            let key_id = match repo
                .crypt4gh_key_id_or_default(&object_id_bg, &master_key_id)
                .await
            {
                Ok(id) => id,
                Err(e) => {
                    tracing::error!(object_id = %object_id_bg, error = %e, "checksum compute: Crypt4GH key id");
                    let _ = repo
                        .set_checksum_status(&object_id_bg, &format!("failed:{e}"))
                        .await;
                    return;
                }
            };
            let ks = LocalKeyStore::new(dir.as_path());
            match ks.get_private_key(&key_id).await {
                Ok(Some(keys)) => Some(keys),
                Ok(None) => {
                    tracing::error!(object_id = %object_id_bg, key_id = %key_id, "checksum compute: Crypt4GH private key missing");
                    let _ = repo
                        .set_checksum_status(&object_id_bg, "failed:crypt4gh private key missing")
                        .await;
                    return;
                }
                Err(e) => {
                    tracing::error!(object_id = %object_id_bg, error = %e, "checksum compute: Crypt4GH key store");
                    let _ = repo
                        .set_checksum_status(&object_id_bg, &format!("failed:{e}"))
                        .await;
                    return;
                }
            }
        } else {
            None
        };

        let (sha256_hex, sha512_hex, md5_hex) = match digest_stored_or_plaintext(
            reader,
            decrypt_keys,
        )
        .await
        {
            Ok(sums) => sums,
            Err(e) => {
                tracing::error!(object_id = %object_id_bg, error = %e, "checksum compute: digest failed");
                let _ = repo
                    .set_checksum_status(&object_id_bg, &format!("failed:{e}"))
                    .await;
                return;
            }
        };

        let checksum_pairs = vec![
            ("sha-256", sha256_hex.as_str()),
            ("sha-512", sha512_hex.as_str()),
            ("md5", md5_hex.as_str()),
        ];

        if let Err(e) = repo.upsert_checksums(&object_id_bg, &checksum_pairs).await {
            tracing::error!(object_id = %object_id_bg, error = %e, "checksum compute: db upsert failed");
            let _ = repo
                .set_checksum_status(&object_id_bg, &format!("failed:{e}"))
                .await;
            return;
        }

        let _ = repo.set_checksum_status(&object_id_bg, "computed").await;
    });
}

/// Multipart file upload; computes checksums, stores file, creates DRS object. Optional encrypt=true.
#[utoipa::path(
    post,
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
        .filter(|f| f.size > 0)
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

#[derive(serde::Serialize, ToSchema)]
pub struct IngestFileResponse {
    pub id: String,
    pub size: i64,
    pub checksums: Vec<ferrum_core::Checksum>,
}

/// Register external URL as DRS object (no local copy).
#[utoipa::path(
    post,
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
    if let Some(ref ws_id) = req.workspace_id {
        let claims =
            auth.ok_or_else(|| DrsError::Forbidden("workspace_id requires authentication".into()))?;
        let sub = claims
            .0
            .sub()
            .ok_or_else(|| DrsError::Forbidden("workspace_id requires authentication".into()))?;
        let ok = ferrum_core::is_workspace_editor_or_owner(state.repo.pool(), ws_id, sub)
            .await
            .map_err(|e| DrsError::Other(e.into()))?;
        if !ok {
            return Err(DrsError::Forbidden(
                "not a workspace editor or owner".into(),
            ));
        }
    }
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
    if let Some(ref store) = state.provenance_store {
        if let Some(ref uris) = req.derived_from {
            for uri in uris {
                if let Some((_host, from_id)) = crate::uri::parse_drs_uri(uri) {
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
    if let Some(ref ws_id) = req.workspace_id {
        let claims =
            auth.ok_or_else(|| DrsError::Forbidden("workspace_id requires authentication".into()))?;
        let sub = claims
            .0
            .sub()
            .ok_or_else(|| DrsError::Forbidden("workspace_id requires authentication".into()))?;
        let ok = ferrum_core::is_workspace_editor_or_owner(state.repo.pool(), ws_id, sub)
            .await
            .map_err(|e| DrsError::Other(e.into()))?;
        if !ok {
            return Err(DrsError::Forbidden(
                "not a workspace editor or owner".into(),
            ));
        }
    }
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
                if let Some(ref store) = state.provenance_store {
                    if let Some(ref uris) = derived_from {
                        for uri in uris {
                            if let Some((_host, from_id)) = crate::uri::parse_drs_uri(uri) {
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
                let object_id = ulid::Ulid::new().to_string();
                let storage_key = format!("drs/{}", object_id);
                let create = CreateObjectRequest {
                    name: name.or(Some(path)),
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
                            if let Some((_host, from_id)) = crate::uri::parse_drs_uri(uri) {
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

#[cfg(test)]
mod checksum_plaintext_tests {
    use super::digest_stored_or_plaintext;
    use ferrum_crypt4gh::{encrypt_bytes_for_pubkey, generate_keypair, KeyStore, LocalKeyStore};
    use sha2::{Digest, Sha256};

    #[tokio::test]
    async fn encrypted_digest_is_plaintext_not_ciphertext() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sec = dir.path().join("node.sec");
        let pub_path = dir.path().join("node.pub");
        generate_keypair(&sec, &pub_path, Some("")).expect("keypair");
        let store = LocalKeyStore::new(dir.path());
        let pubkey = store
            .get_public_key_bytes("node")
            .await
            .expect("public key")
            .expect("public key bytes");
        let plain = b"logical-file-bytes-for-drs-checksum";
        let cipher = encrypt_bytes_for_pubkey(&pubkey, plain).expect("encrypt");
        let keys = store
            .get_private_key("node")
            .await
            .expect("private key")
            .expect("private key bytes");
        let (sha256, _, _) =
            digest_stored_or_plaintext(std::io::Cursor::new(cipher.clone()), Some(keys))
                .await
                .expect("digest");
        assert_eq!(sha256, hex::encode(Sha256::digest(plain)));
        assert_ne!(sha256, hex::encode(Sha256::digest(&cipher)));

        let (stored, _, _) = digest_stored_or_plaintext(std::io::Cursor::new(plain.to_vec()), None)
            .await
            .expect("plain digest");
        assert_eq!(stored, hex::encode(Sha256::digest(plain)));
    }
}
