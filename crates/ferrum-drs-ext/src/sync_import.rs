// SPDX-License-Identifier: Apache-2.0
//! Sneakernet import (A8): the hub reads a bundle that `ferrum sync export` wrote on a
//! field node and carried over on a USB stick.
//!
//! `POST /api/v1/sync/import` (admin), multipart: `bundle` = the `.tar.gz`, optional
//! `origin` = the field node it came from. Each object in the manifest goes through the
//! normal upload path: Crypt4GH objects (re-wrapped for this hub's key on export) are
//! opened and their plaintext SHA-256 checked against the manifest, plain objects are
//! hashed and checked the same way, then stored. Every object gets an ingest node with
//! channel `usb_import` (P2) and a residency entry `sneakernet_imported`. A bundle whose
//! object does not match its checksum imports the others and reports that one as failed.

use crate::api_v1::spool_multipart_field;
use axum::extract::{Multipart, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use ferrum_core::provenance::IngestChannel;
use ferrum_drs::ingest::{process_upload_from_spooled, ParsedMultipartUpload};
use ferrum_drs::state::AppState;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};
use std::sync::Arc;

/// One object of a bundle manifest (`objects[]`, manifest version 2).
#[derive(Debug, Deserialize)]
struct ManifestObject {
    object_id: String,
    path: String,
    #[serde(default)]
    encrypted: bool,
    #[serde(default)]
    crypt4gh_key_id: Option<String>,
    #[serde(default)]
    sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Manifest {
    version: String,
    #[serde(default)]
    exported_at: Option<String>,
    #[serde(default)]
    objects: Vec<ManifestObject>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ImportedObject {
    /// Object id on the field node.
    pub bundle_object_id: String,
    /// Object id here, when imported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_id: Option<String>,
    /// Plaintext SHA-256 from the manifest, checked here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub encrypted: bool,
    pub imported: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ImportResponse {
    pub origin: Option<String>,
    pub exported_at: Option<String>,
    pub objects: Vec<ImportedObject>,
    pub imported: usize,
    pub failed: usize,
}

type ApiErr = (StatusCode, Json<serde_json::Value>);

fn err(status: StatusCode, code: &str, message: impl Into<String>) -> ApiErr {
    (
        status,
        Json(serde_json::json!({ "code": code, "message": message.into() })),
    )
}

/// A manifest path is `objects/<id>/<name>`, relative, without `..`.
fn safe_member(path: &str) -> bool {
    let p = Path::new(path);
    p.starts_with("objects") && p.components().all(|c| matches!(c, Component::Normal(_)))
}

/// Import a sneakernet bundle (A8).
#[utoipa::path(
    post,
    tag = "sync",
    path = "/import",
    responses(
        (status = 200, body = ImportResponse, description = "Per-object result; a failed checksum fails only that object"),
        (status = 400, description = "Not a bundle"),
        (status = 403, description = "Not an admin")
    )
)]
pub async fn post_sync_import(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    mut multipart: Multipart,
) -> Result<Json<ImportResponse>, ApiErr> {
    let claims = auth.as_ref().map(|e| &e.0);
    if !claims.is_some_and(|c| c.is_admin()) {
        return Err(err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "importing a sneakernet bundle requires ferrum:admin",
        ));
    }
    let max_bytes = state.ingest.effective_max_upload_bytes();
    let mut bundle = None;
    let mut origin: Option<String> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, "bad_request", e.to_string()))?
    {
        match field.name().unwrap_or("") {
            "bundle" => {
                let spooled = spool_multipart_field(field, max_bytes, 0)
                    .await
                    .map_err(|e| err(e.status, e.code, e.message))?;
                bundle = Some(spooled);
            }
            "origin" => {
                let v = field
                    .text()
                    .await
                    .map_err(|e| err(StatusCode::BAD_REQUEST, "bad_request", e.to_string()))?;
                let v = v.trim().to_string();
                if !v.is_empty() {
                    origin = Some(v.chars().take(200).collect());
                }
            }
            _ => {}
        }
    }
    let bundle = bundle.ok_or_else(|| {
        err(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "field bundle (the .tar.gz from `ferrum sync export`) is required",
        )
    })?;

    // Unpack into a temp dir. `unpack_in` refuses members that would land outside it.
    let dir = tempfile::tempdir()
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, "internal", e.to_string()))?;
    let (src, dest) = (bundle.path.to_path_buf(), dir.path().to_path_buf());
    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        let file = std::fs::File::open(src)?;
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(file));
        for entry in archive.entries()? {
            let mut entry = entry?;
            entry.unpack_in(&dest)?;
        }
        Ok(())
    })
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, "internal", e.to_string()))?
    .map_err(|e| {
        err(
            StatusCode::BAD_REQUEST,
            "not_a_bundle",
            format!("not a .tar.gz bundle: {e}"),
        )
    })?;

    let raw = std::fs::read(dir.path().join("manifest.json")).map_err(|_| {
        err(
            StatusCode::BAD_REQUEST,
            "not_a_bundle",
            "bundle has no manifest.json",
        )
    })?;
    let manifest: Manifest = serde_json::from_slice(&raw).map_err(|e| {
        err(
            StatusCode::BAD_REQUEST,
            "not_a_bundle",
            format!("manifest.json: {e}"),
        )
    })?;
    if manifest.version != "2" {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "unsupported_bundle",
            format!(
                "manifest version {} (this hub reads version 2)",
                manifest.version
            ),
        ));
    }

    let requester = claims.and_then(|c| c.sub()).map(str::to_string);
    let mut results = Vec::new();
    for obj in &manifest.objects {
        let mut out = ImportedObject {
            bundle_object_id: obj.object_id.clone(),
            object_id: None,
            sha256: obj.sha256.clone(),
            encrypted: obj.encrypted,
            imported: false,
            error: None,
        };
        if !safe_member(&obj.path) {
            out.error = Some(format!("unsafe path in manifest: {}", obj.path));
            results.push(out);
            continue;
        }
        let file = dir.path().join(&obj.path);
        let Ok(meta) = std::fs::metadata(&file) else {
            out.error = Some(format!("{} is missing from the bundle", obj.path));
            results.push(out);
            continue;
        };
        if obj.sha256.is_none() {
            out.error =
                Some("manifest has no sha256 for this object; refusing an unchecked import".into());
            results.push(out);
            continue;
        }
        let name = Path::new(&obj.path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        let parsed = ParsedMultipartUpload {
            file_name: name.clone(),
            explicit_name: name,
            already_encrypted: obj.encrypted.then_some(true),
            crypt4gh_key_id: obj.crypt4gh_key_id.clone(),
            expected_sha256: obj.sha256.clone(),
            client_request_id: Some(format!(
                "usb-import-{}-{}",
                origin.as_deref().unwrap_or("unknown"),
                obj.object_id
            )),
            channel: Some(IngestChannel::UsbImport),
            origin: origin.clone(),
            ..Default::default()
        };
        // The upload path takes ownership of the spool file; give it a copy so the
        // unpacked bundle stays intact if one object fails.
        let spool = match tempfile::NamedTempFile::new()
            .and_then(|t| std::fs::copy(&file, t.path()).map(|_| t.into_temp_path()))
        {
            Ok(p) => p,
            Err(e) => {
                out.error = Some(e.to_string());
                results.push(out);
                continue;
            }
        };
        let path = spool.to_path_buf();
        // Keep the TempPath alive until the upload path has consumed the file.
        let res =
            process_upload_from_spooled(Arc::clone(&state), claims, parsed, path, meta.len()).await;
        drop(spool);
        match res {
            Ok(r) => {
                if let Some(sink) = state.residency_audit.as_ref() {
                    sink.append_warn(
                        "sneakernet_imported",
                        Some(&r.id),
                        requester.as_deref(),
                        Some(&format!(
                            "usb import from {}",
                            origin.as_deref().unwrap_or("an unnamed field node")
                        )),
                        false,
                        Some(r.size),
                    )
                    .await;
                }
                out.object_id = Some(r.id);
                out.imported = true;
            }
            Err(e) => out.error = Some(e.to_string()),
        }
        results.push(out);
    }
    let imported = results.iter().filter(|r| r.imported).count();
    let failed = results.len() - imported;
    Ok(Json(ImportResponse {
        origin,
        exported_at: manifest.exported_at,
        objects: results,
        imported,
        failed,
    }))
}

#[cfg(test)]
mod tests {
    use super::safe_member;

    #[test]
    fn manifest_paths_stay_inside_objects() {
        assert!(safe_member("objects/abc/reads.fastq.gz"));
        assert!(!safe_member("../etc/passwd"));
        assert!(!safe_member("objects/../../x"));
        assert!(!safe_member("/objects/abc/x"));
        assert!(!safe_member("manifest.json"));
    }
}
