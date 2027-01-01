// SPDX-License-Identifier: Apache-2.0
//! F11: who may see which Beacon dataset (public, registered, controlled).

use ferrum_beacon::router;
use ferrum_core::{AuthClaims, FerrumPool, PassportClaims, VisaObject};
use http::{Method, Request, StatusCode};
use tower::ServiceExt;

/// One cholera annotation in each of three datasets plus one without a dataset.
async fn pool() -> FerrumPool {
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
    for (id, level) in [
        ("ds-public", "public"),
        ("ds-registered", "registered"),
        ("ds-controlled", "controlled"),
    ] {
        sqlx::query(
            "INSERT INTO beacon_datasets (id, name, description, assembly_id, access_level)
             VALUES ($1, $1, 'test', NULL, $2)",
        )
        .bind(id)
        .bind(level)
        .execute(&pool)
        .await
        .expect("dataset");
    }
    let repo = ferrum_beacon::repo::BeaconRepo::new(FerrumPool::Sqlite(pool.clone()));
    for (id, ds) in [
        ("p-pub", Some("ds-public")),
        ("p-reg", Some("ds-registered")),
        ("p-ctl", Some("ds-controlled")),
        ("p-none", None),
    ] {
        repo.insert_pathogen_annotation(id, "Vibrio cholerae", &[], None, None, None, ds)
            .await
            .expect("annotation");
    }
    FerrumPool::Sqlite(pool)
}

fn passport(sub: &str, groups: &[&str], grants: &[&str]) -> AuthClaims {
    let claims: PassportClaims = serde_json::from_value(serde_json::json!({
        "sub": sub,
        "groups": groups,
    }))
    .expect("claims");
    AuthClaims::Passport {
        claims,
        visas: grants
            .iter()
            .map(|g| VisaObject {
                r#type: "ControlledAccessGrants".into(),
                asserted: 0,
                value: (*g).into(),
                source: "test".into(),
                conditions: None,
                by: None,
            })
            .collect(),
        raw_token: Some("token".into()),
    }
}

fn injected_demo_user() -> AuthClaims {
    AuthClaims::Jwt {
        sub: "demo-user".into(),
        iss: Some("ferrum-demo".into()),
        exp: 0,
        jti: None,
        scope: None,
        raw_token: None,
    }
}

async fn count(app: axum::Router, who: Option<AuthClaims>) -> i64 {
    let body = serde_json::json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": {
            "filters": [{ "id": "organism", "operator": "=", "value": "Vibrio cholerae" }],
            "requestParameters": { "requestedGranularity": "count" }
        }
    });
    let mut req = Request::builder()
        .method(Method::POST)
        .uri("/g_variants")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    if let Some(c) = who {
        req.extensions_mut().insert(c);
    }
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    json["responseSummary"]["numTotalResults"]
        .as_i64()
        .expect("count")
}

#[tokio::test]
async fn each_requester_sees_only_the_datasets_it_may() {
    let app = router(pool().await);
    // Anonymous: the public dataset and the annotation without a dataset.
    assert_eq!(count(app.clone(), None).await, 2);
    // The placeholder identity of an auth-off node is not a signed-in user.
    assert_eq!(count(app.clone(), Some(injected_demo_user())).await, 2);
    // Signed in: plus registered.
    assert_eq!(
        count(app.clone(), Some(passport("alice", &[], &[]))).await,
        3
    );
    // A grant for the controlled dataset: everything.
    assert_eq!(
        count(app.clone(), Some(passport("bob", &[], &["ds-controlled"]))).await,
        4
    );
    // A grant for another dataset id does not open this one.
    assert_eq!(
        count(app.clone(), Some(passport("eve", &[], &["ds-other"]))).await,
        3
    );
    // Admin: everything.
    assert_eq!(
        count(app, Some(passport("root", &["ferrum:admin"], &[]))).await,
        4
    );
}

