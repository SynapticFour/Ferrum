// SPDX-License-Identifier: Apache-2.0
//! ADR-041: the node key is created on first start and never silently replaced.

use ferrum_core::FerrumPool;
use ferrum_drs::ingest::{
    prepare_node_key, process_upload_from_parts, NodeKeyStatus, ParsedMultipartUpload,
};
use ferrum_drs::state::AppState;
use ferrum_storage::{LocalStorage, ObjectStorage};
use std::path::PathBuf;
use std::sync::Arc;

async fn state(key_dir: Option<PathBuf>, root: &std::path::Path) -> AppState {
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
    let storage = Arc::new(LocalStorage::new(root).expect("storage"));
    AppState {
        repo: Arc::new(ferrum_drs::repo::DrsRepo::new(fp, "localhost".into())),
        storage: Some(storage as Arc<dyn ObjectStorage>),
        s3_presigner: None,
        provenance_store: None,
        crypt4gh_key_dir: key_dir,
        crypt4gh_master_key_id: "node".into(),
        crypt4gh_decrypt_stream: true,
        ingest: Default::default(),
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
    }
}

#[tokio::test]
async fn first_start_generates_then_keeps_the_key() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join(".crypt4gh-keys");
    let s = state(Some(dir.clone()), tmp.path()).await;
    assert!(
        s.ingest.default_encrypt_upload,
        "encryption is on by default"
    );

    let first = prepare_node_key(&s, true).await.unwrap();
    assert!(matches!(first, NodeKeyStatus::Generated { .. }));
    let sec = std::fs::read(dir.join("node.sec")).unwrap();

    let second = prepare_node_key(&s, true).await.unwrap();
    assert!(matches!(second, NodeKeyStatus::Present { .. }));
    assert_eq!(
        std::fs::read(dir.join("node.sec")).unwrap(),
        sec,
        "key unchanged"
    );
}

