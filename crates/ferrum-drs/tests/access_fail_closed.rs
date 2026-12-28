// SPDX-License-Identifier: Apache-2.0
//! ADR-043: with no access policy registered, DRS serves unbound objects as the
//! specification alone, and refuses objects bound to a workspace (fail closed).

use ferrum_core::{auth::AuthClaims, FerrumPool};
use ferrum_drs::access::{
    check_object_byte_access, check_object_create, check_object_metadata_access,
};
use ferrum_drs::error::DrsError;
use ferrum_drs::repo::DrsRepo;
use ferrum_drs::state::AppState;
use ferrum_drs::types::CreateObjectRequest;
use ferrum_storage::{LocalStorage, ObjectStorage};
use std::sync::Arc;

async fn state_with(workspace_id: Option<&str>) -> (AppState, tempfile::TempDir) {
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
            workspace_id: workspace_id.map(str::to_string),
            ont_metrics: None,
            gisaid_metadata: None,
            metadata_ref: None,
        },
        Some("open-obj".into()),
    )
    .await
    .expect("create");

    let state = AppState {
        repo,
        storage: Some(storage as Arc<dyn ObjectStorage>),
        s3_presigner: None,
        provenance_store: None,
        crypt4gh_key_dir: None,
        crypt4gh_master_key_id: "node".into(),
        crypt4gh_decrypt_stream: false,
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
async fn unbound_object_needs_no_policy() {
    let (state, _tmp) = state_with(None).await;
    assert!(state.access_policies.is_empty());
    check_object_metadata_access(&state, "open-obj", None, None)
        .await
        .expect("metadata");
    check_object_byte_access(&state, "open-obj", None, None)
        .await
        .expect("bytes");
}

#[tokio::test]
async fn bound_object_without_policy_is_refused() {
    let (state, _tmp) = state_with(Some("ws-1")).await;
    let claims = jwt_claims("alice");
    for res in [
        check_object_metadata_access(&state, "open-obj", Some(&claims), None).await,
        check_object_byte_access(&state, "open-obj", Some(&claims), None).await,
    ] {
        assert!(matches!(res, Err(DrsError::Forbidden(_))), "{res:?}");
    }
}

#[tokio::test]
async fn create_into_workspace_without_policy_is_refused() {
    let (state, _tmp) = state_with(None).await;
    let claims = jwt_claims("alice");
    check_object_create(&state, None, Some(&claims))
        .await
        .expect("no binding");
    let res = check_object_create(&state, Some("ws-1"), Some(&claims)).await;
    assert!(matches!(res, Err(DrsError::Forbidden(_))), "{res:?}");
}
