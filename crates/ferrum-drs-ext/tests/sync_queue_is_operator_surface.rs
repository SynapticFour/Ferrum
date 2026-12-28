// SPDX-License-Identifier: Apache-2.0
//! The sync queue answers operators, not strangers.
//!
//! `/api/v1/sync` carries five routes. `/push`, `/export` and `/import` each take
//! `AuthClaims` and refuse a caller who cannot sync. `/status` and `/enqueue` took no
//! claims at all, and on 2026-12-27 an anonymous `GET /api/v1/sync/status` against
//! the public demo answered `200 {"items":[],"count":0}`. The queue happened to be
//! empty, so nothing was disclosed -- but it lists object ids and the nodes they are
//! bound for, and `/enqueue` would have let a stranger schedule a transfer.
//!
//! `/api/v1/sync` is in none of the gateway's proxy gates either, so there was no
//! second door holding it. This test holds all five routes to the same predicate,
//! because a second rule for one surface is how two doors come to disagree.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ferrum_core::{AuthClaims, FerrumPool, PassportClaims};
use ferrum_drs::repo::DrsRepo;
use ferrum_drs::AppState;
use std::sync::Arc;
use tower::ServiceExt;

async fn sync_router() -> axum::Router {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .expect("pool");
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .expect("migrate");
    ferrum_core::migrate::run_shared_migrations(&FerrumPool::Sqlite(pool.clone()))
        .await
        .expect("shared migrations");
    let repo = Arc::new(DrsRepo::new(FerrumPool::Sqlite(pool), "localhost".into()));
    let state = AppState {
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
        access_policies: Default::default(),
    };
    ferrum_drs_ext::sync_api_router_configured(Arc::new(state), None)
}

fn with_group(sub: &str, group: &str) -> AuthClaims {
    let claims: PassportClaims = serde_json::from_value(serde_json::json!({
        "sub": sub,
        "groups": [group],
    }))
    .expect("claims");
    AuthClaims::Passport {
        claims,
        visas: vec![],
        raw_token: Some("token".into()),
    }
}

/// A caller with a valid token and no sync right: the token is not the point, the
/// right is. Without this case the test would pass on any router that merely
/// demanded *some* token.
fn researcher() -> AuthClaims {
    AuthClaims::Jwt {
        sub: "researcher".into(),
        iss: None,
        exp: 0,
        jti: None,
        scope: None,
        raw_token: None,
    }
}

async fn status_of(
    app: &axum::Router,
    method: &str,
    uri: &str,
    who: Option<AuthClaims>,
) -> StatusCode {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    if let Some(c) = who {
        req.extensions_mut().insert(c);
    }
    app.clone().oneshot(req).await.unwrap().status()
}

/// Every route on the queue, against every kind of caller. One table rather than a
/// test per route: the point is that the five agree, and a table makes a route
/// added later without a gate visible as a missing row.
#[tokio::test]
async fn the_queue_answers_operators_only() {
    let app = sync_router().await;
    let routes: &[(&str, &str)] = &[
        ("GET", "/status"),
        ("POST", "/enqueue"),
        ("POST", "/import"),
        ("POST", "/push"),
        ("GET", "/export"),
    ];

    for (method, uri) in routes {
        // The invariant is that a stranger gets nothing, not that the refusal wears a
        // particular number. /import rejects a stranger with 400, because its body
        // extractor runs before the gate and there is no bundle in this request; that
        // refuses just as firmly and discloses just as little. Asserting 403 here would
        // be asserting the order the extractors happen to run in.
        let anon = status_of(&app, method, uri, None).await;
        assert!(
            !anon.is_success(),
            "{method} {uri} answered a stranger with {anon}; the sync queue is operator \
             surface and a stranger must get no part of it"
        );

        let researcher_got = status_of(&app, method, uri, Some(researcher())).await;
        assert!(
            !researcher_got.is_success(),
            "{method} {uri} answered a token without ferrum:sync_operator with \
             {researcher_got}"
        );
    }
}

/// And the gate opens for the right caller, by both the group and the admin route.
/// Without this, a gate that refused everyone would pass the test above.
#[tokio::test]
async fn an_operator_gets_past_the_gate() {
    let app = sync_router().await;
    for who in [
        with_group("field-operator", "ferrum:sync_operator"),
        with_group("node-admin", "ferrum:admin"),
    ] {
        let got = status_of(&app, "GET", "/status", Some(who.clone())).await;
        assert_eq!(
            got,
            StatusCode::OK,
            "an operator was refused the queue with {got}"
        );

        // /enqueue reaches its own validation and stops at the missing target, which
        // is what "past the gate" means here: a 400 from resolve_target, not a 403.
        let got = status_of(&app, "POST", "/enqueue", Some(who)).await;
        assert_eq!(
            got,
            StatusCode::BAD_REQUEST,
            "an operator hit {got} on /enqueue, expected 400 for the missing target"
        );
    }
}
