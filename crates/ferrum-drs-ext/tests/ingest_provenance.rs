// SPDX-License-Identifier: Apache-2.0
//! P2: every upload is an ingest node in the provenance graph (who, when, which channel,
//! where the sample came from), and a workspace can require `sample_origin`.

use ferrum_core::config::ContentCheckMode;
use ferrum_core::provenance::{IngestChannel, IngestRecord, ProvenanceGraph};
use ferrum_core::{AuthClaims, FerrumPool};
use ferrum_drs::state::AppState;
use ferrum_storage::{LocalStorage, ObjectStorage};
use http::{Method, Request, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;

const FASTQ: &[u8] = b"@r1\nACGTACGT\n+\nIIIIIIII\n@r2\nGGCCTTAA\n+\n55555555\n";

async fn app(root: &std::path::Path, require: Vec<String>, prov: Arc<Recorder>) -> axum::Router {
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
        provenance_store: Some(prov as Arc<dyn ferrum_core::Provenance>),
        crypt4gh_key_dir: None,
        crypt4gh_master_key_id: "node".into(),
        crypt4gh_decrypt_stream: true,
        ingest: ferrum_core::IngestConfig {
            default_encrypt_upload: false,
            max_upload_bytes: None,
            content_check: ContentCheckMode::Warn,
            require_sample_origin: require,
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
    let export = ferrum_drs_ext::ExportSettings {
        objects_root: root.to_path_buf(),
        hub_rewrap: None,
    };
    SYNC.with(|c| {
        *c.borrow_mut() = Some(ferrum_drs_ext::sync_api_router_configured(
            Arc::new(state.clone()),
            Some(export),
        ))
    });
    ferrum_drs_ext::routers(state).ext
}

thread_local! {
    static SYNC: std::cell::RefCell<Option<axum::Router>> = const { std::cell::RefCell::new(None) };
}

fn sync_router() -> axum::Router {
    SYNC.with(|c| c.borrow().clone().expect("app() first"))
}

#[derive(Default)]
struct Recorder(std::sync::Mutex<Vec<(String, IngestRecord)>>);

#[async_trait::async_trait]
impl ferrum_core::Provenance for Recorder {
    async fn record_wes_input(&self, _: &str, _: &str) -> ferrum_core::Result<()> {
        Ok(())
    }
    async fn record_wes_output(&self, _: &str, _: &str) -> ferrum_core::Result<()> {
        Ok(())
    }
    async fn record_derived_from(&self, _: &str, _: &str) -> ferrum_core::Result<()> {
        Ok(())
    }
    async fn record_ingest(&self, object_id: &str, r: &IngestRecord) -> ferrum_core::Result<()> {
        self.0
            .lock()
            .unwrap()
            .push((object_id.to_string(), r.clone()));
        Ok(())
    }
    async fn upstream(&self, _: &str, _: u32) -> ferrum_core::Result<ProvenanceGraph> {
        Ok(ProvenanceGraph::default())
    }
    async fn downstream(&self, _: &str, _: u32) -> ferrum_core::Result<ProvenanceGraph> {
        Ok(ProvenanceGraph::default())
    }
    async fn both(&self, _: &str, _: u32) -> ferrum_core::Result<ProvenanceGraph> {
        Ok(ProvenanceGraph::default())
    }
    async fn run_lineage(&self, _: &str) -> ferrum_core::Result<ProvenanceGraph> {
        Ok(ProvenanceGraph::default())
    }
    async fn subgraph(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: u32,
    ) -> ferrum_core::Result<ProvenanceGraph> {
        Ok(ProvenanceGraph::default())
    }
}

fn uploader() -> AuthClaims {
    AuthClaims::Jwt {
        sub: "field-collector".into(),
        iss: None,
        exp: 0,
        jti: None,
        scope: None,
        raw_token: None,
    }
}

async fn upload(app: &axum::Router, fields: &[(&str, &str)]) -> (StatusCode, serde_json::Value) {
    let boundary = "p2-boundary";
    let mut body = Vec::new();
    for (k, v) in fields {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n")
                .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"reads.fastq\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(FASTQ);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let mut req = Request::builder()
        .method(Method::POST)
        .uri("/ingest/file")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(axum::body::Body::from(body))
        .unwrap();
    req.extensions_mut().insert(uploader());
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

#[tokio::test]
async fn upload_records_an_ingest_node() {
    let dir = tempfile::tempdir().unwrap();
    let prov = Arc::new(Recorder::default());
    let app = app(dir.path(), vec![], prov.clone()).await;
    let origin = r#"{"sample_id":"S-17","location":"Ilorin","collected_at":"2026-12-20"}"#;
    let (status, body) = upload(&app, &[("channel", "ui"), ("sample_origin", origin)]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["id"].as_str().unwrap().to_string();
    let got = prov.0.lock().unwrap().clone();
    assert_eq!(got.len(), 1);
    let (oid, r) = &got[0];
    assert_eq!(oid, &id);
    assert_eq!(r.channel, IngestChannel::Ui);
    assert_eq!(r.by.as_deref(), Some("field-collector"));
    assert_eq!(r.source_name.as_deref(), Some("reads.fastq"));
    assert_eq!(r.sample_origin.as_ref().unwrap()["location"], "Ilorin");

    // A plain API upload, no origin given: channel api, no origin.
    let (status, _) = upload(&app, &[]).await;
    assert_eq!(status, StatusCode::OK);
    let got = prov.0.lock().unwrap().clone();
    assert_eq!(got[1].1.channel, IngestChannel::Api);
    assert!(got[1].1.sample_origin.is_none());
}

#[tokio::test]
async fn required_sample_origin_is_enforced() {
    let dir = tempfile::tempdir().unwrap();
    let prov = Arc::new(Recorder::default());
    let app = app(dir.path(), vec!["*".into()], prov.clone()).await;
    let (status, body) = upload(&app, &[]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body.to_string().contains("sample_origin is required"),
        "{body}"
    );
    let (status, body) = upload(&app, &[("sample_origin", r#"{"note":"x"}"#)]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = upload(&app, &[("sample_origin", r#"{"sample_id":"S-1"}"#)]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(prov.0.lock().unwrap().len(), 1);
}

fn admin() -> AuthClaims {
    let claims: ferrum_core::PassportClaims = serde_json::from_value(serde_json::json!({
        "sub": "hub-admin",
        "groups": ["ferrum:admin"],
    }))
    .expect("claims");
    AuthClaims::Passport {
        claims,
        visas: vec![],
        raw_token: Some("token".into()),
    }
}

fn bundle(objects: &[(&str, &[u8], &str)]) -> Vec<u8> {
    use sha2::Digest;
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    let mut entries = Vec::new();
    for (id, data, claimed_sha) in objects {
        let path = format!("objects/{id}/reads.fastq");
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        tar.append_data(&mut h, &path, *data).unwrap();
        let sha = if claimed_sha.is_empty() {
            hex::encode(sha2::Sha256::digest(data))
        } else {
            claimed_sha.to_string()
        };
        entries.push(serde_json::json!({
            "object_id": id, "path": path, "encrypted": false,
            "crypt4gh_key_id": null, "size": data.len(), "sha256": sha
        }));
    }
    let manifest = serde_json::to_vec(&serde_json::json!({
        "version": "2", "exported_at": "2026-12-21T18:00:00Z",
        "queue_items": [], "object_ids": [], "metadata_refs": [], "objects": entries
    }))
    .unwrap();
    let mut h = tar::Header::new_gnu();
    h.set_size(manifest.len() as u64);
    h.set_mode(0o644);
    h.set_cksum();
    tar.append_data(&mut h, "manifest.json", manifest.as_slice())
        .unwrap();
    tar.into_inner().unwrap().finish().unwrap()
}

async fn import(bundle: Vec<u8>, who: AuthClaims) -> (StatusCode, serde_json::Value) {
    let boundary = "a8-boundary";
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"origin\"\r\n\r\nfield-node-ilorin\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"bundle\"; filename=\"field-bundle.tar.gz\"\r\n\
         Content-Type: application/gzip\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(&bundle);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let mut req = Request::builder()
        .method(Method::POST)
        .uri("/import")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(axum::body::Body::from(body))
        .unwrap();
    req.extensions_mut().insert(who);
    let res = sync_router().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

#[tokio::test]
async fn usb_bundle_imports_with_checksums_and_provenance() {
    let dir = tempfile::tempdir().unwrap();
    let prov = Arc::new(Recorder::default());
    let _app = app(dir.path(), vec![], prov.clone()).await;
    let bad_sha = "0".repeat(64);
    let b = bundle(&[("field-obj-1", FASTQ, ""), ("field-obj-2", FASTQ, &bad_sha)]);

    let (status, _) = import(b.clone(), uploader()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, body) = import(b, admin()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["imported"], 1, "{body}");
    assert_eq!(body["failed"], 1, "{body}");
    assert_eq!(body["objects"][0]["imported"], true);
    assert!(
        body["objects"][1]["error"]
            .as_str()
            .unwrap()
            .contains("sha"),
        "{body}"
    );
    let got = prov.0.lock().unwrap().clone();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].1.channel, IngestChannel::UsbImport);
    assert_eq!(got[0].1.origin.as_deref(), Some("field-node-ilorin"));
    assert_eq!(got[0].1.by.as_deref(), Some("hub-admin"));
    assert_eq!(
        body["objects"][0]["object_id"].as_str(),
        Some(got[0].0.as_str())
    );
}

#[tokio::test]
async fn not_a_bundle_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let prov = Arc::new(Recorder::default());
    let _app = app(dir.path(), vec![], prov).await;
    let (status, body) = import(b"just bytes".to_vec(), admin()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn export_from_one_node_imports_on_another() {
    // Field node: one upload, then an export over HTTP.
    let field_dir = tempfile::tempdir().unwrap();
    let field_prov = Arc::new(Recorder::default());
    let field = app(field_dir.path(), vec![], field_prov).await;
    let (status, body) = upload(&field, &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut req = Request::builder()
        .uri("/export")
        .body(axum::body::Body::empty())
        .unwrap();
    req.extensions_mut().insert(uploader());
    assert_eq!(
        sync_router().oneshot(req).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let mut req = Request::builder()
        .uri("/export")
        .body(axum::body::Body::empty())
        .unwrap();
    req.extensions_mut().insert(admin());
    let res = sync_router().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()["x-ferrum-bundle-objects"], "1");
    let bundle = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();

    // Hub: a fresh node imports the stick.
    let hub_dir = tempfile::tempdir().unwrap();
    let hub_prov = Arc::new(Recorder::default());
    let _hub = app(hub_dir.path(), vec![], hub_prov.clone()).await;
    let (status, body) = import(bundle, admin()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["imported"], 1, "{body}");
    assert_eq!(
        hub_prov.0.lock().unwrap()[0].1.channel,
        IngestChannel::UsbImport
    );
}
