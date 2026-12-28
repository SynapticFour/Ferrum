// SPDX-License-Identifier: Apache-2.0
//! Layer 1: Standard Crypt4GH file operations — encrypt, decrypt, re-encrypt, key management.

use crate::error::{Crypt4GHError, Result};
use async_trait::async_trait;
use bytes::Bytes;
use crypt4gh::keys::{generate_keys as c4gh_generate_keys, get_private_key, get_public_key};
use crypt4gh::{decrypt, encrypt, reencrypt};
use std::collections::HashSet;
use std::path::Path;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Crypt4GH key (crate type re-export for convenience).
pub type C4ghKeys = crypt4gh::Keys;

/// Build recipient Keys from raw public key bytes (e.g. from age or Crypt4GH format).
/// Encrypt plaintext for a single recipient public key (Ferrum-managed node key for at-rest storage).
/// Uses a fresh ephemeral sender key per call (standard Crypt4GH envelope).
pub fn encrypt_bytes_for_pubkey(recipient_pubkey: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    let mut keys = HashSet::new();
    keys.insert(recipient_keys_from_pubkey(recipient_pubkey));
    let mut reader = std::io::Cursor::new(plaintext.to_vec());
    let mut writer = Vec::new();
    encrypt(&keys, &mut reader, &mut writer, 0, None).map_err(Crypt4GHError::Crypto)?;
    Ok(writer)
}

pub fn recipient_keys_from_pubkey(pubkey: &[u8]) -> C4ghKeys {
    // Learned from neicnordic/crypt4gh reference behavior:
    // the encrypt path requires a non-empty ephemeral sender private key for
    // per-recipient X25519+ChaCha20-Poly1305 header packets. An empty privkey
    // panics in crypt4gh internals for chunk/header encryption.
    // A fresh 32-byte X25519 key from the OS RNG always has a public key, so this cannot fail.
    let ephemeral =
        crypt4gh::keys::generate_private_key().expect("generate ephemeral Crypt4GH key");
    crypt4gh::Keys {
        method: 0,
        privkey: ephemeral[..32].to_vec(),
        recipient_pubkey: pubkey.to_vec(),
    }
}

/// A server key id is the basename of `{id}.sec` and `{id}.pub` in the key directory.
///
/// A path is refused so a stored id cannot point the key store outside that directory.
pub fn require_key_id(id: &str) -> Result<&str> {
    let id = id.trim();
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return Err(Crypt4GHError::KeyError("crypt4gh key id is empty".into()));
    };
    if id.len() > 64
        || !first.is_ascii_alphanumeric()
        || !chars.all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
    {
        return Err(Crypt4GHError::KeyError(format!(
            "crypt4gh key id '{id}' is not a file basename"
        )));
    }
    Ok(id)
}

/// Load recipient keys from a Crypt4GH or OpenSSH public key file.
pub fn load_recipient_keys(path: &Path) -> Result<C4ghKeys> {
    let pubkey = get_public_key(path.to_path_buf()).map_err(Crypt4GHError::Crypto)?;
    Ok(recipient_keys_from_pubkey(&pubkey))
}

/// Generate a new Crypt4GH keypair (age-compatible format when possible).
pub fn generate_keypair(
    seckey_path: &Path,
    pubkey_path: &Path,
    passphrase: Option<&str>,
) -> Result<()> {
    std::fs::create_dir_all(seckey_path.parent().unwrap_or(Path::new(".")))
        .map_err(Crypt4GHError::Io)?;
    std::fs::create_dir_all(pubkey_path.parent().unwrap_or(Path::new(".")))
        .map_err(Crypt4GHError::Io)?;
    let pass = passphrase.unwrap_or("");
    c4gh_generate_keys(
        seckey_path.to_path_buf(),
        pubkey_path.to_path_buf(),
        Ok(pass.to_string()),
        None,
    )
    .map_err(Crypt4GHError::Crypto)
}

