// SPDX-License-Identifier: Apache-2.0
//! Pipelines write empty files all the time: a list with no hits, a marker, an error log. An
//! upload of one was refused with "no file in multipart" (found 2026-12-31 with the CWL
//! conformance tests).

use ferrum_core::FerrumPool;
use ferrum_drs::state::AppState;
use ferrum_storage::{LocalStorage, ObjectStorage};
use http::{Request, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;

const SHA256_OF_NOTHING: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

async fn app(root: &std::path::Path) -> axum::Router {
    std::env::set_var("FERRUM_AUTH__REQUIRE_AUTH", "false");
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
    let state = AppState {
        storage: Some(Arc::new(LocalStorage::new(root).unwrap()) as Arc<dyn ObjectStorage>),
        crypt4gh_key_dir: Some(root.join(".crypt4gh-keys")),
        crypt4gh_decrypt_stream: true,
        ..AppState::for_tests(Arc::new(ferrum_drs::repo::DrsRepo::new(
            FerrumPool::Sqlite(pool),
            "localhost".into(),
        )))
    };
    ferrum_drs::ingest::prepare_node_key(&state, true)
        .await
        .unwrap();
    ferrum_drs_ext::routers(state).ext
}

async fn send(
    app: &axum::Router,
    request: http::request::Builder,
    body: String,
) -> (StatusCode, Vec<u8>) {
    let response = app
        .clone()
        .oneshot(request.body(axum::body::Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, body.to_vec())
}

async fn upload(app: &axum::Router, file_name: &str, encrypt: bool) -> (StatusCode, Vec<u8>) {
    let body = format!(
        "--b\r\nContent-Disposition: form-data; name=\"encrypt\"\r\n\r\n{encrypt}\r\n\
         --b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\n\r\n\r\n--b--\r\n"
    );
    let request =
        Request::post("/ingest/file").header("content-type", "multipart/form-data; boundary=b");
    send(app, request, body).await
}

#[tokio::test]
async fn it_is_stored_and_comes_back_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let app = app(tmp.path()).await;
    for encrypt in [true, false] {
        let (status, body) = upload(&app, "no-hits.tsv", encrypt).await;
        assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        let made: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(made["size"], 0);
        assert!(made["checksums"].to_string().contains(SHA256_OF_NOTHING));
        let uri = format!("/objects/{}/stream", made["id"].as_str().unwrap());
        for range in [None, Some("bytes=0-")] {
            let mut request = Request::get(&uri);
            if let Some(range) = range {
                request = request.header("range", range);
            }
            let (status, body) = send(&app, request, String::new()).await;
            assert_eq!(
                (status, body.len()),
                (StatusCode::OK, 0),
                "encrypt={encrypt} {range:?}"
            );
        }
    }
}

/// What a browser sends when nobody chose a file.
#[tokio::test]
async fn a_part_without_a_file_name_is_still_no_file() {
    let tmp = tempfile::tempdir().unwrap();
    let app = app(tmp.path()).await;
    let (status, body) = upload(&app, "", false).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(String::from_utf8_lossy(&body).contains("no file in multipart"));
}
