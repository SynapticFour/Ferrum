// SPDX-License-Identifier: Apache-2.0
//! htsget asks the same byte-access question DRS answers, and takes its answer.
//!
//! A ticket from htsget carries object bytes: inline `data:` URLs for encrypted
//! objects, DRS `/stream` URLs with Range headers for plain ones. So it answers the
//! same question `/stream` and `/access/*` answer. Until 2026-12-27 it answered it on
//! its own, and differently, in three ways:
//!
//!   1. It never read `require_passport_for_bytes`, which ADR-030 defines as applying
//!      "even for unbound objects". The public demo set it to `true` and htsget served
//!      bytes to anonymous callers the whole time.
//!   2. It treated an object as access-controlled when it carried a `dataset_id`.
//!      DRS counts a `workspace_id` too, so a workspace object with no dataset was
//!      refused at one door and served at the other.
//!   3. Because the bytes are inlined into the ticket, the proxy gate that holds the
//!      DRS byte paths never saw them.
//!
//! Measured against the running demo that day: `/api/v1/drs/objects/ref-hg002-vcf/stream`
//! refused an anonymous caller while the htsget ticket for the same object returned three
//! `data:` URLs of real BGZF. The object was public reference data, so nothing that
//! mattered was disclosed -- but the mechanism did not know that, and would have served
//! a clinical object registered without a dataset exactly as readily.
//!
//! Each case below states what a caller is and what they get. Case 1 is deliberately a
//! *pass*: public reference data stays readable without a sign-in, which is what the
//! demo offers IGV, and a test that only proved refusals would be satisfied by a door
//! that refuses everyone.

