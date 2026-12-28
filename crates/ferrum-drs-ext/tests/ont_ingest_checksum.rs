// SPDX-License-Identifier: Apache-2.0
//! ONT ingest: the checksum job runs, so DRS shows the object's SHA-256.
//!
//! Before v0.5.9 POST /api/v1/ingest/ont set the checksum status to `pending` and never
//! started the background job, so the status stayed pending and DRS hid the checksums
//! for good (found by the s4-showcase field team tour, gap analysis A3).

use ferrum_audit::ResidencyAuditLog;
use ferrum_core::FerrumPool;
use ferrum_drs::state::AppState;
use ferrum_storage::LocalStorage;
use http::{Method, Request, StatusCode};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tower::ServiceExt;

const FASTQ: &[u8] = b"@r1\nACGTACGTAC\n+\nIIIIIIIIII\n@r2\nGGGGCCCC\n+\n55555555\n";

async fn state() -> (Arc<AppState>, tempfile::TempDir) {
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
    let storage = Arc::new(LocalStorage::new(tmp.path()).expect("storage"));
    (
        Arc::new(AppState {
            repo,
            storage: Some(storage),
            s3_presigner: None,
            provenance_store: None,
            crypt4gh_key_dir: None,
            crypt4gh_master_key_id: "node".into(),
            crypt4gh_decrypt_stream: false,
            ingest: Default::default(),
            object_storage_backend: "local".into(),
            bandwidth: None,
            transfer_queue: None,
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
        }),
        tmp,
    )
}

fn multipart(meta: &str, file: &[u8]) -> (String, Vec<u8>) {
    let b = "ontboundary7f3a";
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{b}\r\nContent-Disposition: form-data; name=\"ont_metadata\"\r\n\
             Content-Type: application/json\r\n\r\n{meta}\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(
        format!(
            "--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"run.fastq\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(file);
    body.extend_from_slice(format!("\r\n--{b}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={b}"), body)
}

#[tokio::test]
async fn ont_ingest_ends_with_computed_checksums() {
    let (state, _tmp) = state().await;
    let app = ferrum_drs_ext::api_v1::ingest_api_v1_router(Arc::clone(&state));
    let meta = r#"{"format":"fastq","source_path":"run.fastq","run_id":"RUN1","sample_id":"S1","organism":"Vibrio cholerae","dorado_basecalled":true}"#;
    let (ctype, body) = multipart(meta, FASTQ);
    let resp = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/ont")
                .header("content-type", ctype)
                .body(axum::body::Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let id = v["drs_object_id"]
        .as_str()
        .expect("drs_object_id")
        .to_string();

    let mut last = None;
    for _ in 0..100 {
        last = state.repo.get_checksum_status(&id).await.unwrap();
        if last.as_deref() == Some("computed") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(
        last.as_deref(),
        Some("computed"),
        "checksum status stayed {last:?}"
    );

    let obj = state
        .repo
        .get_object(&id, false)
        .await
        .unwrap()
        .expect("object");
    let want = hex::encode(Sha256::digest(FASTQ));
    assert!(
        obj.checksums
            .iter()
            .any(|c| c.r#type.eq_ignore_ascii_case("sha-256") && c.checksum == want),
        "checksums {:?} lack sha-256 {want}",
        obj.checksums
    );
}
