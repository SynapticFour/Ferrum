// SPDX-License-Identifier: Apache-2.0
//! Owner isolation (ADR-043 step 5, BRA `ISOLATION_MODE`): `user`, `team`, `open`,
//! the team rule, creating objects, and the object list.

use axum::extract::{Extension, Query, State};
use base64::Engine as _;
use ferrum_core::{auth::AuthClaims, DrsIsolationConfig, DrsIsolationMode, FerrumPool};
use ferrum_drs::access::{
    check_object_create, check_object_metadata_access, is_object_visible, record_owner,
};
use ferrum_drs::repo::DrsRepo;
use ferrum_drs::state::AppState;
use ferrum_drs::types::{CreateObjectRequest, ListObjectsQuery};
use ferrum_drs_policy::OwnerIsolationPolicy;
use std::sync::Arc;

/// A token whose payload the policy can read (the signature was checked upstream).
fn claims(sub: &str, payload: serde_json::Value) -> AuthClaims {
    let b64 = |v: &serde_json::Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(serde_json::to_vec(v).unwrap())
    };
    let mut payload = payload;
    payload["sub"] = sub.into();
    AuthClaims::Jwt {
        sub: sub.to_string(),
        iss: None,
        exp: 0,
        jti: None,
        scope: None,
        raw_token: Some(format!(
            "{}.{}.sig",
            b64(&serde_json::json!({"alg": "RS256"})),
            b64(&payload)
        )),
    }
}

fn plain(sub: &str) -> AuthClaims {
    claims(sub, serde_json::json!({}))
}

fn in_group(sub: &str, group: &str) -> AuthClaims {
    claims(sub, serde_json::json!({ "groups": [group] }))
}

fn admin() -> AuthClaims {
    AuthClaims::Passport {
        claims: serde_json::from_value(serde_json::json!({
            "sub": "admin@site",
            "groups": ["ferrum:admin"],
        }))
        .unwrap(),
        visas: vec![],
        raw_token: None,
    }
}

fn cfg(mode: DrsIsolationMode) -> DrsIsolationConfig {
    DrsIsolationConfig {
        mode,
        ..Default::default()
    }
}

