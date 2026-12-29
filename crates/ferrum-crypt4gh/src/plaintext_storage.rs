// SPDX-License-Identifier: Apache-2.0
//! A read-only [`ObjectStorage`] view that serves the plaintext of Crypt4GH objects.
//!
//! Uploads are encrypted by default (ADR-041). Code written for plaintext bytes
//! (htsget region slicing, HTTP `Range` on `/stream`) uses this view: for each storage
//! key registered as encrypted it reports the plaintext size and returns plaintext
//! bytes, reading and decrypting only the 64 KiB segments a range touches, a batch
//! at a time. A failed tag check reaches the reader as an I/O error, never as a
//! short read. Keys that are not registered pass through unchanged.

use crate::random_access::SEGMENT_SIZE;
use crate::{C4ghKeys, SegmentLayout};
use async_trait::async_trait;
use bytes::Bytes;
use ferrum_core::{FerrumError, Result};
use ferrum_storage::ObjectStorage;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncReadExt};

/// Segments read and decrypted per step (4 MiB of plaintext).
const BATCH_SEGMENTS: u64 = 64;

pub struct PlaintextStorage {
    inner: Arc<dyn ObjectStorage>,
    keys: HashMap<String, Vec<C4ghKeys>>,
    layouts: tokio::sync::Mutex<HashMap<String, SegmentLayout>>,
}

impl PlaintextStorage {
    pub fn new(inner: Arc<dyn ObjectStorage>) -> Self {
        Self {
            inner,
            keys: HashMap::new(),
            layouts: tokio::sync::Mutex::new(HashMap::new()),
        }
    }

    /// Serve `storage_key` as the plaintext of a Crypt4GH object opened with `keys`.
    pub fn with_encrypted(mut self, storage_key: &str, keys: Vec<C4ghKeys>) -> Self {
        self.keys.insert(storage_key.to_string(), keys);
        self
    }

    async fn layout(&self, key: &str) -> Result<Option<SegmentLayout>> {
        let Some(keys) = self.keys.get(key) else {
            return Ok(None);
        };
        if let Some(l) = self.layouts.lock().await.get(key) {
            return Ok(Some(l.clone()));
        }
        let cipher_size = self.inner.size(key).await?;
        if cipher_size == 0 {
            return Err(FerrumError::ValidationError(format!(
                "{key}: empty object, not Crypt4GH"
            )));
        }
        let head_end = cipher_size.min(SEGMENT_SIZE) - 1;
        let mut head = Vec::new();
        self.inner
            .get_range(key, 0, head_end)
            .await?
            .read_to_end(&mut head)
            .await
            .map_err(|e| FerrumError::StorageError(anyhow::anyhow!("read header: {e}")))?;
        let keys = keys.clone();
        let layout = tokio::task::spawn_blocking(move || {
            SegmentLayout::from_header(&head, cipher_size, &keys)
        })
        .await
        .map_err(|e| FerrumError::Internal(anyhow::anyhow!(e)))?
        .map_err(|e| FerrumError::EncryptionError(e.into()))?;
        self.layouts
            .lock()
            .await
            .insert(key.to_string(), layout.clone());
        Ok(Some(layout))
    }
}

fn read_only(op: &str) -> FerrumError {
    FerrumError::ValidationError(format!("plaintext view is read-only ({op})"))
}

#[async_trait]
impl ObjectStorage for PlaintextStorage {
    async fn put_bytes(&self, _key: &str, _data: &[u8]) -> Result<()> {
        Err(read_only("put"))
    }

    async fn get(&self, key: &str) -> Result<Box<dyn AsyncRead + Send + Unpin>> {
        match self.layout(key).await? {
            None => self.inner.get(key).await,
            Some(l) if l.plaintext_size() == 0 => Ok(Box::new(tokio::io::empty())),
            Some(l) => self.get_range(key, 0, l.plaintext_size() - 1).await,
        }
    }

    async fn get_range(
        &self,
        key: &str,
        start: u64,
        end: u64,
    ) -> Result<Box<dyn AsyncRead + Send + Unpin>> {
        let Some(layout) = self.layout(key).await? else {
            return self.inner.get_range(key, start, end).await;
        };
        let (first, last) = layout
            .segments_for(start, end)
            .map_err(|e| FerrumError::ValidationError(e.to_string()))?;
        let (tx, rx) = tokio::sync::mpsc::channel::<std::io::Result<Bytes>>(2);
        let inner = Arc::clone(&self.inner);
        let key = key.to_string();
        tokio::spawn(async move {
            let mut seg = first;
            while seg <= last {
                let batch_last = (seg + BATCH_SEGMENTS - 1).min(last);
                let step = async {
                    let (cs, ce) = layout.cipher_range(seg, batch_last);
                    let mut cipher = Vec::with_capacity((ce - cs + 1) as usize);
                    inner
                        .get_range(&key, cs, ce)
                        .await
                        .map_err(std::io::Error::other)?
                        .read_to_end(&mut cipher)
                        .await?;
                    let from = start.max(seg * SEGMENT_SIZE);
                    let to = end.min((batch_last + 1) * SEGMENT_SIZE - 1);
                    let layout = layout.clone();
                    tokio::task::spawn_blocking(move || {
                        layout.decrypt_range(seg, &cipher, from, to)
                    })
                    .await
                    .map_err(std::io::Error::other)?
                    .map_err(|e| std::io::Error::other(e.to_string()))
                };
                let item = step.await.map(Bytes::from);
                let failed = item.is_err();
                if tx.send(item).await.is_err() || failed {
                    return;
                }
                seg = batch_last + 1;
            }
        });
        let stream = tokio_stream::wrappers::ReceiverStream::new(rx);
        Ok(Box::new(tokio_util::io::StreamReader::new(stream)))
    }

