// SPDX-License-Identifier: Apache-2.0
//! A registered object whose file changed must not be served as though it had not.
//!
//! `POST /ingest/register` with kind `existing_object` records a size and never copies the
//! file -- that is the point of it, and a 20 GB file is registered in hundredths of a second.
//! The file can therefore change afterwards. Until 2026-12-28 `/stream` bounded the response
//! by the recorded size, so a file that had grown was cut back to its old length and the
//! response ended cleanly: the caller kept a prefix believing it was the object, and a
//! workflow would have analysed it. That is the failure v0.5.19 closed for a corrupted
//! Crypt4GH object, with the opposite behaviour on this path.
//!
//! Both halves are held here. A file that no longer matches the catalogue must be refused,
//! and an unchanged one must still arrive whole and byte-correct -- either alone proves
//! nothing, because refusing everything satisfies the first and the old behaviour satisfied
//! the second.

use axum::body::to_bytes;
use ferrum_core::FerrumPool;
use ferrum_drs::handlers::get_object_stream;
use ferrum_drs::state::AppState;
use ferrum_storage::{LocalStorage, ObjectStorage};
use http::{Method, Request, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;

const KEY: &str = "drs/reg1";

fn payload() -> Vec<u8> {
    (0..200_000u32).map(|i| (i % 251) as u8).collect()
}

/// A registered, unencrypted object: the file is on disk and the catalogue records its size.
async fn app_with_registered_object() -> (axum::Router, tempfile::TempDir, Vec<u8>) {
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
    let repo = Arc::new(ferrum_drs::repo::DrsRepo::new(
        FerrumPool::Sqlite(pool),
        "localhost".into(),
    ));

    let tmp = tempfile::tempdir().unwrap();
    let plain = payload();
    let storage = Arc::new(LocalStorage::new(tmp.path()).expect("storage"));
    storage.put_bytes(KEY, &plain).await.unwrap();

    repo.create_object_with_id(
        &ferrum_drs::types::CreateObjectRequest {
            name: Some("registered".into()),
            description: None,
            mime_type: Some("application/octet-stream".into()),
            size: plain.len() as i64,
            checksums: vec![],
            aliases: None,
            storage_backend: "local".into(),
            storage_key: KEY.into(),
            is_encrypted: Some(false),
            crypt4gh_key_id: None,
            workspace_id: None,
            ont_metrics: None,
            gisaid_metadata: None,
            metadata_ref: None,
        },
        Some("reg1".into()),
    )
    .await
    .unwrap();

    let state = AppState {
        storage: Some(storage),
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

async fn stream_it(router: &axum::Router) -> (StatusCode, Vec<u8>) {
    let req = Request::builder()
        .method(Method::GET)
        .uri("/objects/reg1/stream")
        .body(axum::body::Body::empty())
        .unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let body = to_bytes(resp.into_body(), 64 << 20)
        .await
        .map(|b| b.to_vec())
        .unwrap_or_default();
    (status, body)
}

#[tokio::test]
async fn an_unchanged_registered_file_arrives_whole_and_byte_correct() {
    let (router, _tmp, plain) = app_with_registered_object().await;
    let (status, body) = stream_it(&router).await;

    assert_eq!(status, StatusCode::OK, "an unchanged file must be served");
    assert_eq!(
        body.len(),
        plain.len(),
        "served {} of {} bytes",
        body.len(),
        plain.len()
    );
    assert_eq!(body, plain, "the bytes differ from the stored file");
}

#[tokio::test]
async fn a_registered_file_that_grew_is_refused_instead_of_cut_back() {
    let (router, tmp, plain) = app_with_registered_object().await;

    // The file gains bytes after registration, as a run that appends would leave it.
    let on_disk = tmp.path().join(KEY);
    let mut grown = plain.clone();
    grown.extend(std::iter::repeat_n(0x5Au8, 4096));
    std::fs::write(&on_disk, &grown).unwrap();

    let (status, body) = stream_it(&router).await;
    assert_ne!(
        status,
        StatusCode::OK,
        "a file that grew was served as though it had not: {} of {} bytes",
        body.len(),
        grown.len()
    );
}

#[tokio::test]
async fn a_registered_file_that_shrank_is_refused() {
    let (router, tmp, plain) = app_with_registered_object().await;

    let on_disk = tmp.path().join(KEY);
    std::fs::write(&on_disk, &plain[..plain.len() / 2]).unwrap();

    let (status, _body) = stream_it(&router).await;
    assert_ne!(status, StatusCode::OK, "a file that shrank must be refused");
}
