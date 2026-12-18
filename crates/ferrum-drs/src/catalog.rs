// SPDX-License-Identifier: Apache-2.0
//! [`ferrum_core::ObjectCatalog`] for the DRS repository: what htsget needs to find and
//! read stored objects, without depending on this crate (ADR-043).

use crate::repo::DrsRepo;
use async_trait::async_trait;
use ferrum_core::{CatalogObject, CatalogStorageRef, ObjectCatalog, Result};

#[async_trait]
impl ObjectCatalog for DrsRepo {
    async fn resolve_id_or_uri(&self, id_or_uri: &str) -> Result<Option<String>> {
        Ok(DrsRepo::resolve_id_or_uri(self, id_or_uri).await?)
    }

    async fn resolve_id(&self, id_or_alias: &str) -> Result<Option<String>> {
        Ok(DrsRepo::resolve_id(self, id_or_alias).await?)
    }

    async fn dataset_id(&self, object_id: &str) -> Result<Option<String>> {
        Ok(self.get_dataset_id(object_id).await?)
    }

    async fn object(&self, object_id: &str) -> Result<Option<CatalogObject>> {
        Ok(self
            .get_object(object_id, false)
            .await?
            .map(|o| CatalogObject {
                name: o.name,
                mime_type: o.mime_type,
            }))
    }

    async fn storage_ref(&self, object_id: &str) -> Result<Option<CatalogStorageRef>> {
        Ok(self
            .get_storage_ref(object_id)
            .await?
            .map(|(backend, key, encrypted)| CatalogStorageRef {
                backend,
                key,
                encrypted,
            }))
    }

    async fn metadata(&self, object_id: &str) -> Result<Vec<(String, String)>> {
        Ok(self.get_metadata(object_id).await?)
    }

    async fn ids_by_name(&self, name: &str) -> Result<Vec<String>> {
        Ok(self.find_object_ids_by_name(name).await?)
    }

    async fn crypt4gh_key_id(&self, object_id: &str, default_id: &str) -> Result<String> {
        Ok(self
            .crypt4gh_key_id_or_default(object_id, default_id)
            .await?)
    }
}
