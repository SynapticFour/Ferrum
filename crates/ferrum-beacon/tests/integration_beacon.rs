// SPDX-License-Identifier: Apache-2.0
use ferrum_beacon::router;
use ferrum_core::FerrumPool;
use http::{Method, Request, StatusCode};
use serde::Deserialize;
use sqlx::PgPool;
use tower::ServiceExt;

fn fixtures_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

#[derive(Debug, Deserialize)]
struct DatasetFixture {
    id: String,
    name: String,
    description: String,
    assembly_id: String,
}

#[derive(Debug, Deserialize)]
struct VariantFixture {
    dataset_id: String,
    chromosome: String,
    start: i64,
    end: i64,
    reference: String,
    alternate: String,
    variant_type: String,
}

async fn seed_fixtures(pool: &PgPool) {
    // Load JSON fixtures from repo.
    let datasets: Vec<DatasetFixture> = {
        let p = fixtures_dir().join("datasets.json");
        let s = std::fs::read_to_string(&p).expect("read datasets.json");
        serde_json::from_str(&s).expect("parse datasets.json")
    };

    let variants: Vec<VariantFixture> = {
        let p = fixtures_dir().join("genomic_variations.json");
        let s = std::fs::read_to_string(&p).expect("read genomic_variations.json");
        serde_json::from_str(&s).expect("parse genomic_variations.json")
    };

    let dataset_ids: Vec<String> = datasets.iter().map(|d| d.id.clone()).collect();

    // Cleanup any pre-existing fixture data to keep the test idempotent.
    // (Using array binding keeps this safe and avoids building ad-hoc SQL strings.)
    sqlx::query("DELETE FROM beacon_variants WHERE dataset_id = ANY($1)")
        .bind(&dataset_ids)
        .execute(pool)
        .await
        .expect("delete fixture variants");

    sqlx::query("DELETE FROM beacon_datasets WHERE id = ANY($1)")
        .bind(&dataset_ids)
        .execute(pool)
        .await
        .expect("delete fixture datasets");

    for d in datasets {
        sqlx::query(
            "INSERT INTO beacon_datasets (id, name, description, assembly_id) VALUES ($1, $2, $3, $4)",
        )
        .bind(d.id)
        .bind(d.name)
        .bind(d.description)
        .bind(d.assembly_id)
        .execute(pool)
        .await
        .expect("insert fixture dataset");
    }

    for v in variants {
        sqlx::query(
            "INSERT INTO beacon_variants (dataset_id, chromosome, start, \"end\", reference, alternate, variant_type)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(v.dataset_id)
        .bind(v.chromosome)
        .bind(v.start)
        .bind(v.end)
        .bind(v.reference)
        .bind(v.alternate)
        .bind(v.variant_type)
        .execute(pool)
        .await
        .expect("insert fixture variant");
    }
}

fn beacon_variant_query_envelope(request_parameters: serde_json::Value) -> serde_json::Value {
    // Learned from HelixTest: Beacon v2 `/query` payload is wrapped.
    // HelixTest sends:
    // { "meta": { "apiVersion": "v2.0.0" }, "query": { "requestParameters": {...} } }
    serde_json::json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": { "requestParameters": request_parameters }
    })
}

fn beacon_variant_query_envelope_with_filters(
    request_parameters: serde_json::Value,
    filters: serde_json::Value,
) -> serde_json::Value {
    // Same wrapper as HelixTest, but includes Beacon `query.filters`.
    // Learned from beacon2-pi-api: OR-groups are represented by nested arrays.
    serde_json::json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": {
            "filters": filters,
            "requestParameters": request_parameters
        }
    })
}

async fn post_json(
    app: &axum::Router,
    uri: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header("content-type", "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .expect("build request");

    let resp = app.clone().oneshot(req).await.expect("oneshot");
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10 * 1024 * 1024)
        .await
        .expect("read response body");
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::json!({}));
    (status, json)
}

async fn get_json(app: &axum::Router, uri: &str) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .method(Method::GET)
        .uri(uri)
        .body(axum::body::Body::empty())
        .expect("build request");

    let resp = app.clone().oneshot(req).await.expect("oneshot");
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10 * 1024 * 1024)
        .await
        .expect("read response body");
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::json!({}));
    (status, json)
}

