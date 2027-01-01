// SPDX-License-Identifier: Apache-2.0
//! ADR-030: `require_passport_for_bytes` gates byte paths for unbound objects only.

use ferrum_core::{auth::AuthClaims, FerrumPool};
use ferrum_drs::access::{check_object_byte_access, check_object_metadata_access};
use ferrum_drs::error::DrsError;
use ferrum_drs::repo::DrsRepo;
use ferrum_drs::state::AppState;
use ferrum_drs::types::CreateObjectRequest;
use ferrum_storage::{LocalStorage, ObjectStorage};
use std::sync::Arc;

/// ADR-049: the three levels, on the details and on the bytes.
#[tokio::test]
async fn closed_node_hides_names_and_bytes_from_anonymous_callers_only() {
    let (mut state, _tmp) = unbound_object_state(true).await;
    state.require_sign_in_for_metadata = true;
    assert!(check_object_metadata_access(&state, "open-obj", None, None)
        .await
        .is_err());
    assert!(check_object_byte_access(&state, "open-obj", None, None)
        .await
        .is_err());
    assert!(
        !ferrum_drs::access::is_object_visible(&state, "open-obj", None)
            .await
            .unwrap()
    );
    let me = jwt_claims("alice");
    check_object_metadata_access(&state, "open-obj", Some(&me), None)
        .await
        .unwrap();
    check_object_byte_access(&state, "open-obj", Some(&me), None)
        .await
        .unwrap();
}

/// ADR-049: a new node decides `none` and keeps it after the first upload; a node that
/// already held objects keeps `all` and is told to warn; the operator's choice wins.
#[tokio::test]
async fn the_first_start_decides_and_an_upload_does_not_reopen() {
    use ferrum_core::AnonymousRead::{All, Metadata, None as Closed};
    use ferrum_drs::anonymous_read::decide;

    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .unwrap();
    let fp = FerrumPool::Sqlite(pool.clone());
    // Without the migration nothing can be decided: an error, which the gateway turns into `none`.
    assert!(decide(&fp, None, true).await.is_err());
    ferrum_core::migrate::run_crate_migrations(&fp, vec![ferrum_drs::migrations()])
        .await
        .unwrap();

    assert_eq!(decide(&fp, None, false).await.unwrap().level, All);
    let new = decide(&fp, None, true).await.unwrap();
    assert_eq!((new.level, new.warn_open), (Closed, false));

    let insert = "INSERT INTO drs_objects (id, name, size, created_time, updated_time) \
                  VALUES ('a', 'a', 1, '2027-01-01T00:00:00Z', '2027-01-01T00:00:00Z')";
    sqlx::query(insert).execute(&pool).await.unwrap();
    assert_eq!(decide(&fp, None, true).await.unwrap().level, Closed);

    sqlx::query("DELETE FROM drs_node_settings")
        .execute(&pool)
        .await
        .unwrap();
    let old = decide(&fp, None, true).await.unwrap();
    assert_eq!((old.level, old.warn_open), (All, true));
    let chosen = decide(&fp, Some(Metadata), true).await.unwrap();
    assert_eq!((chosen.level, chosen.warn_open), (Metadata, false));
}

async fn unbound_object_state(require_passport_for_bytes: bool) -> (AppState, tempfile::TempDir) {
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
    let repo = Arc::new(DrsRepo::new(FerrumPool::Sqlite(pool), "localhost".into()));
    let tmp = tempfile::tempdir().unwrap();
    let storage = Arc::new(LocalStorage::new(tmp.path()).expect("storage"));
    storage.put_bytes("drs/open-obj", b"OPEN").await.unwrap();
    repo.create_object_with_id(
        &CreateObjectRequest {
            name: Some("seed".into()),
            description: None,
            mime_type: Some("application/octet-stream".into()),
            size: 4,
            checksums: vec![],
            aliases: None,
            storage_backend: "local".into(),
            storage_key: "drs/open-obj".into(),
            is_encrypted: Some(false),
            crypt4gh_key_id: None,
            workspace_id: None,
            ont_metrics: None,
            gisaid_metadata: None,
            metadata_ref: None,
        },
        Some("open-obj".into()),
    )
    .await
    .expect("create");

    let state = AppState {
        storage: Some(storage as Arc<dyn ObjectStorage>),
        require_passport_for_bytes,
        ..AppState::for_tests(repo)
    };
    (state, tmp)
}

fn jwt_claims(sub: &str) -> AuthClaims {
    AuthClaims::Jwt {
        sub: sub.to_string(),
        iss: None,
        exp: 0,
        jti: None,
        scope: None,
        raw_token: None,
    }
}

#[tokio::test]
async fn flag_off_anonymous_bytes_allowed_for_unbound_object() {
    let (state, _tmp) = unbound_object_state(false).await;
    check_object_byte_access(&state, "open-obj", None, None)
        .await
        .expect("default behaviour unchanged");
}

#[tokio::test]
async fn flag_on_rejects_anonymous_bytes_with_unauthorized() {
    let (state, _tmp) = unbound_object_state(true).await;
    let err = check_object_byte_access(&state, "open-obj", None, None)
        .await
        .expect_err("anonymous stream/access must be rejected");
    assert!(
        matches!(err, DrsError::Unauthorized(_)),
        "expected Unauthorized (401), got: {err}"
    );
}

#[tokio::test]
async fn flag_on_allows_bytes_with_bearer() {
    let (state, _tmp) = unbound_object_state(true).await;
    check_object_byte_access(&state, "open-obj", Some(&jwt_claims("user@lab")), None)
        .await
        .expect("bearer allowed");
}

#[tokio::test]
async fn flag_on_keeps_anonymous_metadata_for_unbound_object() {
    let (state, _tmp) = unbound_object_state(true).await;
    check_object_metadata_access(&state, "open-obj", None, None)
        .await
        .expect("catalog/metadata stays anonymous for unbound objects");
}
