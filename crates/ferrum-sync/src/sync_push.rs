// SPDX-License-Identifier: Apache-2.0
//! Hub upload adapter for Edge sync push (multipart + chunked resume).
#![allow(clippy::too_many_arguments)]

use crate::sync_queue::{
    hub_push_error_message, load_metadata_document, load_object_sync_info, mark_completed,
    mark_failed_keep_progress, mark_in_progress, normalize_target_url, record_progress,
    SyncQueueItem,
};
use ferrum_audit::residency::ResidencyAuditLog;
use ferrum_core::error::{FerrumError, Result};
use ferrum_core::pool::FerrumPool;
use ferrum_core::HubRewrap;
use reqwest::multipart::{Form, Part};
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

const CHUNK_SIZE: usize = 256 * 1024;

/// Uploads larger than this go to the hub in chunks, and the queue records every
/// acknowledged chunk, so a push that breaks off continues where it stopped.
pub const DEFAULT_CHUNKED_THRESHOLD: u64 = 8 * 1024 * 1024;

#[derive(Default)]
pub struct PushOptions {
    pub dry_run: bool,
    pub bearer_token: Option<String>,
    pub requester: Option<String>,
    /// Needed to push Crypt4GH objects: without it they fail rather than reach the
    /// hub as bytes only this node can open.
    pub hub_rewrap: Option<std::sync::Arc<dyn HubRewrap>>,
    /// Size above which an item goes in chunks (default [`DEFAULT_CHUNKED_THRESHOLD`]).
    pub chunked_threshold: Option<u64>,
}

pub struct PushItemResult {
    pub item_id: String,
    pub object_id: String,
    pub success: bool,
    pub message: String,
}

/// Push all pending/failed items for `target_url` to the hub ingest API.
pub async fn push_pending_items(
    pool: &FerrumPool,
    objects_root: &Path,
    target_url: &str,
    opts: &PushOptions,
) -> Result<Vec<PushItemResult>> {
    let target = normalize_target_url(target_url);
    let items = crate::sync_queue::list_pending_for_target(pool, &target).await?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| FerrumError::Internal(e.into()))?;
    let audit = ResidencyAuditLog::new(pool.clone());

    let mut results = Vec::new();
    for item in items {
        match push_one_item(pool, &client, &audit, objects_root, &target, &item, opts).await {
            Ok(r) => results.push(r),
            Err(e) => {
                let msg = e.to_string();
                // Progress of a chunked push is already in the queue (record_progress);
                // keep it, so the next push resumes.
                let _ = mark_failed_keep_progress(pool, &item.id, &msg).await;
                results.push(PushItemResult {
                    item_id: item.id.clone(),
                    object_id: item.object_id.clone(),
                    success: false,
                    message: msg,
                });
            }
        }
    }
    Ok(results)
}

/// Where a re-wrapped (hub-key) copy of an encrypted object waits until its push
/// completes. Re-wrapping makes a new header each time, so a resumed upload must send
/// the remaining bytes of the same file.
fn staging_path(objects_root: &Path, item_id: &str) -> PathBuf {
    objects_root
        .join(".sync-staging")
        .join(format!("{item_id}.c4gh"))
}

