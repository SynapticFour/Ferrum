// SPDX-License-Identifier: Apache-2.0
//! ADR-043: DRS calls the registered object-event hooks after ingest and knows
//! nothing about what they do (Beacon indexing lives in `ferrum-drs-beacon`).

use async_trait::async_trait;
use ferrum_core::{FerrumPool, ObjectCreated, ObjectEventHooks, ObjectEvents};
use ferrum_drs::state::AppState;
use ferrum_storage::{LocalStorage, ObjectStorage};
use http::{Method, Request, StatusCode};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

#[derive(Default)]
struct Recorder(Mutex<Vec<ObjectCreated>>);

#[async_trait]
impl ObjectEvents for Recorder {
    async fn object_created(&self, event: &ObjectCreated) {
        self.0.lock().unwrap().push(event.clone());
    }
}

#[tokio::test]
async fn ingest_calls_object_created_hooks() {
    std::env::set_var("FERRUM_AUTH__REQUIRE_AUTH", "false");
    let root = tempfile::tempdir().unwrap();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .unwrap();
    ferrum_core::migrate::run_shared_migrations(&ferrum_core::FerrumPool::Sqlite(pool.clone()))
        .await
        .expect("shared migrations");
    let recorder = Arc::new(Recorder::default());
    let state = AppState {
        repo: Arc::new(ferrum_drs::repo::DrsRepo::new(
            FerrumPool::Sqlite(pool),
            "localhost".into(),
        )),
        storage: Some(Arc::new(LocalStorage::new(root.path()).unwrap()) as Arc<dyn ObjectStorage>),
        s3_presigner: None,
        provenance_store: None,
        crypt4gh_key_dir: None,
        crypt4gh_master_key_id: "node".into(),
        crypt4gh_decrypt_stream: true,
        ingest: ferrum_core::IngestConfig {
            default_encrypt_upload: false,
            max_upload_bytes: None,
            ..Default::default()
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
        pipeline: ferrum_core::PipelineConfig {
            auto_htsget_index: false,
            ..Default::default()
        },
        object_events: ObjectEventHooks::new().with(recorder.clone()),
        access_policies: Default::default(),
    };
    let app = ferrum_drs_ext::routers(state).ext;

    let boundary = "hook-test";
    let body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"name\"\r\n\r\nsample.vcf\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"sample.vcf\"\r\n\
         Content-Type: text/plain\r\n\r\n##fileformat=VCFv4.2\r\n--{boundary}--\r\n"
    );
    let res = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/ingest/file")
                .header(
                    "content-type",
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(axum::body::Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let id = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Hooks run in the background after the response.
    for _ in 0..50 {
        if !recorder.0.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let events = recorder.0.lock().unwrap().clone();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].object_id, id);
    assert_eq!(events[0].name.as_deref(), Some("sample.vcf"));
}
