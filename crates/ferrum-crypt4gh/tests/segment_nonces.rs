// SPDX-License-Identifier: Apache-2.0
//! Every Crypt4GH data segment must carry its own random nonce (GA4GH Crypt4GH
//! spec, section 3.3). Reusing one nonce under the session key breaks
//! ChaCha20-Poly1305: the XOR of two plaintext segments leaks and segments can
//! be forged.

use ferrum_crypt4gh::{recipient_keys_from_pubkey, stream_decrypt, stream_encrypt, C4ghKeys};
use std::collections::HashSet;
use std::path::PathBuf;
use tokio::fs;

const SEGMENT: usize = 65_536;
const CIPHER_SEGMENT: usize = 12 + SEGMENT + 16;

/// Length of the header: magic(8) + version(4) + packet count(4) + packets.
fn header_len(c4gh: &[u8]) -> usize {
    assert_eq!(&c4gh[..8], b"crypt4gh");
    let count = u32::from_le_bytes(c4gh[12..16].try_into().unwrap()) as usize;
    let mut pos = 16;
    for _ in 0..count {
        let len = u32::from_le_bytes(c4gh[pos..pos + 4].try_into().unwrap()) as usize;
        pos += len;
    }
    pos
}

fn segment_nonces(c4gh: &[u8]) -> Vec<[u8; 12]> {
    c4gh[header_len(c4gh)..]
        .chunks(CIPHER_SEGMENT)
        .map(|seg| seg[..12].try_into().unwrap())
        .collect()
}

fn temp_path(name: &str) -> PathBuf {
    let pid = std::process::id();
    std::env::temp_dir().join(format!("ferrum-c4gh-{name}-{pid}"))
}

#[tokio::test]
async fn every_segment_has_its_own_nonce() {
    let root = temp_path("nonce");
    fs::create_dir_all(&root).await.unwrap();
    let skpk = crypt4gh::keys::generate_private_key().expect("generate key");
    let (sk, pk) = skpk.split_at(32);
    let mut recipients = HashSet::new();
    recipients.insert(recipient_keys_from_pubkey(pk));
    let dec_key = C4ghKeys {
        method: 0,
        privkey: sk.to_vec(),
        recipient_pubkey: pk.to_vec(),
    };

    // 5 full segments and a partial one.
    let plaintext: Vec<u8> = (0..(5 * SEGMENT + 1234)).map(|i| (i % 251) as u8).collect();
    let (plain, enc, out) = (root.join("p"), root.join("e"), root.join("o"));
    fs::write(&plain, &plaintext).await.unwrap();
    stream_encrypt(
        &recipients,
        fs::File::open(&plain).await.unwrap(),
        fs::File::create(&enc).await.unwrap(),
    )
    .await
    .unwrap();
    let ciphertext = fs::read(&enc).await.unwrap();

    let nonces = segment_nonces(&ciphertext);
    assert_eq!(nonces.len(), 6);
    let distinct: HashSet<_> = nonces.iter().collect();
    assert_eq!(
        distinct.len(),
        nonces.len(),
        "segment nonces repeat: {nonces:02x?}"
    );

    stream_decrypt(
        &[dec_key],
        fs::File::open(&enc).await.unwrap(),
        fs::File::create(&out).await.unwrap(),
        None,
    )
    .await
    .unwrap();
    assert_eq!(fs::read(&out).await.unwrap(), plaintext);
    let _ = fs::remove_dir_all(root).await;
}
