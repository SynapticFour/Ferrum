// SPDX-License-Identifier: Apache-2.0
//! The default case, on every path that hands out bytes.
//!
//! Crypt4GH at rest is this ecosystem's default (ADR-041), and ingest records the **plaintext**
//! size for such an object while the stored file is the longer ciphertext. Three changes in two
//! days each broke one path for exactly that object while the tests around them stayed green:
//!
//! * 2026-12-28, a size comparison meant for registered files refused every whole download of a
//!   Crypt4GH object with 500 -- the catalogue's plaintext size against the storage's ciphertext
//!   size. The test that should have caught it recorded the ciphertext size in its fixture, so
//!   it agreed with the wrong comparison.
//! * 2026-12-29, the same comparison was added at `/access` and on the raw path, which hand out
//!   the same stored bytes and were not covered at all.
//! * 2026-12-29, a hard-linked workflow input was handed to the engine as a `file://` URL and,
//!   where two objects shared a name, as the wrong file.
//!
//! Each was found by someone running the thing, not by a test. So this file is not about a bug:
//! it pins the default case on each byte path at once, so a change to any of them has to answer
//! for all of them. A new way to hand out bytes belongs here on the day it is written.
//!
//! The `/access` cases cover both branches on purpose. A first version covered only the local
//! one, and a refusal injected into the S3 branch -- where the 2026-12-29 check actually sits --
//! left every test green. A guard that does not reach the code it is written for is worse than
//! none, because it reads like cover.
//!
//! What this file does NOT do is prove any path's own policy -- authorization, quarantine,
//! ranges at the edges. Those have their own tests. Here the question is only: does the normal
//! object still come out whole and right.