/// KeyStore trait: resolve keys by ID (e.g. "master", "user:123").
#[allow(clippy::double_must_use)] // async_trait + Clippy 1.99 false positive
#[async_trait]
pub trait KeyStore: Send + Sync {
    /// Get decryption keys (private key) for the given key ID.
    async fn get_private_key(&self, key_id: &str) -> Result<Option<Vec<C4ghKeys>>>;
    /// Get public key bytes for a key ID (for re-encryption recipient).
    async fn get_public_key_bytes(&self, key_id: &str) -> Result<Option<Vec<u8>>>;
    /// Store a key pair (optional; not all backends support write).
    async fn store_key(&self, key_id: &str, keys: &[C4ghKeys]) -> Result<()>;
}

/// Local key store: keys in files under a directory.
pub struct LocalKeyStore {
    base_path: std::path::PathBuf,
}

impl LocalKeyStore {
    pub fn new(base_path: impl Into<std::path::PathBuf>) -> Self {
        Self {
            base_path: base_path.into(),
        }
    }

    fn path_private(&self, key_id: &str) -> std::path::PathBuf {
        self.base_path
            .join(sanitize_key_id(key_id))
            .with_extension("sec")
    }

    fn path_public(&self, key_id: &str) -> std::path::PathBuf {
        self.base_path
            .join(sanitize_key_id(key_id))
            .with_extension("pub")
    }
}

fn sanitize_key_id(id: &str) -> String {
    id.replace(['/', '\\'], "_").replace("..", "_")
}

#[async_trait]
impl KeyStore for LocalKeyStore {
    async fn get_private_key(&self, key_id: &str) -> Result<Option<Vec<C4ghKeys>>> {
        let path = self.path_private(key_id);
        if !path.exists() {
            return Ok(None);
        }
        let path = path.clone();
        // Lesson: dedicated POSIX I/O pool instead of Tokio's spawn_blocking for key file reads.
        // Source: HPC / many concurrent Crypt4GH decrypt streams.
        let raw = ferrum_core::io::posix::spawn_blocking(move || {
            get_private_key(path, Ok(String::new()))
        })
        .await
        .map_err(|e| Crypt4GHError::Other(e.into()))?
        .map_err(Crypt4GHError::Crypto)?;
        // crypt4gh get_private_key returns raw key bytes; wrap as C4ghKeys for KeyStore API
        let keys = C4ghKeys {
            method: 0,
            privkey: raw,
            recipient_pubkey: vec![],
        };
        Ok(Some(vec![keys]))
    }

    async fn get_public_key_bytes(&self, key_id: &str) -> Result<Option<Vec<u8>>> {
        let path = self.path_public(key_id);
        if !path.exists() {
            return Ok(None);
        }
        let path = path.clone();
        let bytes = ferrum_core::io::posix::spawn_blocking(move || get_public_key(path))
            .await
            .map_err(|e| Crypt4GHError::Other(e.into()))?
            .map_err(Crypt4GHError::Crypto)?;
        Ok(Some(bytes))
    }

    async fn store_key(&self, _key_id: &str, _keys: &[C4ghKeys]) -> Result<()> {
        // LocalKeyStore is read-only from API; keys are written via generate_keypair + copy
        Err(Crypt4GHError::KeyError(
            "LocalKeyStore is read-only".to_string(),
        ))
    }
}

/// Chunk size for streaming (align with Crypt4GH segment where possible).
const STREAM_CHUNK: usize = 65536;

/// Lesson 4: bounded channels + explicit yielding avoid unbounded buffering and deadlocks.
/// - IN_FLIGHT_IN: Reader pump -> decrypt/encrypt spawn_blocking
/// - IN_FLIGHT_OUT: spawn_blocking -> async writer pump
const IN_FLIGHT_IN: usize = 8;
const IN_FLIGHT_OUT: usize = 4;

async fn copy_async_read_to_tx<R>(mut read: R, tx: tokio::sync::mpsc::Sender<Bytes>) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
{
    let mut buf = vec![0u8; STREAM_CHUNK];
    loop {
        let n = read.read(&mut buf).await.map_err(Crypt4GHError::Io)?;
        if n == 0 {
            break;
        }
        if tx.send(Bytes::copy_from_slice(&buf[..n])).await.is_err() {
            break;
        }
    }
    Ok(())
}