async fn state_with(mode: DrsIsolationMode) -> AppState {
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
    let policies = ferrum_drs_policy::with_owner_isolation(
        ferrum_drs_policy::policies(repo.clone(), None, None, None, None),
        repo.clone(),
        &cfg(mode),
    );
    for (id, sub, team) in [
        ("alice-obj", Some("alice"), Some("group:lab-a")),
        ("bob-obj", Some("bob"), Some("group:lab-b")),
        ("legacy-obj", None, None),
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
        repo.set_owner(id, sub, team).await.expect("owner");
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

async fn sees(state: &AppState, who: Option<&AuthClaims>) -> Vec<&'static str> {
    let mut out = Vec::new();
    for id in ["alice-obj", "bob-obj", "legacy-obj"] {
        if is_object_visible(state, id, who).await.expect("check") {
            out.push(id);
        }
    }
    out
}

#[tokio::test]
async fn user_mode_shows_own_objects_only() {
    let state = state_with(DrsIsolationMode::User).await;
    assert_eq!(sees(&state, Some(&plain("alice"))).await, ["alice-obj"]);
    assert_eq!(sees(&state, Some(&plain("bob"))).await, ["bob-obj"]);
    assert!(sees(&state, None).await.is_empty());
    assert_eq!(
        sees(&state, Some(&admin())).await,
        ["alice-obj", "bob-obj", "legacy-obj"]
    );
    let err = check_object_metadata_access(&state, "bob-obj", Some(&plain("alice")), None)
        .await
        .expect_err("alice may not read bob's object");
    assert!(err.to_string().contains("owner isolation"), "{err}");
}

#[tokio::test]
async fn team_mode_shows_the_team_objects() {
    let state = state_with(DrsIsolationMode::Team).await;
    // carol is in lab-a: she sees alice's object, not bob's, not the legacy one.
    assert_eq!(
        sees(&state, Some(&in_group("carol", "lab-a"))).await,
        ["alice-obj"]
    );
    assert_eq!(
        sees(&state, Some(&in_group("dave", "lab-b"))).await,
        ["bob-obj"]
    );
    // Without a team claim a caller is a team of one.
    assert!(sees(&state, Some(&plain("carol"))).await.is_empty());
}

#[tokio::test]
async fn open_and_off_show_everything() {
    for mode in [DrsIsolationMode::Open, DrsIsolationMode::Off] {
        let state = state_with(mode).await;
        assert_eq!(
            sees(&state, None).await,
            ["alice-obj", "bob-obj", "legacy-obj"],
            "{mode:?}"
        );
    }
}

#[tokio::test]
async fn create_needs_a_subject_and_records_owner_and_team() {
    let state = state_with(DrsIsolationMode::Team).await;
    let err = check_object_create(&state, None, None)
        .await
        .expect_err("anonymous create refused");
    assert!(err.to_string().contains("owner isolation"), "{err}");
    let carol = in_group("carol", "lab-a");
    check_object_create(&state, None, Some(&carol))
        .await
        .expect("signed-in create");
    record_owner(&state, "legacy-obj", Some(&carol))
        .await
        .expect("record");
    assert_eq!(
        state.repo.get_owner("legacy-obj").await.unwrap(),
        (Some("carol".into()), Some("group:lab-a".into()))
    );
}

#[tokio::test]
async fn list_follows_owner_isolation() {
    let state = Arc::new(state_with(DrsIsolationMode::User).await);
    let q = ListObjectsQuery {
        limit: Some(100),
        ..Default::default()
    };
    let axum::Json(objs) = ferrum_drs_ext::objects::list_objects(
        State(state.clone()),
        Query(q),
        Some(Extension(plain("bob"))),
    )
    .await
    .expect("list");
    let ids: Vec<_> = objs.into_iter().map(|o| o.id).collect();
    assert_eq!(ids, ["bob-obj"]);
}

#[test]
fn team_rule_matches_bra() {
    let repo_less = |c: DrsIsolationConfig, who: AuthClaims| {
        // team_of does not touch the database.
        let pool = sqlx::sqlite::SqlitePoolOptions::new().connect_lazy("sqlite::memory:");
        let repo = Arc::new(DrsRepo::new(
            FerrumPool::Sqlite(pool.unwrap()),
            "localhost".into(),
        ));
        OwnerIsolationPolicy::new(repo, c).team_of(&who)
    };
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _g = rt.enter();
    let team = cfg(DrsIsolationMode::Team);
    // AffiliationAndRole visa first.
    let with_visa = AuthClaims::Passport {
        claims: serde_json::from_value(serde_json::json!({"sub": "v"})).unwrap(),
        visas: vec![serde_json::from_value(serde_json::json!({
            "type": "AffiliationAndRole", "asserted": 0,
            "value": "member@uni.example", "source": "https://uni.example"
        }))
        .unwrap()],
        raw_token: None,
    };
    assert_eq!(repo_less(team.clone(), with_visa), "org:member@uni.example");
    // First group, prefixed once.
    assert_eq!(
        repo_less(team.clone(), in_group("a", "lab-a")),
        "group:lab-a"
    );
    assert_eq!(
        repo_less(team.clone(), in_group("a", "group:lab-a")),
        "group:lab-a"
    );
    // Configured claim names (e.g. Entra `roles`, organisation in `tid`).
    let entra = DrsIsolationConfig {
        mode: DrsIsolationMode::Team,
        groups_claim: "roles".into(),
        groups_prefix: "role:".into(),
        organization_claim: "tid".into(),
    };
    assert_eq!(
        repo_less(
            entra.clone(),
            claims("a", serde_json::json!({"roles": ["Lab"]}))
        ),
        "role:Lab"
    );
    assert_eq!(
        repo_less(entra, claims("a", serde_json::json!({"tid": "t-1"}))),
        "org:t-1"
    );
    // Organisation claim, then a team of one.
    assert_eq!(
        repo_less(
            team.clone(),
            claims("a", serde_json::json!({"organization": "uni"}))
        ),
        "org:uni"
    );
    assert_eq!(repo_less(team, plain("a")), "user:a");
}

#[tokio::test]
async fn others_cannot_change_or_delete_an_object() {
    use ferrum_drs_ext::objects::{delete_object, put_object};
    let state = Arc::new(state_with(DrsIsolationMode::User).await);
    let rename = ferrum_drs::types::UpdateObjectRequest {
        name: Some("taken".into()),
        ..serde_json::from_value(serde_json::json!({})).unwrap()
    };
    let Err(err) = put_object(
        State(state.clone()),
        axum::extract::Path("alice-obj".into()),
        axum::Json(rename),
        Some(Extension(plain("bob"))),
    )
    .await
    else {
        panic!("bob may not rename alice's object");
    };
    assert!(err.to_string().contains("owner isolation"), "{err}");
    let Err(err) = delete_object(
        State(state.clone()),
        axum::extract::Path("alice-obj".into()),
        Some(Extension(plain("bob"))),
    )
    .await
    else {
        panic!("bob may not delete alice's object");
    };
    assert!(err.to_string().contains("owner isolation"), "{err}");
    let axum::Json(done) = delete_object(
        State(state.clone()),
        axum::extract::Path("alice-obj".into()),
        Some(Extension(plain("alice"))),
    )
    .await
    .expect("alice deletes her object");
    assert!(done.deleted);
}

#[tokio::test]
async fn only_admins_set_an_owner() {
    use ferrum_drs_ext::objects::{put_object_owner, ObjectOwner};
    let state = Arc::new(state_with(DrsIsolationMode::User).await);
    let owner = || ObjectOwner {
        owner_sub: Some("alice".into()),
        owner_team: Some("group:lab-a".into()),
    };
    let Err(err) = put_object_owner(
        State(state.clone()),
        axum::extract::Path("legacy-obj".into()),
        Some(Extension(plain("alice"))),
        axum::Json(owner()),
    )
    .await
    else {
        panic!("non-admin refused");
    };
    assert!(err.to_string().contains("ferrum:admin"), "{err}");
    let axum::Json(set) = put_object_owner(
        State(state.clone()),
        axum::extract::Path("legacy-obj".into()),
        Some(Extension(admin())),
        axum::Json(owner()),
    )
    .await
    .expect("admin sets owner");
    assert_eq!(set.owner_sub.as_deref(), Some("alice"));
    assert_eq!(
        sees(&state, Some(&plain("alice"))).await,
        ["alice-obj", "legacy-obj"]
    );
}
