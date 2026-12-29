// SPDX-License-Identifier: Apache-2.0
//! POST /register writes a residency row and fails closed when that insert fails.
//!
//! Seeded from evidence/2026-10/p7-claims-behavior: register created a DRS row
//! and wrote no audit row.

use axum::body::Body;
use ferrum_audit::ResidencyAuditLog;
use ferrum_core::FerrumPool;
use ferrum_drs::repo::DrsRepo;
use ferrum_drs::AppState;
use ferrum_drs_ext::ingest_api_v1_router;
use http::Request;
use sqlx::SqlitePool;
use std::sync::Arc;
use tower::ServiceExt;

async fn pool() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ferrum.db");
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&db)
                .create_if_missing(true),
        )
        .await
        .unwrap();
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .unwrap();
    ferrum_core::migrate::run_shared_migrations(&ferrum_core::FerrumPool::Sqlite(pool.clone()))
        .await
        .expect("shared migrations");
    (dir, pool)
}

fn state(pool: SqlitePool, objects: &std::path::Path) -> Arc<AppState> {
    let ferrum = FerrumPool::Sqlite(pool.clone());
    let local = ferrum_storage::LocalStorage::new(objects).unwrap();
    // Bound before the literal: `..for_tests(..)` is evaluated last, so the repo cannot
    // borrow `ferrum` after the audit log has taken it.
    let repo = Arc::new(DrsRepo::new(ferrum.clone(), "localhost".into()));
    Arc::new(AppState {
        storage: Some(Arc::new(local)),
        residency_audit: Some(Arc::new(ResidencyAuditLog::new(ferrum))),
        ..AppState::for_tests(repo)
    })
}

fn register_body(name: &str) -> String {
    format!(
        r#"{{"items":[{{"kind":"existing_object","storage_backend":"local","storage_key":"drs/{name}","size":4,"name":"{name}"}}]}}"#
    )
}

#[tokio::test]
async fn register_appends_data_uploaded_and_fails_closed_when_audit_is_gone() {
    let (dir, pool) = pool().await;
    let objects = dir.path().join("objects");
    let state = state(pool.clone(), &objects);
    // Registering looks at the file first, so it has to be there.
    std::fs::create_dir_all(objects.join("drs")).unwrap();
    for name in ["registered-with-audit", "registered-after-drop"] {
        std::fs::write(objects.join("drs").join(name), b"data").unwrap();
    }
    let body = register_body("registered-with-audit");
    let app = ingest_api_v1_router(state.clone());
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/register")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), http::StatusCode::OK);
    let audit_n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM residency_audit")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(audit_n, 1);
    // The chain written through the hook, read back with the log itself.
    let verified = ResidencyAuditLog::new(ferrum_core::FerrumPool::Sqlite(pool.clone()))
        .verify()
        .await
        .unwrap();
    assert!(verified.chain_valid);
    assert_eq!(verified.entry_count, 1);

    sqlx::query("DROP TABLE residency_audit")
        .execute(&pool)
        .await
        .unwrap();
    let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM drs_objects")
        .fetch_one(&pool)
        .await
        .unwrap();
    let app = ingest_api_v1_router(state);
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/register")
                .header("content-type", "application/json")
                .body(Body::from(register_body("registered-after-drop")))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), http::StatusCode::INTERNAL_SERVER_ERROR);
    let after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM drs_objects")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        after, before,
        "a failed audit insert must not keep the new object"
    );
}
