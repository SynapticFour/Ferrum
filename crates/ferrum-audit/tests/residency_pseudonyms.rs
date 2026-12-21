// SPDX-License-Identifier: Apache-2.0
//! D1: with a node key set, the residency log stores pseudonyms, not subjects; the same
//! subject maps to the same pseudonym, and a requester still finds their own entries.
//! (Own test binary: the key is process-wide.)

use ferrum_audit::{pseudonym_with, set_pseudonym_key, ResidencyAuditLog};
use ferrum_core::FerrumPool;

#[tokio::test]
async fn requesters_are_stored_as_pseudonyms() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .unwrap();
    let key = [7u8; 32];
    assert!(set_pseudonym_key(key));
    let log = ResidencyAuditLog::new(FerrumPool::Sqlite(pool.clone()));
    log.append(
        "data_downloaded",
        Some("o1"),
        Some("alice@example.org"),
        None,
        true,
        Some(1),
    )
    .await
    .unwrap();
    log.append(
        "data_downloaded",
        Some("o2"),
        Some("bob@example.org"),
        None,
        true,
        Some(1),
    )
    .await
    .unwrap();

    let stored: Vec<String> =
        sqlx::query_scalar("SELECT requester FROM residency_audit ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    let alice = pseudonym_with(&key, "alice@example.org");
    assert_eq!(stored[0], alice);
    assert!(stored
        .iter()
        .all(|r| r.starts_with("psn:") && !r.contains('@')));
    assert_ne!(stored[0], stored[1]);
    assert_ne!(
        alice,
        pseudonym_with(&[8u8; 32], "alice@example.org"),
        "other node, other pseudonym"
    );

    // Alice, not an admin, asks for her entries by subject.
    let mine = log
        .query_range_for_requester(None, None, Some("alice@example.org"), false)
        .await
        .unwrap();
    assert_eq!(mine.entries.len(), 1);
    assert_eq!(mine.entries[0].drs_id.as_deref(), Some("o1"));
    assert!(log.verify().await.unwrap().chain_valid);
}
