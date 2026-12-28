// SPDX-License-Identifier: Apache-2.0
//! F2: the pathogen route next to the dataset-grant route, on a real repository.
//!
//! The unit tests in `duo.rs` decide codes. This one checks the claim the design rests on:
//! that the two routes do not decide for each other. A dataset with recorded DUO
//! conditions is decided by them; a dataset without them is left to the grant route, which
//! must behave exactly as it did before; and an object bound to no dataset is untouched.

use ferrum_core::{auth::AuthClaims, FerrumPool, PathogenAccessConfig, PathogenDataset};
use ferrum_drs::access::check_object_metadata_access;
use ferrum_drs::repo::DrsRepo;
use ferrum_drs::state::AppState;
use ferrum_drs::types::CreateObjectRequest;
use std::sync::Arc;

fn reader(sub: &str, scope: Option<&str>) -> AuthClaims {
    AuthClaims::Jwt {
        sub: sub.into(),
        iss: None,
        exp: 0,
        jti: None,
        scope: scope.map(str::to_owned),
        raw_token: None,
    }
}

fn config() -> PathogenAccessConfig {
    PathogenAccessConfig {
        dataset: vec![
            // The public INSDC isolates: open, and open means open.
            PathogenDataset {
                dataset_id: "typhi-public".into(),
                duo: vec!["DUO:0000004".into()],
                ..Default::default()
            },
            // An Africa CDC project dataset: one project, proved by a broker scope.
            PathogenDataset {
                dataset_id: "agari-klebsiella".into(),
                duo: vec!["DUO:0000027".into(), "DUO:0000029".into()],
                projects: vec!["agari-amr-2026".into()],
                ..Default::default()
            },
            // A condition this node does not decide. It must refuse, not wave through.
            PathogenDataset {
                dataset_id: "cholera-restricted".into(),
                duo: vec!["DUO:0000004".into(), "DUO:0000011".into()],
                ..Default::default()
            },
        ],
    }
}

async fn state() -> AppState {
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
    let cfg = config();
    let policies = ferrum_drs_policy::policies(repo.clone(), None, None, None, Some(&cfg));
    for (id, dataset) in [
        ("open-isolate", Some("typhi-public")),
        ("project-isolate", Some("agari-klebsiella")),
        ("restricted-isolate", Some("cholera-restricted")),
        // A dataset nobody put on the pathogen route: the grant route owns it.
        ("human-genome", Some("human-cohort-7")),
        // No dataset at all.
        ("loose-object", None),
    ] {
        repo.create_object_with_id(
            &CreateObjectRequest {
                name: Some(id.into()),
                description: None,
                mime_type: None,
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
        if let Some(dataset_id) = dataset {
            repo.set_dataset_id(id, dataset_id).await.expect("dataset");
        }
    }
    AppState {
        repo,
        storage: None,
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
        access_policies: policies,
    }
}

async fn may_read(state: &AppState, object: &str, who: Option<&AuthClaims>) -> bool {
    check_object_metadata_access(state, object, who, None)
        .await
        .is_ok()
}

#[tokio::test]
async fn open_pathogen_data_needs_no_token() {
    let state = state().await;
    assert!(may_read(&state, "open-isolate", None).await);
}

#[tokio::test]
async fn a_project_dataset_takes_the_project_scope_and_nothing_else() {
    let state = state().await;
    let inside = reader("ada", Some("openid project:agari-amr-2026"));
    let outside = reader("ada", Some("openid"));
    assert!(may_read(&state, "project-isolate", Some(&inside)).await);
    assert!(!may_read(&state, "project-isolate", Some(&outside)).await);
    assert!(!may_read(&state, "project-isolate", None).await);
}

#[tokio::test]
async fn a_condition_this_node_does_not_decide_refuses_even_beside_an_open_code() {
    let state = state().await;
    let ada = reader("ada", Some("openid"));
    assert!(
        !may_read(&state, "restricted-isolate", Some(&ada)).await,
        "DUO:0000011 is a use restriction no node can check; it must not read as permission"
    );
}

#[tokio::test]
async fn the_other_route_is_left_alone() {
    // Neither object is on the pathogen route: the pathogen policy has to abstain, and
    // the behaviour has to be the one the dataset-grant route had before F2 existed.
    let state = state().await;
    let cfg = PathogenAccessConfig::default();
    let without = ferrum_drs_policy::policies(state.repo.clone(), None, None, None, Some(&cfg));
    let mut bare = state.clone();
    bare.access_policies = without;
    let ada = reader("ada", Some("openid"));
    for object in ["human-genome", "loose-object"] {
        assert_eq!(
            may_read(&state, object, Some(&ada)).await,
            may_read(&bare, object, Some(&ada)).await,
            "{object}: the pathogen route changed a decision that is not its to make"
        );
    }
}
