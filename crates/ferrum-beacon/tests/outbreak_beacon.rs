// SPDX-License-Identifier: Apache-2.0
use ferrum_beacon::{repo::BeaconRepo, router_with_outbreak};
use ferrum_core::FerrumPool;
use ferrum_core::{auth::AuthClaims, auth::PassportClaims, OutbreakConfig, OutbreakPolicy};
use ferrum_outbreak::{ActivateRequest, OutbreakService};
use http::{Method, Request, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;

async fn outbreak_beacon_app() -> axum::Router {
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
    let fp = FerrumPool::Sqlite(pool.clone());
    let repo = BeaconRepo::new(fp.clone());
    repo.insert_pathogen_annotation("mpox1", "Monkeypox_virus", &[], None, None, None, None)
        .await
        .expect("insert");

    let outbreak = Arc::new(OutbreakService::new(
        fp.clone(),
        OutbreakConfig {
            enabled: true,
            policies: vec![OutbreakPolicy {
                name: "mpox_who_emergency".into(),
                trigger_pathogen: "Monkeypox_virus".into(),
                emergency_recipients: vec!["who.int".into()],
                access_level: "beacon_only".into(),
                gisaid_auto_package: true,
            }],
        },
    ));
    outbreak
        .activate(&ActivateRequest {
            policy: "mpox_who_emergency".into(),
            activated_by: "ops@lab.org".into(),
        })
        .await
        .expect("activate");

    router_with_outbreak(fp, Some(outbreak))
}

fn who_passport_claims() -> AuthClaims {
    AuthClaims::Passport {
        raw_token: None,
        claims: PassportClaims {
            sub: Some("who-user".into()),
            iss: Some("who.int".into()),
            exp: None,
            iat: None,
            jti: None,
            ga4gh_passport_v1: None,
            scope: None,
            aud: None,
            groups: None,
        },
        visas: vec![],
    }
}

#[tokio::test]
async fn test_outbreak_emergency_recipient_beacon_http() {
    let app = outbreak_beacon_app().await;
    let body = serde_json::json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": {
            "filters": [{ "id": "organism", "operator": "=", "value": "Monkeypox_virus" }],
            "requestParameters": { "requestedGranularity": "boolean" }
        }
    });
    let req = Request::builder()
        .method(Method::POST)
        .uri("/g_variants/query")
        .header("content-type", "application/json")
        .extension(who_passport_claims())
        .body(axum::body::Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let v: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(v["responseSummary"]["exists"], true);
}

/// F11: a controlled dataset opens to emergency recipients while the policy is active,
/// and to nobody else.
#[tokio::test]
async fn emergency_recipient_sees_controlled_pathogen_dataset() {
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
        "INSERT INTO beacon_datasets (id, name, description, access_level)
         VALUES ('ds-mpox', 'Mpox', 'test', 'controlled')",
    )
    .execute(&pool)
    .await
    .expect("dataset");
    let fp = FerrumPool::Sqlite(pool.clone());
    BeaconRepo::new(fp.clone())
        .insert_pathogen_annotation(
            "m1",
            "Monkeypox virus",
            &[],
            None,
            None,
            None,
            Some("ds-mpox"),
        )
        .await
        .expect("insert");
    let outbreak = Arc::new(OutbreakService::new(
        fp.clone(),
        OutbreakConfig {
            enabled: true,
            policies: vec![OutbreakPolicy {
                name: "mpox".into(),
                trigger_pathogen: "Monkeypox virus".into(),
                emergency_recipients: vec!["who.int".into()],
                access_level: "beacon_only".into(),
                gisaid_auto_package: false,
            }],
        },
    ));
    let app = router_with_outbreak(fp, Some(outbreak.clone()));

    let exists = |claims: Option<AuthClaims>| {
        let app = app.clone();
        async move {
            let body = serde_json::json!({
                "meta": { "apiVersion": "v2.0.0" },
                "query": {
                    "filters": [{ "id": "organism", "operator": "=", "value": "Monkeypox virus" }],
                    "requestParameters": { "requestedGranularity": "boolean" }
                }
            });
            let mut req = Request::builder()
                .method(Method::POST)
                .uri("/g_variants")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(serde_json::to_vec(&body).unwrap()))
                .unwrap();
            if let Some(c) = claims {
                req.extensions_mut().insert(c);
            }
            let resp = app.oneshot(req).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            let v: serde_json::Value = serde_json::from_slice(
                &axum::body::to_bytes(resp.into_body(), usize::MAX)
                    .await
                    .unwrap(),
            )
            .unwrap();
            v["responseSummary"]["exists"].as_bool().unwrap()
        }
    };
    let stranger = || {
        let mut c = who_passport_claims();
        if let AuthClaims::Passport { claims, .. } = &mut c {
            claims.iss = Some("https://who.int.attacker.example".into());
            claims.sub = Some("someone".into());
        }
        c
    };

    // No active policy: controlled stays closed, also for the WHO.
    assert!(!exists(None).await);
    assert!(!exists(Some(who_passport_claims())).await);

    outbreak
        .activate(&ActivateRequest {
            policy: "mpox".into(),
            activated_by: "ops@lab.org".into(),
        })
        .await
        .expect("activate");
    assert!(exists(Some(who_passport_claims())).await);
    assert!(!exists(Some(stranger())).await);
    assert!(!exists(None).await);
}
