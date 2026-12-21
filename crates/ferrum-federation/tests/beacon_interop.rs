// SPDX-License-Identifier: Apache-2.0
//! Beacon v2 interop of federated queries (v0.5.8): `start`/`end` as arrays,
//! `variantType`, the pre-v0.5.8 fallback, and peers that take no filtered queries.

use axum::{extract::State, http::StatusCode as AxStatus, routing::post, Json, Router};
use ferrum_beacon::router_with_services;
use ferrum_core::config::{AggregateStrategy, FederationConfig, FerrumPeerConfig};
use ferrum_core::FerrumPool;
use ferrum_federation::{FederationClient, FederationRuntime};
use http::{Method, Request, StatusCode};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

type Seen = Arc<Mutex<Vec<Value>>>;

/// How a mock peer treats `start`/`end`.
#[derive(Clone, Copy)]
enum PeerKind {
    /// Like bycon (Progenetix): arrays only, scalars give HTTP 500; unknown filters 422.
    Strict,
    /// Like Ferrum before v0.5.8: scalars only, arrays give HTTP 422.
    OldFerrum,
}

async fn spawn_peer(kind: PeerKind, count: i64) -> (String, Seen) {
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let handler = move |State(seen): State<Seen>, Json(body): Json<Value>| async move {
        seen.lock().unwrap().push(body.clone());
        let rp = &body["query"]["requestParameters"];
        let start_is_array = rp["start"].is_array();
        let ok = match kind {
            PeerKind::Strict => {
                if rp.get("start").is_some() && !start_is_array {
                    return (AxStatus::INTERNAL_SERVER_ERROR, Json(json!({})));
                }
                let filters = body["query"]["filters"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                if !filters.is_empty() {
                    return (
                        AxStatus::UNPROCESSABLE_ENTITY,
                        Json(
                            json!({"error": {"errorCode": 422, "errorMessage": "no valid query"}}),
                        ),
                    );
                }
                true
            }
            PeerKind::OldFerrum => !start_is_array,
        };
        if !ok {
            return (AxStatus::UNPROCESSABLE_ENTITY, Json(json!({})));
        }
        (
            AxStatus::OK,
            Json(json!({"responseSummary": {"exists": count > 0, "numTotalResults": count}})),
        )
    };
    let app = Router::new()
        .route("/beacon/g_variants", post(handler))
        .with_state(Arc::clone(&seen));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}/beacon"), seen)
}

