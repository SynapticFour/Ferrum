// SPDX-License-Identifier: Apache-2.0
//! Registering many files: written in one step, with everything that one file alone gets, and
//! nothing of a batch that has a mistake in it.

use axum::body::Body;
use axum::extract::Extension;
use ferrum_audit::ResidencyAuditLog;
use ferrum_core::{AuthClaims, FerrumPool};
use ferrum_drs::repo::DrsRepo;
use ferrum_drs::AppState;
use ferrum_drs_ext::ingest_api_v1_router;
use http::{Request, StatusCode};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::sync::Arc;
use tower::ServiceExt;

/// More than one INSERT holds, and not a multiple of it.
const FILES: usize = 1203;

struct Node {
    state: Arc<AppState>,
    pool: SqlitePool,
    dir: tempfile::TempDir,
}

impl Node {
    async fn new() -> Self {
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
        let ferrum = FerrumPool::Sqlite(pool.clone());
        ferrum_core::migrate::run_shared_migrations(&ferrum)
            .await
            .unwrap();
        std::fs::create_dir(dir.path().join("many")).unwrap();
        for i in 0..FILES {
            std::fs::write(dir.path().join(format!("many/{i}.txt")), i.to_string()).unwrap();
        }
        let repo = Arc::new(DrsRepo::new(ferrum.clone(), "localhost".into()));
        let state = Arc::new(AppState {
            storage: Some(Arc::new(
                ferrum_storage::LocalStorage::new(dir.path()).unwrap(),
            )),
            residency_audit: Some(Arc::new(ResidencyAuditLog::new(ferrum))),
            ..AppState::for_tests(repo)
        });
        Self { state, pool, dir }
    }

    async fn register(&self, items: Vec<Value>) -> (StatusCode, Value) {
        let claims = AuthClaims::Jwt {
            sub: "archivist".into(),
            iss: None,
            exp: 0,
            jti: None,
            scope: None,
            raw_token: None,
        };
        let request = Request::post("/register")
            .header("content-type", "application/json")
            .body(Body::from(json!({ "items": items }).to_string()))
            .unwrap();
        let r = ingest_api_v1_router(self.state.clone())
            .layer(Extension(claims))
            .oneshot(request)
            .await
            .unwrap();
        let status = r.status();
        let body = axum::body::to_bytes(r.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    async fn count(&self, what: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM {what}")))
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

fn item(i: usize) -> Value {
    json!({
        "kind": "existing_object",
        "storage_backend": "local",
        "storage_key": format!("many/{i}.txt"),
        "size": i.to_string().len(),
        "name": format!("{i}.txt"),
        "checksums": [{"type": "md5", "checksum": format!("{i:032}")}],
    })
}

#[tokio::test]
async fn every_file_of_a_large_batch_gets_all_that_one_file_gets() {
    let node = Node::new().await;
    let (status, body) = node.register((0..FILES).map(item).collect()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ids = body["result"]["object_ids"].as_array().unwrap();
    assert_eq!(ids.len(), FILES);
    let files = FILES as i64;
    assert_eq!(
        node.count("drs_objects WHERE owner_sub = 'archivist'")
            .await,
        files
    );
    assert_eq!(
        node.count("storage_references WHERE version_mark IS NOT NULL")
            .await,
        files
    );
    assert_eq!(node.count("drs_checksums").await, files);
    assert_eq!(node.count("drs_access_methods").await, files);

    // The answer names the objects in the order of the request.
    for i in [0, 499, 500, 1000, FILES - 1] {
        let id = ids[i].as_str().unwrap();
        let object = node
            .state
            .repo
            .get_object(id, false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(object.name.as_deref(), Some(format!("{i}.txt").as_str()));
        assert_eq!(object.checksums[0].checksum, format!("{i:032}"));
        let (_, key, _) = node.state.repo.get_storage_ref(id).await.unwrap().unwrap();
        assert_eq!(key, format!("many/{i}.txt"));
        assert_eq!(
            body["result"]["self_uris"][i],
            format!("drs://localhost/{id}")
        );
    }

    let log = ResidencyAuditLog::new(FerrumPool::Sqlite(node.pool.clone()))
        .query_range(None, None)
        .await
        .unwrap();
    assert!(log.chain_valid);
    let logged: Vec<_> = log.entries.iter().map(|e| e.drs_id.as_deref()).collect();
    assert_eq!(logged, ids.iter().map(Value::as_str).collect::<Vec<_>>());
    assert!(log
        .entries
        .iter()
        .all(|e| e.requester.as_deref() == Some("archivist") && !e.data_left_node));
}

#[tokio::test]
async fn one_wrong_file_and_nothing_of_the_batch_is_registered() {
    let node = Node::new().await;
    let mut not_there = item(7);
    not_there["storage_key"] = json!("many/nowhere.txt");
    let mut other_size = item(7);
    other_size["size"] = json!(99);
    let mut outside = item(7);
    outside["storage_key"] = json!("../secret");
    let mut bad_key = item(7);
    bad_key["crypt4gh_key_id"] = json!("../key");
    for wrong in [not_there, other_size, outside, bad_key] {
        let (status, body) = node.register(vec![item(1), item(2), wrong, item(3)]).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        for table in ["drs_objects", "storage_references", "residency_audit"] {
            assert_eq!(node.count(table).await, 0, "{table} after {body}");
        }
    }
    drop(node.dir);
}

#[tokio::test]
async fn without_a_log_entry_no_object_stays() {
    let node = Node::new().await;
    sqlx::query("DROP TABLE residency_audit")
        .execute(&node.pool)
        .await
        .unwrap();
    let (status, _) = node.register((0..5).map(item).collect()).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(node.count("drs_objects").await, 0);
}
