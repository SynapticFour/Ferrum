// SPDX-License-Identifier: Apache-2.0
//! Download rewrap stays on /stream. A missing client key still returns plaintext.

use axum::body::to_bytes;
use base64::Engine;
use ferrum_core::FerrumPool;
use ferrum_crypt4gh::{
    encrypt_bytes_for_pubkey, generate_keypair, stream_decrypt, KeyStore, LocalKeyStore,
};
use ferrum_drs::handlers::get_object_stream;
use ferrum_drs::state::AppState;
use ferrum_storage::{BandwidthMonitor, LocalStorage, ObjectStorage};
use http::{Method, Request, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;

const PAYLOAD: &[u8] = b"ferrum crypt4gh download rewrap payload";

async fn encrypted_app() -> (AppState, tempfile::TempDir, String) {
    std::env::set_var("FERRUM_AUTH__REQUIRE_AUTH", "false");
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .expect("pool");
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .expect("migrate");
    ferrum_core::migrate::run_shared_migrations(&ferrum_core::FerrumPool::Sqlite(pool.clone()))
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
    generate_keypair(&keys.join("client.sec"), &keys.join("client.pub"), None).unwrap();
    let store = LocalKeyStore::new(&keys);
    let node_pk = store
        .get_public_key_bytes("node")
        .await
        .unwrap()
        .expect("node pub");
    let ciphertext = encrypt_bytes_for_pubkey(&node_pk, PAYLOAD).unwrap();
    let storage = Arc::new(LocalStorage::new(tmp.path()).expect("storage"));
    storage.put_bytes("drs/enc1", &ciphertext).await.unwrap();
    repo.create_object_with_id(
        &ferrum_drs::types::CreateObjectRequest {
            name: Some("enc".into()),
            description: None,
            mime_type: Some("application/octet-stream".into()),
            size: ciphertext.len() as i64,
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
    let client_pk = store
        .get_public_key_bytes("client")
        .await
        .unwrap()
        .expect("client pub");
    let header = base64::engine::general_purpose::STANDARD.encode(client_pk);
    let bw = Arc::new(BandwidthMonitor::new(Default::default()));
    bw.inject_mock_bps(50_000_000);
    let state = AppState {
        repo,
        storage: Some(storage),
        s3_presigner: None,
        provenance_store: None,
        crypt4gh_key_dir: Some(keys),
        crypt4gh_master_key_id: "node".into(),
        crypt4gh_decrypt_stream: true,
        ingest: Default::default(),
        object_storage_backend: "local".into(),
        bandwidth: Some(bw),
        transfer_queue: None,
        residency_audit: None,
        denied_audit: None,
        background_gate: None,
        ingest_require_auth: false,
        require_passport_for_bytes: false,
        workflow_input_secret: None,
        metadata_store_enabled: false,
        pipeline: ferrum_core::PipelineConfig::default(),
        object_events: Default::default(),
        access_policies: Default::default(),
    };
    (state, tmp, header)
}

fn app(state: AppState) -> axum::Router {
    axum::Router::new()
        .route(
            "/objects/:object_id/stream",
            axum::routing::get(get_object_stream),
        )
        .with_state(Arc::new(state))
}

#[tokio::test]
async fn rewrap_header_is_decryptable_by_the_client_key_only() {
    let (state, tmp, header) = encrypted_app().await;
    let req = Request::builder()
        .method(Method::GET)
        .uri("/objects/enc1/stream")
        .header("x-crypt4gh-public-key", &header)
        .body(axum::body::Body::empty())
        .unwrap();
    let resp = app(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get("x-ferrum-drs-stream-path")
            .and_then(|v| v.to_str().ok()),
        Some("crypt4gh_rewrap")
    );
    let body = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    assert!(body.starts_with(b"crypt4gh"));
    let wrapped = tmp.path().join("wrapped.c4gh");
    let plain_path = tmp.path().join("plain.bin");
    tokio::fs::write(&wrapped, &body).await.unwrap();
    let store = LocalKeyStore::new(tmp.path().join("keys"));
    let keys = store
        .get_private_key("client")
        .await
        .unwrap()
        .expect("client sec");
    let input = tokio::fs::File::open(&wrapped).await.unwrap();
    let output = tokio::fs::File::create(&plain_path).await.unwrap();
    stream_decrypt(&keys, input, output, None)
        .await
        .expect("client decrypt");
    let plain = tokio::fs::read(&plain_path).await.unwrap();
    assert_eq!(plain, PAYLOAD);
    let node_keys = store
        .get_private_key("node")
        .await
        .unwrap()
        .expect("node sec");
    let node_out = tmp.path().join("node-out.bin");
    let node_in = tokio::fs::File::open(&wrapped).await.unwrap();
    let node_file = tokio::fs::File::create(&node_out).await.unwrap();
    let node_decrypt = stream_decrypt(&node_keys, node_in, node_file, None).await;
    assert!(
        node_decrypt.is_err(),
        "the download header is for the client key, not the node key"
    );
}

#[tokio::test]
async fn stream_without_client_key_stays_plaintext() {
    let (state, _tmp, _header) = encrypted_app().await;
    let req = Request::builder()
        .method(Method::GET)
        .uri("/objects/enc1/stream")
        .body(axum::body::Body::empty())
        .unwrap();
    let resp = app(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get("x-ferrum-drs-stream-path")
            .and_then(|v| v.to_str().ok()),
        Some("crypt4gh_decrypt")
    );
    let body = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(&body[..], PAYLOAD);
}

#[tokio::test]
async fn bad_client_key_does_not_return_plaintext() {
    let (state, _tmp, _header) = encrypted_app().await;
    let req = Request::builder()
        .method(Method::GET)
        .uri("/objects/enc1/stream")
        .header("x-crypt4gh-public-key", "not-a-key")
        .body(axum::body::Body::empty())
        .unwrap();
    let resp = app(state).oneshot(req).await.unwrap();
    assert_ne!(resp.status(), StatusCode::OK);
    let body = to_bytes(resp.into_body(), 64 * 1024).await.unwrap();
    assert!(!body.starts_with(b"crypt4gh"));
    assert_ne!(&body[..], PAYLOAD);
}

#[tokio::test]
async fn each_object_opens_with_the_server_key_stored_on_that_object() {
    std::env::set_var("FERRUM_AUTH__REQUIRE_AUTH", "false");
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .expect("pool");
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .expect("migrate");
    ferrum_core::migrate::run_shared_migrations(&ferrum_core::FerrumPool::Sqlite(pool.clone()))
        .await
        .expect("shared migrations");
    let repo = Arc::new(ferrum_drs::repo::DrsRepo::new(
        FerrumPool::Sqlite(pool),
        "localhost".into(),
    ));
    let tmp = tempfile::tempdir().unwrap();
    let keys = tmp.path().join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    for id in ["node", "batch-a", "batch-b"] {
        generate_keypair(
            &keys.join(format!("{id}.sec")),
            &keys.join(format!("{id}.pub")),
            None,
        )
        .unwrap();
    }
    let store = LocalKeyStore::new(&keys);
    let storage = Arc::new(LocalStorage::new(tmp.path()).expect("storage"));
    let payloads = [
        ("file-a", "batch-a", b"payload-a".as_slice()),
        ("file-b", "batch-b", b"payload-b".as_slice()),
    ];
    for (object_id, key_id, payload) in payloads {
        let pk = store.get_public_key_bytes(key_id).await.unwrap().unwrap();
        let ciphertext = encrypt_bytes_for_pubkey(&pk, payload).unwrap();
        storage
            .put_bytes(&format!("drs/{object_id}"), &ciphertext)
            .await
            .unwrap();
        repo.create_object_with_id(
            &ferrum_drs::types::CreateObjectRequest {
                name: Some(object_id.into()),
                description: None,
                mime_type: Some("application/octet-stream".into()),
                size: ciphertext.len() as i64,
                checksums: vec![],
                aliases: None,
                storage_backend: "local".into(),
                storage_key: format!("drs/{object_id}"),
                is_encrypted: Some(true),
                crypt4gh_key_id: Some(key_id.into()),
                workspace_id: None,
                ont_metrics: None,
                gisaid_metadata: None,
                metadata_ref: None,
            },
            Some(object_id.into()),
        )
        .await
        .unwrap();
    }
    let bw = Arc::new(BandwidthMonitor::new(Default::default()));
    bw.inject_mock_bps(50_000_000);
    let state = AppState {
        repo: repo.clone(),
        storage: Some(storage),
        s3_presigner: None,
        provenance_store: None,
        crypt4gh_key_dir: Some(keys),
        crypt4gh_master_key_id: "node".into(),
        crypt4gh_decrypt_stream: true,
        ingest: Default::default(),
        object_storage_backend: "local".into(),
        bandwidth: Some(bw),
        transfer_queue: None,
        residency_audit: None,
        denied_audit: None,
        background_gate: None,
        ingest_require_auth: false,
        require_passport_for_bytes: false,
        workflow_input_secret: None,
        metadata_store_enabled: false,
        pipeline: ferrum_core::PipelineConfig::default(),
        object_events: Default::default(),
        access_policies: Default::default(),
    };
    for (object_id, payload) in [("file-a", &b"payload-a"[..]), ("file-b", &b"payload-b"[..])] {
        let req = Request::builder()
            .method(Method::GET)
            .uri(format!("/objects/{object_id}/stream"))
            .body(axum::body::Body::empty())
            .unwrap();
        let resp = app(state.clone()).oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{object_id}");
        let body = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(&body[..], payload, "{object_id}");
    }
    repo.create_object_with_id(
        &ferrum_drs::types::CreateObjectRequest {
            name: Some("mismatched".into()),
            description: None,
            mime_type: Some("application/octet-stream".into()),
            size: 1,
            checksums: vec![],
            aliases: None,
            storage_backend: "local".into(),
            storage_key: "drs/file-a".into(),
            is_encrypted: Some(true),
            crypt4gh_key_id: Some("batch-b".into()),
            workspace_id: None,
            ont_metrics: None,
            gisaid_metadata: None,
            metadata_ref: None,
        },
        Some("mismatched".into()),
    )
    .await
    .unwrap();
    let req = Request::builder()
        .method(Method::GET)
        .uri("/objects/mismatched/stream")
        .body(axum::body::Body::empty())
        .unwrap();
    let resp = app(state).oneshot(req).await.unwrap();
    let body = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    assert_ne!(&body[..], b"payload-a");
}