#[tokio::test]
async fn default_upload_is_stored_encrypted_with_plaintext_size() {
    let tmp = tempfile::tempdir().unwrap();
    let s = Arc::new(state(Some(tmp.path().join(".crypt4gh-keys")), tmp.path()).await);
    prepare_node_key(&s, true).await.unwrap();
    let payload = b"ACGTACGTACGT plaintext that must not be on disk".to_vec();
    let resp = process_upload_from_parts(
        Arc::clone(&s),
        None,
        ParsedMultipartUpload {
            file_name: Some("sample.fq".into()),
            data: payload.clone(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        resp.size,
        payload.len() as i64,
        "DRS size is what /stream returns"
    );

    let stored = s.storage.as_ref().unwrap();
    let key = format!("drs/{}", resp.id);
    let mut reader = stored.get(&key).await.unwrap();
    let mut bytes = Vec::new();
    tokio::io::AsyncReadExt::read_to_end(&mut *reader, &mut bytes)
        .await
        .unwrap();
    assert!(bytes.starts_with(b"crypt4gh"), "stored as Crypt4GH");
    assert!(
        !bytes
            .windows(payload.len())
            .any(|w| w == payload.as_slice()),
        "plaintext must not be stored"
    );
}

#[tokio::test]
async fn missing_key_with_encrypted_objects_fails_closed() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join(".crypt4gh-keys");
    let s = Arc::new(state(Some(dir.clone()), tmp.path()).await);
    prepare_node_key(&s, true).await.unwrap();
    process_upload_from_parts(
        Arc::clone(&s),
        None,
        ParsedMultipartUpload {
            file_name: Some("a.bin".into()),
            data: b"secret".to_vec(),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    // The key directory is lost (e.g. a volume not mounted).
    std::fs::remove_dir_all(&dir).unwrap();
    let err = prepare_node_key(&s, true).await.unwrap_err().to_string();
    assert!(err.contains("Restore the key"), "{err}");
    assert!(
        !dir.join("node.sec").exists(),
        "no new key may hide the loss"
    );
}

#[tokio::test]
async fn half_a_key_pair_fails_closed() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join(".crypt4gh-keys");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("node.pub"), b"x").unwrap();
    let s = state(Some(dir.clone()), tmp.path()).await;
    let err = prepare_node_key(&s, true).await.unwrap_err().to_string();
    assert!(err.contains("only one of"), "{err}");
    assert!(!dir.join("node.sec").exists());
}

#[tokio::test]
async fn no_key_directory_or_generation_off_fails_closed() {
    let tmp = tempfile::tempdir().unwrap();
    let s = state(None, tmp.path()).await;
    let err = prepare_node_key(&s, true).await.unwrap_err().to_string();
    assert!(err.contains("CRYPT4GH_KEY_DIR"), "{err}");

    let dir = tmp.path().join(".crypt4gh-keys");
    let s = state(Some(dir.clone()), tmp.path()).await;
    let err = prepare_node_key(&s, false).await.unwrap_err().to_string();
    assert!(err.contains("generate_node_key = false"), "{err}");
    assert!(!dir.exists());
}

#[tokio::test]
async fn range_on_an_encrypted_object_returns_plaintext_bytes() {
    use http::{Request, StatusCode};
    use tower::ServiceExt;
    let tmp = tempfile::tempdir().unwrap();
    let s = Arc::new(state(Some(tmp.path().join(".crypt4gh-keys")), tmp.path()).await);
    prepare_node_key(&s, true).await.unwrap();
    // Three segments and a bit, so ranges cross segment boundaries.
    let payload: Vec<u8> = (0..(3 * 65_536 + 777))
        .map(|i| (i * 13 % 251) as u8)
        .collect();
    let resp = process_upload_from_parts(
        Arc::clone(&s),
        None,
        ParsedMultipartUpload {
            file_name: Some("reads.bam".into()),
            data: payload.clone(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let app = axum::Router::new()
        .route(
            "/objects/:object_id/stream",
            axum::routing::get(ferrum_drs::handlers::get_object_stream),
        )
        .with_state(Arc::clone(&s));

    for (a, b) in [
        (0usize, 99usize),
        (65_530, 65_545),
        (131_000, payload.len() - 1),
    ] {
        let req = Request::builder()
            .uri(format!("/objects/{}/stream", resp.id))
            .header("range", format!("bytes={a}-{b}"))
            .body(axum::body::Body::empty())
            .unwrap();
        let r = app.clone().oneshot(req).await.unwrap();
        assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT, "{a}-{b}");
        assert_eq!(
            r.headers()["content-range"].to_str().unwrap(),
            format!("bytes {a}-{b}/{}", payload.len())
        );
        assert_eq!(
            r.headers()["x-ferrum-drs-stream-path"].to_str().unwrap(),
            "crypt4gh_decrypt_range"
        );
        let body = axum::body::to_bytes(r.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body.as_ref(), &payload[a..=b], "{a}-{b}");
    }
}

#[tokio::test]
async fn already_encrypted_upload_is_checked_and_stored_as_sent() {
    use sha2::Digest;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join(".crypt4gh-keys");
    let s = Arc::new(state(Some(dir.clone()), tmp.path()).await);
    prepare_node_key(&s, true).await.unwrap();
    let node_pub = crypt4gh::keys::get_public_key(dir.join("node.pub")).unwrap();
    let plaintext: Vec<u8> = (0..150_000).map(|i| (i % 199) as u8).collect();
    let sha = hex::encode(sha2::Sha256::digest(&plaintext));

    let spool = |bytes: Vec<u8>| {
        let p = tmp.path().join(format!("spool-{}", bytes.len()));
        std::fs::write(&p, &bytes).unwrap();
        let n = bytes.len() as u64;
        (p, n)
    };
    let upload = |expected: Option<String>| ParsedMultipartUpload {
        file_name: Some("synced.bin".into()),
        already_encrypted: Some(true),
        crypt4gh_key_id: Some("node".into()),
        expected_sha256: expected,
        ..Default::default()
    };

    // For another key: refused.
    let other = crypt4gh::keys::generate_private_key().unwrap();
    let foreign = ferrum_crypt4gh::encrypt_bytes_for_pubkey(&other[32..], &plaintext).unwrap();
    let (p, n) = spool(foreign);
    let err =
        ferrum_drs::ingest::process_upload_from_spooled(Arc::clone(&s), None, upload(None), p, n)
            .await
            .err()
            .expect("foreign key must be refused")
            .to_string();
    assert!(
        err.contains("does not open") || err.contains("not Crypt4GH"),
        "{err}"
    );

    // For this node, wrong plaintext checksum: refused.
    let ours = ferrum_crypt4gh::encrypt_bytes_for_pubkey(&node_pub, &plaintext).unwrap();
    let (p, n) = spool(ours.clone());
    let err = ferrum_drs::ingest::process_upload_from_spooled(
        Arc::clone(&s),
        None,
        upload(Some("00".repeat(32))),
        p,
        n,
    )
    .await
    .err()
    .expect("wrong checksum must be refused")
    .to_string();
    assert!(err.contains("checksum mismatch"), "{err}");

    // For this node, right checksum: stored byte for byte, DRS size is the plaintext size.
    let (p, n) = spool(ours.clone());
    let resp = ferrum_drs::ingest::process_upload_from_spooled(
        Arc::clone(&s),
        None,
        upload(Some(sha)),
        p,
        n,
    )
    .await
    .unwrap();
    assert_eq!(resp.size, plaintext.len() as i64);
    let mut reader = s
        .storage
        .as_ref()
        .unwrap()
        .get(&format!("drs/{}", resp.id))
        .await
        .unwrap();
    let mut stored = Vec::new();
    tokio::io::AsyncReadExt::read_to_end(&mut *reader, &mut stored)
        .await
        .unwrap();
    assert_eq!(stored, ours, "stored as sent, not encrypted again");
}

/// G9: DRS requires at least one checksum. The plaintext SHA-256 is part of the object
/// from the moment it exists, not only after the background job.
#[tokio::test]
async fn encrypted_upload_has_plaintext_sha256_immediately() {
    use sha2::{Digest, Sha256};
    let tmp = tempfile::tempdir().unwrap();
    let s = Arc::new(state(Some(tmp.path().join(".crypt4gh-keys")), tmp.path()).await);
    prepare_node_key(&s, true).await.unwrap();
    let payload = b"ACGT checksum at create".to_vec();
    let expected = hex::encode(Sha256::digest(&payload));
    let resp = process_upload_from_parts(
        Arc::clone(&s),
        None,
        ParsedMultipartUpload {
            file_name: Some("c.fq".into()),
            data: payload,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(resp.checksums.len(), 1);
    assert_eq!(resp.checksums[0].r#type, "sha-256");
    assert_eq!(resp.checksums[0].checksum, expected);

    let obj = s.repo.get_object(&resp.id, false).await.unwrap().unwrap();
    assert!(
        obj.checksums
            .iter()
            .any(|c| c.r#type == "sha-256" && c.checksum == expected),
        "object carries the plaintext SHA-256 right after create: {:?}",
        obj.checksums
    );
}
