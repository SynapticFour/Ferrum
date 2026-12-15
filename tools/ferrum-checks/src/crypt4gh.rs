// SPDX-License-Identifier: Apache-2.0
//! Crypt4GH re-wrap on DRS delivery (Ferrum-only, ADR-042).
//!
//! Ferrum re-encrypts the Crypt4GH header for the key a client sends in
//! `X-Crypt4GH-Public-Key`. Crypt4GH is a GA4GH file format; delivering it re-wrapped
//! through DRS is not part of a released GA4GH specification, so this check lives here
//! and not in HelixTest. It moved from HelixTest `crypt4gh_ferrum_http.rs`.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use crypt4gh::{keys, Keys};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Cursor;
use std::path::PathBuf;

/// Inputs for the `crypt4gh` suite.
#[derive(Debug, Clone)]
pub struct Crypt4ghOptions {
    /// Encrypted-at-rest DRS object to fetch.
    pub object_id: String,
    /// Client Crypt4GH secret key (the bytes come back encrypted for it).
    pub secret_key: PathBuf,
    pub passphrase: String,
    /// Optional base64 public key; derived from the secret key when absent.
    pub public_key_b64: Option<String>,
    /// URL that serves the plaintext of the same object. Defaults to the Ferrum DRS
    /// stream (`/api/v1/drs/objects/{id}/stream`), which decrypts on the node when
    /// `crypt4gh_decrypt_stream` is on.
    pub plain_url: Option<String>,
}

pub const HEADER: &str = "X-Crypt4GH-Public-Key";
const MAX_BYTES: usize = 8 * 1024 * 1024;

pub fn load_secret_key(opts: &Crypt4ghOptions) -> Result<Vec<u8>, String> {
    if !opts.secret_key.is_file() {
        return Err(format!(
            "Crypt4GH client secret key not found at {}",
            opts.secret_key.display()
        ));
    }
    keys::get_private_key(opts.secret_key.clone(), Ok(opts.passphrase.clone()))
        .map_err(|e| format!("load Crypt4GH client key: {e}"))
}

pub fn public_key_b64(opts: &Crypt4ghOptions, secret: &[u8]) -> Result<String, String> {
    if let Some(b64) = opts.public_key_b64.as_deref().map(str::trim) {
        if !b64.is_empty() {
            return Ok(b64.to_string());
        }
    }
    let pk = if secret.len() >= 64 {
        secret[32..64].to_vec()
    } else if secret.len() >= 32 {
        keys::get_public_key_from_private_key(&secret[..32])
            .map_err(|e| format!("derive public key: {e}"))?
    } else {
        return Err("client secret key too short".into());
    };
    Ok(STANDARD.encode(pk))
}

/// First access URL of a DRS object, preferring one whose type mentions crypt4gh.
pub fn pick_access_url(drs_object: &Value) -> Result<String, String> {
    let methods = drs_object
        .get("access_methods")
        .and_then(Value::as_array)
        .ok_or("DRS object has no access_methods")?;
    let mut fallback = None;
    for m in methods {
        let Some(url) = m
            .get("access_url")
            .and_then(|a| a.get("url").or(Some(a)))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let typ = m.get("type").and_then(Value::as_str).unwrap_or("");
        if typ.to_ascii_lowercase().contains("crypt4gh") {
            return Ok(url.to_string());
        }
        fallback.get_or_insert_with(|| url.to_string());
    }
    fallback.ok_or_else(|| "no access_methods[].access_url in DRS object".to_string())
}

/// DRS access returns JSON `{ "url": … }`; one follow reaches the bytes.
pub fn access_json_url(body: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let url = v.get("url")?.as_str()?.trim();
    (url.starts_with("https://") || url.starts_with("http://")).then(|| url.to_string())
}

/// Gateway-own URLs (`…/ga4gh/drs/v1/…`, `…/api/v1/drs/…`) carry the node's public
/// DRS hostname, which may not resolve from where the checks run. Send them to `base`
/// instead; other URLs (for example presigned bucket URLs) stay as they are.
pub fn rebase_gateway_url(url: &str, base: &str) -> String {
    let Some(rest) = url.split_once("://").map(|(_, r)| r) else {
        return url.to_string();
    };
    let path = rest.find('/').map(|i| &rest[i..]).unwrap_or("");
    if path.starts_with("/ga4gh/drs/v1/") || path.starts_with("/api/v1/drs/") {
        format!("{}{}", base.trim_end_matches('/'), path)
    } else {
        url.to_string()
    }
}

pub fn is_crypt4gh(body: &[u8]) -> bool {
    body.starts_with(b"crypt4gh")
}