use ferrum_core::{AuthClaims, FerrumPool, PassportClaims};
use ferrum_drs::repo::DrsRepo;
use ferrum_drs::state::AppState;
use ferrum_htsget::HtsgetState;
use ferrum_storage::{LocalStorage, ObjectStorage};
use http::{Request, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;

const BASE: &str = "http://ferrum.test";

struct Fixture {
    app: axum::Router,
    _tmp: tempfile::TempDir,
}

/// `passport_for_bytes` is the host's own switch, the one the demo sets.
async fn fixture(passport_for_bytes: bool) -> Fixture {
    std::env::set_var("FERRUM_AUTH__REQUIRE_AUTH", "false");
    let tmp = tempfile::tempdir().expect("tmp");
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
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
    let repo = Arc::new(DrsRepo::new(
        FerrumPool::Sqlite(pool),
        "ferrum.test".to_string(),
    ));
    let storage = Arc::new(LocalStorage::new(tmp.path().join("objects")).expect("storage"));

    // Two objects, alike in every way but their binding. "unbound" is public reference
    // data; "in-workspace" belongs to a workspace and no dataset -- the case htsget
    // used to miss entirely.
    for (id, workspace) in [("unbound", None), ("in-workspace", Some("ws-1"))] {
        let key = format!("drs/{id}");
        storage.put_bytes(&key, b"not really a vcf").await.unwrap();
        repo.create_object_with_id(
            &ferrum_drs::types::CreateObjectRequest {
                name: Some(format!("{id}.vcf.gz")),
                description: None,
                mime_type: Some("application/octet-stream".into()),
                size: 16,
                checksums: vec![],
                aliases: None,
                storage_backend: "local".into(),
                storage_key: key,
                is_encrypted: Some(false),
                crypt4gh_key_id: None,
                workspace_id: workspace.map(str::to_string),
                ont_metrics: None,
                gisaid_metadata: None,
                metadata_ref: None,
            },
            Some(id.to_string()),
        )
        .await
        .expect("register");
    }

    let drs = Arc::new(AppState {
        storage: Some(storage.clone()),
        require_passport_for_bytes: passport_for_bytes,
        ..AppState::for_tests(repo.clone())
    });

    // Composed the way the gateway composes them: one state answers the byte question
    // for both doors.
    let htsget = Arc::new(HtsgetState {
        repo,
        public_base_url: BASE.into(),
        storage: Some(storage),
        crypt4gh_key_dir: None,
        crypt4gh_master_key_id: "node".into(),
        crypt4gh_decrypt_stream: false,
        byte_access: drs.clone() as Arc<dyn ferrum_core::ObjectByteAccess>,
    });

    Fixture {
        app: axum::Router::new().nest("/ga4gh/htsget/v1", ferrum_htsget::router(htsget)),
        _tmp: tmp,
    }
}

fn researcher() -> AuthClaims {
    let claims: PassportClaims = serde_json::from_value(serde_json::json!({
        "sub": "demo-researcher",
        "groups": [],
    }))
    .expect("claims");
    AuthClaims::Passport {
        claims,
        visas: vec![],
        raw_token: Some("token".into()),
    }
}

async fn ticket_status(f: &Fixture, id: &str, who: Option<AuthClaims>) -> StatusCode {
    let mut req = Request::builder()
        .method("GET")
        .uri(format!("/ga4gh/htsget/v1/variants/{id}"))
        .body(axum::body::Body::empty())
        .unwrap();
    if let Some(c) = who {
        req.extensions_mut().insert(c);
    }
    f.app.clone().oneshot(req).await.unwrap().status()
}

#[tokio::test]
async fn public_reference_data_stays_open_without_a_sign_in() {
    let f = fixture(false).await;
    assert_eq!(
        ticket_status(&f, "unbound", None).await,
        StatusCode::OK,
        "an unbound object was refused to an anonymous caller; the demo offers exactly \
         this to IGV, whose \"Load from URL\" sends no Passport"
    );
}

#[tokio::test]
async fn a_workspace_object_is_refused_at_this_door_too() {
    let f = fixture(false).await;
    let got = ticket_status(&f, "in-workspace", None).await;
    assert_eq!(
        got,
        StatusCode::FORBIDDEN,
        "a workspace-bound object answered an anonymous htsget request with {got}. DRS \
         refuses it; htsget used to serve it, because it asked only about dataset_id"
    );
    // And a Passport without a grant for it fares no better: the refusal is about the
    // object's binding, not about carrying some token.
    let got = ticket_status(&f, "in-workspace", Some(researcher())).await;
    assert_eq!(
        got,
        StatusCode::FORBIDDEN,
        "a workspace-bound object answered a researcher Passport with {got}"
    );
}

#[tokio::test]
async fn the_hosts_passport_switch_reaches_this_door() {
    let f = fixture(true).await;
    let got = ticket_status(&f, "unbound", None).await;
    assert_eq!(
        got,
        StatusCode::UNAUTHORIZED,
        "with require_passport_for_bytes on, an anonymous ticket for an unbound object \
         answered {got}. ADR-030 defines the switch as covering unbound objects, and the \
         public demo had it on while this door ignored it"
    );
    assert_eq!(
        ticket_status(&f, "unbound", Some(researcher())).await,
        StatusCode::OK,
        "with a Passport the same object must still be readable, or the switch is not a \
         policy but an outage"
    );
}

/// igv.js sends with each address of a ticket the headers the ticket names, and no others.
/// So a caller with a token needs that token in the ticket, or the bytes answer 401.
#[tokio::test]
async fn the_ticket_names_the_callers_own_sign_in_for_the_bytes() {
    let f = fixture(true).await;
    let mut req = Request::builder()
        .uri("/ga4gh/htsget/v1/variants/unbound")
        .header("Authorization", "Bearer abc")
        .body(axum::body::Body::empty())
        .unwrap();
    req.extensions_mut().insert(researcher());
    let res = f.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.headers()["cache-control"], "no-store");
    let body = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    let ticket: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        ticket["htsget"]["urls"][0]["headers"]["Authorization"], "Bearer abc",
        "{ticket}"
    );
}