async fn send(
    app: axum::Router,
    method: Method,
    uri: &str,
    body: Option<serde_json::Value>,
    who: Option<AuthClaims>,
) -> (StatusCode, serde_json::Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(match body {
            Some(b) => axum::body::Body::from(serde_json::to_vec(&b).unwrap()),
            None => axum::body::Body::empty(),
        })
        .unwrap();
    if let Some(c) = who {
        req.extensions_mut().insert(c);
    }
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

#[tokio::test]
async fn admin_sets_access_level_and_configuration_reports_it() {
    let app = router(pool().await);
    let admin = || Some(passport("root", &["ferrum:admin"], &[]));
    let set = |level: &str| Some(serde_json::json!({ "access_level": level }));

    let (s, _) = send(app.clone(), Method::GET, "/datasets", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _) = send(
        app.clone(),
        Method::GET,
        "/datasets",
        None,
        Some(injected_demo_user()),
    )
    .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _) = send(
        app.clone(),
        Method::PUT,
        "/datasets/ds-public/access",
        set("controlled"),
        Some(passport("alice", &[], &[])),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    let (s, list) = send(app.clone(), Method::GET, "/datasets", None, admin()).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 3);

    let (s, body) = send(
        app.clone(),
        Method::PUT,
        "/datasets/ds-public/access",
        set("controlled"),
        admin(),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["access_level"], "controlled");
    // Anonymous now sees only the annotation without a dataset.
    assert_eq!(count(app.clone(), None).await, 1);

    let (s, _) = send(
        app.clone(),
        Method::PUT,
        "/datasets/missing/access",
        set("public"),
        admin(),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = send(
        app.clone(),
        Method::PUT,
        "/datasets/ds-public/access",
        set("secret"),
        admin(),
    )
    .await;
    assert!(s.is_client_error());

    let (s, cfg) = send(app, Method::GET, "/configuration", None, None).await;
    assert_eq!(s, StatusCode::OK);
    let levels = &cfg["response"]["securityAttributes"]["securityLevels"];
    assert_eq!(
        levels,
        &serde_json::json!(["PUBLIC", "REGISTERED", "CONTROLLED"])
    );
}

/// Until v0.5.23 the level counted for pathogen queries only: a `controlled` dataset told
/// everyone whether a human variant is in it. Both query forms, each requester, each level.
#[tokio::test]
async fn variant_queries_respect_the_dataset_level() {
    let fp = pool().await;
    let FerrumPool::Sqlite(p) = &fp else {
        unreachable!()
    };
    let repo = ferrum_beacon::repo::BeaconRepo::new(fp.clone());
    use ferrum_beacon::repo::AccessLevel::{Controlled, Public, Registered};
    repo.ensure_dataset("default", "cohort", None, "GRCh38", Controlled)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO beacon_variants (dataset_id, chromosome, start, \"end\", reference, alternate, variant_type)
         VALUES ('default', 'chr1', 1000, 1000, 'A', 'T', 'SNV')",
    )
    .execute(p)
    .await
    .unwrap();

    let ok = StatusCode::OK;
    let (no_sign_in, no_grant) = (StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN);
    for (level, anonymous, signed_in) in [
        (Controlled, no_sign_in, no_grant),
        (Registered, no_sign_in, ok),
        (Public, ok, ok),
    ] {
        repo.set_dataset_access("default", level).await.unwrap();
        // A later upload renames the dataset and must not reopen it.
        repo.ensure_dataset("default", "next upload", None, "GRCh38", Public)
            .await
            .unwrap();
        for (who, expected) in [
            (None, anonymous),
            (Some(injected_demo_user()), anonymous),
            (Some(passport("alice", &[], &[])), signed_in),
            (Some(passport("bob", &[], &["default"])), ok),
            (Some(passport("root", &["ferrum:admin"], &[])), ok),
        ] {
            for assembly in ["", "&assemblyId=GRCh38"] {
                let uri = format!(
                    "/g_variants?referenceName=1&start=1000&referenceBases=A&alternateBases=T{assembly}"
                );
                let app = router(fp.clone());
                let (status, body) = send(app, Method::GET, &uri, None, who.clone()).await;
                assert_eq!(status, expected, "GET {level:?} {assembly} {who:?}: {body}");
                if expected == ok {
                    assert_eq!(body["responseSummary"]["exists"], true, "{body}");
                } else {
                    assert!(body["responseSummary"].is_null(), "{body}");
                }
            }
            let post = serde_json::json!({
                "meta": { "apiVersion": "v2.0.0" },
                "query": { "requestParameters": { "referenceName": "1", "start": [1000],
                    "referenceBases": "A", "alternateBases": "T" } }
            });
            let (status, body) = send(
                router(fp.clone()),
                Method::POST,
                "/g_variants",
                Some(post),
                who.clone(),
            )
            .await;
            assert_eq!(status, expected, "POST {level:?} {who:?}: {body}");
        }
    }
}