async fn memory_pool() -> sqlx::SqlitePool {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .unwrap();
    ferrum_core::migrate::run_shared_migrations(&FerrumPool::Sqlite(pool.clone()))
        .await
        .expect("shared migrations");
    sqlx::query(
        "INSERT OR IGNORE INTO beacon_datasets (id, name, description, assembly_id)
         VALUES ('default', 'default', 'default', 'GRCh38')",
    )
    .execute(&pool)
    .await
    .unwrap();
    // One SNV inside the TP53 window used below.
    sqlx::query(
        "INSERT INTO beacon_variants (dataset_id, chromosome, start, \"end\", reference, alternate, variant_type)
         VALUES ('default', 'chr17', 7675087, 7675087, 'C', 'T', 'SNV')",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool
}

fn peer(name: &str, url: &str, forward_filters: bool) -> FerrumPeerConfig {
    FerrumPeerConfig {
        name: name.into(),
        beacon_endpoint: url.into(),
        public_key: None,
        timeout_ms: 3000,
        service_token: None,
        forward_filters,
    }
}

async fn app_with_peers(peers: Vec<FerrumPeerConfig>) -> Router {
    let pool = memory_pool().await;
    let federation = FederationClient::new(
        FederationRuntime::from_config(&FederationConfig {
            enabled: true,
            peers,
            fan_out_parallel: true,
            aggregate_strategy: AggregateStrategy::Union,
            peer_requests_per_minute: 100,
        })
        .unwrap(),
    );
    router_with_services(
        FerrumPool::Sqlite(pool),
        None,
        Some(Arc::new(ferrum_federation::BeaconPeerFederation::new(
            Arc::new(federation),
            None,
        ))),
        None,
        None,
    )
}

async fn send(app: Router, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(b) => {
            req = req.header("content-type", "application/json");
            axum::body::Body::from(b.to_string())
        }
        None => axum::body::Body::empty(),
    };
    let resp = app.oneshot(req.body(body).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

const TP53_DELETIONS: &str = "/federated/g_variants?referenceName=17&start=7500000,7674000\
&end=7675000,7800000&variantType=EFO:0030067&requestedGranularity=count";

#[tokio::test]
async fn bracket_and_variant_type_reach_a_strict_peer_as_arrays() {
    let (url, seen) = spawn_peer(PeerKind::Strict, 1932).await;
    let app = app_with_peers(vec![peer("progenetix", &url, false)]).await;
    let (status, v) = send(app, Method::GET, TP53_DELETIONS, None).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    // The local node holds an SNV in the window but no deletion: 0 locally.
    assert_eq!(v["info"]["federation"]["local"]["count"], 0, "{v}");
    assert_eq!(v["responseSummary"]["numTotalResults"], 1932, "{v}");
    let body = seen.lock().unwrap()[0].clone();
    let rp = &body["query"]["requestParameters"];
    assert_eq!(rp["start"], json!([7500000, 7674000]));
    assert_eq!(rp["end"], json!([7675000, 7800000]));
    assert_eq!(rp["variantType"], "EFO:0030067");
    assert!(
        rp.get("referenceBases").is_none(),
        "unset parameters are left out: {rp}"
    );
}

#[tokio::test]
async fn single_position_goes_out_as_one_element_arrays() {
    let (url, seen) = spawn_peer(PeerKind::Strict, 0).await;
    let app = app_with_peers(vec![peer("strict", &url, true)]).await;
    let (status, v) = send(
        app,
        Method::GET,
        "/federated/g_variants?referenceName=17&start=7675087&referenceBases=C&alternateBases=T&requestedGranularity=count",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert!(v["info"]["federation"]["warnings"].is_null(), "{v}");
    assert_eq!(v["responseSummary"]["numTotalResults"], 1, "local SNV: {v}");
    let rp = seen.lock().unwrap()[0]["query"]["requestParameters"].clone();
    assert_eq!(rp["start"], json!([7675087]));
    assert_eq!(rp["end"], json!([7675087]));
}

#[tokio::test]
async fn old_ferrum_peer_is_asked_again_in_its_shape() {
    let (url, seen) = spawn_peer(PeerKind::OldFerrum, 2).await;
    let app = app_with_peers(vec![peer("edge", &url, true)]).await;
    let (status, v) = send(
        app,
        Method::GET,
        "/federated/g_variants?referenceName=1&start=1000&referenceBases=A&alternateBases=T&requestedGranularity=count",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert!(v["info"]["federation"]["warnings"].is_null(), "{v}");
    assert_eq!(v["responseSummary"]["numTotalResults"], 2, "{v}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2, "array form, then the old form");
    assert_eq!(seen[1]["query"]["requestParameters"]["start"], json!(1000));
}

#[tokio::test]
async fn no_fallback_when_the_old_shape_cannot_carry_the_query() {
    let (url, seen) = spawn_peer(PeerKind::OldFerrum, 2).await;
    let app = app_with_peers(vec![peer("edge", &url, true)]).await;
    let (status, v) = send(app, Method::GET, TP53_DELETIONS, None).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(seen.lock().unwrap().len(), 1);
    let peers = v["info"]["federation"]["peerResults"].as_array().unwrap();
    assert!(peers[0]["error"].as_str().unwrap().contains("422"), "{v}");
    assert_eq!(v["responseSummary"]["numTotalResults"], 0, "{v}");
}

#[tokio::test]
async fn filtered_query_skips_a_peer_without_forward_filters() {
    let (url, seen) = spawn_peer(PeerKind::Strict, 1932).await;
    let app = app_with_peers(vec![peer("progenetix", &url, false)]).await;
    let body = json!({
        "meta": {"apiVersion": "v2.0.0"},
        "query": {"filters": [{"id": "NCBITaxon:666"}], "requestedGranularity": "count"}
    });
    let (status, v) = send(app, Method::POST, "/federated/g_variants", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert!(
        seen.lock().unwrap().is_empty(),
        "the peer must not be asked"
    );
    assert!(
        v["info"]["federation"]["warnings"].is_null(),
        "skipped is no warning: {v}"
    );
    let peers = v["info"]["federation"]["peerResults"].as_array().unwrap();
    assert_eq!(peers[0]["peer"], "progenetix");
    assert!(peers[0]["skipped"].is_string(), "{v}");
    assert!(peers[0]["error"].is_null(), "{v}");
}

async fn local_app() -> Router {
    router_with_services(
        FerrumPool::Sqlite(memory_pool().await),
        None,
        None,
        None,
        None,
    )
}

fn count_body(rp: Value) -> Value {
    json!({"meta": {"apiVersion": "v2.0.0"}, "query": {"requestParameters": rp, "requestedGranularity": "count"}})
}

#[tokio::test]
async fn receiver_takes_arrays_and_single_integers() {
    for start in [json!([7675087]), json!(7675087)] {
        let (status, v) = send(
            local_app().await,
            Method::POST,
            "/g_variants",
            Some(count_body(json!({
                "referenceName": "17", "start": start, "referenceBases": "C", "alternateBases": "T"
            }))),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{start}: {v}");
        assert_eq!(v["responseSummary"]["numTotalResults"], 1, "{start}: {v}");
    }
    let (status, _) = send(
        local_app().await,
        Method::POST,
        "/g_variants",
        Some(count_body(
            json!({"referenceName": "17", "start": [1, 2, 3]}),
        )),
    )
    .await;
    assert!(status.is_client_error(), "three values: {status}");
}

#[tokio::test]
async fn receiver_bracket_and_variant_type() {
    let bracket = json!({
        "referenceName": "17", "start": [7500000, 7674000], "end": [7675000, 7800000]
    });
    let (_, v) = send(
        local_app().await,
        Method::POST,
        "/g_variants",
        Some(count_body(bracket.clone())),
    )
    .await;
    assert_eq!(
        v["responseSummary"]["numTotalResults"], 1,
        "bracket covers the SNV: {v}"
    );

    let mut del = bracket.clone();
    del["variantType"] = json!("EFO:0030067");
    let (status, v) = send(
        local_app().await,
        Method::POST,
        "/g_variants",
        Some(count_body(del)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(
        v["responseSummary"]["numTotalResults"], 0,
        "no deletions held: {v}"
    );

    let mut snv = bracket;
    snv["variantType"] = json!("SNV");
    let (_, v) = send(
        local_app().await,
        Method::POST,
        "/g_variants",
        Some(count_body(snv)),
    )
    .await;
    assert_eq!(v["responseSummary"]["numTotalResults"], 1, "{v}");

    let (status, v) = send(
        local_app().await,
        Method::GET,
        "/g_variants?referenceName=17&start=7600000,7675000&end=7675100&variantType=SNP&requestedGranularity=count",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(v["responseSummary"]["numTotalResults"], 1, "{v}");
}