async fn push_one_item(
    pool: &FerrumPool,
    client: &reqwest::Client,
    audit: &ResidencyAuditLog,
    objects_root: &Path,
    target: &str,
    item: &SyncQueueItem,
    opts: &PushOptions,
) -> Result<PushItemResult> {
    if opts.dry_run {
        return Ok(PushItemResult {
            item_id: item.id.clone(),
            object_id: item.object_id.clone(),
            success: true,
            message: format!("dry-run: would push {} bytes to {target}", item.bytes_total),
        });
    }

    mark_in_progress(pool, &item.id).await?;
    let info = load_object_sync_info(pool, &item.object_id)
        .await?
        .ok_or_else(|| FerrumError::NotFound(item.object_id.clone()))?;
    let file_path = objects_root.join(&info.storage_key);
    if !file_path.is_file() {
        return Err(FerrumError::NotFound(format!(
            "object file missing: {}",
            file_path.display()
        )));
    }

    let client_request_id = format!("ferrum-sync-{}", item.id);
    let resuming = item.bytes_sent > 0 && item.resume_token.is_some();

    // ADR-041, decision A: an encrypted object travels as Crypt4GH for the hub's key.
    // Only the header changes; the hub opens it, checks the plaintext checksum and
    // stores it as sent. A plaintext object is sent as before (the hub encrypts it).
    let mut extra: Vec<(&'static str, String)> = Vec::new();
    if let Some(ref sha) = info.sha256 {
        extra.push(("expected_sha256", sha.clone()));
    }
    let staged = if info.is_encrypted {
        let rewrap = opts.hub_rewrap.clone().ok_or_else(|| {
            FerrumError::ValidationError(
                "object is Crypt4GH-encrypted: the hub's public key is needed to re-wrap it (set [sync] hub_public_key or let `ferrum sync push` fetch it from the hub)".into(),
            )
        })?;
        let dest = staging_path(objects_root, &item.id);
        if !(resuming && dest.is_file()) {
            if resuming {
                // The staged copy is gone: the hub's partial upload cannot be continued.
                record_progress(pool, &item.id, 0, None).await?;
            }
            if let Some(parent) = dest.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| FerrumError::StorageError(e.into()))?;
            }
            let partial = dest.with_extension("c4gh.part");
            let src = file_path.clone();
            let key_id = info
                .crypt4gh_key_id
                .clone()
                .filter(|k| !k.trim().is_empty());
            let rw = std::sync::Arc::clone(&rewrap);
            let out = partial.clone();
            tokio::task::spawn_blocking(move || rw.rewrap(&src, key_id.as_deref(), &out))
                .await
                .map_err(|e| FerrumError::Internal(e.into()))?
                .map_err(|e| FerrumError::EncryptionError(e.into()))?;
            tokio::fs::rename(&partial, &dest)
                .await
                .map_err(|e| FerrumError::StorageError(e.into()))?;
        }
        extra.push(("already_encrypted", "true".into()));
        extra.push(("crypt4gh_key_id", rewrap.hub_key_id().to_string()));
        Some(dest)
    } else {
        None
    };
    let upload_path = staged.clone().unwrap_or_else(|| file_path.clone());
    let upload_len = tokio::fs::metadata(&upload_path)
        .await
        .map_err(|e| FerrumError::StorageError(e.into()))?
        .len();

    // The hub stores and links the sample's metadata, and refuses (409) a sample it
    // already holds with other metadata instead of merging.
    let meta = match item.metadata_ref.as_deref() {
        Some(mref) => match load_metadata_document(pool, mref).await? {
            Some(doc) => Some(UploadMeta::Bundle(
                serde_json::to_string(&doc)
                    .map_err(|e| FerrumError::ValidationError(e.to_string()))?,
            )),
            None => Some(UploadMeta::Ref(mref.to_string())),
        },
        None => None,
    };

    let threshold = opts.chunked_threshold.unwrap_or(DEFAULT_CHUNKED_THRESHOLD);
    let chunked = resuming || upload_len > threshold;
    let sent = if chunked {
        push_chunked(
            client,
            pool,
            target,
            &upload_path,
            &info.name,
            item,
            &client_request_id,
            meta.as_ref(),
            &extra,
            opts,
        )
        .await
    } else {
        push_full_multipart(
            client,
            &format!("{target}/api/v1/ingest/upload"),
            &upload_path,
            &info.name,
            &client_request_id,
            meta.as_ref(),
            &extra,
            opts,
        )
        .await
    };
    // The staged copy stays only while a chunked upload can continue from it.
    let keep_staged = chunked && matches!(&sent, Err(e) if !matches!(e, FerrumError::Conflict(_)));
    if let (Some(ref dest), false) = (&staged, keep_staged) {
        let _ = tokio::fs::remove_file(dest).await;
    }
    let response = sent?;

    mark_completed(pool, &item.id, info.size).await?;
    audit
        .append_warn(
            "sync_push_completed",
            Some(&item.object_id),
            opts.requester.as_deref(),
            Some(target),
            true,
            Some(info.size),
        )
        .await;

    let hub_object = hub_object_id(&response)
        .map(|id| format!(" as {id}"))
        .unwrap_or_default();
    let how = if resuming {
        format!(", resumed at byte {}", item.bytes_sent)
    } else if chunked {
        ", in chunks".to_string()
    } else {
        String::new()
    };
    Ok(PushItemResult {
        item_id: item.id.clone(),
        object_id: item.object_id.clone(),
        success: true,
        message: format!("pushed {} bytes to {target}{hub_object}{how}", info.size),
    })
}