async fn copy_rx_to_async_write<W>(
    mut write: W,
    mut rx: tokio::sync::mpsc::Receiver<Bytes>,
) -> Result<()>
where
    W: AsyncWrite + Unpin + Send,
{
    while let Some(chunk) = rx.recv().await {
        write
            .write_all(chunk.as_ref())
            .await
            .map_err(Crypt4GHError::Io)?;
    }
    write.flush().await.map_err(Crypt4GHError::Io)?;
    Ok(())
}

/// Bridge: async read from R, sync decrypt, async write to W. Runs decrypt in spawn_blocking with
/// channel-based Read/Write for bounded memory.
pub async fn stream_decrypt<R, W>(
    keys: &[C4ghKeys],
    read: R,
    write: W,
    sender_pubkey: Option<&[u8]>,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (tx_in, rx_in) = tokio::sync::mpsc::channel::<Bytes>(IN_FLIGHT_IN);
    let (tx_out, rx_out) = tokio::sync::mpsc::channel::<Bytes>(IN_FLIGHT_OUT);
    let keys = keys.to_vec();
    let sender = sender_pubkey.map(Vec::from);

    let mut reader = ChannelReader::new(rx_in);
    let mut writer = ChannelWriter::new(tx_out);

    let join = tokio::task::spawn_blocking(move || {
        decrypt(&keys, &mut reader, &mut writer, 0, None, &sender)
    });

    let read_task = tokio::spawn(copy_async_read_to_tx(read, tx_in));
    let write_task = tokio::spawn(copy_rx_to_async_write(write, rx_out));

    join.await.map_err(|e| Crypt4GHError::Other(e.into()))??;
    read_task
        .await
        .map_err(|e| Crypt4GHError::Other(e.into()))??;
    write_task
        .await
        .map_err(|e| Crypt4GHError::Other(e.into()))??;
    Ok(())
}

/// Stream encrypt: async read -> encrypt -> async write.
pub async fn stream_encrypt<R, W>(
    recipient_keys: &HashSet<C4ghKeys>,
    read: R,
    write: W,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (tx_in, rx_in) = tokio::sync::mpsc::channel::<Bytes>(IN_FLIGHT_IN);
    let (tx_out, rx_out) = tokio::sync::mpsc::channel::<Bytes>(IN_FLIGHT_OUT);
    let keys = recipient_keys.clone();

    let mut reader = ChannelReader::new(rx_in);
    let mut writer = ChannelWriter::new(tx_out);

    let join =
        tokio::task::spawn_blocking(move || encrypt(&keys, &mut reader, &mut writer, 0, None));

    let read_task = tokio::spawn(copy_async_read_to_tx(read, tx_in));
    let write_task = tokio::spawn(copy_rx_to_async_write(write, rx_out));

    join.await.map_err(|e| Crypt4GHError::Other(e.into()))??;
    read_task
        .await
        .map_err(|e| Crypt4GHError::Other(e.into()))??;
    write_task
        .await
        .map_err(|e| Crypt4GHError::Other(e.into()))??;
    Ok(())
}

/// Re-encrypt stream: decrypt with keys, re-encrypt for recipient_keys. Header rewrapping without full plaintext.
pub async fn stream_reencrypt<R, W>(
    keys: &[C4ghKeys],
    recipient_keys: &HashSet<C4ghKeys>,
    read: R,
    write: W,
    trim: bool,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (tx_in, rx_in) = tokio::sync::mpsc::channel::<Bytes>(IN_FLIGHT_IN);
    let (tx_out, rx_out) = tokio::sync::mpsc::channel::<Bytes>(IN_FLIGHT_OUT);
    let keys = keys.to_vec();
    let recipients = recipient_keys.clone();

    let mut reader = ChannelReader::new(rx_in);
    let mut writer = ChannelWriter::new(tx_out);

    let join = tokio::task::spawn_blocking(move || {
        reencrypt(&keys, &recipients, &mut reader, &mut writer, trim)
    });

    let read_task = tokio::spawn(copy_async_read_to_tx(read, tx_in));
    let write_task = tokio::spawn(copy_rx_to_async_write(write, rx_out));

    join.await.map_err(|e| Crypt4GHError::Other(e.into()))??;
    read_task
        .await
        .map_err(|e| Crypt4GHError::Other(e.into()))??;
    write_task
        .await
        .map_err(|e| Crypt4GHError::Other(e.into()))??;
    Ok(())
}

