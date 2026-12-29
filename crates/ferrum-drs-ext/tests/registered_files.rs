// SPDX-License-Identifier: Apache-2.0
//! Files that stay where they are: register, read, change, confirm.
//!
//! Through the routes a client uses. A registered file is not copied, so the one promise that
//! can be kept is that a changed file is not handed out as if nothing had happened.

use axum::body::Body;
use ferrum_core::{FerrumPool, WorkflowInputResolver};
use ferrum_drs::handlers::get_object_stream;
use ferrum_drs::repo::DrsRepo;
use ferrum_drs::AppState;
use ferrum_drs_ext::ingest_api_v1_router;
use http::{Request, StatusCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tower::ServiceExt;

const KEY: &str = "customer/reads.fastq";
const DATA: &[u8] = b"@r1\nACGT\n+\nFFFF\n";
const OTHER: &[u8] = b"@r1\nTTTT\n+\nFFFF\n";

struct Node {
    state: Arc<AppState>,
    dir: tempfile::TempDir,
}

impl Node {
    async fn new() -> Self {
        Self::with_local_roots(false).await
    }

    /// With roots, a workflow input may be a hard link instead of a URL (ADR-048).
    async fn with_local_roots(roots: bool) -> Self {
        std::env::set_var("FERRUM_AUTH__REQUIRE_AUTH", "false");
        let dir = tempfile::tempdir().unwrap();
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("../ferrum-embed/migrations")
            .run(&pool)
            .await
            .unwrap();
        let pool = FerrumPool::Sqlite(pool);
        ferrum_core::migrate::run_shared_migrations(&pool)
            .await
            .unwrap();
        let storage = ferrum_storage::LocalStorage::new(dir.path()).unwrap();
        let state = Arc::new(AppState {
            storage: Some(Arc::new(storage)),
            workflow_input_local_roots: roots
                .then(|| std::fs::canonicalize(dir.path()).unwrap())
                .into_iter()
                .collect(),
            workflow_input_secret: Some("a-test-secret-that-is-long-enough".into()),
            ..AppState::for_tests(Arc::new(DrsRepo::new(pool, "localhost".into())))
        });
        let node = Self { state, dir };
        std::fs::create_dir(node.dir.path().join("customer")).unwrap();
        node.write(DATA, 0);
        node
    }

    fn file(&self) -> PathBuf {
        self.dir.path().join(KEY)
    }

    /// Written with a chosen modification time, so that no test depends on the clock.
    fn write(&self, data: &[u8], minute: u64) {
        std::fs::write(self.file(), data).unwrap();
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + 60 * minute);
        let file = std::fs::File::options()
            .write(true)
            .open(self.file())
            .unwrap();
        file.set_modified(time).unwrap();
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        let request = Request::post(path)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let r = ingest_api_v1_router(self.state.clone())
            .oneshot(request)
            .await
            .unwrap();
        let status = r.status();
        let body = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    async fn register(&self, sha: Option<&str>) -> String {
        let checksums: Vec<Value> = sha
            .iter()
            .map(|s| json!({"type": "sha-256", "checksum": s}))
            .collect();
        let (status, body) = self
            .post("/register", item(KEY, DATA.len(), checksums))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["result"]["object_ids"][0]
            .as_str()
            .unwrap()
            .to_string()
    }

    async fn read(&self, id: &str) -> (StatusCode, Vec<u8>) {
        let router = axum::Router::new()
            .route(
                "/objects/:object_id/stream",
                axum::routing::get(get_object_stream),
            )
            .with_state(self.state.clone());
        let r = router
            .oneshot(
                Request::get(format!("/objects/{id}/stream"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = r.status();
        let body = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
        (status, body.to_vec())
    }

    async fn objects(&self) -> i64 {
        let FerrumPool::Sqlite(pool) = self.state.repo.pool() else {
            unreachable!()
        };
        sqlx::query_scalar("SELECT COUNT(*) FROM drs_objects")
            .fetch_one(pool)
            .await
            .unwrap()
    }
}

fn item(key: &str, size: usize, checksums: Vec<Value>) -> Value {
    json!({"items": [{
        "kind": "existing_object", "storage_backend": "local", "storage_key": key,
        "size": size, "name": "reads.fastq", "checksums": checksums,
    }]})
}

fn sha(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

#[tokio::test]
async fn an_unchanged_file_is_read_and_given_to_a_workflow() {
    let node = Node::new().await;
    let id = node.register(None).await;
    assert_eq!(node.read(&id).await, (StatusCode::OK, DATA.to_vec()));
    let input = node
        .state
        .resolve_drs_uri(&format!("drs://localhost/{id}"), "run-1", None)
        .await
        .expect("an unchanged file is a valid input");
    assert!(input.url.contains(&id));
}

#[tokio::test]
async fn other_content_of_the_same_length_is_refused_for_reading_and_for_a_workflow() {
    let node = Node::new().await;
    let id = node.register(None).await;
    assert_eq!(DATA.len(), OTHER.len(), "the size must not give it away");
    node.write(OTHER, 1);

    let (status, body) = node.read(&id).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(!body.windows(4).any(|w| w == b"TTTT"), "no byte of it");

    let refused = node
        .state
        .resolve_drs_uri(&format!("drs://localhost/{id}"), "run-1", None)
        .await
        .expect_err("a run must not start on other data");
    assert!(
        format!("{refused:?}").contains("written again"),
        "the submitter has to learn why: {refused:?}"
    );
}

#[tokio::test]
async fn a_hard_link_is_no_way_around_the_check() {
    let node = Node::with_local_roots(true).await;
    let id = node.register(None).await;
    let uri = format!("drs://localhost/{id}");
    let input = node.state.resolve_drs_uri(&uri, "run-1", None).await;
    assert!(
        input.expect("unchanged").local_path.is_some(),
        "without a path this test would prove nothing"
    );
    node.write(OTHER, 1);
    assert!(node
        .state
        .resolve_drs_uri(&uri, "run-1", None)
        .await
        .is_err());
}

#[tokio::test]
async fn a_deleted_file_stops_a_workflow_before_it_starts() {
    let node = Node::new().await;
    let id = node.register(None).await;
    std::fs::remove_file(node.file()).unwrap();
    assert_eq!(node.read(&id).await.0, StatusCode::NOT_FOUND);
    assert!(node
        .state
        .resolve_drs_uri(&format!("drs://localhost/{id}"), "run-1", None)
        .await
        .is_err());
}

#[tokio::test]
async fn a_wrong_entry_is_refused_and_nothing_of_its_batch_is_registered() {
    let node = Node::new().await;
    for (key, size, reason) in [
        ("customer/missing.fastq", DATA.len(), "not in this node"),
        (KEY, DATA.len() + 1, "the request says"),
    ] {
        let mut batch = item(KEY, DATA.len(), vec![]);
        let wrong = item(key, size, vec![])["items"][0].clone();
        batch["items"].as_array_mut().unwrap().push(wrong);
        let (status, body) = node.post("/register", batch).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body["message"].as_str().unwrap().contains(reason), "{body}");
    }
    assert_eq!(node.objects().await, 0);
}

#[tokio::test]
async fn a_restored_file_is_confirmed_by_its_checksum() {
    let node = Node::new().await;
    let id = node.register(Some(&sha(DATA))).await;
    node.write(DATA, 5); // same data, other time: a backup came back
    assert_eq!(node.read(&id).await.0, StatusCode::CONFLICT);

    let (status, body) = node
        .post("/register/confirm", json!({"object_ids": [id]}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["confirmed"][0]["confirmed_by"], "sha-256");
    assert_eq!(node.read(&id).await, (StatusCode::OK, DATA.to_vec()));
}

#[tokio::test]
async fn other_data_cannot_be_confirmed() {
    let node = Node::new().await;
    let with_sha = node.register(Some(&sha(DATA))).await;
    let without = node.register(None).await;
    node.write(OTHER, 1);

    // Not even on the caller's word: the checksum knows better.
    let confirm =
        |id: &str, accept: bool| json!({"object_ids": [id], "accept_without_checksum": accept});
    let (status, _) = node
        .post("/register/confirm", confirm(&with_sha, true))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(node.read(&with_sha).await.0, StatusCode::CONFLICT);

    // Without a checksum Ferrum does not know, and says so until somebody takes the decision.
    let (status, _) = node
        .post("/register/confirm", confirm(&without, false))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = node
        .post("/register/confirm", confirm(&without, true))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(node.read(&without).await.0, StatusCode::OK);

    // Another length is another file.
    node.write(b"short", 2);
    let (status, _) = node
        .post("/register/confirm", confirm(&without, true))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn an_entry_from_before_the_mark_existed_still_works() {
    let node = Node::new().await;
    let id = node.register(None).await;
    let FerrumPool::Sqlite(pool) = node.state.repo.pool() else {
        unreachable!()
    };
    sqlx::query("UPDATE storage_references SET version_mark = NULL")
        .execute(pool)
        .await
        .unwrap();
    node.write(DATA, 9);
    assert_eq!(node.read(&id).await.0, StatusCode::OK);
}
