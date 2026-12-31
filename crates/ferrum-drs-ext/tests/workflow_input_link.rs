// SPDX-License-Identifier: Apache-2.0
//! The link a workflow gets, opened at the real router: the capability stands in the path, so
//! that the address ends in the file's name (nf-core refuses any other).

use axum::body::to_bytes;
use ferrum_core::{FerrumPool, WorkflowInputResolver};
use ferrum_drs::state::AppState;
use ferrum_storage::{LocalStorage, ObjectStorage};
use http::{Request, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;

async fn node() -> (axum::Router, AppState, tempfile::TempDir) {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .unwrap();
    ferrum_core::migrate::run_shared_migrations(&FerrumPool::Sqlite(pool.clone()))
        .await
        .unwrap();
    let repo = Arc::new(ferrum_drs::repo::DrsRepo::new(
        FerrumPool::Sqlite(pool),
        "localhost".into(),
    ));
    let tmp = tempfile::tempdir().unwrap();
    let storage = Arc::new(LocalStorage::new(tmp.path()).unwrap());
    for (id, name) in [("one", "a.fastq.gz"), ("two", "b.fastq.gz")] {
        storage
            .put_bytes(id, format!("reads of {id}").as_bytes())
            .await
            .unwrap();
        repo.create_object_with_id(
            &ferrum_drs::types::CreateObjectRequest {
                name: Some(name.into()),
                description: None,
                mime_type: None,
                size: 12,
                checksums: vec![],
                aliases: None,
                storage_backend: "local".into(),
                storage_key: id.into(),
                is_encrypted: Some(false),
                crypt4gh_key_id: None,
                workspace_id: None,
                ont_metrics: None,
                gisaid_metadata: None,
                metadata_ref: None,
            },
            Some(id.into()),
        )
        .await
        .unwrap();
    }
    let state = AppState {
        storage: Some(storage),
        public_base_url: Some("https://node".into()),
        workflow_input_secret: Some("only-for-this-test".into()),
        ..AppState::for_tests(repo)
    };
    (ferrum_drs_ext::routers(state.clone()).ext, state, tmp)
}

async fn get(app: &axum::Router, uri: &str) -> (StatusCode, Vec<u8>) {
    let request = Request::builder()
        .uri(uri)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, body.to_vec())
}

#[tokio::test]
async fn it_opens_its_own_object_by_name_and_no_other() {
    let (app, state, _tmp) = node().await;
    let resolved = state
        .resolve_drs_uri("drs://localhost/one", "run-1", None)
        .await
        .unwrap();
    let link = resolved.named_url.expect("the object has a name");
    let path = link
        .strip_prefix("https://node/api/v1/drs")
        .expect("this node's address");
    assert!(path.ends_with("/a.fastq.gz"), "{path}");
    assert!(!path.contains('?'), "{path}");

    let (status, body) = get(&app, path).await;
    assert_eq!((status, &body[..]), (StatusCode::OK, &b"reads of one"[..]));

    // The capability is for one object, whatever name follows it.
    let other = path.replace("/objects/one/", "/objects/two/");
    assert_eq!(get(&app, &other).await.0, StatusCode::FORBIDDEN);
    let forged = path.replace("fwi1.", "fwi1.x");
    assert_eq!(get(&app, &forged).await.0, StatusCode::FORBIDDEN);

    // The other form, which every engine but Nextflow gets.
    let other = resolved
        .url
        .strip_prefix("https://node/api/v1/drs")
        .unwrap();
    assert!(other.contains("/stream/a.fastq.gz?input_token="), "{other}");
    assert_eq!(get(&app, other).await.0, StatusCode::OK);
}