/// Sync Read that reads from a channel (for use inside spawn_blocking). Exported for proxy pipeline.
pub(crate) struct ChannelReader {
    receiver: tokio::sync::mpsc::Receiver<Bytes>,
    current: std::io::Cursor<Bytes>,
}

impl ChannelReader {
    pub(crate) fn new(receiver: tokio::sync::mpsc::Receiver<Bytes>) -> Self {
        Self {
            receiver,
            current: std::io::Cursor::new(Bytes::new()),
        }
    }
}

impl std::io::Read for ChannelReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.current.position() as usize >= self.current.get_ref().len() {
            match self.receiver.blocking_recv() {
                Some(chunk) => self.current = std::io::Cursor::new(chunk),
                None => return Ok(0),
            }
        }
        std::io::Read::read(&mut self.current, buf)
    }
}

/// Sync Write that sends to a channel. Exported for proxy pipeline.
pub(crate) struct ChannelWriter {
    sender: tokio::sync::mpsc::Sender<Bytes>,
    buffer: Vec<u8>,
}

impl Drop for ChannelWriter {
    fn drop(&mut self) {
        // crypt4gh's encrypt/decrypt implementations may not call `flush()` on the
        // provided Write. Drop runs on the spawn_blocking thread, so blocking_send is safe.
        if !self.buffer.is_empty() {
            let chunk = std::mem::take(&mut self.buffer);
            let _ = self.sender.blocking_send(Bytes::from(chunk));
        }
    }
}

impl ChannelWriter {
    pub(crate) fn new(sender: tokio::sync::mpsc::Sender<Bytes>) -> Self {
        Self {
            sender,
            buffer: Vec::with_capacity(STREAM_CHUNK),
        }
    }
}

impl std::io::Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        // The `crypt4gh` crate may not call `flush()` at the end of encrypt/decrypt.
        // Forward each write immediately; blocking_send is used only on spawn_blocking.
        self.buffer.extend_from_slice(buf);
        let chunk = std::mem::take(&mut self.buffer);
        self.sender
            .blocking_send(Bytes::from(chunk))
            .map_err(|_| std::io::ErrorKind::BrokenPipe)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Re-encrypt in-memory (for key exchange: small payload or header-only).
pub fn reencrypt_bytes(
    keys: &[C4ghKeys],
    recipient_keys: &HashSet<C4ghKeys>,
    input: Bytes,
    trim: bool,
) -> std::result::Result<Bytes, crypt4gh::error::Crypt4GHError> {
    let mut reader = std::io::Cursor::new(input);
    let mut writer = Vec::new();
    reencrypt(keys, recipient_keys, &mut reader, &mut writer, trim)?;
    Ok(Bytes::from(writer))
}

/// Reads the plaintext of a Crypt4GH file without writing it anywhere.
///
/// Decryption runs on its own thread and feeds an OS pipe. At end of data the
/// reader reports whether decryption succeeded: a failed tag check or a wrong key
/// is an `io::Error` on the final `read`, so a caller that reads to the end
/// cannot mistake a truncated stream for the whole file.
pub struct DecryptingReader {
    pipe: std::io::PipeReader,
    worker: Option<std::thread::JoinHandle<std::result::Result<(), String>>>,
}

impl DecryptingReader {
    /// Open `path` and decrypt it with `keys` (the node secret key).
    pub fn open(path: &Path, keys: Vec<C4ghKeys>) -> Result<Self> {
        let mut file = std::fs::File::open(path).map_err(Crypt4GHError::Io)?;
        let (pipe, mut writer) = std::io::pipe().map_err(Crypt4GHError::Io)?;
        let worker = std::thread::Builder::new()
            .name("crypt4gh-decrypt".into())
            .spawn(move || {
                decrypt(&keys, &mut file, &mut writer, 0, None, &None).map_err(|e| e.to_string())
            })
            .map_err(Crypt4GHError::Io)?;
        Ok(Self {
            pipe,
            worker: Some(worker),
        })
    }
}