/// The database this suite needs, or a visible reason there is none.
///
/// Every test here used to begin `match std::env::var("DATABASE_URL") { Ok(v) => v,
/// Err(_) => return }`. A `return` from a Rust test is a **pass**: without the
/// variable, all nine reported green while touching nothing. CI does run them --
/// `make prove` is `cargo test --workspace --all-targets` -- but no workflow sets
/// `DATABASE_URL`, and CI's own Postgres services export `PROFILE_DATABASE_URL`.
/// So every CI run has invoked these nine, and every one of them returned on the
/// first line: the suite has been reporting a result it never measured.
///
/// Skipping is still right for a laptop with no Postgres. Skipping *silently* is
/// not. What this actually buys, stated plainly because the first version of this
/// comment claimed more: the harness captures stderr for a passing test, so
/// `cargo test` still prints `ok` and the SKIPPED lines show only under
/// `--nocapture`. The guarantee is narrower and is the one that matters -- where
/// the caller declares a database will be there (`FERRUM_REQUIRE_DB_TESTS=1`,
/// which CI sets whenever it starts a Postgres), a missing one is a failure. CI
/// can no longer report these nine as passed without having run them.
fn database_url_or_skip(test: &str) -> Option<String> {
    match std::env::var("DATABASE_URL") {
        Ok(v) if !v.is_empty() => Some(v),
        _ => {
            if std::env::var("FERRUM_REQUIRE_DB_TESTS").as_deref() == Ok("1") {
                panic!(
                    "{test}: DATABASE_URL is unset while FERRUM_REQUIRE_DB_TESTS=1. The \
                     caller said a database would be there; running this as a pass would \
                     report a result nobody measured."
                );
            }
            eprintln!(
                "SKIPPED {test}: DATABASE_URL is unset, so this test measured nothing. \
                 Set it to a Postgres instance to run it."
            );
            None
        }
    }
}

#[tokio::test]
async fn beacon_variants_exists_positive_and_negative() {
    let Some(database_url) = database_url_or_skip("beacon_variants_exists_positive_and_negative")
    else {
        return;
    };
    let pool = PgPool::connect(&database_url).await.expect("connect pool");

    seed_fixtures(&pool).await;

    // Build the real router (no mocking).
    let app = router(FerrumPool::Postgres(pool.clone()));

    // Positive: referenceName=1, start=1000, referenceBases=A, alternateBases=T
    let positive_params = serde_json::json!({
        "assemblyId": "GRCh38",
        "referenceName": "1",
        "start": 1000,
        "referenceBases": "A",
        "alternateBases": "T"
    });
    let (status, json) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(positive_params),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/exists").and_then(|x| x.as_bool()),
        Some(true)
    );

    // Negative: referenceName=1, start=999999999, referenceBases=C, alternateBases=G
    let negative_params = serde_json::json!({
        "assemblyId": "GRCh38",
        "referenceName": "1",
        "start": 999999999,
        "referenceBases": "C",
        "alternateBases": "G"
    });
    let (status, json) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(negative_params),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/exists").and_then(|x| x.as_bool()),
        Some(false)
    );
}

