// SPDX-License-Identifier: Apache-2.0
//! Beacon indexing of new VCF objects. A DRS × Beacon feature, so it lives in
//! its own crate and plugs into DRS as an [`ObjectEvents`] hook (ADR-043): DRS
//! does not depend on Beacon. Moved from `ferrum_drs::pipeline_hooks`;
//! behaviour is unchanged.

use async_trait::async_trait;
use ferrum_beacon::repo::{AccessLevel, BeaconRepo};
use ferrum_core::{is_vcf_like, ObjectCreated, ObjectEvents, PipelineConfig};
use ferrum_drs::repo::DrsRepo;

use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Indexes VCF objects into the configured Beacon dataset after ingest.
pub struct VcfBeaconIndexer {
    repo: Arc<DrsRepo>,
    has_storage: bool,
    background_gate: Option<Arc<dyn ferrum_core::BackgroundWork>>,
    key_dir: Option<PathBuf>,
    master_key_id: String,
    pipeline: PipelineConfig,
    /// Level of a dataset an upload creates: `controlled` on a node that is closed to
    /// callers who are not signed in (ADR-049), else `public` as before.
    new_dataset_level: AccessLevel,
    /// Root of local object storage, from the configured storage (`[storage] base_path`).
    local_root: Option<PathBuf>,
}

impl VcfBeaconIndexer {
    /// Built from the DRS state it serves.
    pub fn for_drs(state: &ferrum_drs::AppState) -> Self {
        Self {
            repo: state.repo.clone(),
            has_storage: state.storage.is_some(),
            background_gate: state.background_gate.clone(),
            key_dir: state.crypt4gh_key_dir.clone(),
            master_key_id: state.crypt4gh_master_key_id.clone(),
            pipeline: state.pipeline.clone(),
            new_dataset_level: if state.require_passport_for_bytes {
                AccessLevel::Controlled
            } else {
                AccessLevel::Public
            },
            local_root: state
                .storage
                .as_ref()
                .and_then(|s| s.local_root().map(Path::to_path_buf)),
        }
    }
}

#[async_trait]
impl ObjectEvents for VcfBeaconIndexer {
    async fn object_created(&self, event: &ObjectCreated) {
        if !self.pipeline.auto_index_beacon
            || !is_vcf_like(event.name.as_deref(), event.mime_type.as_deref())
        {
            return;
        }
        let repo = &self.repo;
        let object_id = event.object_id.as_str();
        let _ = repo.set_vcf_index_status(object_id, "pending").await;
        if !self.has_storage {
            let _ = repo
                .set_vcf_index_status(object_id, "failed:no_storage")
                .await;
            return;
        }
        if self
            .background_gate
            .as_ref()
            .is_some_and(|g| !g.allows_background_work())
        {
            let _ = repo
                .set_vcf_index_status(object_id, "deferred_low_power")
                .await;
            return;
        }
        let _ = repo.set_vcf_index_status(object_id, "running").await;
        let status = match index_vcf_object(
            repo,
            self.local_root.as_deref(),
            object_id,
            &self.pipeline.default_beacon_dataset,
            self.key_dir.as_deref(),
            &self.master_key_id,
            self.new_dataset_level,
        )
        .await
        {
            Ok(n) if n > 0 => format!("completed:{n}"),
            Ok(_) => "completed:0".into(),
            Err(e) => format!("failed:{e}"),
        };
        let _ = repo.set_vcf_index_status(object_id, &status).await;
    }
}

/// Index a stored VCF file into Beacon. A Crypt4GH object (ADR-041 default) is
/// decrypted through a pipe with its node key; no plaintext is written to disk.
pub async fn index_stored_vcf(
    repo: &DrsRepo,
    object_id: &str,
    dataset_id: &str,
    path: PathBuf,
    encrypted: bool,
    key_dir: Option<&Path>,
    master_key_id: &str,
) -> Result<usize, String> {
    let pool = repo.pool().clone();
    if !encrypted {
        return ferrum_beacon::vcf_index::index_vcf_path(&pool, dataset_id, &path)
            .await
            .map_err(|e| e.to_string());
    }
    let key_dir = key_dir.ok_or("encrypted VCF but no Crypt4GH key directory")?;
    let key_id = repo
        .crypt4gh_key_id_or_default(object_id, master_key_id)
        .await
        .map_err(|e| e.to_string())?;
    use ferrum_crypt4gh::KeyStore;
    let keys = ferrum_crypt4gh::LocalKeyStore::new(key_dir)
        .get_private_key(&key_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Crypt4GH private key '{key_id}' not found"))?;
    let reader = ferrum_crypt4gh::DecryptingReader::open(&path, keys).map_err(|e| e.to_string())?;
    ferrum_beacon::vcf_index::index_vcf_reader(&pool, dataset_id, reader)
        .await
        .map_err(|e| e.to_string())
}

async fn index_vcf_object(
    repo: &DrsRepo,
    local_root: Option<&Path>,
    object_id: &str,
    dataset_id: &str,
    key_dir: Option<&Path>,
    master_key_id: &str,
    level_if_new: AccessLevel,
) -> Result<usize, String> {
    let Some((backend, storage_key, encrypted)) = repo
        .get_storage_ref(object_id)
        .await
        .map_err(|e| e.to_string())?
    else {
        return Err("no storage ref".into());
    };
    if backend != "local" {
        return Err("beacon auto-index only supports local storage on Edge".into());
    }
    // The configured storage root. Before, only FERRUM_STORAGE__LOCAL_PATH /
    // FERRUM_OBJECTS_DIR (else ./data) were read, so a node with `[storage] base_path`
    // in its config file never indexed its uploads.
    let path = match local_root {
        Some(root) => {
            ferrum_storage::local_object_path(root, &storage_key).map_err(|e| e.to_string())?
        }
        None => ferrum_beacon::vcf_index::local_object_path(&storage_key),
    };
    if !path.is_file() {
        return Err(format!("local VCF not found at {}", path.display()));
    }
    let beacon = BeaconRepo::new(repo.pool().clone());
    beacon
        .ensure_dataset(dataset_id, object_id, None, "GRCh38", level_if_new)
        .await
        .map_err(|e| e.to_string())?;
    index_stored_vcf(
        repo,
        object_id,
        dataset_id,
        path,
        encrypted,
        key_dir,
        master_key_id,
    )
    .await
}