/// The upstream error, rendered short enough to log.
///
/// `crypt4gh`'s own Display prints the offending block with `{:?}` -- `#[error("Could not
/// decrypt block: {0:?}, {1:?}")]` -- so one failed 64 KiB segment rendered about 290 kB
/// of decimal numbers, and every decryption failure wrote that to the log. The bytes say
/// nothing a reader can act on: which segment failed and why is in the variant name.
/// Found 2026-12-28 while flipping a bit in a stored object.
fn brief_error(full: &str) -> String {
    const MAX: usize = 200;
    match full.char_indices().nth(MAX) {
        None => full.to_string(),
        Some((cut, _)) => format!("{}… ({} more characters)", &full[..cut], full.len() - cut),
    }
}

impl std::io::Read for DecryptingReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = std::io::Read::read(&mut self.pipe, buf)?;
        if n == 0 && !buf.is_empty() {
            if let Some(worker) = self.worker.take() {
                return match worker.join() {
                    Ok(Ok(())) => Ok(0),
                    Ok(Err(e)) => Err(std::io::Error::other(format!(
                        "crypt4gh decrypt: {}",
                        brief_error(&e)
                    ))),
                    Err(_) => Err(std::io::Error::other("crypt4gh decrypt thread panicked")),
                };
            }
        }
        Ok(n)
    }
}

/// [`ferrum_core::PlaintextOpener`] backed by the node key directory: opens a stored
/// Crypt4GH object as plaintext (tags checked) for integrity checks.
pub struct NodeKeyOpener {
    key_dir: std::path::PathBuf,
    master_key_id: String,
}

impl NodeKeyOpener {
    pub fn new(key_dir: impl Into<std::path::PathBuf>, master_key_id: impl Into<String>) -> Self {
        Self {
            key_dir: key_dir.into(),
            master_key_id: master_key_id.into(),
        }
    }
}

impl ferrum_core::PlaintextOpener for NodeKeyOpener {
    fn open(
        &self,
        path: &Path,
        key_id: Option<&str>,
    ) -> std::io::Result<Box<dyn std::io::Read + Send>> {
        let key_id = key_id.unwrap_or(&self.master_key_id);
        let key_id = require_key_id(key_id).map_err(|e| std::io::Error::other(e.to_string()))?;
        let sec = self.key_dir.join(format!("{key_id}.sec"));
        let privkey = get_private_key(sec, Ok(String::new()))
            .map_err(|e| std::io::Error::other(format!("Crypt4GH key '{key_id}': {e}")))?;
        let keys = C4ghKeys {
            method: 0,
            privkey,
            recipient_pubkey: vec![],
        };
        let reader = DecryptingReader::open(path, vec![keys])
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        Ok(Box::new(reader))
    }
}

/// [`ferrum_core::HubRewrap`]: re-wraps an object encrypted for this node so that the
/// hub's key opens it. Only the header is rewritten (`crypt4gh::reencrypt`, trimmed to
/// the hub as sole recipient); the body is copied unchanged.
pub struct HubRewrapper {
    node_key_dir: std::path::PathBuf,
    node_master_key_id: String,
    hub_recipient: std::collections::HashSet<C4ghKeys>,
    hub_key_id: String,
    hub_public_key: Vec<u8>,
}

impl HubRewrapper {
    pub fn new(
        node_key_dir: impl Into<std::path::PathBuf>,
        node_master_key_id: impl Into<String>,
        hub_public_key: &[u8],
        hub_key_id: impl Into<String>,
    ) -> Result<Self> {
        if hub_public_key.len() != 32 {
            return Err(Crypt4GHError::KeyError(format!(
                "hub public key must be 32 bytes, got {}",
                hub_public_key.len()
            )));
        }
        let mut hub_recipient = HashSet::new();
        hub_recipient.insert(recipient_keys_from_pubkey(hub_public_key));
        Ok(Self {
            node_key_dir: node_key_dir.into(),
            node_master_key_id: node_master_key_id.into(),
            hub_recipient,
            hub_key_id: hub_key_id.into(),
            hub_public_key: hub_public_key.to_vec(),
        })
    }

