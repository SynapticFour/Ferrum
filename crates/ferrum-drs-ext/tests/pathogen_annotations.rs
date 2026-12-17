// SPDX-License-Identifier: Apache-2.0
//! POST /api/v1/ingest/pathogen-annotations: AMR genes, serotype and virulence factors become
//! searchable by the Beacon pathogen filters.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ferrum_core::dialect::sql_pathogen_count;
use ferrum_core::{DbDialect, FerrumPool, OrganismFilter};
use ferrum_drs::repo::DrsRepo;
use ferrum_drs::types::CreateObjectRequest;
use ferrum_drs::AppState;
use ferrum_drs_ext::api_v1::ingest_api_v1_router;
use std::sync::Arc;
use tower::ServiceExt;

const OBJECT_ID: &str = "obj-vc-1";

async fn setup(ingest_require_auth: bool) -> (axum::Router, sqlx::SqlitePool, Arc<DrsRepo>) {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool");
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .expect("migrate");
    let repo = Arc::new(DrsRepo::new(
        FerrumPool::Sqlite(pool.clone()),
        "localhost".into(),
    ));
    repo.create_object_with_id(
        &CreateObjectRequest {
            name: Some("vibrio-cholerae-consensus".into()),
            description: None,
            mime_type: Some("text/x-fasta".into()),
            size: 3,
            checksums: vec![],
            aliases: None,
            storage_backend: "local".into(),
            storage_key: "drs/obj-vc-1".into(),
            is_encrypted: Some(false),
            crypt4gh_key_id: None,
            workspace_id: None,
            ont_metrics: None,
            gisaid_metadata: None,
            metadata_ref: None,
        },
        Some(OBJECT_ID.to_string()),
    )
    .await
    .expect("create");
    let state = AppState {
        repo: repo.clone(),
        storage: None,
        s3_presigner: None,
        provenance_store: None,
        crypt4gh_key_dir: None,
        crypt4gh_master_key_id: "node".into(),
        crypt4gh_decrypt_stream: false,
        ingest: Default::default(),
        object_storage_backend: "local".into(),
        outbreak: None,
        bandwidth: None,
        transfer_queue: None,
        residency_audit: None,
        denied_audit: None,
        background_gate: None,
        ads_introspect: None,
        solum_consent: None,
        ingest_require_auth,
        require_passport_for_bytes: false,
        metadata_store_enabled: false,
        pipeline: ferrum_core::PipelineConfig::default(),
        object_events: Default::default(),
    };
    (ingest_api_v1_router(Arc::new(state)), pool, repo)
}

fn post(uri: &str, body: String) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap()
}

