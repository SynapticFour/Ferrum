// SPDX-License-Identifier: Apache-2.0
//! ferrum-meta bundle validation and persistence at ingest.

use ferrum_drs::error::DrsError;
use ferrum_drs::repo::DrsRepo;
use ferrum_meta_connect::{
    detect_profile, parse_submission_document, submission_alias, validate_submission, MetaProfile,
};
use serde_json::Value;

pub struct StoredMetadata {
    pub metadata_ref: String,
    pub profile: MetaProfile,
    pub version: i64,
    pub content_sha256: String,
    pub unchanged: bool,
}

pub fn validate_ferrum_meta_bundle(
    bundle: &Value,
    profile: Option<MetaProfile>,
) -> Result<(MetaProfile, ferrum_meta_connect::MetaValidationReport), String> {
    let profile = profile.unwrap_or_else(|| detect_profile(bundle));
    let report = validate_submission(bundle, Some(profile));
    if !report.valid {
        return Err(format!(
            "ferrum-meta validation failed with {} error(s)",
            report.error_count()
        ));
    }
    Ok((profile, report))
}

pub async fn store_ferrum_meta_bundle(
    repo: &DrsRepo,
    bundle: &Value,
    profile: Option<MetaProfile>,
) -> Result<StoredMetadata, DrsError> {
    store_ferrum_meta_bundle_versioned(repo, bundle, profile, None).await
}

pub async fn store_ferrum_meta_bundle_versioned(
    repo: &DrsRepo,
    bundle: &Value,
    profile: Option<MetaProfile>,
    expected_version: Option<i64>,
) -> Result<StoredMetadata, DrsError> {
    let (profile, _report) =
        validate_ferrum_meta_bundle(bundle, profile).map_err(DrsError::Validation)?;
    let alias = submission_alias(bundle)
        .ok_or_else(|| DrsError::Validation("ferrum-meta submission has no alias".into()))?;
    let document = serde_json::to_string(bundle)
        .map_err(|e| DrsError::Validation(format!("serialize ferrum-meta: {e}")))?;
    let result = repo
        .upsert_metadata_submission(&alias, profile.as_str(), &document, expected_version)
        .await?;
    Ok(StoredMetadata {
        metadata_ref: result.alias,
        profile,
        version: result.version,
        content_sha256: result.content_sha256,
        unchanged: result.unchanged,
    })
}

pub async fn link_object_metadata_ref(
    repo: &DrsRepo,
    object_id: &str,
    metadata_ref: &str,
) -> Result<(), DrsError> {
    repo.set_object_metadata_ref(object_id, metadata_ref).await
}

pub async fn unlink_object_metadata_ref(repo: &DrsRepo, object_id: &str) -> Result<(), DrsError> {
    repo.clear_object_metadata_ref(object_id).await
}

pub fn provenance_destination(
    metadata_ref: Option<&str>,
    collector: Option<&str>,
    collected_at: Option<&str>,
    location_label: Option<&str>,
    latitude: Option<f64>,
    longitude: Option<f64>,
) -> String {
    serde_json::json!({
        "metadata_ref": metadata_ref,
        "collector": collector,
        "collected_at": collected_at,
        "location_label": location_label,
        "latitude": latitude,
        "longitude": longitude,
    })
    .to_string()
}

/// Metadata sent with an upload (`/api/v1/ingest/upload` and `/upload/chunk`).
#[derive(Debug, Default)]
pub struct UploadMetadata {
    pub bundle: Option<Value>,
    pub metadata_ref: Option<String>,
    pub reject_conflict: bool,
}

impl UploadMetadata {
    pub fn is_empty(&self) -> bool {
        self.bundle.is_none() && self.metadata_ref.is_none()
    }
}

