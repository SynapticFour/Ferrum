// SPDX-License-Identifier: Apache-2.0
//! F4: `GET /api/v1/drs/objects/{id}/sequence` serves a region of a FASTA object.
//!
//! The catalog holds assemblies as INSDC publishes them, gzipped, so the test uploads a
//! gzipped FASTA and asks for a slice out of the middle of it.

use ferrum_core::FerrumPool;
use ferrum_drs::state::AppState;
use ferrum_storage::{LocalStorage, ObjectStorage};
use http::{Method, Request, StatusCode};
use std::io::Write;
use std::sync::Arc;
use tower::ServiceExt;

async fn app(root: &std::path::Path) -> axum::Router {
    app_with(root, false).await
}

/// `encrypted` stores uploads as Crypt4GH, which is this node's default (ADR-041).
async fn app_with(root: &std::path::Path, encrypted: bool) -> axum::Router {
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
    let state = AppState {
        repo: Arc::new(ferrum_drs::repo::DrsRepo::new(
            FerrumPool::Sqlite(pool),
            "localhost".into(),
        )),
        storage: Some(storage as Arc<dyn ObjectStorage>),
        s3_presigner: None,
        provenance_store: None,
        crypt4gh_key_dir: if encrypted {
            let dir = root.join("keys");
            std::fs::create_dir_all(&dir).expect("key dir");
            ferrum_crypt4gh::generate_keypair(&dir.join("node.sec"), &dir.join("node.pub"), None)
                .expect("node key pair");
            Some(dir)
        } else {
            None
        },
        crypt4gh_master_key_id: "node".into(),
        crypt4gh_decrypt_stream: true,
        ingest: ferrum_core::IngestConfig {
            max_upload_bytes: Some(64 << 20),
            default_encrypt_upload: encrypted,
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
        pipeline: ferrum_core::PipelineConfig::default(),
        object_events: Default::default(),
        access_policies: Default::default(),
    };
    ferrum_drs_ext::routers(state).ext
}

/// 300 bases of a made-up contig, 60 per line, plus a second short contig.
fn assembly_fasta() -> Vec<u8> {
    let mut out = String::from(">contig1 made-up assembly, not a real genome\n");
    let unit = "ACGT";
    let mut seq = String::new();
    while seq.len() < 300 {
        seq.push_str(unit);
    }
    seq.truncate(300);
    for line in seq.as_bytes().chunks(60) {
        out.push_str(std::str::from_utf8(line).unwrap());
        out.push('\n');
    }
    out.push_str(">plasmid1\nTTTTCCCCGGGG\n");
    out.into_bytes()
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    enc.write_all(bytes).expect("gzip");
    enc.finish().expect("gzip finish")
}

async fn upload(app: &axum::Router, filename: &str, body: Vec<u8>) -> String {
    let boundary = "ferrum-fasta-test";
    let mut payload = Vec::new();
    payload.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"name\"\r\n\r\n{filename}\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    payload.extend_from_slice(&body);
    payload.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let req = Request::builder()
        .method(Method::POST)
        .uri("/ingest/file")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(axum::body::Body::from(payload))
        .unwrap();
    let res = app.clone().oneshot(req).await.expect("ingest");
    let status = res.status();
    let raw = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .expect("body");
    assert_eq!(
        status,
        StatusCode::OK,
        "ingest failed: {}",
        String::from_utf8_lossy(&raw)
    );
    let v: serde_json::Value = serde_json::from_slice(&raw).expect("json");
    v["id"].as_str().expect("object id").to_string()
}

async fn get(app: &axum::Router, uri: String) -> (StatusCode, String) {
    let req = Request::builder()
        .method(Method::GET)
        .uri(uri)
        .body(axum::body::Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.expect("request");
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .expect("body");
    (status, String::from_utf8_lossy(&bytes).to_string())
}

#[tokio::test]
async fn serves_a_slice_of_a_gzipped_assembly() {
    let dir = tempfile::tempdir().expect("tmp");
    let app = app(dir.path()).await;
    let id = upload(&app, "assembly.fna.gz", gzip(&assembly_fasta())).await;

    // The index first: which sequences are in there, and how long.
    let (status, body) = get(&app, format!("/objects/{id}/sequence")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let v: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(v["sequences"][0]["name"], "contig1");
    assert_eq!(v["sequences"][0]["length"], 300);
    assert_eq!(v["sequences"][1]["name"], "plasmid1");
    assert_eq!(v["sequences"][1]["length"], 12);
    assert_eq!(v["coordinates"], "0-based, half-open");

    // A slice that crosses the file's line breaks.
    let (status, body) = get(
        &app,
        format!("/objects/{id}/sequence?name=contig1&start=58&end=66"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        ">contig1:59-66 made-up assembly, not a real genome\nGTACGTAC\n"
    );

    // One line when asked for one line.
    let (_s, body) = get(
        &app,
        format!("/objects/{id}/sequence?name=plasmid1&line_width=0"),
    )
    .await;
    assert_eq!(body, ">plasmid1:1-12\nTTTTCCCCGGGG\n");
}

#[tokio::test]
async fn refuses_an_unknown_sequence_a_bad_range_and_a_non_fasta_object() {
    let dir = tempfile::tempdir().expect("tmp");
    let app = app(dir.path()).await;
    let id = upload(&app, "assembly.fna.gz", gzip(&assembly_fasta())).await;

    let (status, body) = get(&app, format!("/objects/{id}/sequence?name=nope")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("nope"), "{body}");

    let (status, _b) = get(
        &app,
        format!("/objects/{id}/sequence?name=contig1&start=10&end=5"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _b) = get(
        &app,
        format!("/objects/{id}/sequence?name=contig1&start=0&end=301"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let other = upload(&app, "variants.vcf", b"##fileformat=VCFv4.2\n".to_vec()).await;
    let (status, body) = get(&app, format!("/objects/{other}/sequence")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("htsget"), "{body}");
}

#[tokio::test]
async fn an_object_named_fasta_that_is_not_fasta_is_refused_clearly() {
    let dir = tempfile::tempdir().expect("tmp");
    let app = app(dir.path()).await;
    let id = upload(&app, "broken.fasta", b"no header line here\n".to_vec()).await;
    let (status, body) = get(&app, format!("/objects/{id}/sequence")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("FASTA"), "{body}");
}

/// Objects in this demo are Crypt4GH at rest, so a slice has to work through the node's
/// plaintext view; otherwise the endpoint would be useless where it matters.
#[tokio::test]
async fn slices_an_encrypted_assembly_through_the_plaintext_view() {
    let dir = tempfile::tempdir().expect("tmp");
    let app = app_with(dir.path(), true).await;
    let id = upload(&app, "assembly.fna.gz", gzip(&assembly_fasta())).await;

    let (status, body) = get(&app, format!("/objects/{id}/sequence")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let v: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(v["sequences"][0]["length"], 300);

    let (status, body) = get(
        &app,
        format!("/objects/{id}/sequence?name=contig1&start=58&end=66"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        ">contig1:59-66 made-up assembly, not a real genome\nGTACGTAC\n"
    );
}

/// A catalog names an object as it likes: the demo's seed uses its alias, which carries
/// no extension, and an ingest can leave the mime as octet-stream. The content decides.
#[tokio::test]
async fn an_object_whose_name_says_nothing_is_read_as_fasta() {
    let dir = tempfile::tempdir().expect("tmp");
    let app = app(dir.path()).await;
    let id = upload(&app, "pathogen-typhi-gh-2023-fasta", assembly_fasta()).await;
    let (status, body) = get(&app, format!("/objects/{id}/sequence")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("contig1"), "{body}");
    let (status, body) = get(
        &app,
        format!("/objects/{id}/sequence?name=contig1&start=0&end=10"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body.lines().skip(1).collect::<String>().len(),
        10,
        "ten bases: {body}"
    );
}