    /// SHA-256 of the hub's raw public key, hex: compare with the hub's
    /// `fingerprint_sha256` before trusting a fetched key.
    pub fn hub_fingerprint(&self) -> String {
        use sha2::Digest;
        hex::encode(sha2::Sha256::digest(&self.hub_public_key))
    }
}

impl ferrum_core::HubRewrap for HubRewrapper {
    fn hub_key_id(&self) -> &str {
        &self.hub_key_id
    }

    fn rewrap(&self, src: &Path, key_id: Option<&str>, dest: &Path) -> std::io::Result<()> {
        let key_id = key_id.unwrap_or(&self.node_master_key_id);
        let key_id = require_key_id(key_id).map_err(|e| std::io::Error::other(e.to_string()))?;
        let sec = self.node_key_dir.join(format!("{key_id}.sec"));
        let privkey = get_private_key(sec, Ok(String::new()))
            .map_err(|e| std::io::Error::other(format!("Crypt4GH key '{key_id}': {e}")))?;
        let node = vec![C4ghKeys {
            method: 0,
            privkey,
            recipient_pubkey: vec![],
        }];
        let mut reader = std::io::BufReader::new(std::fs::File::open(src)?);
        let mut writer = std::io::BufWriter::new(std::fs::File::create(dest)?);
        reencrypt(&node, &self.hub_recipient, &mut reader, &mut writer, true)
            .map_err(|e| std::io::Error::other(format!("re-wrap for hub: {e}")))?;
        let file = writer.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()
    }
}

/// Parse a hub public key given as base64 (32 raw bytes, or the content of a Crypt4GH
/// / OpenSSH `.pub` file) or as a path to such a file. Returns the 32 raw bytes.
pub fn parse_hub_public_key(value: &str) -> Result<Vec<u8>> {
    use base64::Engine;
    let value = value.trim();
    let path = Path::new(value);
    if path.is_file() {
        return get_public_key(path.to_path_buf()).map_err(Crypt4GHError::Crypto);
    }
    let raw = base64::engine::general_purpose::STANDARD
        .decode(value)
        .map_err(|e| {
            Crypt4GHError::KeyError(format!("hub public key is neither a file nor base64: {e}"))
        })?;
    if raw.len() == 32 {
        return Ok(raw);
    }
    // Base64 of a whole .pub file.
    let tmp = tempfile::NamedTempFile::new().map_err(Crypt4GHError::Io)?;
    std::fs::write(tmp.path(), &raw).map_err(Crypt4GHError::Io)?;
    get_public_key(tmp.path().to_path_buf()).map_err(Crypt4GHError::Crypto)
}

#[cfg(test)]
mod brief_error_tests {
    use super::brief_error;

    #[test]
    fn a_long_upstream_error_is_cut_and_says_so() {
        // What the upstream Display produces for a failed 64 KiB segment: the block as
        // decimal numbers. Roughly 290 kB reached the log for every decryption failure.
        let block = (0..65_536u32)
            .map(|i| (i % 251).to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let full = format!("Could not decrypt block: [{block}], [1, 2, 3]");
        assert!(full.len() > 200_000, "the fixture must be the big one");
        let short = brief_error(&full);
        assert!(short.len() < 400, "still {} characters", short.len());
        assert!(
            short.contains("Could not decrypt block"),
            "the cause survives"
        );
        assert!(short.contains("more characters"), "and the cut is stated");
    }

    #[test]
    fn a_short_error_is_passed_through_unchanged() {
        // Cutting everything would hide the errors worth reading.
        let full = "No header packet could be decrypted";
        assert_eq!(brief_error(full), full);
    }

    #[test]
    fn it_does_not_split_a_character_in_half() {
        let full = "ä".repeat(500);
        let short = brief_error(&full);
        assert!(short.starts_with(&"ä".repeat(200)));
    }
}