pub fn decrypt(ciphertext: &[u8], secret: &[u8]) -> Result<Vec<u8>, String> {
    let keys = vec![Keys {
        method: 0,
        privkey: secret.to_vec(),
        recipient_pubkey: vec![],
    }];
    let mut out = Vec::new();
    crypt4gh::decrypt(
        &keys,
        &mut Cursor::new(ciphertext),
        &mut out,
        0,
        None,
        &None,
    )
    .map_err(|e| format!("Crypt4GH decrypt: {e}"))?;
    Ok(out)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// SHA-256 of the plaintext as DRS lists it (`sha-256` or `sha256`).
pub fn drs_sha256(drs_object: &Value) -> Option<String> {
    drs_object
        .get("checksums")?
        .as_array()?
        .iter()
        .find(|c| {
            c.get("type").and_then(Value::as_str).is_some_and(|t| {
                t.eq_ignore_ascii_case("sha-256") || t.eq_ignore_ascii_case("sha256")
            })
        })?
        .get("checksum")?
        .as_str()
        .map(str::to_string)
}

/// Read a response body, refusing anything over 8 MiB (test objects are small).
pub async fn body_capped(resp: reqwest::Response) -> Result<Vec<u8>, String> {
    if resp
        .content_length()
        .is_some_and(|n| n as usize > MAX_BYTES)
    {
        return Err(format!("response larger than {MAX_BYTES} bytes"));
    }
    let b = resp.bytes().await.map_err(|e| e.to_string())?;
    if b.len() > MAX_BYTES {
        return Err(format!("response larger than {MAX_BYTES} bytes"));
    }
    Ok(b.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_json_follows_one_http_url() {
        assert_eq!(
            access_json_url(br#"{"url":" https://h/api/v1/drs/objects/x/stream "}"#).as_deref(),
            Some("https://h/api/v1/drs/objects/x/stream")
        );
        assert!(access_json_url(b"crypt4gh\x01\x00").is_none());
        assert!(access_json_url(br#"{"url":"file:///tmp/x"}"#).is_none());
    }

    #[test]
    fn gateway_urls_go_to_base() {
        assert_eq!(
            rebase_gateway_url(
                "https://localhost/ga4gh/drs/v1/objects/a/access/b",
                "http://127.0.0.1:8080/"
            ),
            "http://127.0.0.1:8080/ga4gh/drs/v1/objects/a/access/b"
        );
        assert_eq!(
            rebase_gateway_url(
                "https://node.example/api/v1/drs/objects/a/stream?x=1",
                "http://gw"
            ),
            "http://gw/api/v1/drs/objects/a/stream?x=1"
        );
        assert_eq!(
            rebase_gateway_url("https://bucket.s3.example/key?sig=1", "http://gw"),
            "https://bucket.s3.example/key?sig=1"
        );
    }

    #[test]
    fn picks_crypt4gh_access_method_first() {
        let obj = serde_json::json!({"access_methods": [
            {"type": "https", "access_url": {"url": "https://h/a"}},
            {"type": "crypt4gh", "access_url": {"url": "https://h/b"}}
        ]});
        assert_eq!(pick_access_url(&obj).unwrap(), "https://h/b");
    }

    #[test]
    fn reads_drs_sha256_in_either_spelling() {
        let obj = serde_json::json!({"checksums": [{"type": "sha-256", "checksum": "ab"}]});
        assert_eq!(drs_sha256(&obj).as_deref(), Some("ab"));
    }

    /// Load a passphrase-protected key and decrypt a body encrypted for it.
    #[test]
    fn decrypts_a_body_for_the_client_key() {
        let dir = std::env::temp_dir().join(format!("ferrum-checks-c4gh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (sk, pk) = (dir.join("client.sec"), dir.join("client.pub"));
        keys::generate_keys(sk.clone(), pk.clone(), Ok("pass".into()), None).unwrap();
        let opts = Crypt4ghOptions {
            object_id: "x".into(),
            secret_key: sk.clone(),
            passphrase: "pass".into(),
            public_key_b64: None,
            plain_url: None,
        };
        let secret = load_secret_key(&opts).unwrap();
        assert!(load_secret_key(&Crypt4ghOptions {
            passphrase: "wrong".into(),
            ..opts.clone()
        })
        .is_err());
        assert!(!public_key_b64(&opts, &secret).unwrap().is_empty());

        let plaintext = b"ferrum-checks crypt4gh body".to_vec();
        let recipients = std::collections::HashSet::from([Keys {
            method: 0,
            privkey: keys::generate_private_key().unwrap()[..32].to_vec(),
            recipient_pubkey: keys::get_public_key(pk).unwrap(),
        }]);
        let mut ct = Vec::new();
        crypt4gh::encrypt(&recipients, &mut &plaintext[..], &mut ct, 0, None).unwrap();
        assert!(is_crypt4gh(&ct));
        assert_eq!(decrypt(&ct, &secret).unwrap(), plaintext);
        let _ = std::fs::remove_dir_all(dir);
    }
}
