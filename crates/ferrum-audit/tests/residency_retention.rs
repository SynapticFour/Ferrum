// SPDX-License-Identifier: Apache-2.0
//! D1: old residency entries are archived to a file and removed from the table; the
//! remaining chain and the archive both still verify, and nothing else can delete rows.

use ferrum_audit::{verify_archive, ResidencyAuditLog};
use ferrum_core::FerrumPool;
use sha2::{Digest, Sha256};
use sqlx::sqlite::SqlitePoolOptions;

async fn pool() -> sqlx::SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .unwrap();
    let fp = FerrumPool::Sqlite(pool.clone());
    ferrum_core::migrate::run_shared_migrations(&fp)
        .await
        .unwrap();
    ferrum_core::migrate::run_crate_migrations(&fp, vec![ferrum_audit::migrations()])
        .await
        .unwrap();
    pool
}

#[tokio::test]
async fn old_entries_archive_and_the_chain_still_verifies() {
    let pool = pool().await;
    let log = ResidencyAuditLog::new(FerrumPool::Sqlite(pool.clone()));
    for i in 0..5 {
        log.append(
            "data_uploaded",
            Some(&format!("o{i}")),
            Some("alice"),
            None,
            false,
            Some(i),
        )
        .await
        .unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let cutoff = time::OffsetDateTime::now_utc() + time::Duration::days(1);
    let cp = log
        .archive_older_than(cutoff, dir.path())
        .await
        .unwrap()
        .expect("a segment");
    // The newest entry stays as chain head; four go to the archive.
    assert_eq!(cp.entry_count, 4);
    assert_eq!(cp.sealed_through_id, 4);

    let v = log.verify().await.unwrap();
    assert!(
        v.chain_valid,
        "remaining chain verifies from the checkpoint"
    );
    assert_eq!(v.entry_count, 2, "head + residency_archived");
    let all = log.query_range(None, None).await.unwrap();
    assert!(all.chain_valid);
    let last = all.entries.last().unwrap();
    assert_eq!(last.event_type, "residency_archived");
    assert!(last
        .destination
        .as_deref()
        .unwrap()
        .contains(&cp.archive_sha256));

    let body = std::fs::read_to_string(dir.path().join(&cp.archive_name)).unwrap();
    assert_eq!(
        hex::encode(Sha256::digest(body.as_bytes())),
        cp.archive_sha256
    );
    assert_eq!(verify_archive(&body).unwrap(), cp.last_entry_hash);
    let tampered = body.replacen("alice", "mallory", 1);
    assert!(verify_archive(&tampered).is_err());

    // Rows a checkpoint does not cover stay undeletable, and checkpoints too.
    assert!(sqlx::query("DELETE FROM residency_audit")
        .execute(&pool)
        .await
        .is_err());
    assert!(sqlx::query("DELETE FROM residency_audit_checkpoints")
        .execute(&pool)
        .await
        .is_err());

    // A second pass archives what is old now, chaining from the first checkpoint.
    log.append(
        "data_downloaded",
        Some("o9"),
        Some("bob"),
        None,
        true,
        Some(9),
    )
    .await
    .unwrap();
    let cp2 = log
        .archive_older_than(cutoff, dir.path())
        .await
        .unwrap()
        .expect("second segment");
    assert_eq!(cp2.entry_count, 2);
    let body2 = std::fs::read_to_string(dir.path().join(&cp2.archive_name)).unwrap();
    assert!(body2.contains(&format!("\"prev_hash\":\"{}\"", cp.last_entry_hash)));
    verify_archive(&body2).unwrap();
    assert!(log.verify().await.unwrap().chain_valid);
}

#[tokio::test]
async fn nothing_old_means_nothing_archived() {
    let pool = pool().await;
    let log = ResidencyAuditLog::new(FerrumPool::Sqlite(pool));
    log.append("data_uploaded", Some("o"), Some("a"), None, false, None)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let cutoff = time::OffsetDateTime::now_utc() - time::Duration::days(30);
    assert!(log
        .archive_older_than(cutoff, dir.path())
        .await
        .unwrap()
        .is_none());
    assert!(log.verify().await.unwrap().chain_valid);
}