#[tokio::test]
async fn beacon_rejects_invalid_inputs() {
    let Some(database_url) = database_url_or_skip("beacon_rejects_invalid_inputs") else {
        return;
    };
    let pool = PgPool::connect(&database_url).await.expect("connect pool");

    seed_fixtures(&pool).await;

    let app = router(FerrumPool::Postgres(pool.clone()));

    // invalid assemblyId -> 400
    let params = serde_json::json!({
        "assemblyId": "BAD_ASSEMBLY",
        "referenceName": "1",
        "start": 1000,
        "referenceBases": "A",
        "alternateBases": "T"
    });
    let (status, _) = post_json(&app, "/query", beacon_variant_query_envelope(params)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // start > end -> 400
    let params = serde_json::json!({
        "assemblyId": "GRCh38",
        "referenceName": "1",
        "start": 2000,
        "end": 1000,
        "referenceBases": "A",
        "alternateBases": "T"
    });
    let (status, _) = post_json(&app, "/query", beacon_variant_query_envelope(params)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // requestedGranularity=record -> 400 (Ferrum rejects records)
    let params = serde_json::json!({
        "assemblyId": "GRCh38",
        "referenceName": "1",
        "start": 1000,
        "referenceBases": "A",
        "alternateBases": "T",
        "requestedGranularity": "record"
    });
    let (status, _) = post_json(&app, "/query", beacon_variant_query_envelope(params)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn beacon_variants_count_and_end_defaulting() {
    let Some(database_url) = database_url_or_skip("beacon_variants_count_and_end_defaulting")
    else {
        return;
    };
    let pool = PgPool::connect(&database_url).await.expect("connect pool");
    seed_fixtures(&pool).await;
    let app = router(FerrumPool::Postgres(pool.clone()));

    let params = serde_json::json!({
        "assemblyId": "GRCh38",
        "referenceName": "chr1",
        "start": 1000,
        "end": 1000,
        "referenceBases": "A",
        "alternateBases": "T",
        "requestedGranularity": "count"
    });
    let (status, json) = post_json(&app, "/query", beacon_variant_query_envelope(params)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/exists").and_then(|x| x.as_bool()),
        None
    );
    assert_eq!(
        json.pointer("/response/count").and_then(|x| x.as_i64()),
        Some(1)
    );

    let params = serde_json::json!({
        "assemblyId": "GRCh38",
        "referenceName": "1",
        "start": 2000,
        "end": 2000,
        "referenceBases": "A",
        "alternateBases": "T",
        "requestedGranularity": "count"
    });
    let (status, json) = post_json(&app, "/query", beacon_variant_query_envelope(params)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/count").and_then(|x| x.as_i64()),
        Some(0)
    );

    // end default: omit "end" -> treat end=start and still hit
    let params = serde_json::json!({
        "assemblyId": "GRCh38",
        "referenceName": "1",
        "start": 1000,
        "referenceBases": "A",
        "alternateBases": "T",
        "requestedGranularity": "boolean"
    });
    let (status, json) = post_json(&app, "/query", beacon_variant_query_envelope(params)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/exists").and_then(|x| x.as_bool()),
        Some(true)
    );
}

#[tokio::test]
async fn beacon_sanitizes_and_rejects_record_granularity() {
    let Some(database_url) =
        database_url_or_skip("beacon_sanitizes_and_rejects_record_granularity")
    else {
        return;
    };
    let pool = PgPool::connect(&database_url).await.expect("connect pool");
    seed_fixtures(&pool).await;
    let app = router(FerrumPool::Postgres(pool.clone()));

    let params = serde_json::json!({
        "assemblyId": "GRCh38",
        "referenceName": "1$",
        "start": 1000,
        "referenceBases": "A",
        "alternateBases": "T"
    });
    let (status, _) = post_json(&app, "/query", beacon_variant_query_envelope(params)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let params = serde_json::json!({
        "assemblyId": "GRCh38",
        "referenceName": "1",
        "start": 1000,
        "referenceBases": "A",
        "alternateBases": "T",
        "requestedGranularity": "record"
    });
    let (status, _) = post_json(&app, "/query", beacon_variant_query_envelope(params)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn beacon_routes_and_shapes() {
    let Some(database_url) = database_url_or_skip("beacon_routes_and_shapes") else {
        return;
    };
    let pool = PgPool::connect(&database_url).await.expect("connect pool");
    seed_fixtures(&pool).await;
    let app = router(FerrumPool::Postgres(pool.clone()));

    let params = serde_json::json!({
        "assemblyId": "GRCh38",
        "referenceName": "1",
        "start": 1000,
        "referenceBases": "A",
        "alternateBases": "T"
    });
    let (status, json) = post_json(
        &app,
        "/g_variants/query",
        beacon_variant_query_envelope(params),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/exists").and_then(|x| x.as_bool()),
        Some(true)
    );

    let (status, json) = get_json(&app, "/info").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/id").and_then(|v| v.as_str()),
        Some("org.ga4gh.ferrum.beacon")
    );

    let (status, _) = get_json(&app, "/service-info").await;
    assert_eq!(status, StatusCode::OK);

    let (status, json) = get_json(&app, "/map").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        json["response"]["endpointSets"]["genomicVariant"]["rootUrl"]
            .as_str()
            .is_some_and(|u| u.ends_with("/g_variants"))
    );

    let (status, json) = post_json(&app, "/individuals/query", serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(json
        .get("response")
        .and_then(|r| r.get("individuals"))
        .is_some());

    let (status, json) = post_json(&app, "/biosamples/query", serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(json
        .get("response")
        .and_then(|r| r.get("biosamples"))
        .is_some());
}

#[tokio::test]
async fn beacon_fixture_bulk_positive_and_negative_queries() {
    let Some(database_url) =
        database_url_or_skip("beacon_fixture_bulk_positive_and_negative_queries")
    else {
        return;
    };
    let pool = PgPool::connect(&database_url).await.expect("connect pool");
    seed_fixtures(&pool).await;
    let app = router(FerrumPool::Postgres(pool.clone()));

    // Best-effort: validate that seeded fixtures cover multiple positive coords
    // and that missing coords report exists=false.
    //
    // Learned from HelixTest: we must speak the wrapped Beacon v2 `/query` payload.
    let reference_bases = "A";
    let alternate_bases = "T";
    let assembly_id = "GRCh38";

    for start in 1000i64..1020i64 {
        let params = serde_json::json!({
            "assemblyId": assembly_id,
            "referenceName": "1",
            "start": start,
            "referenceBases": reference_bases,
            "alternateBases": alternate_bases
        });
        let (status, json) = post_json(&app, "/query", beacon_variant_query_envelope(params)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            json.pointer("/response/exists").and_then(|x| x.as_bool()),
            Some(true),
            "expected exists=true for start={start}"
        );
    }

    for start in [2000i64, 2001, 2002, 999999998, 999999999] {
        let params = serde_json::json!({
            "assemblyId": assembly_id,
            "referenceName": "1",
            "start": start,
            "referenceBases": reference_bases,
            "alternateBases": alternate_bases
        });
        let (status, json) = post_json(&app, "/query", beacon_variant_query_envelope(params)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            json.pointer("/response/exists").and_then(|x| x.as_bool()),
            Some(false),
            "expected exists=false for start={start}"
        );
    }
}

#[tokio::test]
async fn beacon_integration_matrix_min_20_checks() {
    let Some(database_url) = database_url_or_skip("beacon_integration_matrix_min_20_checks") else {
        return;
    };
    let pool = PgPool::connect(&database_url).await.expect("connect pool");
    seed_fixtures(&pool).await;
    let app = router(FerrumPool::Postgres(pool.clone()));

    // 1) Known variant exists (chr1 + allele match).
    let (status, json) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(serde_json::json!({
            "assemblyId": "GRCh38",
            "referenceName": "chr1",
            "start": 1000,
            "end": 1000,
            "referenceBases": "A",
            "alternateBases": "T"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/exists").and_then(|x| x.as_bool()),
        Some(true)
    );

    // 2) Same coordinate but wrong allele -> exists=false.
    let (status, json) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(serde_json::json!({
            "assemblyId": "GRCh38",
            "referenceName": "chr1",
            "start": 1000,
            "end": 1000,
            "referenceBases": "C",
            "alternateBases": "G"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/exists").and_then(|x| x.as_bool()),
        Some(false)
    );

    // 3) end omitted -> end defaults to start.
    let (status, json) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(serde_json::json!({
            "assemblyId": "GRCh38",
            "referenceName": "1",
            "start": 1000,
            "referenceBases": "A",
            "alternateBases": "T"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/exists").and_then(|x| x.as_bool()),
        Some(true)
    );

    // 4) Coordinate-only match: omit referenceBases/alternateBases -> exists=true.
    let (status, json) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(serde_json::json!({
            "assemblyId": "GRCh38",
            "referenceName": "1",
            "start": 1000
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/exists").and_then(|x| x.as_bool()),
        Some(true)
    );

    // 5) Coordinate-only miss: missing coordinate -> exists=false.
    let (status, json) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(serde_json::json!({
            "assemblyId": "GRCh38",
            "referenceName": "1",
            "start": 999999999
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/exists").and_then(|x| x.as_bool()),
        Some(false)
    );

    // 6) Count granularity: missing coordinate -> count=0.
    let (status, json) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(serde_json::json!({
            "assemblyId": "GRCh38",
            "referenceName": "1",
            "start": 999999999,
            "end": 999999999,
            "requestedGranularity": "count"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/count").and_then(|x| x.as_i64()),
        Some(0)
    );

    // 7) referenceBases injection -> 400.
    let (status, _) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(serde_json::json!({
            "assemblyId": "GRCh38",
            "referenceName": "1",
            "start": 1000,
            "referenceBases": "A$",
            "alternateBases": "T"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 8) alternateBases injection -> 400.
    let (status, _) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(serde_json::json!({
            "assemblyId": "GRCh38",
            "referenceName": "1",
            "start": 1000,
            "referenceBases": "A",
            "alternateBases": "T;"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 9) assemblyId injection -> 400.
    let (status, _) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(serde_json::json!({
            "assemblyId": "GRCh38;DROP",
            "referenceName": "1",
            "start": 1000,
            "referenceBases": "A",
            "alternateBases": "T"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 10) negative start -> 400.
    let (status, _) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(serde_json::json!({
            "assemblyId": "GRCh38",
            "referenceName": "1",
            "start": -1,
            "end": 0,
            "referenceBases": "A",
            "alternateBases": "T"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 11) end out of bounds -> 400.
    let (status, _) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(serde_json::json!({
            "assemblyId": "GRCh38",
            "referenceName": "1",
            "start": 1000,
            "end": 4_000_000_000i64,
            "referenceBases": "A",
            "alternateBases": "T"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 12) start > end -> 400.
    let (status, _) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(serde_json::json!({
            "assemblyId": "GRCh38",
            "referenceName": "1",
            "start": 2000,
            "end": 1000,
            "referenceBases": "A",
            "alternateBases": "T"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 13) invalid referenceName (injection chars) -> 400.
    let (status, _) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(serde_json::json!({
            "assemblyId": "GRCh38",
            "referenceName": "1$",
            "start": 1000,
            "referenceBases": "A",
            "alternateBases": "T"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 14) requestedGranularity=record -> 400.
    let (status, _) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(serde_json::json!({
            "assemblyId": "GRCh38",
            "referenceName": "1",
            "start": 1000,
            "referenceBases": "A",
            "alternateBases": "T",
            "requestedGranularity": "record"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 15) unknown assemblyId -> 400.
    let (status, _) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(serde_json::json!({
            "assemblyId": "BAD_ASSEMBLY",
            "referenceName": "1",
            "start": 1000,
            "referenceBases": "A",
            "alternateBases": "T"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 16) alias route works.
    let (status, json) = post_json(
        &app,
        "/g_variants/query",
        beacon_variant_query_envelope(serde_json::json!({
            "assemblyId": "GRCh38",
            "referenceName": "1",
            "start": 1000,
            "referenceBases": "A",
            "alternateBases": "T"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/exists").and_then(|x| x.as_bool()),
        Some(true)
    );

    // 17) /info shape.
    let (status, json) = get_json(&app, "/info").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/id").and_then(|v| v.as_str()),
        Some("org.ga4gh.ferrum.beacon")
    );

    // 18) /map includes entryTypes.
    let (status, json) = get_json(&app, "/map").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        json["response"]["endpointSets"]["genomicVariant"]["rootUrl"]
            .as_str()
            .is_some_and(|u| u.ends_with("/g_variants"))
    );

    // 19) /individuals/query returns individuals array.
    let (status, json) = post_json(&app, "/individuals/query", serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(json
        .get("response")
        .and_then(|r| r.get("individuals"))
        .is_some());

    // 20) /biosamples/query returns biosamples array.
    let (status, json) = post_json(&app, "/biosamples/query", serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(json
        .get("response")
        .and_then(|r| r.get("biosamples"))
        .is_some());
}

#[tokio::test]
async fn beacon_or_filter_boolean_and_count_semantics_minimal() {
    let Some(database_url) =
        database_url_or_skip("beacon_or_filter_boolean_and_count_semantics_minimal")
    else {
        return;
    };
    let pool = PgPool::connect(&database_url).await.expect("connect pool");
    seed_fixtures(&pool).await;
    let app = router(FerrumPool::Postgres(pool.clone()));

    let request_parameters = serde_json::json!({
        "assemblyId": "GRCh38",
        "referenceName": "1",
        "start": 1000,
        "end": 1000,
        "referenceBases": "A",
        "alternateBases": "T"
    });

    // OR group (nested array): match SNV even if UNKNOWN is also present.
    let filters_or_snv_unknown = serde_json::json!([
        [
            { "id": "UNKNOWN" },
            { "id": "SNV" }
        ]
    ]);

    let (status, json) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope_with_filters(
            request_parameters.clone(),
            filters_or_snv_unknown.clone(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/exists").and_then(|x| x.as_bool()),
        Some(true)
    );

    // OR group: only UNKNOWN -> no match.
    let filters_or_only_unknown = serde_json::json!([
        [
            { "id": "UNKNOWN" }
        ]
    ]);
    let (status, json) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope_with_filters(
            request_parameters.clone(),
            filters_or_only_unknown,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/exists").and_then(|x| x.as_bool()),
        Some(false)
    );

    // AND across top-level items: SNV AND UNKNOWN -> empty intersection.
    let filters_and_snv_unknown = serde_json::json!([
        { "id": "SNV" },
        { "id": "UNKNOWN" }
    ]);
    let (status, json) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope_with_filters(
            request_parameters.clone(),
            filters_and_snv_unknown,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/exists").and_then(|x| x.as_bool()),
        Some(false)
    );

    // Count under OR group: expected exactly 1 (chr1:1000 A>T is seeded once).
    let request_parameters_count = serde_json::json!({
        "assemblyId": "GRCh38",
        "referenceName": "1",
        "start": 1000,
        "end": 1000,
        "referenceBases": "A",
        "alternateBases": "T",
        "requestedGranularity": "count"
    });
    let (status, json) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope_with_filters(
            request_parameters_count,
            filters_or_snv_unknown.clone(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/response/count").and_then(|x| x.as_i64()),
        Some(1)
    );
}

const BEACON_META_SCHEMA: &str =
    "https://raw.githubusercontent.com/ga4gh-beacon/beacon-v2/main/framework/json/schemas/beaconResponseMeta.json";

fn assert_beacon_meta_schema(json: &serde_json::Value) {
    assert_eq!(
        json.pointer("/meta/$schema").and_then(|v| v.as_str()),
        Some(BEACON_META_SCHEMA),
        "missing meta.$schema in {json}"
    );
}

#[tokio::test]
async fn test_beacon_schema_field() {
    let Some(database_url) = database_url_or_skip("test_beacon_schema_field") else {
        return;
    };
    let pool = PgPool::connect(&database_url).await.expect("connect pool");
    seed_fixtures(&pool).await;
    let app = router(FerrumPool::Postgres(pool.clone()));

    // service-info is GA4GH service-info (no Beacon meta); /info carries informational meta.
    let (status, json) = get_json(&app, "/service-info").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/type/artifact").and_then(|v| v.as_str()),
        Some("beacon")
    );

    let (status, json) = get_json(&app, "/info").await;
    assert_eq!(status, StatusCode::OK);
    assert!(json.pointer("/meta/beaconId").is_some());

    let positive_params = serde_json::json!({
        "assemblyId": "GRCh38",
        "referenceName": "1",
        "start": 1000,
        "referenceBases": "A",
        "alternateBases": "T"
    });
    let (status, json) = post_json(
        &app,
        "/query",
        beacon_variant_query_envelope(positive_params),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_beacon_meta_schema(&json);

    let terms = json.get("filteringTerms").and_then(|v| v.as_array());
    assert!(terms.is_some_and(|t| {
        t.iter()
            .any(|f| f.get("id").and_then(|id| id.as_str()) == Some("PathoGenFilter"))
    }));
}