/// Metadata sent with an upload: the submission itself, or the alias of one the hub has.
enum UploadMeta {
    Bundle(String),
    Ref(String),
}

fn add_meta(form: Form, meta: Option<&UploadMeta>) -> Form {
    match meta {
        Some(UploadMeta::Bundle(raw)) => form
            .text("ferrum_meta", raw.clone())
            .text("metadata_conflict", "reject"),
        Some(UploadMeta::Ref(alias)) => form.text("metadata_ref", alias.clone()),
        None => form,
    }
}

/// The hub's object id from an upload or final-chunk response.
fn hub_object_id(body: &serde_json::Value) -> Option<String> {
    body.get("object_id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| {
            body.pointer("/result/object_ids/0")
                .and_then(|v| v.as_str())
                .map(str::to_string)
        })
}

async fn push_full_multipart(
    client: &reqwest::Client,
    url: &str,
    file_path: &Path,
    file_name: &str,
    client_request_id: &str,
    meta: Option<&UploadMeta>,
    extra: &[(&'static str, String)],
    opts: &PushOptions,
) -> Result<serde_json::Value> {
    let part = Part::file(file_path)
        .await
        .map_err(|e| FerrumError::StorageError(e.into()))?
        .file_name(file_name.to_string());

    let mut form = Form::new()
        .part("file", part)
        .text("client_request_id", client_request_id.to_string())
        .text("name", file_name.to_string());
    for (k, v) in extra {
        form = form.text(*k, v.clone());
    }
    form = add_meta(form, meta);
    let body = send_multipart_raw(client, url, form, opts).await?;
    Ok(serde_json::from_str(&body).unwrap_or(serde_json::json!({})))
}

/// The hub's `completed_bytes` when it refused a chunk for a wrong offset (it took the
/// previous chunk, but this node did not record it before the link broke).
fn hub_completed_bytes(message: &str) -> Option<u64> {
    let tail = message.split("checkpoint completed_bytes ").nth(1)?;
    tail.chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .ok()
}

async fn push_chunked(
    client: &reqwest::Client,
    pool: &FerrumPool,
    target: &str,
    file_path: &Path,
    file_name: &str,
    item: &SyncQueueItem,
    client_request_id: &str,
    meta: Option<&UploadMeta>,
    extra: &[(&'static str, String)],
    opts: &PushOptions,
) -> Result<serde_json::Value> {
    let url = format!("{target}/api/v1/ingest/upload/chunk");
    let mut file = tokio::fs::File::open(file_path)
        .await
        .map_err(|e| FerrumError::StorageError(e.into()))?;
    let total = file
        .metadata()
        .await
        .map_err(|e| FerrumError::StorageError(e.into()))?
        .len();
    let (mut offset, mut upload_token) = match item.resume_token.clone() {
        Some(t) if item.bytes_sent > 0 && (item.bytes_sent as u64) < total => {
            (item.bytes_sent as u64, Some(t))
        }
        _ => (0, None),
    };
    let mut buf = vec![0u8; CHUNK_SIZE];
    let mut realigned = false;
    let mut restarted = false;

    loop {
        file.seek(SeekFrom::Start(offset))
            .await
            .map_err(|e| FerrumError::StorageError(e.into()))?;
        let mut n = 0;
        while n < buf.len() {
            let r = file
                .read(&mut buf[n..])
                .await
                .map_err(|e| FerrumError::StorageError(e.into()))?;
            if r == 0 {
                break;
            }
            n += r;
        }
        if n == 0 {
            return Err(FerrumError::Internal(anyhow::anyhow!(
                "upload ended at byte {offset} of {total} without the hub completing it"
            )));
        }
        let last = offset + n as u64 >= total;
        let mut form = Form::new()
            .part(
                "file",
                Part::bytes(buf[..n].to_vec()).file_name(file_name.to_string()),
            )
            .text("total_bytes", total.to_string())
            .text("chunk_offset", offset.to_string())
            .text("name", file_name.to_string())
            .text("client_request_id", client_request_id.to_string());
        for (k, v) in extra {
            form = form.text(*k, v.clone());
        }
        if let Some(ref token) = upload_token {
            form = form.text("upload_token", token.clone());
        }
        // Metadata on the first chunk (the hub refuses a conflicting sample before the
        // bytes travel) and on the last (the hub stores and links it).
        if offset == 0 || last {
            form = add_meta(form, meta);
        }
        let (status, body) = send_multipart_status(client, &url, form, opts).await?;
        if !(200..300).contains(&status) {
            let message = hub_push_error_message(status, &body);
            if status == 409 {
                return Err(FerrumError::Conflict(message));
            }
            // The hub took a chunk this node did not record: continue from the hub's count.
            if let (false, Some(at)) = (realigned, hub_completed_bytes(&body)) {
                realigned = true;
                offset = at;
                record_progress(pool, &item.id, offset as i64, upload_token.as_deref()).await?;
                continue;
            }
            // The hub no longer knows the session (expired or purged): start over once.
            if status == 404 && upload_token.is_some() && !restarted {
                restarted = true;
                offset = 0;
                upload_token = None;
                record_progress(pool, &item.id, 0, None).await?;
                continue;
            }
            return Err(FerrumError::ValidationError(message));
        }
        let json: serde_json::Value =
            serde_json::from_str(&body).map_err(|e| FerrumError::Internal(e.into()))?;
        if upload_token.is_none() {
            upload_token = json
                .get("upload_token")
                .and_then(|v| v.as_str())
                .map(str::to_string);
        }
        if json.get("complete").and_then(|v| v.as_bool()) == Some(true) {
            return Ok(json);
        }
        offset = json
            .get("completed_bytes")
            .and_then(|v| v.as_u64())
            .unwrap_or(offset + n as u64);
        record_progress(pool, &item.id, offset as i64, upload_token.as_deref()).await?;
    }
}

/// Send a form; a network failure is an error, any HTTP answer is returned as is.
async fn send_multipart_status(
    client: &reqwest::Client,
    url: &str,
    form: Form,
    opts: &PushOptions,
) -> Result<(u16, String)> {
    let mut req = client.post(url).multipart(form);
    if let Some(ref token) = opts.bearer_token {
        req = req.bearer_auth(token);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| FerrumError::Internal(e.into()))?;
    let status = resp.status().as_u16();
    Ok((status, resp.text().await.unwrap_or_default()))
}

async fn send_multipart_raw(
    client: &reqwest::Client,
    url: &str,
    form: Form,
    opts: &PushOptions,
) -> Result<String> {
    let mut req = client.post(url).multipart(form);
    if let Some(ref token) = opts.bearer_token {
        req = req.bearer_auth(token);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| FerrumError::Internal(e.into()))?;
    let status = resp.status().as_u16();
    let body = resp.text().await.unwrap_or_default();
    if (200..300).contains(&status) {
        return Ok(body);
    }
    if status == 409 {
        return Err(FerrumError::Conflict(hub_push_error_message(status, &body)));
    }
    Err(FerrumError::ValidationError(hub_push_error_message(
        status, &body,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_hubs_completed_bytes() {
        let body = r#"{"code":"validation","message":"chunk_offset 262144 does not match checkpoint completed_bytes 524288"}"#;
        assert_eq!(hub_completed_bytes(body), Some(524288));
        assert_eq!(hub_completed_bytes("hub returned HTTP 400: other"), None);
    }

    #[test]
    fn hub_object_id_from_both_responses() {
        let chunk = serde_json::json!({"complete": true, "object_id": "abc"});
        let job = serde_json::json!({"status": "succeeded", "result": {"object_ids": ["def"]}});
        assert_eq!(hub_object_id(&chunk).as_deref(), Some("abc"));
        assert_eq!(hub_object_id(&job).as_deref(), Some("def"));
    }

    #[test]
    fn staging_is_per_item_under_the_object_root() {
        let p = staging_path(Path::new("/data/objects"), "01J");
        assert_eq!(p, Path::new("/data/objects/.sync-staging/01J.c4gh"));
    }

    const _: () = {
        assert!(CHUNK_SIZE >= 64 * 1024);
        assert!(CHUNK_SIZE <= 1024 * 1024);
    };
}
