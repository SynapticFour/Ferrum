// SPDX-License-Identifier: Apache-2.0
//! A `drs://` input that points at a url-registered object.
//!
//! `register` with kind `url` stores the URL as the object's storage key and keeps no headers
//! for it. Until 2026-12-28 the resolver fell through to the `/stream` branch for such an
//! object, so the engine was handed a `/stream` URL for bytes this node does not store and the
//! run failed with HTTP 400. The registered URL is what the engine should get.
//!
//! The second test is the one that matters for safety: registration checks the URL against the
//! SSRF policy because *Ferrum* would fetch it, but here the *engine* fetches it. A submitter
//! must not be able to point an engine at an internal address, so the check has to hold again
//! at resolution time -- and the policy may have tightened since the object was registered.

use ferrum_core::{ResolveInputError, WorkflowInputResolver};
use ferrum_drs::state::AppState;
use std::sync::Arc;

async fn state_with_url_object(url: &str) -> Arc<AppState> {
    std::env::set_var("FERRUM_AUTH__REQUIRE_AUTH", "false");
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
    let repo = Arc::new(ferrum_drs::repo::DrsRepo::new(
        ferrum_core::FerrumPool::Sqlite(pool),
        "ferrum.example.com".into(),
    ));

    repo.create_object_with_id(
        &ferrum_drs::types::CreateObjectRequest {
            name: Some("external.fastq.gz".into()),
            description: Some(format!("External URL: {url}")),
            mime_type: Some("application/gzip".into()),
            size: 0,
            checksums: vec![],
            aliases: None,
            storage_backend: "url".into(),
            storage_key: url.to_string(),
            is_encrypted: Some(false),
            crypt4gh_key_id: None,
            workspace_id: None,
            ont_metrics: None,
            gisaid_metadata: None,
            metadata_ref: None,
        },
        Some("url1".into()),
    )
    .await
    .unwrap();

    Arc::new(AppState {
        // Deliberately unset: a url-registered object must resolve without one, because
        // nothing is minted for it.
        workflow_input_secret: None,
        ..AppState::for_tests(repo)
    })
}

#[tokio::test]
async fn the_engine_gets_the_registered_url_itself() {
    let state = state_with_url_object("https://example.org/data/external.fastq.gz").await;

    let resolved = state
        .resolve_drs_uri(
            "drs://ferrum.example.com/ga4gh/drs/v1/objects/url1",
            "run-1",
            None,
        )
        .await
        .expect("a url-registered object must resolve");

    assert_eq!(
        resolved.url, "https://example.org/data/external.fastq.gz",
        "the engine must get the registered URL"
    );
    assert!(
        !resolved.url.contains("/stream"),
        "the engine was sent to /stream for bytes this node does not store: {}",
        resolved.url
    );
    assert!(
        !resolved.url.contains("input_token"),
        "nothing should be minted for a url-registered object: {}",
        resolved.url
    );
}

#[tokio::test]
async fn an_internal_address_is_refused_instead_of_handed_to_the_engine() {
    let state = state_with_url_object("https://127.0.0.1/admin/secrets").await;

    let err = state
        .resolve_drs_uri(
            "drs://ferrum.example.com/ga4gh/drs/v1/objects/url1",
            "run-1",
            None,
        )
        .await
        .expect_err("an internal address must not be handed to an engine");

    match err {
        ResolveInputError::NoShareableUrl(message) => {
            assert!(
                message.contains("url1"),
                "the refusal should name the object: {message}"
            );
        }
        other => panic!("expected a refusal naming the URL, got {other:?}"),
    }
}
