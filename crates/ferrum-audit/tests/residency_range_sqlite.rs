// SPDX-License-Identifier: Apache-2.0
//! SQLite range queries on the residency log must include rows exactly at the
//! bounds. Rows are stored as `...T08:00:00.123456Z`; the bounds used to be bound
//! as `...+00:00`, which sorts below the stored text of the same instant.

use ferrum_audit::ResidencyAuditLog;
use ferrum_core::FerrumPool;
use sqlx::sqlite::SqlitePoolOptions;
use time::Duration;

#[tokio::test]
async fn sqlite_range_includes_rows_at_both_bounds() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .unwrap();
    ferrum_core::migrate::run_shared_migrations(&ferrum_core::FerrumPool::Sqlite(pool.clone()))
        .await
        .expect("shared migrations");
    let audit = ResidencyAuditLog::new(FerrumPool::Sqlite(pool));
    for i in 0..3 {
        audit
            .append(
                "data_uploaded",
                Some(&format!("o{i}")),
                Some("r"),
                None,
                false,
                None,
            )
            .await
            .unwrap();
    }
    let all = audit.query_range(None, None).await.unwrap().entries;
    assert_eq!(all.len(), 3);

    for e in &all {
        let exact = audit
            .query_range(Some(e.timestamp), Some(e.timestamp))
            .await
            .unwrap()
            .entries;
        assert!(
            exact.iter().any(|x| x.id == e.id),
            "row {} at {} missing from [ts, ts]",
            e.id,
            e.timestamp
        );
    }

    // Bounds that fall between microseconds: inside still included, outside not.
    let first = all[0].timestamp;
    let nano = Duration::nanoseconds(1);
    let inside = audit
        .query_range(Some(first - nano), Some(first + nano))
        .await
        .unwrap()
        .entries;
    assert!(inside.iter().any(|x| x.id == all[0].id));
    let after = audit
        .query_range(Some(first + nano), None)
        .await
        .unwrap()
        .entries;
    assert!(after.iter().all(|x| x.timestamp > first));
    let before = audit
        .query_range(None, Some(first - nano))
        .await
        .unwrap()
        .entries;
    assert!(before.iter().all(|x| x.timestamp < first));
}
