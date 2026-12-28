// SPDX-License-Identifier: Apache-2.0
//! Q1: the ingest content check. An upload that is not what its name says is recorded
//! (`warn`), withheld until an admin releases it (`quarantine`) or refused (`reject`).

use ferrum_core::config::ContentCheckMode;
use ferrum_core::{AuthClaims, FerrumPool, PassportClaims};
use ferrum_drs::state::AppState;
use ferrum_storage::{LocalStorage, ObjectStorage};
use http::{Method, Request, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;

const MP3: &[u8] = b"ID3\x04\x00\x00\x00\x00\x00\x21not a genome, a song";
const FASTQ: &[u8] = b"@r1\nACGTACGT\n+\nIIIIIIII\n@r2\nGGCCTTAA\n+\n55555555\n";

async fn app(root: &std::path::Path, mode: ContentCheckMode) -> axum::Router {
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
    let storage = Arc::new(LocalStorage::new(root).expect("storage"));
    let state = AppState {
        repo: Arc::new(ferrum_drs::repo::DrsRepo::new(
            FerrumPool::Sqlite(pool),
            "localhost".into(),
        )),
        storage: Some(storage as Arc<dyn ObjectStorage>),
        s3_presigner: None,
        provenance_store: None,
        crypt4gh_key_dir: None,
        crypt4gh_master_key_id: "node".into(),
        crypt4gh_decrypt_stream: true,
        ingest: ferrum_core::IngestConfig {
            default_encrypt_upload: false,
            max_upload_bytes: None,
            content_check: mode,
            require_sample_origin: Vec::new(),
        },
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
    ferrum_drs_ext::routers(state).ext
}

fn admin() -> AuthClaims {
    let claims: PassportClaims = serde_json::from_value(serde_json::json!({
        "sub": "node-admin",
        "groups": ["ferrum:admin"],
    }))
    .expect("claims");
    AuthClaims::Passport {
        claims,
        visas: vec![],
        raw_token: Some("token".into()),
    }
}

fn researcher() -> AuthClaims {
    AuthClaims::Jwt {
        sub: "researcher".into(),
        iss: None,
        exp: 0,
        jti: None,
        scope: None,
        raw_token: None,
    }
}

async fn send(
    app: &axum::Router,
    mut req: Request<axum::body::Body>,
    who: Option<AuthClaims>,
) -> (StatusCode, serde_json::Value) {
    if let Some(c) = who {
        req.extensions_mut().insert(c);
    }
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let json = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| serde_json::json!({ "raw": String::from_utf8_lossy(&bytes) }));
    (status, json)
}

async fn upload(app: &axum::Router, name: &str, data: &[u8]) -> (StatusCode, serde_json::Value) {
    let boundary = "q1-boundary";
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\
         Content-Type: application/octet-stream\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let req = Request::builder()
        .method(Method::POST)
        .uri("/ingest/file")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(axum::body::Body::from(body))
        .unwrap();
    send(app, req, Some(researcher())).await
}

async fn stream(app: &axum::Router, id: &str, who: AuthClaims) -> StatusCode {
    let req = Request::builder()
        .uri(format!("/objects/{id}/stream"))
        .body(axum::body::Body::empty())
        .unwrap();
    send(app, req, Some(who)).await.0
}

#[tokio::test]
async fn reject_refuses_music_named_as_bam() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path(), ContentCheckMode::Reject).await;
    let (status, body) = upload(&app, "sample.bam", MP3).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"], "content_check_failed");
    assert_eq!(body["details"]["verdict"], "not_genomic");
    assert_eq!(body["details"]["detected"], "mp3");
    assert!(body["message"].as_str().unwrap().contains("MP3"), "{body}");
    // A real FASTQ goes through, and says so.
    let (status, body) = upload(&app, "reads.fastq", FASTQ).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["content_check"]["verdict"], "ok");
    assert_eq!(body["content_check"]["outcome"], "accepted");
}

#[tokio::test]
async fn reject_refuses_a_foreign_crypt4gh_container() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path(), ContentCheckMode::Reject).await;
    let (status, body) = upload(&app, "reads.fastq", b"crypt4gh\x01\x00\x00\x00junk").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["details"]["verdict"], "encrypted_unreadable");
}

#[tokio::test]
async fn warn_stores_and_records_the_finding() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path(), ContentCheckMode::Warn).await;
    let (status, body) = upload(&app, "sample.bam", MP3).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["content_check"]["outcome"], "warned");
    let id = body["id"].as_str().unwrap().to_string();
    assert_eq!(stream(&app, &id, researcher()).await, StatusCode::OK);
    let req = Request::builder()
        .uri(format!("/objects/{id}/content-check"))
        .body(axum::body::Body::empty())
        .unwrap();
    let (status, body) = send(&app, req, Some(researcher())).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["content_check"]["verdict"], "not_genomic");
}

#[tokio::test]
async fn quarantine_withholds_until_an_admin_releases() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path(), ContentCheckMode::Quarantine).await;
    let (status, body) = upload(&app, "sample.bam", MP3).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["content_check"]["outcome"], "quarantined");
    let id = body["id"].as_str().unwrap().to_string();

    assert_eq!(stream(&app, &id, researcher()).await, StatusCode::FORBIDDEN);
    // The admin can look at the bytes to decide.
    assert_eq!(stream(&app, &id, admin()).await, StatusCode::OK);

    let release = |who: AuthClaims| {
        let req = Request::builder()
            .method(Method::POST)
            .uri(format!("/objects/{id}/content-check/release"))
            .body(axum::body::Body::empty())
            .unwrap();
        let app = app.clone();
        async move { send(&app, req, Some(who)).await }
    };
    let (status, _) = release(researcher()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = release(admin()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["content_check"]["outcome"], "released");
    assert_eq!(body["content_check"]["released"]["by"], "node-admin");
    assert_eq!(stream(&app, &id, researcher()).await, StatusCode::OK);
    // Releasing twice is refused, not a silent success.
    let (status, _) = release(admin()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn off_checks_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path(), ContentCheckMode::Off).await;
    let (status, body) = upload(&app, "sample.bam", MP3).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("content_check").is_none(), "{body}");
}
