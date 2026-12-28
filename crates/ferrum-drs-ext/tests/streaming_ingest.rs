// SPDX-License-Identifier: Apache-2.0
//! Uploads and downloads stream: memory use of `/ingest/file` and `/objects/{id}/stream`
//! does not grow with the file size.
//! Own test binary, so no other test shares the process's peak-memory counter.

use ferrum_core::FerrumPool;
use ferrum_drs::state::AppState;
use ferrum_storage::{LocalStorage, ObjectStorage};
use http::{Method, Request, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;

async fn app(root: &std::path::Path, encrypt: bool) -> axum::Router {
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
    let storage = Arc::new(LocalStorage::new(root).expect("storage"));
    let ingest = ferrum_core::IngestConfig {
        default_encrypt_upload: encrypt,
        max_upload_bytes: Some(4 << 30),
        ..Default::default()
    };
    let state = AppState {
        repo: Arc::new(ferrum_drs::repo::DrsRepo::new(
            FerrumPool::Sqlite(pool),
            "localhost".into(),
        )),
        storage: Some(storage as Arc<dyn ObjectStorage>),
        s3_presigner: None,
        provenance_store: None,
        crypt4gh_key_dir: encrypt.then(|| root.join(".crypt4gh-keys")),
        crypt4gh_master_key_id: "node".into(),
        crypt4gh_decrypt_stream: true,
        ingest,
        object_storage_backend: "local".into(),
        bandwidth: None,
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
    if encrypt {
        ferrum_drs::ingest::prepare_node_key(&state, true)
            .await
            .expect("node key");
    }
    ferrum_drs_ext::routers(state).ext
}

/// Peak resident memory of this process (Linux), in bytes.
fn peak_rss() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

/// A multipart body of `size` bytes, produced in 1 MiB pieces (never held whole). Each
/// piece is handed over after the reader has been made to wait once, as a network socket
/// does; an always-ready stream would let the multipart parser read ahead without limit.
fn multipart_body(size: usize) -> (String, axum::body::Body) {
    let boundary = "ferrum-stream-test".to_string();
    let head = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"name\"\r\n\r\nbig.bin\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"big.bin\"\r\n\
         Content-Type: application/octet-stream\r\n\r\n"
    );
    let tail = format!("\r\n--{boundary}--\r\n");
    let piece = bytes::Bytes::from(vec![b'x'; 1 << 20]);
    let mut parts: Vec<Result<bytes::Bytes, std::io::Error>> = vec![Ok(head.into())];
    let mut left = size;
    while left > 0 {
        let n = left.min(piece.len());
        parts.push(Ok(piece.slice(..n)));
        left -= n;
    }
    parts.push(Ok(tail.into()));
    let stream = futures_util::stream::unfold(parts.into_iter(), |mut it| async move {
        tokio::task::yield_now().await;
        it.next().map(|item| (item, it))
    });
    (boundary, axum::body::Body::from_stream(stream))
}

async fn upload(app: axum::Router, size: usize) -> serde_json::Value {
    let (boundary, body) = multipart_body(size);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/ingest/file")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body)
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upload_memory_does_not_grow_with_file_size() {
    // Plaintext first, then Crypt4GH (the default): both stream.
    for encrypt in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let app = app(tmp.path(), encrypt).await;
        let app_for_download = app.clone();

        // Warm up (allocator, SQLite, first request).
        upload(app.clone(), 1 << 20).await;
        let Some(before) = peak_rss() else {
            eprintln!("no /proc/self/status: skipped");
            return;
        };

        let size = 256 << 20;
        let resp = upload(app, size).await;
        assert_eq!(resp["size"], size as i64);
        assert_eq!(resp["checksums"][0]["type"], "sha-256");

        let grew = peak_rss().unwrap().saturating_sub(before);
        // The old path kept the file in memory about three times over (> 700 MiB here).
        assert!(
            grew < 64 << 20,
            "encrypt={encrypt}: peak memory grew by {} MiB for a {} MiB upload",
            grew >> 20,
            size >> 20
        );

        // Download it again, reading the body piece by piece as a client would.
        let id = resp["id"].as_str().unwrap().to_string();
        let before = peak_rss().unwrap();
        let req = Request::builder()
            .method(Method::GET)
            .uri(format!("/objects/{id}/stream"))
            .body(axum::body::Body::empty())
            .unwrap();
        let res = app_for_download.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let mut body = res.into_body().into_data_stream();
        let mut received: u64 = 0;
        while let Some(chunk) = futures_util::StreamExt::next(&mut body).await {
            received += chunk.unwrap().len() as u64;
        }
        assert_eq!(received, size as u64, "encrypt={encrypt}: downloaded size");
        let grew = peak_rss().unwrap().saturating_sub(before);
        assert!(
            grew < 64 << 20,
            "encrypt={encrypt}: peak memory grew by {} MiB for a {} MiB download",
            grew >> 20,
            size >> 20
        );
    }
}
