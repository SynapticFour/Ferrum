// SPDX-License-Identifier: Apache-2.0
//! OpenDAL-backed object storage (optional `opendal` feature).
//!
//! Lesson 7: one async API for many backends (S3, POSIX, GCS, …).
//! Source: Apache OpenDAL — production use in Databend, GreptimeDB, and similar TB-scale Rust systems.
//!
//! [`OpenDalStorage::get`] streams through OpenDAL's reader; it does not read the object whole.

use crate::ObjectStorage;
use async_trait::async_trait;
use ferrum_core::error::{FerrumError, Result};
use opendal::Operator;
use std::path::Path;
use tokio::io::AsyncRead;

fn map_err(e: opendal::Error) -> FerrumError {
    FerrumError::StorageError(anyhow::Error::from(e))
}

/// Storage backed by any OpenDAL-supported service (build the [`Operator`] yourself).
pub struct OpenDalStorage {
    op: Operator,
}

impl OpenDalStorage {
    pub fn new(op: Operator) -> Self {
        Self { op }
    }

    /// POSIX / NFS mount style backend: `root` is the base directory for keys.
    pub fn from_local_dir(root: impl AsRef<Path>) -> Result<Self> {
        use opendal::services::Fs;
        let root = root.as_ref().to_str().ok_or_else(|| {
            FerrumError::ValidationError("OpenDAL fs root path must be valid UTF-8".into())
        })?;
        let op = Operator::new(Fs::default().root(root)).map_err(map_err)?;
        Ok(Self { op })
    }
}

#[async_trait]
impl ObjectStorage for OpenDalStorage {
    async fn put_bytes(&self, key: &str, data: &[u8]) -> Result<()> {
        self.op.write(key, data.to_vec()).await.map_err(map_err)?;
        Ok(())
    }

    /// Written in pieces from the file, not read whole.
    async fn put_file(&self, key: &str, path: &Path) -> Result<()> {
        use tokio::io::AsyncReadExt;
        let mut file = tokio::fs::File::open(path)
            .await
            .map_err(|e| FerrumError::StorageError(anyhow::anyhow!("put_file open: {e}")))?;
        let mut writer = self.op.writer(key).await.map_err(map_err)?;
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = file
                .read(&mut buf)
                .await
                .map_err(|e| FerrumError::StorageError(anyhow::anyhow!("put_file read: {e}")))?;
            if n == 0 {
                break;
            }
            writer.write(buf[..n].to_vec()).await.map_err(map_err)?;
        }
        writer.close().await.map_err(map_err)?;
        Ok(())
    }

    async fn get(&self, key: &str) -> Result<Box<dyn AsyncRead + Send + Unpin>> {
        // Streamed in pieces, not read whole.
        use tokio_util::compat::FuturesAsyncReadCompatExt;
        let reader = self
            .op
            .reader(key)
            .await
            .map_err(map_err)?
            .into_futures_async_read(..)
            .await
            .map_err(map_err)?;
        Ok(Box::new(reader.compat()))
    }

    async fn get_range(
        &self,
        key: &str,
        start: u64,
        end: u64,
    ) -> Result<Box<dyn AsyncRead + Send + Unpin>> {
        if end < start {
            return Err(FerrumError::ValidationError(format!(
                "invalid byte range {start}-{end}"
            )));
        }
        use tokio_util::compat::FuturesAsyncReadCompatExt;
        let reader = self
            .op
            .reader(key)
            .await
            .map_err(map_err)?
            .into_futures_async_read(start..end + 1)
            .await
            .map_err(map_err)?;
        Ok(Box::new(reader.compat()))
    }

    async fn delete(&self, key: &str) -> Result<()> {
        self.op.delete(key).await.map_err(map_err)?;
        Ok(())
    }

    async fn exists(&self, key: &str) -> Result<bool> {
        match self.op.stat(key).await {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == opendal::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(map_err(e)),
        }
    }

    async fn size(&self, key: &str) -> Result<u64> {
        let m = self.op.stat(key).await.map_err(map_err)?;
        Ok(m.content_length())
    }

    async fn version_mark(&self, key: &str) -> Result<Option<String>> {
        let m = self.op.stat(key).await.map_err(map_err)?;
        Ok(m.etag().map(|t| format!("etag:{t}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    #[tokio::test]
    async fn get_and_range_stream_the_object() {
        let op = Operator::new(opendal::services::Memory::default()).unwrap();
        let store = OpenDalStorage::new(op);
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        store.put_bytes("k", &data).await.unwrap();

        let mut all = Vec::new();
        store
            .get("k")
            .await
            .unwrap()
            .read_to_end(&mut all)
            .await
            .unwrap();
        assert_eq!(all, data);

        let mut part = Vec::new();
        store
            .get_range("k", 1000, 1999)
            .await
            .unwrap()
            .read_to_end(&mut part)
            .await
            .unwrap();
        assert_eq!(part, &data[1000..2000]);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        std::fs::write(&path, &data).unwrap();
        store.put_file("f", &path).await.unwrap();
        let mut back = Vec::new();
        store
            .get("f")
            .await
            .unwrap()
            .read_to_end(&mut back)
            .await
            .unwrap();
        assert_eq!(back, data);
    }
}
