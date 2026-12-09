// SPDX-License-Identifier: Apache-2.0
//! Random access to the plaintext of a Crypt4GH file.
//!
//! A Crypt4GH body is a sequence of independent segments: 12-byte nonce, up to
//! 64 KiB of ciphertext, 16-byte tag. Plaintext bytes `a..=b` therefore live in
//! segments `a / 64Ki ..= b / 64Ki`, and only those need to be read and decrypted.
//! [`SegmentLayout`] holds what that mapping needs: header length, session keys and
//! sizes. Files with an edit list (a server-side cut of the plaintext) are refused;
//! Ferrum never writes one.

use crate::error::{Crypt4GHError, Result};
use crate::C4ghKeys;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};

/// Plaintext bytes per segment.
pub const SEGMENT_SIZE: u64 = 65_536;
/// Bytes a segment adds: nonce (12) and Poly1305 tag (16).
pub const SEGMENT_OVERHEAD: u64 = 28;
/// Ciphertext bytes of a full segment.
pub const CIPHER_SEGMENT_SIZE: u64 = SEGMENT_SIZE + SEGMENT_OVERHEAD;

/// Where the plaintext of one Crypt4GH file lives in its ciphertext.
#[derive(Clone)]
pub struct SegmentLayout {
    header_len: u64,
    cipher_size: u64,
    session_keys: Vec<Vec<u8>>,
}

impl std::fmt::Debug for SegmentLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SegmentLayout")
            .field("header_len", &self.header_len)
            .field("cipher_size", &self.cipher_size)
            .field("session_keys", &self.session_keys.len())
            .finish()
    }
}

impl SegmentLayout {
    /// Parse the header at the start of `head` (the first bytes of the file; the
    /// header must fit) and open it with `keys`. `cipher_size` is the file size.
    pub fn from_header(head: &[u8], cipher_size: u64, keys: &[C4ghKeys]) -> Result<Self> {
        let header_len = header_length(head)?;
        if header_len as u64 > cipher_size {
            return Err(bad("header is longer than the file"));
        }
        let count = u32::from_le_bytes(head[12..16].try_into().expect("checked")) as usize;
        let mut packets = Vec::with_capacity(count);
        let mut pos = 16usize;
        for _ in 0..count {
            let len = u32::from_le_bytes(head[pos..pos + 4].try_into().expect("checked")) as usize;
            packets.push(head[pos + 4..pos + len].to_vec());
            pos += len;
        }
        let decrypted = crypt4gh::header::deconstruct_header_body(packets, keys, &None)
            .map_err(Crypt4GHError::Crypto)?;
        if decrypted.edit_list_packet.is_some() {
            return Err(bad(
                "Crypt4GH edit lists are not supported for ranged reads",
            ));
        }
        if decrypted.data_enc_packets.is_empty() {
            return Err(bad("no session key in the header for this node key"));
        }
        let layout = Self {
            header_len: header_len as u64,
            cipher_size,
            session_keys: decrypted.data_enc_packets,
        };
        // A body that ends in a partial nonce+tag is not a Crypt4GH file.
        let rest = layout.body_len() % CIPHER_SEGMENT_SIZE;
        if rest != 0 && rest <= SEGMENT_OVERHEAD {
            return Err(bad("truncated last segment"));
        }
        Ok(layout)
    }

    /// Bytes of the header.
    pub fn header_len(&self) -> u64 {
        self.header_len
    }

    fn body_len(&self) -> u64 {
        self.cipher_size - self.header_len
    }

    /// Plaintext size of the file.
    pub fn plaintext_size(&self) -> u64 {
        let body = self.body_len();
        let full = body / CIPHER_SEGMENT_SIZE;
        let rest = body % CIPHER_SEGMENT_SIZE;
        full * SEGMENT_SIZE + rest.saturating_sub(SEGMENT_OVERHEAD)
    }

    /// Ciphertext byte range (inclusive) holding segments `first..=last`.
    pub fn cipher_range(&self, first: u64, last: u64) -> (u64, u64) {
        let start = self.header_len + first * CIPHER_SEGMENT_SIZE;
        let end = (self.header_len + (last + 1) * CIPHER_SEGMENT_SIZE).min(self.cipher_size) - 1;
        (start, end)
    }

    /// Segment numbers holding plaintext bytes `start..=end`.
    pub fn segments_for(&self, start: u64, end: u64) -> Result<(u64, u64)> {
        let size = self.plaintext_size();
        if start > end || end >= size {
            return Err(bad(&format!(
                "plaintext range {start}-{end} outside 0-{}",
                size.saturating_sub(1)
            )));
        }
        Ok((start / SEGMENT_SIZE, end / SEGMENT_SIZE))
    }

    /// Decrypt the ciphertext of segments starting at `first` (as returned for
    /// [`Self::cipher_range`]) and return plaintext bytes `start..=end` of the file.
    /// Every segment's tag is checked.
    pub fn decrypt_range(
        &self,
        first: u64,
        cipher: &[u8],
        start: u64,
        end: u64,
    ) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity((end - start + 1) as usize);
        for (i, seg) in cipher.chunks(CIPHER_SEGMENT_SIZE as usize).enumerate() {
            let plain = self.decrypt_segment(seg)?;
            let seg_start = (first + i as u64) * SEGMENT_SIZE;
            let seg_end = seg_start + plain.len() as u64; // exclusive
            let from = start.max(seg_start);
            let to = (end + 1).min(seg_end);
            if from < to {
                out.extend_from_slice(
                    &plain[(from - seg_start) as usize..(to - seg_start) as usize],
                );
            }
        }
        if out.len() as u64 != end - start + 1 {
            return Err(bad("ciphertext shorter than the requested range"));
        }
        Ok(out)
    }

    fn decrypt_segment(&self, seg: &[u8]) -> Result<Vec<u8>> {
        if seg.len() as u64 <= SEGMENT_OVERHEAD {
            return Err(bad("segment too short"));
        }
        let (nonce, data) = seg.split_at(12);
        let nonce = Nonce::from_slice(nonce);
        self.session_keys
            .iter()
            .find_map(|k| {
                ChaCha20Poly1305::new(Key::from_slice(k))
                    .decrypt(nonce, data)
                    .ok()
            })
            .ok_or_else(|| bad("segment failed authentication"))
    }
}

/// Header length from the first bytes of a Crypt4GH file (magic, version, packets).
pub fn header_length(head: &[u8]) -> Result<usize> {
    if head.len() < 16 || &head[..8] != b"crypt4gh" {
        return Err(bad("not a Crypt4GH file"));
    }
    let count = u32::from_le_bytes(head[12..16].try_into().expect("len checked")) as usize;
    let mut pos = 16usize;
    for _ in 0..count {
        let len_bytes = head
            .get(pos..pos + 4)
            .ok_or_else(|| bad("header longer than the bytes read"))?;
        let len = u32::from_le_bytes(len_bytes.try_into().expect("4 bytes")) as usize;
        if len < 4 {
            return Err(bad("invalid header packet length"));
        }
        pos = pos
            .checked_add(len)
            .filter(|p| *p <= head.len())
            .ok_or_else(|| bad("header longer than the bytes read"))?;
    }
    Ok(pos)
}

fn bad(msg: &str) -> Crypt4GHError {
    Crypt4GHError::Other(anyhow::anyhow!("crypt4gh: {msg}"))
}
