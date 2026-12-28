// SPDX-License-Identifier: Apache-2.0
//! GET /api/v1/drs/objects lists only what GET /objects/{id} would show the caller:
//! workspace-private and dataset-bound objects stay hidden from others, and
//! `offset`/`limit` count visible objects.

use axum::extract::{Extension, Query, State};
use ferrum_core::{auth::AuthClaims, FerrumPool};
use ferrum_drs::repo::DrsRepo;
use ferrum_drs::state::AppState;
use ferrum_drs::types::{CreateObjectRequest, ListObjectsQuery};
use ferrum_storage::{LocalStorage, ObjectStorage};
use std::sync::Arc;

async fn workspace_drs_state() -> (AppState, tempfile::TempDir) {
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
    sqlx::query(
        "CREATE TABLE workspaces (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            owner_sub TEXT NOT NULL,
            slug TEXT NOT NULL UNIQUE,
            is_archived INTEGER NOT NULL DEFAULT 0,
            settings TEXT NOT NULL DEFAULT '{}'
        )",
    )
    .execute(&pool)
    .await
    .expect("workspaces");
    sqlx::query(
        "CREATE TABLE workspace_members (
            workspace_id TEXT NOT NULL,
            sub TEXT NOT NULL,
            role TEXT NOT NULL,
            invited_by TEXT NOT NULL,
            PRIMARY KEY (workspace_id, sub)
        )",
    )
    .execute(&pool)
    .await
    .expect("members");
    sqlx::query(
        "INSERT INTO workspaces (id, name, owner_sub, slug) VALUES ('ws-1', 'Lab', 'owner@lab', 'lab')",
    )
    .execute(&pool)
    .await
    .expect("ws");
    sqlx::query(
        "INSERT INTO workspace_members (workspace_id, sub, role, invited_by) VALUES ('ws-1', 'member@lab', 'viewer', 'owner@lab')",
    )
    .execute(&pool)
    .await
    .expect("member");

    let fp = FerrumPool::Sqlite(pool);
    let repo = Arc::new(DrsRepo::new(fp, "localhost".into()));
    let tmp = tempfile::tempdir().unwrap();
    let storage = Arc::new(LocalStorage::new(tmp.path()).expect("storage"));
    storage.put_bytes("drs/ws-obj", b"PRIVATE").await.unwrap();
    repo.create_object_with_id(
        &CreateObjectRequest {
            name: Some("private-seq".into()),
            description: None,
            mime_type: Some("application/octet-stream".into()),
            size: 7,
            checksums: vec![],
            aliases: None,
            storage_backend: "local".into(),
            storage_key: "drs/ws-obj".into(),
            is_encrypted: Some(false),
            crypt4gh_key_id: None,
            workspace_id: Some("ws-1".into()),
            ont_metrics: None,
            gisaid_metadata: None,
            metadata_ref: None,
        },
        Some("ws-obj".into()),
    )
    .await
    .expect("create");
    for (id, dataset) in [
        ("open-1", None),
        ("dataset-obj", Some("ds-1")),
        ("open-2", None),
        ("open-3", None),
    ] {
        repo.create_object_with_id(
            &CreateObjectRequest {
                name: Some(id.into()),
                description: None,
                mime_type: Some("application/octet-stream".into()),
                size: 1,
                checksums: vec![],
                aliases: None,
                storage_backend: "local".into(),
                storage_key: format!("drs/{id}"),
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
        .expect("create");
        if let Some(ds) = dataset {
            repo.set_dataset_id(id, ds).await.expect("dataset");
        }
    }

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
    let mut state = state;
    state.access_policies = ferrum_drs_policy::policies(state.repo.clone(), None, None, None, None);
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

async fn list(state: &Arc<AppState>, who: Option<&str>, limit: u32, offset: u32) -> Vec<String> {
    let q = ListObjectsQuery {
        limit: Some(limit),
        offset: Some(offset),
        ..Default::default()
    };
    let auth = who.map(|s| Extension(jwt_claims(s)));
    let axum::Json(objs) =
        ferrum_drs_ext::objects::list_objects(State(state.clone()), Query(q), auth)
            .await
            .expect("list");
    let mut ids: Vec<String> = objs.into_iter().map(|o| o.id).collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn list_hides_objects_the_caller_may_not_see() {
    let (state, _tmp) = workspace_drs_state().await;
    let state = Arc::new(state);
    assert_eq!(
        list(&state, None, 100, 0).await,
        ["open-1", "open-2", "open-3"]
    );
    assert_eq!(
        list(&state, Some("outsider@other"), 100, 0).await,
        ["open-1", "open-2", "open-3"]
    );
    assert_eq!(
        list(&state, Some("member@lab"), 100, 0).await,
        ["open-1", "open-2", "open-3", "ws-obj"]
    );
}

#[tokio::test]
async fn list_pages_count_visible_objects() {
    let (state, _tmp) = workspace_drs_state().await;
    let state = Arc::new(state);
    let first = list(&state, None, 2, 0).await;
    let second = list(&state, None, 2, 2).await;
    assert_eq!(first.len(), 2, "{first:?}");
    assert_eq!(second.len(), 1, "{second:?}");
    let mut all = [first, second].concat();
    all.sort();
    assert_eq!(all, ["open-1", "open-2", "open-3"]);
}

#[tokio::test]
async fn list_without_policies_hides_bound_objects() {
    let (mut state, _tmp) = workspace_drs_state().await;
    state.access_policies = Default::default();
    let state = Arc::new(state);
    assert_eq!(
        list(&state, Some("member@lab"), 100, 0).await,
        ["open-1", "open-2", "open-3"]
    );
}
