// SPDX-License-Identifier: Apache-2.0
//! Pathogen Beacon filters and human-genomics regression (SQLite fixtures).

use ferrum_beacon::router;
use ferrum_core::FerrumPool;
use http::{Method, Request, StatusCode};
use tower::ServiceExt;

async fn seeded_pool() -> FerrumPool {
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
        "INSERT INTO beacon_datasets (id, name, description, assembly_id) VALUES ('ds-hg38', 'Human', 'test', 'GRCh38')",
    )
    .execute(&pool)
    .await
    .expect("dataset");

    sqlx::query(
        "INSERT INTO beacon_variants (dataset_id, chromosome, start, \"end\", reference, alternate, variant_type)
         VALUES ('ds-hg38', '1', 100000, 100000, 'A', 'G', 'SNV')",
    )
    .execute(&pool)
    .await
    .expect("variant");

    let repo = ferrum_beacon::repo::BeaconRepo::new(FerrumPool::Sqlite(pool.clone()));
    repo.insert_pathogen_annotation(
        "p-amr",
        "Klebsiella_pneumoniae",
        &["blaNDM-1".to_string()],
        None,
        Some(10.0),
        None,
        None,
    )
    .await
    .expect("pathogen");
    repo.insert_pathogen_annotation(
        "p-tb",
        "Mycobacterium_tuberculosis",
        &[],
        None,
        None,
        None,
        None,
    )
    .await
    .expect("tb");

    FerrumPool::Sqlite(pool)
}

fn beacon_query(body: serde_json::Value) -> Request<axum::body::Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/g_variants/query")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap()
}

#[tokio::test]
async fn test_pathogen_filter_amr() {
    let app = router(seeded_pool().await);
    let body = serde_json::json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": {
            "filters": [
                { "id": "organism", "operator": "=", "value": "Klebsiella_pneumoniae" },
                { "id": "amrGene", "operator": "=", "value": "blaNDM-1" }
            ],
            "requestParameters": { "requestedGranularity": "boolean" }
        }
    });
    let resp = app.oneshot(beacon_query(body)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let v: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(v["responseSummary"]["exists"], true);
}

#[tokio::test]
async fn test_organism_filter_in_filters_array() {
    let app = router(seeded_pool().await);
    let body = serde_json::json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": {
            "filters": [{
                "id": "organism", "operator": "=", "value": "Mycobacterium_tuberculosis"
            }],
            "requestParameters": { "requestedGranularity": "boolean" }
        }
    });
    let resp = app.oneshot(beacon_query(body)).await.unwrap();
    let v: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(v["responseSummary"]["exists"], true);
}

#[tokio::test]
async fn test_human_genomics_unaffected_with_pathogen_data_present() {
    let app = router(seeded_pool().await);

    let human = serde_json::json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": {
            "requestParameters": {
                "assemblyId": "GRCh38",
                "referenceName": "1",
                "start": 100000,
                "requestedGranularity": "boolean"
            }
        }
    });
    let human_resp = app.clone().oneshot(beacon_query(human)).await.unwrap();
    assert_eq!(human_resp.status(), StatusCode::OK);
    let hv: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(human_resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(hv["responseSummary"]["exists"], true);

    let pathogen = serde_json::json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": {
            "filters": [{ "id": "organism", "operator": "=", "value": "Mycobacterium_tuberculosis" }],
            "requestParameters": { "requestedGranularity": "boolean" }
        }
    });
    let p_resp = app.oneshot(beacon_query(pathogen)).await.unwrap();
    let pv: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(p_resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(pv["responseSummary"]["exists"], true);
}

#[tokio::test]
async fn test_human_query_without_pathogen_fields_unchanged_negative() {
    let app = router(seeded_pool().await);
    let body = serde_json::json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": {
            "requestParameters": {
                "assemblyId": "GRCh38",
                "referenceName": "1",
                "start": 999999,
                "requestedGranularity": "boolean"
            }
        }
    });
    let resp = app.oneshot(beacon_query(body)).await.unwrap();
    let v: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(v["responseSummary"]["exists"], false);
}

// --- ADR-042: Beacon v2 spec filters -------------------------------------------------

async fn pool_with_taxon() -> FerrumPool {
    let pool = seeded_pool().await;
    if let FerrumPool::Sqlite(p) = &pool {
        sqlx::query("UPDATE pathogen_annotations SET taxon_id = 573 WHERE id = 'p-amr'")
            .execute(p)
            .await
            .expect("taxon");
    }
    pool
}

