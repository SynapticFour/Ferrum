// SPDX-License-Identifier: Apache-2.0
//! ferrum-checks against a small mock of the Ferrum HTTP contract. The real gateway is
//! exercised in CI (`deploy/scripts/ci-minion-field-chain-e2e.sh`).

use axum::extract::{Multipart, Path};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use ferrum_checks::{any_failed, run, Options, Status, Suite};
use serde_json::{json, Value};

async fn spawn(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn opts(base: String, references: usize) -> Options {
    Options {
        base,
        peer: None,
        bearer: None,
        min_references: references,
        crypt4gh: None,
        infra: None,
        passport_object_id: "test-object-1".into(),
    }
}

async fn ingest_ont(mut mp: Multipart) -> Json<Value> {
    let mut meta_ok = false;
    let mut file_ok = false;
    while let Some(field) = mp.next_field().await.unwrap() {
        match field.name() {
            Some("ont_metadata") => {
                let v: Value = serde_json::from_str(&field.text().await.unwrap()).unwrap();
                meta_ok = v["organism"] == "Plasmodium falciparum";
            }
            Some("file") => file_ok = !field.bytes().await.unwrap().is_empty(),
            _ => {}
        }
    }
    assert!(meta_ok && file_ok);
    Json(json!({ "object_id": "obj/1" }))
}

async fn beacon(Json(body): Json<Value>) -> Json<Value> {
    let f = &body["query"]["filters"][0];
    let hit =
        f["id"] == "organism" && f["operator"] == "=" && f["value"] == "Plasmodium falciparum";
    Json(json!({ "meta": {}, "responseSummary": { "exists": hit } }))
}

fn healthy_gateway() -> Router {
    Router::new()
        .route(
            "/api/v1/references",
            get(|| async { Json(json!([{ "id": "a" }, { "id": "b" }])) }),
        )
        .route("/api/v1/ingest/ont", post(ingest_ont))
        .route(
            "/ga4gh/drs/v1/objects/:id",
            get(|Path(id): Path<String>| async move {
                assert_eq!(id, "obj/1");
                Json(json!({ "id": id, "ont_metrics": { "mean_qscore": 12.5 } }))
            }),
        )
        .route("/ga4gh/beacon/v2/g_variants/query", post(beacon))
}

#[tokio::test]
async fn healthy_gateway_passes_and_disabled_outbreak_skips() {
    let base = spawn(healthy_gateway()).await;
    let results = run(&Suite::ALL, &opts(base, 2)).await;
    assert!(!any_failed(&results), "{results:#?}");
    let passed = results.iter().filter(|r| r.status == Status::Pass).count();
    assert_eq!(passed, 4, "{results:#?}");
    // Outbreak routes are absent (404) → skip; no peer, key or broker → skips.
    assert!(results
        .iter()
        .any(|r| r.suite == Suite::Outbreak && r.status == Status::Skip));
    assert!(results
        .iter()
        .any(|r| r.suite == Suite::Federation && r.status == Status::Skip));
}

#[tokio::test]
async fn too_few_references_and_deprecated_beacon_answer_fail() {
    let app = Router::new()
        .route(
            "/api/v1/references",
            get(|| async { Json(json!([{ "id": "a" }])) }),
        )
        .route("/api/v1/ingest/ont", post(ingest_ont))
        .route(
            "/ga4gh/drs/v1/objects/:id",
            get(|| async { Json(json!({ "id": "x" })) }),
        )
        .route(
            "/ga4gh/beacon/v2/g_variants/query",
            post(|| async {
                let mut h = HeaderMap::new();
                h.insert("deprecation", "@1".parse().unwrap());
                (h, Json(json!({ "responseSummary": { "exists": true } })))
            }),
        );
    let base = spawn(app).await;
    let results = run(&[Suite::References, Suite::Ont], &opts(base, 6)).await;
    assert!(any_failed(&results));
    let failed: Vec<_> = results
        .iter()
        .filter(|r| r.status == Status::Fail)
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(failed.len(), 3, "{failed:?}");
}