use axum::body::to_bytes;
use ferrum_core::{FerrumPool, WorkflowInputResolver};
use ferrum_crypt4gh::{encrypt_bytes_for_pubkey, generate_keypair, KeyStore, LocalKeyStore};
use ferrum_drs::handlers::{get_access, get_object_stream};
use ferrum_drs::state::AppState;
use ferrum_storage::{LocalStorage, ObjectStorage};
use http::{Method, Request, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;

const OBJECT: &str = "enc-default";
const KEY: &str = "drs/enc-default";

fn plaintext() -> Vec<u8> {
    (0..300_000u32).map(|i| (i % 241) as u8).collect()
}

/// Enough of an S3 presigner to reach the S3 branch of `/access`. The URL's content does not
/// matter here; that the branch is entered and answers does.
struct FixedPresigner;

#[async_trait::async_trait]
impl ferrum_drs::presign::S3Presigner for FixedPresigner {
    async fn presign(
        &self,
        key: &str,
        _range: Option<(u64, u64)>,
        _expires_in: std::time::Duration,
    ) -> ferrum_drs::error::Result<String> {
        Ok(format!("https://bucket.example.com/{key}?signed=yes"))
    }
}

struct Fixture {
    router: axum::Router,
    state: Arc<AppState>,
    plain: Vec<u8>,
    ciphertext: Vec<u8>,
    _tmp: tempfile::TempDir,
}

async fn fixture() -> Fixture {
    fixture_on("local").await
}

/// `backend` is what the catalogue records. The bytes stay on local storage either way, so the
/// size and version checks can run; only the branch taken by `/access` differs.
async fn fixture_on(backend: &str) -> Fixture {
    std::env::set_var("FERRUM_AUTH__REQUIRE_AUTH", "false");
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
    let repo = Arc::new(ferrum_drs::repo::DrsRepo::new(
        FerrumPool::Sqlite(pool),
        "localhost".into(),
    ));

    let tmp = tempfile::tempdir().unwrap();
    let keys = tmp.path().join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    generate_keypair(&keys.join("node.sec"), &keys.join("node.pub"), None).unwrap();
    let store = LocalKeyStore::new(&keys);
    let node_pk = store
        .get_public_key_bytes("node")
        .await
        .unwrap()
        .expect("node pub");

    let plain = plaintext();
    let ciphertext = encrypt_bytes_for_pubkey(&node_pk, &plain).unwrap();
    assert!(
        ciphertext.len() > plain.len(),
        "the premise of this file: ciphertext is longer than plaintext"
    );

    let storage = Arc::new(LocalStorage::new(tmp.path()).expect("storage"));
    storage.put_bytes(KEY, &ciphertext).await.unwrap();

    repo.create_object_with_id(
        &ferrum_drs::types::CreateObjectRequest {
            name: Some("sample.fastq.gz".into()),
            description: None,
            mime_type: Some("application/gzip".into()),
            // As ingest records it, and the whole point of this file.
            size: plain.len() as i64,
            checksums: vec![],
            aliases: None,
            storage_backend: backend.into(),
            storage_key: KEY.into(),
            is_encrypted: Some(true),
            crypt4gh_key_id: None,
            workspace_id: None,
            ont_metrics: None,
            gisaid_metadata: None,
            metadata_ref: None,
        },
        Some(OBJECT.into()),
    )
    .await
    .unwrap();

    let state = Arc::new(AppState {
        storage: Some(storage),
        s3_presigner: (backend == "s3")
            .then(|| Arc::new(FixedPresigner) as Arc<dyn ferrum_drs::presign::S3Presigner>),
        crypt4gh_key_dir: Some(keys.clone()),
        crypt4gh_decrypt_stream: true,
        public_base_url: Some("https://ferrum.example.com".into()),
        workflow_input_secret: Some("a-secret-for-this-test-only".into()),
        ..AppState::for_tests(repo)
    });

    let router = axum::Router::new()
        .route(
            "/objects/:object_id/stream",
            axum::routing::get(get_object_stream),
        )
        .route(
            "/objects/:object_id/access/:access_id",
            axum::routing::get(get_access),
        )
        .with_state(Arc::clone(&state));

    Fixture {
        router,
        state,
        plain,
        ciphertext,
        _tmp: tmp,
    }
}

async fn get(router: &axum::Router, uri: &str, range: Option<&str>) -> (StatusCode, Vec<u8>) {
    let mut req = Request::builder().method(Method::GET).uri(uri);
    if let Some(r) = range {
        req = req.header("range", r);
    }
    let resp = router
        .clone()
        .oneshot(req.body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let body = to_bytes(resp.into_body(), 64 << 20)
        .await
        .map(|b| b.to_vec())
        .unwrap_or_default();
    (status, body)
}

#[tokio::test]
async fn the_whole_object_comes_out_as_plaintext() {
    let f = fixture().await;
    let (status, body) = get(&f.router, &format!("/objects/{OBJECT}/stream"), None).await;

    assert_eq!(status, StatusCode::OK, "a whole download was refused");
    assert_eq!(
        body.len(),
        f.plain.len(),
        "served {} bytes of {}",
        body.len(),
        f.plain.len()
    );
    assert_eq!(body, f.plain, "the bytes are not the stored plaintext");
}

#[tokio::test]
async fn a_byte_range_comes_out_of_the_plaintext() {
    let f = fixture().await;
    let (status, body) = get(
        &f.router,
        &format!("/objects/{OBJECT}/stream"),
        Some("bytes=1000-1999"),
    )
    .await;

    assert_eq!(status, StatusCode::PARTIAL_CONTENT, "a range was refused");
    assert_eq!(
        body.len(),
        1000,
        "a 1000-byte range came back as {}",
        body.len()
    );
    assert_eq!(
        body,
        f.plain[1000..2000],
        "the range is not that slice of the plaintext"
    );
}

#[tokio::test]
async fn the_raw_path_hands_out_the_stored_ciphertext_unchanged() {
    let f = fixture().await;
    let (status, body) = get(
        &f.router,
        &format!("/objects/{OBJECT}/stream?raw=true"),
        None,
    )
    .await;

    assert_eq!(status, StatusCode::OK, "the raw path was refused");
    assert_eq!(
        body, f.ciphertext,
        "the raw path did not return the stored bytes unchanged"
    );
}

#[tokio::test]
async fn an_access_method_is_served_for_it() {
    let f = fixture().await;
    let object = f
        .state
        .repo
        .get_object(OBJECT, true)
        .await
        .unwrap()
        .expect("the object");
    let access_id = object
        .access_methods
        .unwrap_or_default()
        .into_iter()
        .find_map(|m| m.access_id)
        .expect("an access method");

    let (status, body) = get(
        &f.router,
        &format!("/objects/{OBJECT}/access/{access_id}"),
        None,
    )
    .await;

    assert_eq!(status, StatusCode::OK, "/access was refused for it");
    let url: serde_json::Value = serde_json::from_slice(&body).expect("a JSON access URL");
    assert!(
        url.get("url").and_then(|u| u.as_str()).is_some(),
        "no url in the access response: {url}"
    );
}

#[tokio::test]
async fn it_resolves_as_a_workflow_input() {
    let f = fixture().await;
    let resolved = f
        .state
        .resolve_drs_uri(
            &format!("drs://localhost/ga4gh/drs/v1/objects/{OBJECT}"),
            "run-default",
            None,
        )
        .await
        .expect("the default object must be usable as a workflow input");

    assert!(
        resolved.url.contains("/stream"),
        "an encrypted object must go through /stream, which decrypts: {}",
        resolved.url
    );
    assert!(
        resolved.url.contains("input_token="),
        "no capability was minted: {}",
        resolved.url
    );
    assert!(
        resolved.url.contains("/sample.fastq.gz?"),
        "the engine would see no file name: {}",
        resolved.url
    );
    let named = resolved
        .named_url
        .expect("an address that ends in the name");
    assert!(
        named.contains("/stream/fwi1.") && named.ends_with("/sample.fastq.gz"),
        "nf-core takes only an address that ends in the file's name: {named}"
    );
    assert_eq!(
        resolved.local_path, None,
        "ciphertext under the node key must never be offered as a path (ADR-048)"
    );
}

/// The branch the 2026-12-29 check sits in. Without this case, a refusal injected there left
/// every other test in this file green.
#[tokio::test]
async fn an_access_method_is_served_for_it_on_s3_too() {
    let f = fixture_on("s3").await;
    let object = f
        .state
        .repo
        .get_object(OBJECT, true)
        .await
        .unwrap()
        .expect("the object");
    let access_id = object
        .access_methods
        .unwrap_or_default()
        .into_iter()
        .find_map(|m| m.access_id)
        .expect("an access method");

    let (status, body) = get(
        &f.router,
        &format!("/objects/{OBJECT}/access/{access_id}"),
        None,
    )
    .await;

    assert_eq!(
        status,
        StatusCode::OK,
        "/access was refused on the S3 branch"
    );
    let url: serde_json::Value = serde_json::from_slice(&body).expect("a JSON access URL");
    let got = url.get("url").and_then(|u| u.as_str()).unwrap_or_default();
    assert!(
        got.contains("signed=yes"),
        "the S3 branch was not taken: {got}"
    );
}
