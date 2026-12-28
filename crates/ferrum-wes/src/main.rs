// SPDX-License-Identifier: Apache-2.0
//! Standalone WES binary. Build with: cargo run -p ferrum-wes --features standalone
//! Requires DATABASE_URL (PostgreSQL). Optional: WES_WORK_DIR, BIND (default 0.0.0.0:8083).

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use std::net::SocketAddr;
    use tracing_subscriber::prelude::*;

    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "ferrum_wes=info,tower_http=info".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let database_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://ferrum:ferrum@localhost:5432/ferrum".to_string());
    let mut db = ferrum_core::DatabasePool::from_url(&database_url).await?;
    db.run_migrations().await?;
    let pool = match db {
        ferrum_core::DatabasePool::Postgres(p) => p,
        ferrum_core::DatabasePool::Sqlite(_) => {
            return Err(anyhow::anyhow!("WES requires PostgreSQL").into());
        }
    };
    let work_dir_base = std::env::var("WES_WORK_DIR")
        .ok()
        .map(std::path::PathBuf::from);
    let tes_url = std::env::var("WES_TES_URL").ok();
    let trs_register_url = std::env::var("WES_TRS_REGISTER_URL").ok();
    // Refuse to start on a WDL engine that is configured but not here, rather than failing
    // at the first run. Does nothing unless the operator set one of the two variables.
    ferrum_wes::preflight_wdl_engine()?;

    // Standalone: spec and Ferrum-only routes at the root (the gateway splits them, ADR-042).
    let app = ferrum_wes::routers(
        pool,
        work_dir_base,
        tes_url,
        trs_register_url,
        None,
        None,
        None,
        None,
        vec![],
        // run_access: standalone grants no workspace roles and checks no ADS binding.
        None,
        ferrum_core::RunHooks::new(),
        // workflow_input_resolver: standalone has no DRS state, so a drs:// input is
        // refused with a clear message rather than handed to an engine that cannot open
        // it. The gateway injects the real resolver.
        None,
        // federation_config: only a parameter when the discovery feature is on. Without this
        // the standalone binary did not build with standalone,discovery together -- the
        // documented build (standalone alone) was fine, so nothing caught it.
        #[cfg(feature = "discovery")]
        None,
    )
    .combined();

    let bind: SocketAddr = std::env::var("BIND")
        .unwrap_or_else(|_| "0.0.0.0:8083".to_string())
        .parse()?;
    let listener = tokio::net::TcpListener::bind(bind).await?;
    tracing::info!("WES standalone listening on {}", bind);
    axum::serve(listener, app).await?;
    Ok(())
}
