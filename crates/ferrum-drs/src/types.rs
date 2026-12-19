// SPDX-License-Identifier: Apache-2.0
//! DRS 1.4 API types (GA4GH schema).

use ferrum_core::{AccessMethod, Checksum};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// DRS Object (GA4GH DRS 1.4). Required: id, self_uri, size, created_time, checksums.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DrsObject {
    pub id: String,
    pub self_uri: String,
    pub size: i64,
    pub created_time: String,
    pub checksums: Vec<Checksum>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_methods: Option<Vec<AccessMethod>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contents: Option<Vec<ContentsObject>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<String>>,
    /// ONT QC metrics (Ferrum extension; stored on `drs_objects.ont_metrics`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ont_metrics: Option<serde_json::Value>,
    /// GISAID submission metadata (Ferrum extension; stored on `drs_objects.gisaid_metadata`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gisaid_metadata: Option<serde_json::Value>,
    /// ferrum-meta submission alias (stored on `drs_objects.metadata_ref`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata_ref: Option<String>,
    /// Ferrum extension: `storage_references.storage_backend` (`s3`, `local`, `url`, …).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage_backend: Option<String>,
    /// Ferrum extension: Crypt4GH at-rest encryption (`storage_references.is_encrypted`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_encrypted: Option<bool>,
    /// Ferrum extension: workspace scope when object is linked to a study workspace.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// Ferrum extension: async checksum job status (`pending`, `computed`, `failed:…`, `deferred_low_power`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checksum_status: Option<String>,
}

impl DrsObject {
    /// Returns `self_uri` in canonical `drs://` form.
    ///
    /// Learned from Broad Terra / DRS production behavior: some implementations
    /// accidentally emit `http(s)://...` URLs. Ferrum canonicalizes by rebuilding
    /// from the object id and the local DRS hostname.
    pub fn canonical_self_uri(&self, host: &str) -> String {
        format!("drs://{}/{}", host, self.id)
    }
}

/// Contents of a bundle (nested or top-level).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ContentsObject {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drs_uri: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contents: Option<Vec<ContentsObject>>,
}

/// Access URL response (GET /objects/{id}/access/{access_id}).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AccessUrl {
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<Vec<String>>,
    /// Optional expiry timestamp (ISO 8601) for signed URLs.
    /// Not part of the base GA4GH schema, but useful for clients.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// Resume token for chunked / bandwidth-adaptive transfers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume_token: Option<String>,
    /// Bytes already transferred when resuming.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_completed: Option<i64>,
}

/// List objects query (admin).
#[derive(Debug, Clone, Default, Deserialize, ToSchema, utoipa::IntoParams)]
pub struct ListObjectsQuery {
    pub limit: Option<u32>,
    pub offset: Option<u32>,
    pub mime_type: Option<String>,
    pub min_size: Option<i64>,
    pub max_size: Option<i64>,
    pub workspace_id: Option<String>,
}

/// Create object request (admin POST /objects).
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateObjectRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub mime_type: Option<String>,
    pub size: i64,
    pub checksums: Vec<ChecksumInput>,
    pub aliases: Option<Vec<String>>,
    pub storage_backend: String,
    pub storage_key: String,
    pub is_encrypted: Option<bool>,
    /// Server key basename for this file (`{id}.sec` / `{id}.pub`). One file, one header key.
    /// Empty means the configured master key when the file is encrypted.
    #[serde(default)]
    pub crypt4gh_key_id: Option<String>,
    /// Optional workspace ID (caller must be workspace editor/owner).
    pub workspace_id: Option<String>,
    /// ONT quality metrics (JSON) for Nanopore ingest.
    #[serde(default)]
    pub ont_metrics: Option<serde_json::Value>,
    /// GISAID submission metadata (JSON) captured at ingest.
    #[serde(default)]
    pub gisaid_metadata: Option<serde_json::Value>,
    /// ferrum-meta submission alias bound at ingest.
    #[serde(default)]
    pub metadata_ref: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub struct ChecksumInput {
    pub r#type: String,
    pub checksum: String,
}

/// Update object request (admin PUT /objects/{id}).
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct UpdateObjectRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub mime_type: Option<String>,
    pub size: Option<i64>,
    pub checksums: Option<Vec<ChecksumInput>>,
    pub aliases: Option<Vec<String>>,
}

/// Ingest URL request (POST /ingest/url).
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct IngestUrlRequest {
    pub url: String,
    pub name: Option<String>,
    pub mime_type: Option<String>,
    pub aliases: Option<Vec<String>>,
    /// Optional workspace ID (caller must be workspace editor/owner).
    pub workspace_id: Option<String>,
    /// Optional DRS URIs (drs://host/id) this object was derived from; records provenance edges.
    pub derived_from: Option<Vec<String>>,
}

/// Ingest batch request (POST /ingest/batch).
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct IngestBatchRequest {
    pub items: Vec<IngestBatchItem>,
    /// Optional workspace ID for all items (caller must be workspace editor/owner).
    pub workspace_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum IngestBatchItem {
    Url {
        url: String,
        name: Option<String>,
        mime_type: Option<String>,
        #[serde(default)]
        derived_from: Option<Vec<String>>,
    },
    Path {
        path: String,
        name: Option<String>,
        #[serde(default)]
        derived_from: Option<Vec<String>>,
    },
}

/// Sample metadata of a pathogen annotation (F1), normalized: collection date `YYYY-MM-DD`,
/// country ISO 3166-1 alpha-2 in upper case, host as a normalized organism name and/or NCBI
/// Taxonomy ID, sample type in lower case. Beacon filters `collectionDate`, `country`,
/// `host` and `sampleType` read these.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathogenSampleMetadata {
    pub collection_date: Option<String>,
    pub country: Option<String>,
    pub host: Option<String>,
    pub host_taxon_id: Option<i64>,
    pub sample_type: Option<String>,
}

impl PathogenSampleMetadata {
    pub fn is_empty(&self) -> bool {
        self.collection_date.is_none()
            && self.country.is_none()
            && self.host.is_none()
            && self.host_taxon_id.is_none()
            && self.sample_type.is_none()
    }
}
