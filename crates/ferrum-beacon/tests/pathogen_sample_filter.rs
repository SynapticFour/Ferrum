// SPDX-License-Identifier: Apache-2.0
//! F1: Beacon pathogen filters on sample metadata (collection date, country, host,
//! sample type). SQLite always; Postgres when `FERRUM_TEST_PG_URL` names an empty database.

use ferrum_beacon::router;
use ferrum_core::FerrumPool;
use http::{Method, Request, StatusCode};
use tower::ServiceExt;

/// (id, organism, collection_date, country, host, host_taxon_id, sample_type)
const ROWS: &[(&str, &str, &str, &str, &str, i64, &str)] = &[
    (
        "vc-ke-1",
        "Vibrio cholerae",
        "2024-03-07",
        "KE",
        "Homo sapiens",
        9606,
        "stool",
    ),
    (
        "vc-ke-2",
        "Vibrio cholerae",
        "2024-05-20",
        "KE",
        "Homo sapiens",
        9606,
        "stool",
    ),
    (
        "vc-mz-1",
        "Vibrio cholerae",
        "2023-11-02",
        "MZ",
        "Homo sapiens",
        9606,
        "environmental water",
    ),
    (
        "sal-za-1",
        "Salmonella enterica",
        "2024-04-15",
        "ZA",
        "Gallus gallus",
        9031,
        "carcass swab",
    ),
];

async fn seed(pool: &FerrumPool) {
    let repo = ferrum_beacon::repo::BeaconRepo::new(pool.clone());
    for (id, organism, ..) in ROWS {
        repo.insert_pathogen_annotation(id, organism, &[], None, None, None, None)
            .await
            .expect("annotation");
    }
    // One annotation without sample metadata: it never matches a sample filter.
    repo.insert_pathogen_annotation("vc-bare", "Vibrio cholerae", &[], None, None, None, None)
        .await
        .expect("bare");
    let sql = "UPDATE pathogen_annotations
               SET collection_date = $2, country = $3, host = $4, host_taxon_id = $5, sample_type = $6
               WHERE id = $1";
    for (id, _, date, country, host, taxon, sample) in ROWS {
        match pool {
            FerrumPool::Sqlite(p) => {
                sqlx::query(sql)
                    .bind(id)
                    .bind(date)
                    .bind(country)
                    .bind(host)
                    .bind(taxon)
                    .bind(sample)
                    .execute(p)
                    .await
                    .expect("update");
            }
            FerrumPool::Postgres(p) => {
                sqlx::query(sql)
                    .bind(id)
                    .bind(date)
                    .bind(country)
                    .bind(host)
                    .bind(taxon)
                    .bind(sample)
                    .execute(p)
                    .await
                    .expect("update");
            }
        }
    }
}

async fn count(pool: &FerrumPool, filters: serde_json::Value) -> (StatusCode, serde_json::Value) {
    let app = router(pool.clone());
    let body = serde_json::json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": {
            "filters": filters,
            "requestParameters": { "requestedGranularity": "count" }
        }
    });
    let req = Request::builder()
        .method(Method::POST)
        .uri("/g_variants/query")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

async fn n(pool: &FerrumPool, filters: serde_json::Value) -> i64 {
    let (status, v) = count(pool, filters.clone()).await;
    assert_eq!(status, StatusCode::OK, "{filters} -> {v}");
    v["responseSummary"]["numTotalResults"]
        .as_i64()
        .unwrap_or_else(|| panic!("no count for {filters}: {v}"))
}

fn f(id: &str, op: &str, value: serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "id": id, "operator": op, "value": value })
}

async fn scenario(pool: FerrumPool) {
    seed(&pool).await;
    use serde_json::json;

    // Country, alone and with the organism.
    assert_eq!(n(&pool, json!([f("country", "=", json!("KE"))])).await, 2);
    assert_eq!(n(&pool, json!([f("country", "=", json!("ke"))])).await, 2);
    assert_eq!(
        n(
            &pool,
            json!([{ "id": "NCBITaxon:666" }, f("country", "=", json!("MZ"))])
        )
        .await,
        0,
        "the seed rows carry no pathogen taxon id"
    );
    assert_eq!(
        n(
            &pool,
            json!([
                f("organism", "=", json!("Vibrio_cholerae")),
                f("country", "=", json!("MZ"))
            ])
        )
        .await,
        1
    );

    // Collection date: inclusive range, strict bounds, single day.
    assert_eq!(
        n(
            &pool,
            json!([
                f("collectionDate", ">=", json!("2024-01-01")),
                f("collectionDate", "<=", json!("2024-04-15"))
            ])
        )
        .await,
        2
    );
    assert_eq!(
        n(
            &pool,
            json!([f("collectionDate", ">", json!("2024-04-15"))])
        )
        .await,
        1
    );
    assert_eq!(
        n(
            &pool,
            json!([f("collectionDate", "<", json!("2024-03-07"))])
        )
        .await,
        1
    );
    assert_eq!(
        n(
            &pool,
            json!([f("collectionDate", "=", json!("2024-03-07"))])
        )
        .await,
        1
    );

    // Host by name (any spelling) or by taxon id; sample type in any case.
    assert_eq!(
        n(&pool, json!([f("host", "=", json!("homo_sapiens"))])).await,
        3
    );
    assert_eq!(
        n(&pool, json!([f("host", "=", json!("NCBITaxon:9031"))])).await,
        1
    );
    assert_eq!(
        n(
            &pool,
            json!([f("sampleType", "=", json!("Environmental Water"))])
        )
        .await,
        1
    );

    // All together.
    assert_eq!(
        n(
            &pool,
            json!([
                f("organism", "=", json!("Vibrio cholerae")),
                f("country", "=", json!("KE")),
                f("host", "=", json!("NCBITaxon:9606")),
                f("sampleType", "=", json!("stool")),
                f("collectionDate", ">=", json!("2024-04-01"))
            ])
        )
        .await,
        1
    );

    // Refused values are a 400, not an empty answer.
    for bad in [
        json!([f("collectionDate", ">=", json!("2024-03"))]),
        json!([f("country", "=", json!("Kenya"))]),
        json!([f("sampleType", ">=", json!("stool"))]),
    ] {
        let (status, _) = count(&pool, bad.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn sample_metadata_filters_sqlite() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .expect("pool");
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .expect("migrate");
    let pool = FerrumPool::Sqlite(pool);
    ferrum_core::migrate::run_shared_migrations(&pool)
        .await
        .expect("shared migrations");
    scenario(pool).await;
}

#[tokio::test]
async fn sample_metadata_filters_postgres() {
    let Ok(url) = std::env::var("FERRUM_TEST_PG_URL") else {
        eprintln!("skipped: FERRUM_TEST_PG_URL not set");
        return;
    };
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect(&url)
        .await
        .expect("pool");
    sqlx::migrate!("../ferrum-core/migrations")
        .run(&pool)
        .await
        .expect("migrate");
    let pool = FerrumPool::Postgres(pool);
    ferrum_core::migrate::run_shared_migrations(&pool)
        .await
        .expect("shared migrations");
    scenario(pool).await;
}
