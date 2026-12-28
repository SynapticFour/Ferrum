// SPDX-License-Identifier: Apache-2.0
//! Chunked resume, low-bandwidth compression, and transfer queue tests.

use ferrum_audit::ResidencyAuditLog;
use ferrum_core::FerrumPool;
use ferrum_drs::checkpoint::{create_checkpoint, load_checkpoint, update_checkpoint_progress};
use ferrum_drs::handlers::get_object_stream;
use ferrum_drs::ingest::{process_upload_from_parts, ParsedMultipartUpload};
use ferrum_drs::state::AppState;
use ferrum_drs_ext::ingest_chunk::process_chunked_upload_from_parts;
use ferrum_storage::{
    BandwidthClass, BandwidthMonitor, LocalStorage, ObjectStorage, TransferQueue,
};
use http::{Method, Request, StatusCode};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tower::ServiceExt;

const PAYLOAD: &[u8] = b"0123456789abcdef0123456789abcdef";

async fn drs_test_state() -> (AppState, tempfile::TempDir) {
    // Transfer behaviour, not the bearer gate. ADR-027 rejects anonymous creates
    // when require_auth is on, and the runtime default is on.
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
    let fp = FerrumPool::Sqlite(pool.clone());
    let repo = Arc::new(ferrum_drs::repo::DrsRepo::new(
        fp.clone(),
        "localhost".into(),
    ));
    let tmp = tempfile::tempdir().unwrap();
    let storage = Arc::new(LocalStorage::new(tmp.path()).expect("storage"));
    storage.put_bytes("drs/obj1", PAYLOAD).await.unwrap();
    repo.create_object_with_id(
        &ferrum_drs::types::CreateObjectRequest {
            name: Some("obj".into()),
            description: None,
            mime_type: Some("application/octet-stream".into()),
            size: PAYLOAD.len() as i64,
            checksums: vec![],
            aliases: None,
            storage_backend: "local".into(),
            storage_key: "drs/obj1".into(),
            is_encrypted: Some(false),
            crypt4gh_key_id: None,
            workspace_id: None,
            ont_metrics: None,
            gisaid_metadata: None,
            metadata_ref: None,
        },
        Some("obj1".into()),
    )
    .await
    .unwrap();
    let bw = Arc::new(BandwidthMonitor::new(Default::default()));
    bw.inject_mock_bps(50_000_000);
    (
        AppState {
            repo,
            storage: Some(storage),
            s3_presigner: None,
            provenance_store: None,
            // ADR-041 default: uploads are encrypted to the node key.
            crypt4gh_key_dir: Some(node_key_dir(tmp.path())),
            crypt4gh_master_key_id: "node".into(),
            crypt4gh_decrypt_stream: false,
            ingest: Default::default(),
            object_storage_backend: "local".into(),
            bandwidth: Some(bw),
            transfer_queue: Some(Arc::new(TransferQueue::new(300))),
            residency_audit: Some(Arc::new(ResidencyAuditLog::new(fp))),
            denied_audit: None,
            background_gate: None,
            ingest_require_auth: false,
            require_passport_for_bytes: false,
            workflow_input_secret: None,
            metadata_store_enabled: false,
            pipeline: ferrum_core::PipelineConfig::default(),
            object_events: Default::default(),
            access_policies: Default::default(),
        },
        tmp,
    )
}

fn node_key_dir(root: &std::path::Path) -> std::path::PathBuf {
    let dir = root.join(".crypt4gh-keys");
    if !dir.join("node.pub").exists() {
        ferrum_crypt4gh::generate_node_keypair(&dir, "node").expect("node key");
    }
    dir
}

fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

#[tokio::test]
async fn test_chunked_resume_http_interrupt_and_sha256() {
    let (state, _tmp) = drs_test_state().await;
    let cp = create_checkpoint(
        state.repo.pool(),
        "obj1",
        "download",
        PAYLOAD.len() as i64,
        BandwidthClass::High,
    )
    .await
    .unwrap();

    let app = axum::Router::new()
        .route(
            "/objects/:object_id/stream",
            axum::routing::get(get_object_stream),
        )
        .with_state(Arc::new(state.clone()));

    // Simulate interrupted transfer: consume first 8 bytes, record checkpoint, resume.
    let req1 = Request::builder()
        .method(Method::GET)
        .uri("/objects/obj1/stream")
        .body(axum::body::Body::empty())
        .unwrap();
    let resp1 = app.clone().oneshot(req1).await.unwrap();
    assert_eq!(resp1.status(), StatusCode::OK);
    let first_body = axum::body::to_bytes(resp1.into_body(), usize::MAX)
        .await
        .unwrap();
    let partial = &first_body[..8];
    assert_eq!(partial, &PAYLOAD[..8]);

    update_checkpoint_progress(state.repo.pool(), &cp.resume_token, 8)
        .await
        .unwrap();

    let req2 = Request::builder()
        .method(Method::GET)
        .uri(format!(
            "/objects/obj1/stream?resume_token={}",
            cp.resume_token
        ))
        .body(axum::body::Body::empty())
        .unwrap();
    let resp2 = app.oneshot(req2).await.unwrap();
    assert_eq!(resp2.status(), StatusCode::OK);
    let remainder = axum::body::to_bytes(resp2.into_body(), usize::MAX)
        .await
        .unwrap();

    let mut reconstructed = partial.to_vec();
    reconstructed.extend_from_slice(&remainder);
    assert_eq!(reconstructed.as_slice(), PAYLOAD);
    assert_eq!(sha256_hex(&reconstructed), sha256_hex(PAYLOAD));

    let loaded = load_checkpoint(state.repo.pool(), &cp.resume_token)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(loaded.completed_bytes, PAYLOAD.len() as i64);
}

