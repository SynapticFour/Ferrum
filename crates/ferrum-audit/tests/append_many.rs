// SPDX-License-Identifier: Apache-2.0
//! A batch of entries is one step: in order, chained, all of them or none.

use ferrum_audit::ResidencyAuditLog;
use ferrum_core::{AuditEvent, FerrumPool};
use std::sync::Arc;

fn event(id: &str) -> AuditEvent<'_> {
    AuditEvent {
        event_type: "data_uploaded",
        object_id: Some(id),
        requester: Some("writer"),
        destination: None,
        data_left_node: false,
        bytes_transferred: Some(1000),
    }
}

/// Batches and single entries from several writers at once end in one valid chain, and every
/// batch stands in it as it was given.
async fn batches_and_single_entries_share_one_chain(pool: FerrumPool) {
    // Two logs on one database, like two gateways: the lock inside the process is not enough.
    let logs = [
        Arc::new(ResidencyAuditLog::new(pool.clone())),
        Arc::new(ResidencyAuditLog::new(pool)),
    ];
    let mut tasks = Vec::new();
    for writer in 0..6 {
        let log = Arc::clone(&logs[writer % 2]);
        tasks.push(tokio::spawn(async move {
            let ids: Vec<String> = (0..700).map(|i| format!("w{writer}-{i:03}")).collect();
            let events: Vec<_> = ids.iter().map(|id| event(id)).collect();
            log.append_all(&events).await.unwrap();
            log.append("data_accessed", Some("one"), None, None, false, None)
                .await
                .unwrap();
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    logs[0].append_all(&[]).await.unwrap();
    let all = logs[0].query_range(None, None).await.unwrap();
    assert!(all.chain_valid);
    assert_eq!(all.entries.len(), 6 * 701);
    for writer in 0..6 {
        let prefix = format!("w{writer}-");
        let got: Vec<(usize, &str)> = all
            .entries
            .iter()
            .enumerate()
            .filter_map(|(at, e)| Some((at, e.drs_id.as_deref()?)))
            .filter(|(_, id)| id.starts_with(&prefix))
            .collect();
        assert_eq!(got.len(), 700);
        for (i, (at, id)) in got.iter().enumerate() {
            assert_eq!(*id, format!("w{writer}-{i:03}"), "order inside a batch");
            assert_eq!(
                *at,
                got[0].0 + i,
                "nobody writes into the middle of a batch"
            );
        }
    }
}

#[tokio::test]
async fn sqlite() {
    let dir = tempfile::tempdir().unwrap();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(dir.path().join("audit.db"))
                .create_if_missing(true)
                .busy_timeout(std::time::Duration::from_secs(8)),
        )
        .await
        .unwrap();
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .unwrap();
    ferrum_core::migrate::run_shared_migrations(&FerrumPool::Sqlite(pool.clone()))
        .await
        .unwrap();
    batches_and_single_entries_share_one_chain(FerrumPool::Sqlite(pool)).await;
}

/// Set FERRUM_TEST_DATABASE_URL to an empty database; without it the test is skipped.
#[tokio::test]
async fn postgres() {
    let Ok(url) = std::env::var("FERRUM_TEST_DATABASE_URL") else {
        eprintln!("skipped: FERRUM_TEST_DATABASE_URL not set");
        return;
    };
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&url)
        .await
        .unwrap();
    sqlx::raw_sql("DROP TABLE IF EXISTS residency_audit CASCADE")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!(
        "../../ferrum-core/migrations/20250611000003_africa_network_governance.up.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    batches_and_single_entries_share_one_chain(FerrumPool::Postgres(pool)).await;
}