async fn call(
    app: axum::Router,
    req: Request<axum::body::Body>,
) -> (StatusCode, http::HeaderMap, serde_json::Value) {
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        headers,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

fn get(uri: &str) -> Request<axum::body::Body> {
    Request::builder()
        .method(Method::GET)
        .uri(uri)
        .body(axum::body::Body::empty())
        .unwrap()
}

#[tokio::test]
async fn spec_filters_find_pathogen_without_deprecation() {
    let app = router(pool_with_taxon().await);
    let body = serde_json::json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": {
            "filters": [
                { "id": "NCBITaxon:573" },
                { "id": "amrGene", "operator": "=", "value": "blaNDM-1" },
                { "id": "qScore", "operator": ">=", "value": 9 }
            ],
            "requestParameters": { "requestedGranularity": "count" }
        }
    });
    let (status, headers, json) = call(app, beacon_query(body)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["responseSummary"]["exists"], true);
    assert_eq!(json["responseSummary"]["numTotalResults"], 1);
    assert!(headers.get("deprecation").is_none());
    assert!(json["info"]["deprecations"].is_null());
}

#[tokio::test]
async fn spec_filters_exclude_by_qscore_and_name() {
    let app = router(pool_with_taxon().await);
    let body = serde_json::json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": {
            "filters": [
                { "id": "organism", "operator": "=", "value": "klebsiella pneumoniae" },
                { "id": "qScore", "operator": ">=", "value": 20 }
            ],
            "requestParameters": {}
        }
    });
    let (status, _, json) = call(app, beacon_query(body)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["responseSummary"]["exists"], false);
}

#[tokio::test]
async fn get_with_ncbitaxon_filter() {
    let app = router(pool_with_taxon().await);
    let (status, headers, json) = call(app, get("/g_variants?filters=NCBITaxon:573")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["responseSummary"]["exists"], true);
    assert!(headers.get("deprecation").is_none());
}

#[tokio::test]
async fn legacy_pathogen_forms_are_gone() {
    // G7 (v0.5.0): the v0.4.x `organism=` parameter and `PathoGenFilter` id no longer
    // select pathogen data, and nothing is answered with deprecation headers.
    let app = router(pool_with_taxon().await);
    let (_, headers, json) = call(
        app.clone(),
        get("/g_variants?organism=Klebsiella_pneumoniae"),
    )
    .await;
    assert!(headers.get("deprecation").is_none());
    assert!(json["info"]["deprecations"].is_null());
    assert_ne!(json["responseSummary"]["exists"], true);

    let body = serde_json::json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": {
            "filters": [{ "id": "PathoGenFilter", "organism": "Mycobacterium tuberculosis" }],
            "requestParameters": {}
        }
    });
    let (_, headers, json) = call(app, beacon_query(body)).await;
    assert!(headers.get("deprecation").is_none());
    assert_ne!(json["responseSummary"]["exists"], true);
}

#[tokio::test]
async fn bad_spec_filter_is_a_client_error() {
    let app = router(pool_with_taxon().await);
    let body = serde_json::json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": {
            "filters": [{ "id": "amrGene", "operator": ">", "value": "blaNDM-1" }],
            "requestParameters": {}
        }
    });
    let (status, _, _) = call(app, beacon_query(body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn filtering_terms_list_taxa_and_alphanumeric_terms() {
    let app = router(pool_with_taxon().await);
    let (status, _, json) = call(app, get("/filtering_terms")).await;
    assert_eq!(status, StatusCode::OK);
    let terms = json["response"]["filteringTerms"].as_array().unwrap();
    assert!(terms.iter().any(|t| t["id"] == "NCBITaxon:573"
        && t["type"] == "ontologyTerm"
        && t["label"] == "Klebsiella pneumoniae"));
    for id in ["organism", "amrGene", "serotype", "qScore"] {
        assert!(
            terms
                .iter()
                .any(|t| t["id"] == id && t["type"] == "alphanumeric"),
            "{id}"
        );
    }
    assert_eq!(
        json["response"]["resources"][0]["namespacePrefix"],
        "NCBITaxon"
    );
}

#[tokio::test]
async fn service_info_has_no_custom_filtering_terms() {
    let app = router(pool_with_taxon().await);
    let (_, _, json) = call(app, get("/service-info")).await;
    assert!(json.get("filteringTerms").is_none());
}

/// Beacon v2 request bodies: `requestParameters` is optional, and `requestedGranularity`
/// sits on `query`.
#[tokio::test]
async fn spec_request_body_without_request_parameters() {
    let app = router(pool_with_taxon().await);
    let body = serde_json::json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": {
            "filters": [{ "id": "NCBITaxon:573" }],
            "requestedGranularity": "count"
        }
    });
    let req = Request::builder()
        .method(Method::POST)
        .uri("/g_variants")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    let (status, _, json) = call(app.clone(), req).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["responseSummary"]["numTotalResults"], 1);

    // Filters only, default granularity (boolean).
    let body = serde_json::json!({ "query": { "filters": [{ "id": "NCBITaxon:573" }] } });
    let req = Request::builder()
        .method(Method::POST)
        .uri("/g_variants")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    let (status, _, json) = call(app, req).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["responseSummary"]["exists"], true);
}