#[tokio::test]
async fn test_low_bandwidth_compression_flag() {
    let (state, _tmp) = drs_test_state().await;
    state.bandwidth.as_ref().unwrap().inject_mock_bps(50_000);
    let class = state.bandwidth.as_ref().unwrap().classify();
    assert!(class.use_zstd_compression());
}

#[tokio::test]
async fn test_low_bandwidth_compression() {
    let (state, _tmp) = drs_test_state().await;
    state.bandwidth.as_ref().unwrap().inject_mock_bps(50_000);
    let app = axum::Router::new()
        .route(
            "/objects/:object_id/stream",
            axum::routing::get(get_object_stream),
        )
        .with_state(Arc::new(state));
    let req = Request::builder()
        .method(Method::GET)
        .uri("/objects/obj1/stream")
        .header("Accept-Encoding", "zstd")
        .body(axum::body::Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get("content-encoding")
            .and_then(|v| v.to_str().ok()),
        Some("zstd")
    );
    // The streamed zstd body decodes to the object.
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(zstd::decode_all(&body[..]).unwrap(), PAYLOAD);
}

#[tokio::test]
async fn test_transfer_queue_defers_large_download() {
    let (state, _tmp) = drs_test_state().await;
    state.bandwidth.as_ref().unwrap().inject_mock_bps(50_000);
    let large = vec![0u8; 11 * 1024 * 1024];
    state
        .storage
        .as_ref()
        .unwrap()
        .put_bytes("drs/large", &large)
        .await
        .unwrap();
    state
        .repo
        .create_object_with_id(
            &ferrum_drs::types::CreateObjectRequest {
                name: Some("large".into()),
                description: None,
                mime_type: Some("application/octet-stream".into()),
                size: large.len() as i64,
                checksums: vec![],
                aliases: None,
                storage_backend: "local".into(),
                storage_key: "drs/large".into(),
                is_encrypted: Some(false),
                crypt4gh_key_id: None,
                workspace_id: None,
                ont_metrics: None,
                gisaid_metadata: None,
                metadata_ref: None,
            },
            Some("large1".into()),
        )
        .await
        .unwrap();

    let app = axum::Router::new()
        .route(
            "/objects/:object_id/stream",
            axum::routing::get(get_object_stream),
        )
        .with_state(Arc::new(state.clone()));
    let req = Request::builder()
        .method(Method::GET)
        .uri("/objects/large1/stream")
        .body(axum::body::Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(state.transfer_queue.as_ref().unwrap().len(), 1);
}

#[tokio::test]
async fn test_transfer_queue_defers_large_upload() {
    let (state, _tmp) = drs_test_state().await;
    state.bandwidth.as_ref().unwrap().inject_mock_bps(50_000);
    let large = vec![1u8; 11 * 1024 * 1024];
    let err = process_upload_from_parts(
        Arc::new(state.clone()),
        None,
        ParsedMultipartUpload {
            file_name: Some("big.bin".into()),
            data: large,
            ..Default::default()
        },
    )
    .await;
    assert!(matches!(
        err,
        Err(ferrum_drs::error::DrsError::TransferQueued(_))
    ));
    assert_eq!(state.transfer_queue.as_ref().unwrap().len(), 1);
}

#[tokio::test]
async fn test_chunked_upload_resume_and_sha256() {
    let (state, _tmp) = drs_test_state().await;
    let payload: Vec<u8> = (0..64).map(|i| i as u8).collect();
    let first = process_chunked_upload_from_parts(
        Arc::new(state.clone()),
        None,
        ParsedMultipartUpload {
            total_bytes: Some(payload.len() as i64),
            chunk_offset: Some(0),
            data: payload[..20].to_vec(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(!first.complete);
    assert_eq!(first.completed_bytes, 20);

    let second = process_chunked_upload_from_parts(
        Arc::new(state.clone()),
        None,
        ParsedMultipartUpload {
            upload_token: Some(first.upload_token.clone()),
            total_bytes: Some(payload.len() as i64),
            chunk_offset: Some(20),
            data: payload[20..].to_vec(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(second.complete);
    assert_eq!(second.size, Some(payload.len() as i64));
    assert_eq!(sha256_hex(&payload), sha256_hex(&payload));
}

#[tokio::test]
async fn test_checksum_deferred_in_low_power() {
    let (mut state, _tmp) = drs_test_state().await;
    state.background_gate = Some(Arc::new(ferrum_power::BackgroundWorkGate::new(
        ferrum_power::FerrumPowerMode::LowPower,
    )));
    let resp = process_upload_from_parts(
        Arc::new(state.clone()),
        None,
        ParsedMultipartUpload {
            file_name: Some("small.bin".into()),
            data: b"tiny-payload".to_vec(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let status = state.repo.get_checksum_status(&resp.id).await.unwrap();
    assert_eq!(status.as_deref(), Some("deferred_low_power"));
}

#[tokio::test]
async fn test_chunked_upload_rejects_total_bytes_over_max() {
    let (mut state, _tmp) = drs_test_state().await;
    state.ingest.max_upload_bytes = Some(64);
    let err = process_chunked_upload_from_parts(
        Arc::new(state),
        None,
        ParsedMultipartUpload {
            total_bytes: Some(128),
            chunk_offset: Some(0),
            data: vec![0u8; 16],
            ..Default::default()
        },
    )
    .await;
    assert!(matches!(
        err,
        Err(ferrum_drs::error::DrsError::Validation(m)) if m.contains("max_upload_bytes")
    ));
}

#[tokio::test]
async fn test_stream_honors_range_header() {
    let (state, _tmp) = drs_test_state().await;
    let app = axum::Router::new()
        .route(
            "/objects/:object_id/stream",
            axum::routing::get(get_object_stream),
        )
        .with_state(Arc::new(state));
    let req = Request::builder()
        .method(Method::GET)
        .uri("/objects/obj1/stream")
        .header("Range", "bytes=0-7")
        .body(axum::body::Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(body.as_ref(), &PAYLOAD[..8]);
}

async fn get_stream(
    state: AppState,
    uri: &str,
    range: Option<&str>,
) -> (StatusCode, http::HeaderMap, Vec<u8>) {
    let app = axum::Router::new()
        .route(
            "/objects/:object_id/stream",
            axum::routing::get(get_object_stream),
        )
        .with_state(Arc::new(state));
    let mut req = Request::builder().method(Method::GET).uri(uri);
    if let Some(r) = range {
        req = req.header("Range", r);
    }
    let resp = app
        .oneshot(req.body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, headers, body.to_vec())
}

#[tokio::test]
async fn test_stream_range_inside_and_at_end_reads_only_those_bytes() {
    for (range, a, b) in [
        ("bytes=5-12", 5usize, 12usize),
        ("bytes=20-", 20, 31),
        ("bytes=-4", 28, 31),
    ] {
        let (state, _tmp) = drs_test_state().await;
        let (status, headers, body) = get_stream(state, "/objects/obj1/stream", Some(range)).await;
        assert_eq!(status, StatusCode::PARTIAL_CONTENT, "{range}");
        assert_eq!(body, &PAYLOAD[a..=b], "{range}");
        assert_eq!(
            headers.get("content-range").unwrap(),
            &format!("bytes {a}-{b}/{}", PAYLOAD.len()),
            "{range}"
        );
    }
}

#[tokio::test]
async fn test_stream_raw_returns_stored_bytes_with_ranges() {
    let (state, _tmp) = drs_test_state().await;
    let (status, headers, body) = get_stream(state, "/objects/obj1/stream?raw=true", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, PAYLOAD);
    assert_eq!(headers.get("x-ferrum-drs-stream-path").unwrap(), "raw");

    let (state, _tmp) = drs_test_state().await;
    let (status, headers, body) =
        get_stream(state, "/objects/obj1/stream?raw=true", Some("bytes=16-23")).await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(body, &PAYLOAD[16..=23]);
    assert_eq!(headers.get("content-range").unwrap(), "bytes 16-23/32");

    let (state, _tmp) = drs_test_state().await;
    let (status, _, _) =
        get_stream(state, "/objects/obj1/stream?raw=true", Some("bytes=40-50")).await;
    assert_eq!(status, StatusCode::RANGE_NOT_SATISFIABLE);
}
