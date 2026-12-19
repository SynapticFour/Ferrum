// SPDX-License-Identifier: Apache-2.0
//! ADR-043 point 3: crate migrations after the frozen baseline, on a database that
//! v0.5.3 migrated. SQLite always; Postgres when `FERRUM_TEST_PG_URL` names an empty
//! database (CI's Postgres jobs, or a local server).

use ferrum_core::migrate::{run_crate_migrations, run_migrator, run_shared_migrations};
use ferrum_core::FerrumPool;
use sqlx::migrate::Migrator;

const CRATE_MIGRATION_SQL: &str = "CREATE TABLE adr043_crate_demo (id TEXT PRIMARY KEY);";

fn baseline(pool: &FerrumPool) -> Migrator {
    match pool {
        FerrumPool::Sqlite(_) => sqlx::migrate!("../ferrum-embed/migrations"),
        FerrumPool::Postgres(_) => sqlx::migrate!("../ferrum-core/migrations"),
    }
}

async fn applied(pool: &FerrumPool) -> Vec<(i64, Vec<u8>)> {
    let q = "SELECT version, checksum FROM _sqlx_migrations ORDER BY version";
    match pool {
        FerrumPool::Sqlite(p) => sqlx::query_as(q).fetch_all(p).await.unwrap(),
        FerrumPool::Postgres(p) => sqlx::query_as(q).fetch_all(p).await.unwrap(),
    }
}

async fn table_exists(pool: &FerrumPool) -> bool {
    let n: i64 = match pool {
        FerrumPool::Sqlite(p) => sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='adr043_crate_demo'",
        )
        .fetch_one(p)
        .await
        .unwrap(),
        FerrumPool::Postgres(p) => sqlx::query_scalar(
            "SELECT COUNT(*) FROM information_schema.tables WHERE table_name='adr043_crate_demo'",
        )
        .fetch_one(p)
        .await
        .unwrap(),
    };
    n == 1
}

/// Columns the first shared-table migration (F1, `20261219000001`) adds.
async fn pathogen_sample_columns(pool: &FerrumPool) -> Vec<String> {
    let mut cols: Vec<String> = match pool {
        FerrumPool::Sqlite(p) => sqlx::query_scalar(
            "SELECT name FROM pragma_table_info('pathogen_annotations')
             WHERE name IN ('collection_date','country','host','host_taxon_id','sample_type')",
        )
        .fetch_all(p)
        .await
        .unwrap(),
        FerrumPool::Postgres(p) => sqlx::query_scalar(
            "SELECT column_name::text FROM information_schema.columns
             WHERE table_name = 'pathogen_annotations'
               AND column_name IN ('collection_date','country','host','host_taxon_id','sample_type')",
        )
        .fetch_all(p)
        .await
        .unwrap(),
    };
    cols.sort();
    cols
}

async fn check(pool: FerrumPool) {
    // 1. A database as v0.5.3 left it: the baseline, run the way v0.5.3 ran it.
    let v053 = baseline(&pool);
    pool.run_migrations(v053).await.unwrap();
    let before = applied(&pool).await;
    assert_eq!(
        before.last().unwrap().0,
        ferrum_core::migrate::BASELINE_LAST_VERSION
    );

    // 2. The new start sequence: baseline, shared-table set, every crate's set. It keeps
    //    the baseline's recorded checksums and adds only versions after the baseline.
    run_migrator(&pool, baseline(&pool)).await.unwrap();
    run_shared_migrations(&pool).await.unwrap();
    run_crate_migrations(&pool, ferrum_gateway::crate_migration_sets())
        .await
        .unwrap();
    let upgraded = applied(&pool).await;
    assert_eq!(
        &upgraded[..before.len()],
        &before[..],
        "upgrade must not touch the baseline"
    );
    assert!(upgraded[before.len()..]
        .iter()
        .all(|(v, _)| *v > ferrum_core::migrate::BASELINE_LAST_VERSION));
    assert!(upgraded.iter().any(|(v, _)| *v == 20261219000001));
    assert_eq!(
        pathogen_sample_columns(&pool).await,
        [
            "collection_date",
            "country",
            "host",
            "host_taxon_id",
            "sample_type"
        ]
    );
    // Running the whole sequence again changes nothing.
    run_migrator(&pool, baseline(&pool)).await.unwrap();
    run_shared_migrations(&pool).await.unwrap();
    run_crate_migrations(&pool, ferrum_gateway::crate_migration_sets())
        .await
        .unwrap();
    assert_eq!(applied(&pool).await, upgraded);

    // 3. A crate adds a migration after the baseline: it runs, and the baseline still
    //    starts afterwards (it would refuse without ignore_missing).
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("20991231000001_adr043_crate_demo.up.sql"),
        CRATE_MIGRATION_SQL,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("20991231000001_adr043_crate_demo.down.sql"),
        "DROP TABLE adr043_crate_demo;",
    )
    .unwrap();
    let crate_set = Migrator::new(dir.path()).await.unwrap();
    run_migrator(&pool, crate_set).await.unwrap();
    assert!(table_exists(&pool).await);

    run_migrator(&pool, baseline(&pool)).await.unwrap();

    // 4. Running the crate's set again is a no-op.
    run_migrator(&pool, Migrator::new(dir.path()).await.unwrap())
        .await
        .unwrap();
    assert_eq!(applied(&pool).await.len(), upgraded.len() + 1);

    // 5. Why ignore_missing: run strictly, as v0.5.3 did, the baseline refuses a database
    //    that carries a crate's version. Last, because a failed run on Postgres keeps its
    //    advisory lock on that connection.
    let strict = baseline(&pool);
    let err = pool.run_migrations(strict).await.unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("20991231000001") || msg.contains("20261219000001"),
        "without ignore_missing the baseline refuses a version after it: {err}"
    );
}

#[tokio::test]
async fn crate_migrations_after_baseline_sqlite() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("ferrum.db").display()
    );
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .unwrap();
    check(FerrumPool::Sqlite(pool)).await;
}

#[cfg(feature = "postgres")]
#[tokio::test]
async fn crate_migrations_after_baseline_postgres() {
    let Ok(url) = std::env::var("FERRUM_TEST_PG_URL") else {
        eprintln!("skipped: FERRUM_TEST_PG_URL not set");
        return;
    };
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect(&url)
        .await
        .unwrap();
    check(FerrumPool::Postgres(pool)).await;
}
