// SPDX-License-Identifier: Apache-2.0
//! Object storage backends: [`ObjectStorage`], [`LocalStorage`], [`S3Storage`].

mod bandwidth;
mod local;
#[cfg(feature = "opendal")]
mod opendal_store;
mod parts;
#[cfg(feature = "s3")]
mod s3;
mod transfer_queue;

pub use bandwidth::{BandwidthClass, BandwidthMonitor, MIN_BANDWIDTH_SAMPLE_BYTES};
pub use local::{local_object_path, LocalStorage};
#[cfg(feature = "opendal")]
pub use opendal_store::OpenDalStorage;
pub use parts::{split_file_part_ranges, split_into_part_ranges};
#[cfg(feature = "s3")]
pub use s3::S3Storage;
pub use transfer_queue::{QueuedTransfer, TransferDirection, TransferQueue};

use async_trait::async_trait;
use ferrum_core::error::Result;
use tokio::io::{AsyncRead, AsyncReadExt};

/// Object storage backend: put_bytes, get, delete, exists, size.
/// Only [`ObjectStorage::put_bytes`] is used (no generic put) so the trait is object-safe for `Arc<dyn ObjectStorage>`.
#[allow(clippy::double_must_use)] // async_trait + Clippy 1.99 false positive
#[async_trait]
pub trait ObjectStorage: Send + Sync {
    async fn put_bytes(&self, key: &str, data: &[u8]) -> Result<()>;

    /// Store object bytes from a local file path (streaming; avoids loading entire file into RAM).
    async fn put_file(&self, key: &str, path: &std::path::Path) -> Result<()> {
        let data = tokio::fs::read(path).await.map_err(|e| {
            ferrum_core::FerrumError::StorageError(anyhow::anyhow!("put_file read: {e}"))
        })?;
        self.put_bytes(key, &data).await
    }

    async fn get(&self, key: &str) -> Result<Box<dyn AsyncRead + Send + Unpin>>;

    /// Bytes `start..=end` of an object (both inclusive, like HTTP `Range`).
    ///
    /// Backends override this with a native ranged read (seek, S3 `Range`), so the cost
    /// follows the bytes requested, not the object size. The default reads from the start
    /// and discards the prefix; it is correct but slow for ranges far into large objects.
    async fn get_range(
        &self,
        key: &str,
        start: u64,
        end: u64,
    ) -> Result<Box<dyn AsyncRead + Send + Unpin>> {
        if end < start {
            return Err(ferrum_core::FerrumError::ValidationError(format!(
                "invalid byte range {start}-{end}"
            )));
        }
        let mut reader = self.get(key).await?;
        let skipped = tokio::io::copy(&mut (&mut reader).take(start), &mut tokio::io::sink())
            .await
            .map_err(|e| {
                ferrum_core::FerrumError::StorageError(anyhow::anyhow!("range skip: {e}"))
            })?;
        if skipped < start {
            return Err(ferrum_core::FerrumError::ValidationError(format!(
                "range start {start} is past the end of {key}"
            )));
        }
        Ok(Box::new(reader.take(end - start + 1)))
    }

    async fn delete(&self, key: &str) -> Result<()>;

    async fn exists(&self, key: &str) -> Result<bool>;

    /// Where this key's bytes are on the local filesystem, for a backend that has such a
    /// place. None for anything reached over a network: there is no path to hand anyone.
    /// Used by ADR-048 to hard-link a workflow input instead of copying it.
    fn local_path(&self, _key: &str) -> Option<std::path::PathBuf> {
        None
    }

    async fn size(&self, key: &str) -> Result<u64>;

    /// A short mark that changes when somebody writes the object again: the modification time
    /// on disk, the ETag on S3. Read from metadata, never from content.
    ///
    /// `None` means the backend has no such mark. Equal marks do not prove equal content.
    async fn version_mark(&self, _key: &str) -> Result<Option<String>> {
        Ok(None)
    }

    /// Filesystem root for a local backend.
    ///
    /// `None` for S3 and other backends that are not a directory on this
    /// machine. Local ingest uses the root to commit the DRS row before the
    /// final object name exists.
    fn local_root(&self) -> Option<&std::path::Path> {
        None
    }

    /// Append bytes to an object (creates the key when missing).
    async fn append_bytes(&self, key: &str, data: &[u8]) -> Result<()> {
        let mut buf = if self.exists(key).await? {
            let mut reader = self.get(key).await?;
            let mut existing = Vec::new();
            reader.read_to_end(&mut existing).await.map_err(|e| {
                ferrum_core::FerrumError::StorageError(anyhow::anyhow!("append read: {e}"))
            })?;
            existing
        } else {
            Vec::new()
        };
        buf.extend_from_slice(data);
        self.put_bytes(key, &buf).await
    }
}