/// Parse the upload form's `ferrum_meta` (JSON or YAML), `metadata_ref` and
/// `metadata_conflict` (`reject` or absent).
pub fn parse_upload_metadata(
    ferrum_meta: Option<&str>,
    metadata_ref: Option<&str>,
    metadata_conflict: Option<&str>,
) -> Result<UploadMetadata, DrsError> {
    let bundle = match ferrum_meta.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let is_yaml = raw.starts_with("ferrum_meta_version:")
                || raw.starts_with("studies:")
                || raw.starts_with("---");
            Some(
                parse_submission_document(raw, is_yaml)
                    .map_err(|e| DrsError::Validation(format!("invalid ferrum_meta: {e}")))?,
            )
        }
        None => None,
    };
    let metadata_ref = metadata_ref
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if bundle.is_some() && metadata_ref.is_some() {
        return Err(DrsError::Validation(
            "send ferrum_meta or metadata_ref, not both".into(),
        ));
    }
    let reject_conflict = match metadata_conflict.map(str::trim).filter(|s| !s.is_empty()) {
        None => false,
        Some(v) if v.eq_ignore_ascii_case("reject") => true,
        Some(other) => {
            return Err(DrsError::Validation(format!(
                "metadata_conflict must be 'reject', got {other:?}"
            )))
        }
    };
    Ok(UploadMetadata {
        bundle,
        metadata_ref,
        reject_conflict,
    })
}

/// Checks before any byte is stored: the bundle validates; under `reject`, an alias
/// that exists with other content is a conflict (409); a `metadata_ref` must exist.
pub async fn precheck_upload_metadata(
    repo: &DrsRepo,
    meta: &UploadMetadata,
) -> Result<(), DrsError> {
    if let Some(ref bundle) = meta.bundle {
        validate_ferrum_meta_bundle(bundle, None).map_err(DrsError::Validation)?;
        if meta.reject_conflict {
            let alias = submission_alias(bundle).ok_or_else(|| {
                DrsError::Validation("ferrum-meta submission has no alias".into())
            })?;
            if let Some(existing) = repo.get_metadata_submission(&alias).await? {
                let document = serde_json::to_string(bundle)
                    .map_err(|e| DrsError::Validation(format!("serialize ferrum-meta: {e}")))?;
                use sha2::{Digest, Sha256};
                let sha = hex::encode(Sha256::digest(document.as_bytes()));
                if existing.content_sha256 != sha {
                    return Err(DrsError::Conflict(format!(
                        "sample '{alias}' already exists on this node with other metadata (version {}); \
                         Ferrum does not merge: rename the sample at the source or ask this node's \
                         operator (docs/FIELD-SYNC-HUB.md)",
                        existing.version
                    )));
                }
            }
        }
    }
    if let Some(ref alias) = meta.metadata_ref {
        if repo.get_metadata_submission(alias).await?.is_none() {
            return Err(DrsError::Validation(format!(
                "metadata_ref '{alias}' is not a submission on this node"
            )));
        }
    }
    Ok(())
}

/// After the object exists: store the bundle (an identical one is a no-op) and link it.
/// Returns the linked alias.
pub async fn apply_upload_metadata(
    repo: &DrsRepo,
    object_id: &str,
    meta: &UploadMetadata,
) -> Result<Option<String>, DrsError> {
    let alias = if let Some(ref bundle) = meta.bundle {
        Some(
            store_ferrum_meta_bundle(repo, bundle, None)
                .await?
                .metadata_ref,
        )
    } else {
        meta.metadata_ref.clone()
    };
    if let Some(ref a) = alias {
        link_object_metadata_ref(repo, object_id, a).await?;
    }
    Ok(alias)
}

#[cfg(test)]
mod upload_metadata_tests {
    use super::*;

    #[test]
    fn parses_bundle_ref_and_conflict_mode() {
        let m = parse_upload_metadata(
            Some(r#"{"ferrum_meta_version":"0.1.0","studies":[{"alias":"s1"}]}"#),
            None,
            Some("reject"),
        )
        .unwrap();
        assert!(m.bundle.is_some() && m.reject_conflict && !m.is_empty());

        let m = parse_upload_metadata(None, Some(" alias-1 "), None).unwrap();
        assert_eq!(m.metadata_ref.as_deref(), Some("alias-1"));
        assert!(!m.reject_conflict);

        assert!(parse_upload_metadata(None, None, None).unwrap().is_empty());
        assert!(parse_upload_metadata(Some("{}"), Some("a"), None).is_err());
        assert!(parse_upload_metadata(None, None, Some("merge")).is_err());
        assert!(parse_upload_metadata(Some("{not json"), None, None).is_err());
    }
}