async fn json_body(res: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn beacon_count(
    pool: &sqlx::SqlitePool,
    organism: Option<&str>,
    amr: Option<&str>,
    serotype: Option<&str>,
    min_q: Option<f64>,
) -> i64 {
    // Same binding as ferrum-beacon: a name is normalized, `NCBITaxon:N` becomes `$5`.
    let filter = organism.and_then(OrganismFilter::parse);
    let (organism, taxon) = OrganismFilter::binds(filter.as_ref());
    let sql = sql_pathogen_count(DbDialect::Sqlite);
    let (n,): (i64,) = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(organism)
        .bind(amr)
        .bind(serotype)
        .bind(min_q)
        .bind(taxon)
        // Datasets the requester may see (F11); unassigned annotations are public.
        .bind("[]")
        .fetch_one(pool)
        .await
        .unwrap();
    n
}

#[tokio::test]
async fn annotation_makes_amr_and_serotype_searchable_and_updates_in_place() {
    let (app, pool, repo) = setup(false).await;

    // Before: nothing to find.
    assert_eq!(
        beacon_count(&pool, None, Some("blaCTX-M-15"), None, None).await,
        0
    );

    let res = app
        .clone()
        .oneshot(post(
            "/pathogen-annotations",
            serde_json::json!({
                "drs_object_id": OBJECT_ID,
                "organism": " Vibrio cholerae ",
                "amr_genes": ["blaCTX-M-15", " catB9 ", "", "blaCTX-M-15"],
                "serotype": "O1 Ogawa",
                "virulence_factors": ["ctxA", "tcpA"],
                "ont_qscore_min": 12.5
            })
            .to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
    let body = json_body(res).await;
    assert_eq!(body["created"], true);
    assert_eq!(body["organism"], "Vibrio cholerae");
    assert_eq!(
        body["amr_genes"],
        serde_json::json!(["blaCTX-M-15", "catB9"])
    );

    assert_eq!(
        beacon_count(
            &pool,
            Some("Vibrio cholerae"),
            Some("blaCTX-M-15"),
            None,
            None
        )
        .await,
        1
    );
    assert_eq!(
        beacon_count(&pool, None, None, Some("O1 Ogawa"), Some(12.0)).await,
        1
    );

    // Second call updates the same row; Q-score is kept when not sent.
    let res = app
        .clone()
        .oneshot(post(
            "/pathogen-annotations",
            serde_json::json!({
                "drs_object_id": OBJECT_ID,
                "organism": "Vibrio cholerae",
                "amr_genes": ["catB9"],
                "serotype": "O1 Inaba"
            })
            .to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await["created"], false);

    let (rows,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM pathogen_annotations WHERE drs_object_id = $1")
            .bind(OBJECT_ID)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(rows, 1, "update must not add a second annotation row");
    assert_eq!(
        beacon_count(&pool, None, Some("blaCTX-M-15"), None, None).await,
        0
    );
    assert_eq!(
        beacon_count(&pool, None, Some("catB9"), Some("O1 Inaba"), Some(12.0)).await,
        1
    );

    // Existing helper still works for the ONT ingest path.
    drop(repo);
}

#[tokio::test]
async fn annotation_rejects_unknown_object_and_empty_organism() {
    let (app, _pool, _repo) = setup(false).await;
    let res = app
        .clone()
        .oneshot(post(
            "/pathogen-annotations",
            r#"{"drs_object_id":"missing","organism":"Salmonella enterica"}"#.into(),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    let res = app
        .clone()
        .oneshot(post(
            "/pathogen-annotations",
            format!(r#"{{"drs_object_id":"{OBJECT_ID}","organism":"   "}}"#),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    let res = app
        .clone()
        .oneshot(post(
            "/pathogen-annotations",
            format!(
                r#"{{"drs_object_id":"{OBJECT_ID}","organism":"Vibrio cholerae","ont_qscore_min":-1}}"#
            ),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn annotation_and_ont_metrics_require_collector_when_ingest_auth_is_on() {
    let (app, _pool, _repo) = setup(true).await;
    let res = app
        .clone()
        .oneshot(post(
            "/pathogen-annotations",
            format!(r#"{{"drs_object_id":"{OBJECT_ID}","organism":"Vibrio cholerae"}}"#),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let res = app
        .clone()
        .oneshot(post(
            "/ont-metrics",
            format!(
                r#"{{"drs_object_id":"{OBJECT_ID}","quality_metrics":{{"mean_qscore":12.0,"read_count":10,"n50":1000,"total_bases":10000,"pass_reads":9,"fail_reads":1}}}}"#
            ),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn organism_spellings_and_taxon_id_find_the_same_annotation() {
    let (app, pool, _repo) = setup(false).await;
    let res = app
        .clone()
        .oneshot(post(
            "/pathogen-annotations",
            format!(
                r#"{{"drs_object_id":"{OBJECT_ID}","organism":"Vibrio_cholerae","taxon_id":666}}"#
            ),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
    let body = json_body(res).await;
    assert_eq!(
        body["organism"], "Vibrio cholerae",
        "stored in normalized form"
    );
    assert_eq!(body["taxon_id"], 666);

    for spelling in [
        "Vibrio cholerae",
        "Vibrio_cholerae",
        "vibrio  CHOLERAE",
        "NCBITaxon:666",
        "taxid:666",
    ] {
        assert_eq!(
            beacon_count(&pool, Some(spelling), None, None, None).await,
            1,
            "{spelling} must find the annotation"
        );
    }
    assert_eq!(
        beacon_count(&pool, Some("Vibrio"), None, None, None).await,
        0
    );
    assert_eq!(
        beacon_count(&pool, Some("NCBITaxon:1773"), None, None, None).await,
        0
    );

    // Update without taxon_id keeps it.
    let res = app
        .clone()
        .oneshot(post(
            "/pathogen-annotations",
            format!(
                r#"{{"drs_object_id":"{OBJECT_ID}","organism":"Vibrio cholerae","amr_genes":["catB9"]}}"#
            ),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        beacon_count(&pool, Some("NCBITaxon:666"), Some("catB9"), None, None).await,
        1
    );

    let res = app
        .clone()
        .oneshot(post(
            "/pathogen-annotations",
            format!(
                r#"{{"drs_object_id":"{OBJECT_ID}","organism":"Vibrio cholerae","taxon_id":0}}"#
            ),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}
