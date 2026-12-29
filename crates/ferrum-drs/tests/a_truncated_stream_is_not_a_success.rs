// SPDX-License-Identifier: Apache-2.0
//! A stream that ends early must not look like a complete object.
//!
//! Found on 2026-12-28 by flipping one bit in a stored Crypt4GH object: the downloader
//! received 131,072 of 324,003 bytes and reported success. `/stream` sends its status
//! before the body, the producer runs in a detached task, and every item of the response
//! stream was mapped to `Ok` -- so a decryption failure merely dropped the sender, hyper
//! wrote the terminating chunk, and the caller kept a prefix believing it was the object.
//! A workflow would have analysed a truncated genome and reported a result.
//!
//! The fix is that the failure travels the same channel as the bytes, as an `Err`, so
//! hyper abandons the body and the client sees a truncated message. These tests hold both
//! halves: a corrupted object must fail for the client, and an intact one must still
//! arrive whole and correct. Either alone is worthless -- a door that refuses everyone
//! satisfies the first, and the old behaviour satisfied the second.

use axum::body::to_bytes;
use ferrum_core::FerrumPool;
use ferrum_crypt4gh::{encrypt_bytes_for_pubkey, generate_keypair, KeyStore, LocalKeyStore};
use ferrum_drs::handlers::get_object_stream;
use ferrum_drs::state::AppState;
use ferrum_storage::{LocalStorage, ObjectStorage};
use http::{Method, Request, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;

/// Large enough that bytes reach the client before the failure, as in the report: a
/// payload of a few bytes would fail before the first chunk and prove less.
fn payload() -> Vec<u8> {
    (0..320_000u32).map(|i| (i % 251) as u8).collect()
}

/// `corrupt` flips one bit in the stored ciphertext, past the header, where a data
/// segment's MAC will catch it mid-stream rather than at the start.
async fn app_with_object(corrupt: bool) -> (axum::Router, tempfile::TempDir, Vec<u8>) {
    std::env::set_var("FERRUM_AUTH__REQUIRE_AUTH", "false");
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .expect("pool");
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .expect("migrate");
    ferrum_core::migrate::run_shared_migrations(&FerrumPool::Sqlite(pool.clone()))
        .await
        .expect("shared migrations");
    let fp = FerrumPool::Sqlite(pool);
    let repo = Arc::new(ferrum_drs::repo::DrsRepo::new(
        fp.clone(),
        "localhost".into(),
    ));

    let tmp = tempfile::tempdir().unwrap();
    let keys = tmp.path().join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    generate_keypair(&keys.join("node.sec"), &keys.join("node.pub"), None).unwrap();
    let store = LocalKeyStore::new(&keys);
    let node_pk = store
        .get_public_key_bytes("node")
        .await
        .unwrap()
        .expect("node pub");

    let plain = payload();
    let mut ciphertext = encrypt_bytes_for_pubkey(&node_pk, &plain).unwrap();
    if corrupt {
        // Well past the Crypt4GH header, inside the second data segment.
        let at = ciphertext.len() / 2;
        ciphertext[at] ^= 0b0000_0001;
    }

    let storage = Arc::new(LocalStorage::new(tmp.path()).expect("storage"));
    storage.put_bytes("drs/enc1", &ciphertext).await.unwrap();
    repo.create_object_with_id(
        &ferrum_drs::types::CreateObjectRequest {
            name: Some("enc".into()),
            description: None,
            mime_type: Some("application/octet-stream".into()),
            // As ingest records it: the plaintext size. With the ciphertext size here, this test
            // stayed green while every full download of an ingested object was refused.
            size: plain.len() as i64,
            checksums: vec![],
            aliases: None,
            storage_backend: "local".into(),
            storage_key: "drs/enc1".into(),
            is_encrypted: Some(true),
            crypt4gh_key_id: None,
            workspace_id: None,
            ont_metrics: None,
            gisaid_metadata: None,
            metadata_ref: None,
        },
        Some("enc1".into()),
    )
    .await
    .unwrap();

    let state = AppState {
        storage: Some(storage),
        crypt4gh_key_dir: Some(keys),
        crypt4gh_decrypt_stream: true,
        ..AppState::for_tests(repo)
    };
    let router = axum::Router::new()
        .route(
            "/objects/:object_id/stream",
            axum::routing::get(get_object_stream),
        )
        .with_state(Arc::new(state));
    (router, tmp, plain)
}

async fn stream_it(router: axum::Router) -> (StatusCode, Result<Vec<u8>, String>) {
    let req = Request::builder()
        .method(Method::GET)
        .uri("/objects/enc1/stream")
        .body(axum::body::Body::empty())
        .unwrap();
    let resp = router.oneshot(req).await.unwrap();
    let status = resp.status();
    let body = to_bytes(resp.into_body(), 64 << 20)
        .await
        .map(|b| b.to_vec())
        .map_err(|e| e.to_string());
    (status, body)
}

#[tokio::test]
async fn a_corrupted_object_fails_for_the_client_instead_of_ending_quietly() {
    let (router, _tmp, plain) = app_with_object(true).await;
    let (status, body) = stream_it(router).await;

    // The status is sent before the first byte, so it is still 200. That is HTTP, not a
    // bug -- what matters is that the BODY does not end as though it were complete.
    assert_eq!(status, StatusCode::OK);
    match body {
        Err(_) => {}
        Ok(bytes) => panic!(
            "a corrupted object streamed {} of {} bytes and the body ended cleanly: a \
             caller cannot tell this from the whole object",
            bytes.len(),
            plain.len()
        ),
    }
}

#[tokio::test]
async fn an_intact_object_still_arrives_whole() {
    // Without this, refusing every stream would pass the test above.
    let (router, _tmp, plain) = app_with_object(false).await;
    let (status, body) = stream_it(router).await;
    assert_eq!(status, StatusCode::OK);
    let bytes = body.expect("an intact object must stream to the end");
    assert_eq!(
        bytes.len(),
        plain.len(),
        "an intact object must arrive with every byte"
    );
    assert_eq!(bytes, plain, "and with the right bytes");
}
