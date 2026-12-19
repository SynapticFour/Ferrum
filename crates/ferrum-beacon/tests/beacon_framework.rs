// SPDX-License-Identifier: Apache-2.0
//! Beacon v2 framework informational endpoints (ADR-042, G8). SQLite fixture.

use ferrum_beacon::router;
use ferrum_core::FerrumPool;
use http::{Method, Request, StatusCode};
use tower::ServiceExt;

async fn app() -> axum::Router {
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
    router(FerrumPool::Sqlite(pool))
}

async fn get(app: &axum::Router, uri: &str) -> (StatusCode, serde_json::Value) {
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(uri)
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

fn assert_informational_meta(v: &serde_json::Value) {
    assert_eq!(v["meta"]["beaconId"], "org.ga4gh.ferrum.beacon", "{v}");
    assert_eq!(v["meta"]["apiVersion"], "v2.0.0");
    assert!(v["meta"]["returnedSchemas"].is_array());
}

#[tokio::test]
async fn root_and_info_are_beacon_info_responses() {
    let app = app().await;
    for path in ["/", "/info"] {
        let (status, v) = get(&app, path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_informational_meta(&v);
        for field in ["id", "name", "apiVersion", "environment"] {
            assert!(
                v["response"][field].is_string(),
                "{path} response.{field}: {v}"
            );
        }
        assert!(v["response"]["organization"]["id"].is_string());
        assert!(v["response"]["organization"]["name"].is_string());
        assert!(v.get("id").is_none(), "no top-level id outside response");
    }
}

#[tokio::test]
async fn service_info_follows_ga4gh_service_info() {
    let (status, v) = get(&app().await, "/service-info").await;
    assert_eq!(status, StatusCode::OK);
    for field in ["id", "name", "version"] {
        assert!(v[field].is_string(), "{field}: {v}");
    }
    assert_eq!(v["type"]["group"], "org.ga4gh");
    assert_eq!(v["type"]["artifact"], "beacon");
    assert!(v["organization"]["name"].is_string() && v["organization"]["url"].is_string());
    assert!(v.get("meta").is_none());
    assert!(v.get("filteringTerms").is_none());
}

#[tokio::test]
async fn configuration_entry_types_and_map() {
    let app = app().await;

    let (status, v) = get(&app, "/configuration").await;
    assert_eq!(status, StatusCode::OK);
    assert_informational_meta(&v);
    let c = &v["response"];
    assert!(c["$schema"].is_string());
    assert!(["PROD", "TEST", "DEV"].contains(
        &c["maturityAttributes"]["productionStatus"]
            .as_str()
            .unwrap()
    ));
    assert_eq!(c["securityAttributes"]["defaultGranularity"], "boolean");
    let gv = &c["entryTypes"]["genomicVariant"];
    for field in ["id", "name", "partOfSpecification"] {
        assert!(gv[field].is_string(), "{field}");
    }
    assert!(gv["ontologyTermForThisType"]["id"].is_string());
    assert!(gv["defaultSchema"]["referenceToSchemaDefinition"].is_string());

    let (status, v) = get(&app, "/entry_types").await;
    assert_eq!(status, StatusCode::OK);
    assert_informational_meta(&v);
    assert_eq!(
        v["response"]["entryTypes"]["genomicVariant"]["id"],
        "genomicVariant"
    );

    let (status, v) = get(&app, "/map").await;
    assert_eq!(status, StatusCode::OK);
    assert_informational_meta(&v);
    let set = &v["response"]["endpointSets"]["genomicVariant"];
    assert_eq!(set["entryType"], "genomicVariant");
    assert!(set["rootUrl"]
        .as_str()
        .unwrap()
        .ends_with("/ga4gh/beacon/v2/g_variants"));
}
