// SPDX-License-Identifier: Apache-2.0
//! Sneakernet export bundle: objects + ferrum-meta + audit slice for physical transfer.

use crate::error::{FerrumError, Result};
use crate::pool::FerrumPool;
use crate::residency::ResidencyAuditLog;
use crate::sync_queue::{list_queue_items, SyncQueueItem};
use crate::timefmt::WireTime;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};
use tar::Builder;

#[derive(Debug, serde::Serialize)]
pub struct SneakernetManifest {
    pub version: String,
    pub exported_at: String,
    pub queue_items: Vec<SyncQueueItem>,
    pub object_ids: Vec<String>,
    pub metadata_refs: Vec<String>,
    /// One entry per object file in `objects/` (since version 2).
    pub objects: Vec<BundleObject>,
}

/// How an object file in the bundle is stored (ADR-041, sync decision A).
#[derive(Debug, Clone, serde::Serialize)]
pub struct BundleObject {
    pub object_id: String,
    /// Path inside the bundle.
    pub path: String,
    /// Crypt4GH, encrypted for the hub's key `crypt4gh_key_id` (re-wrapped on export).
    pub encrypted: bool,
    pub crypt4gh_key_id: Option<String>,
    /// Plaintext size and SHA-256, for checking after decryption on the hub.
    pub size: i64,
    pub sha256: Option<String>,
}

/// Build a gzip-compressed tar export for sneakernet / USB transfer.
///
/// Crypt4GH objects are re-wrapped for the hub's key with `rewrap` (header only), so
/// the stick holds nothing in plaintext and nothing only this node can open. Without
/// `rewrap` an export that contains encrypted objects fails.
pub async fn build_sneakernet_bundle(
    pool: &FerrumPool,
    objects_root: &Path,
    output: &Path,
    gisaid_archive: Option<Vec<u8>>,
    rewrap: Option<std::sync::Arc<dyn crate::sync_push::HubRewrap>>,
) -> Result<SneakernetManifest> {
    let queue_items = list_queue_items(pool, None).await?;
    let object_ids: Vec<String> = if queue_items.is_empty() {
        crate::sync_queue::list_local_object_ids(pool).await?
    } else {
        queue_items.iter().map(|i| i.object_id.clone()).collect()
    };

    let mut metadata_refs = Vec::new();
    let mut objects = Vec::new();
    // (path in bundle, file to copy, temp file kept alive until the tar is written)
    let mut files: Vec<(String, PathBuf, Option<tempfile::NamedTempFile>)> = Vec::new();
    for oid in &object_ids {
        let Some(info) = crate::sync_queue::load_object_sync_info(pool, oid).await? else {
            continue;
        };
        if let Some(ref m) = info.metadata_ref {
            if !metadata_refs.contains(m) {
                metadata_refs.push(m.clone());
            }
        }
        let src = objects_root.join(&info.storage_key);
        if !src.is_file() {
            continue;
        }
        let dest = format!("objects/{}/{}", oid, info.name);
        let (path, tmp, key_id) = if info.is_encrypted {
            let rw = rewrap.clone().ok_or_else(|| {
                FerrumError::ValidationError(format!(
                    "object {oid} is Crypt4GH-encrypted: the hub's public key is needed to export it ([sync] hub_public_key)"
                ))
            })?;
            let tmp =
                tempfile::NamedTempFile::new().map_err(|e| FerrumError::StorageError(e.into()))?;
            let (src2, dest2) = (src.clone(), tmp.path().to_path_buf());
            let key = info
                .crypt4gh_key_id
                .clone()
                .filter(|k| !k.trim().is_empty());
            let rw2 = std::sync::Arc::clone(&rw);
            tokio::task::spawn_blocking(move || rw2.rewrap(&src2, key.as_deref(), &dest2))
                .await
                .map_err(|e| FerrumError::Internal(e.into()))?
                .map_err(|e| FerrumError::EncryptionError(e.into()))?;
            (
                tmp.path().to_path_buf(),
                Some(tmp),
                Some(rw.hub_key_id().to_string()),
            )
        } else {
            (src, None, None)
        };
        objects.push(BundleObject {
            object_id: oid.clone(),
            path: dest.clone(),
            encrypted: info.is_encrypted,
            crypt4gh_key_id: key_id,
            size: info.size,
            sha256: info.sha256.clone(),
        });
        files.push((dest, path, tmp));
    }

    let manifest = SneakernetManifest {
        version: "2".into(),
        exported_at: time::OffsetDateTime::now_utc().wire_rfc3339(),
        queue_items: queue_items.clone(),
        object_ids: object_ids.clone(),
        metadata_refs: metadata_refs.clone(),
        objects,
    };

    let audit = ResidencyAuditLog::new(pool.clone());
    let audit_entries = audit
        .query_range(None, None)
        .await
        .map(|r| r.entries)
        .unwrap_or_default();

    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent).map_err(|e| FerrumError::StorageError(e.into()))?;
    }
    let file = std::fs::File::create(output).map_err(|e| FerrumError::StorageError(e.into()))?;
    let enc = GzEncoder::new(file, Compression::default());
    let mut tar = Builder::new(enc);

    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| FerrumError::ValidationError(e.to_string()))?;
    append_tar_bytes(&mut tar, "manifest.json", &manifest_bytes)?;

    for (dest, path, _tmp) in &files {
        append_tar_file(&mut tar, dest, path)?;
    }

    for alias in &metadata_refs {
        if let Some(doc) = crate::sync_queue::load_metadata_document(pool, alias).await? {
            let bytes = serde_json::to_vec_pretty(&doc)
                .map_err(|e| FerrumError::ValidationError(e.to_string()))?;
            append_tar_bytes(&mut tar, &format!("meta/{alias}.json"), &bytes)?;
        }
    }

    let audit_json = serde_json::to_vec_pretty(&json!({ "entries": audit_entries }))
        .map_err(|e| FerrumError::ValidationError(e.to_string()))?;
    append_tar_bytes(&mut tar, "audit/residency_slice.json", &audit_json)?;

    if let Some(gisaid) = gisaid_archive {
        append_tar_bytes(&mut tar, "gisaid/package.tar", &gisaid)?;
    }

    tar.finish()
        .map_err(|e| FerrumError::StorageError(e.into()))?;
    Ok(manifest)
}

fn append_tar_bytes<W: Write>(tar: &mut Builder<W>, path: &str, data: &[u8]) -> Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    tar.append_data(&mut header, path, data)
        .map_err(|e| FerrumError::StorageError(e.into()))
}

fn append_tar_file<W: Write>(tar: &mut Builder<W>, dest: &str, src: &Path) -> Result<()> {
    let mut file = std::fs::File::open(src).map_err(|e| FerrumError::StorageError(e.into()))?;
    tar.append_file(dest, &mut file)
        .map_err(|e| FerrumError::StorageError(e.into()))
}

/// Resolve local object storage root from config paths.
pub fn resolve_objects_root(cfg: &crate::config::FerrumConfig) -> PathBuf {
    if let Some(ref africa) = cfg.africa {
        if let Some(ref p) = africa.objects_path {
            return p.clone();
        }
    }
    if let Some(ref p) = cfg.storage.base_path {
        return PathBuf::from(p);
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".ferrum/objects");
    }
    PathBuf::from("objects")
}