    async fn delete(&self, _key: &str) -> Result<()> {
        Err(read_only("delete"))
    }

    async fn exists(&self, key: &str) -> Result<bool> {
        self.inner.exists(key).await
    }

    /// Of the stored file: whoever rewrites it changes the mark, encrypted or not.
    async fn version_mark(&self, key: &str) -> Result<Option<String>> {
        self.inner.version_mark(key).await
    }

    async fn size(&self, key: &str) -> Result<u64> {
        match self.layout(key).await? {
            Some(l) => Ok(l.plaintext_size()),
            None => self.inner.size(key).await,
        }
    }

    async fn append_bytes(&self, _key: &str, _data: &[u8]) -> Result<()> {
        Err(read_only("append"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrum_storage::LocalStorage;

    async fn setup(
        len: usize,
    ) -> (
        tempfile::TempDir,
        Arc<dyn ObjectStorage>,
        Vec<u8>,
        Vec<C4ghKeys>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let storage: Arc<dyn ObjectStorage> = Arc::new(LocalStorage::new(dir.path()).unwrap());
        let skpk = crypt4gh::keys::generate_private_key().unwrap();
        let (sk, pk) = skpk.split_at(32);
        let plaintext: Vec<u8> = (0..len).map(|i| (i * 7 % 253) as u8).collect();
        let cipher = crate::encrypt_bytes_for_pubkey(pk, &plaintext).unwrap();
        storage.put_bytes("drs/enc", &cipher).await.unwrap();
        storage.put_bytes("drs/plain", &plaintext).await.unwrap();
        let keys = vec![C4ghKeys {
            method: 0,
            privkey: sk.to_vec(),
            recipient_pubkey: pk.to_vec(),
        }];
        (dir, storage, plaintext, keys)
    }

    async fn read(r: Result<Box<dyn AsyncRead + Send + Unpin>>) -> std::io::Result<Vec<u8>> {
        let mut out = Vec::new();
        r.map_err(std::io::Error::other)?
            .read_to_end(&mut out)
            .await?;
        Ok(out)
    }

    #[tokio::test]
    async fn serves_plaintext_ranges_across_batches() {
        // 70 segments: more than one batch of 64.
        let len = 70 * SEGMENT_SIZE as usize + 333;
        let (_d, storage, plaintext, keys) = setup(len).await;
        let view = PlaintextStorage::new(Arc::clone(&storage)).with_encrypted("drs/enc", keys);
        assert_eq!(view.size("drs/enc").await.unwrap(), len as u64);
        assert_eq!(view.size("drs/plain").await.unwrap(), len as u64);
        assert_eq!(read(view.get("drs/enc").await).await.unwrap(), plaintext);
        let seg = SEGMENT_SIZE as usize;
        for (a, b) in [
            (0, 9),
            (seg - 1, seg),
            (63 * seg + 5, 66 * seg + 7),
            (len - 10, len - 1),
        ] {
            let got = read(view.get_range("drs/enc", a as u64, b as u64).await)
                .await
                .unwrap();
            assert_eq!(got, plaintext[a..=b], "{a}-{b}");
        }
        // Unregistered keys pass through.
        assert_eq!(
            read(view.get_range("drs/plain", 3, 7).await).await.unwrap(),
            plaintext[3..=7]
        );
        assert!(view.put_bytes("drs/x", b"x").await.is_err());
    }

    #[tokio::test]
    async fn tampered_segment_is_an_error_not_a_short_read() {
        let len = 3 * SEGMENT_SIZE as usize;
        let (dir, storage, _plain, keys) = setup(len).await;
        let path = dir.path().join("drs/enc");
        let mut bytes = std::fs::read(&path).unwrap();
        let n = bytes.len();
        bytes[n - 100] ^= 1; // last segment
        std::fs::write(&path, &bytes).unwrap();
        let view = PlaintextStorage::new(storage).with_encrypted("drs/enc", keys);
        assert!(read(view.get("drs/enc").await).await.is_err());
        // Ranges that avoid the bad segment still work.
        assert!(read(view.get_range("drs/enc", 0, 10).await).await.is_ok());
    }
}
