// SPDX-License-Identifier: Apache-2.0
//! Gateway start-up: configuration, storage, database, service wiring.
//!
//! Lives in the library (not `main.rs`) so the same start-up runs from the
//! `ferrum-gateway` binary and from an embedding host (`ferrum-mobile`: iOS
//! and Android apps). Stop an embedded gateway with [`crate::request_shutdown`].

use crate::run;
#[cfg(feature = "postgres")]
use ferrum_embed::PostgresStorage;
use ferrum_embed::{
    default_ferrum_home, ensure_data_dirs, log_platform_startup, probe_auth_endpoints, Database,
    EmbedMode, MemoryCapGuard, MemoryCapState, SqliteStorage,
};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

/// Merge `FERRUM_STORAGE__*` env into storage config so Docker/CI never lose nested fields
#[cfg_attr(not(feature = "drs"), allow(dead_code))]
pub(crate) fn merged_storage_config(
    base: Option<&ferrum_core::StorageConfig>,
) -> ferrum_core::StorageConfig {
    let mut s = base.cloned().unwrap_or_default();
    if let Ok(v) = std::env::var("FERRUM_STORAGE__BACKEND") {
        let v = v.trim();
        if !v.is_empty() {
            s.backend = v.to_string();
        }
    }
    if s.s3_endpoint
        .as_ref()
        .map(|e| e.trim().is_empty())
        .unwrap_or(true)
    {
        if let Ok(v) = std::env::var("FERRUM_STORAGE__S3_ENDPOINT") {
            let v = v.trim().to_string();
            if !v.is_empty() {
                s.s3_endpoint = Some(v);
            }
        }
    }
    if s.s3_bucket
        .as_ref()
        .map(|e| e.trim().is_empty())
        .unwrap_or(true)
    {
        if let Ok(v) = std::env::var("FERRUM_STORAGE__S3_BUCKET") {
            let v = v.trim().to_string();
            if !v.is_empty() {
                s.s3_bucket = Some(v);
            }
        }
    }
    if s.s3_region
        .as_ref()
        .map(|e| e.trim().is_empty())
        .unwrap_or(true)
    {
        if let Ok(v) = std::env::var("FERRUM_STORAGE__S3_REGION") {
            let v = v.trim().to_string();
            if !v.is_empty() {
                s.s3_region = Some(v);
            }
        }
    }
    if s.s3_access_key_id
        .as_ref()
        .map(|e| e.trim().is_empty())
        .unwrap_or(true)
    {
        if let Ok(v) = std::env::var("FERRUM_STORAGE__S3_ACCESS_KEY_ID") {
            let v = v.trim().to_string();
            if !v.is_empty() {
                s.s3_access_key_id = Some(v);
            }
        }
    }
    if s.s3_secret_access_key
        .as_ref()
        .map(|e| e.trim().is_empty())
        .unwrap_or(true)
    {
        if let Ok(v) = std::env::var("FERRUM_STORAGE__S3_SECRET_ACCESS_KEY") {
            let v = v.trim().to_string();
            if !v.is_empty() {
                s.s3_secret_access_key = Some(v);
            }
        }
    }
    s
}

#[cfg_attr(not(feature = "drs"), allow(dead_code))]
fn storage_backend_is_s3_like(backend: &str) -> bool {
    matches!(
        backend.trim().to_ascii_lowercase().as_str(),
        "s3" | "minio" | "s3-compatible"
    )
}

#[cfg_attr(not(feature = "drs"), allow(dead_code))]
async fn build_object_storage(
    storage_cfg: &ferrum_core::StorageConfig,
) -> Option<std::sync::Arc<dyn ferrum_storage::ObjectStorage>> {
    if storage_backend_is_s3_like(&storage_cfg.backend) {
        if storage_cfg
            .s3_endpoint
            .as_ref()
            .map(|e| e.trim().is_empty())
            .unwrap_or(true)
        {
            tracing::warn!(
                "storage.backend is S3-compatible but s3_endpoint is empty — AWS SDK will use default AWS S3; set FERRUM_STORAGE__S3_ENDPOINT for MinIO (DRS /stream will 404 if the object only exists on MinIO)"
            );
        }
        #[cfg(not(feature = "s3"))]
        {
            tracing::error!(
                backend = %storage_cfg.backend,
                "this build has no S3 support (local-files build, e.g. ferrum-mobile); DRS stream/ingest to object storage disabled"
            );
            None
        }
        #[cfg(feature = "s3")]
        match ferrum_storage::S3Storage::from_config(storage_cfg).await {
            Ok(s) => {
                tracing::info!(
                    endpoint = ?storage_cfg.s3_endpoint,
                    bucket = ?storage_cfg.s3_bucket,
                    backend = %storage_cfg.backend,
                    "S3-compatible object storage initialized for DRS"
                );
                Some(std::sync::Arc::new(s) as std::sync::Arc<dyn ferrum_storage::ObjectStorage>)
            }
            Err(e) => {
                tracing::error!(
                    error = %e,
                    endpoint = ?storage_cfg.s3_endpoint,
                    bucket = ?storage_cfg.s3_bucket,
                    "S3Storage::from_config failed; DRS stream/ingest to object storage disabled"
                );
                None
            }
        }
    } else {
        let base = storage_cfg.base_path.as_deref().unwrap_or("./ferrum-blobs");
        match ferrum_storage::LocalStorage::new(base) {
            Ok(s) => {
                tracing::info!(base_path = %base, "Local object storage initialized for DRS");
                Some(std::sync::Arc::new(s) as std::sync::Arc<dyn ferrum_storage::ObjectStorage>)
            }
            Err(e) => {
                tracing::warn!(error = %e, "LocalStorage init failed; DRS upload ingest disabled");
                None
            }
        }
    }
}

/// Drop interrupted writes that are older than one hour.
///
/// Scans the object directory (including nested keys), the directory that
/// holds the emergency note, and the `backups` directory under the Ferrum
/// data directory. A missing directory is skipped. Other file names stay.
fn sweep_interrupted_writes(cfg: &ferrum_core::FerrumConfig) {
    let mut dirs = vec![(ferrum_core::resolve_objects_root(cfg), true)];
    if let Some(note) = ferrum_power::power::checkpoint_path() {
        if let Some(dir) = note.parent() {
            dirs.push((dir.to_path_buf(), false));
        }
    }
    if let Some(home) = default_ferrum_home() {
        dirs.push((home.join("backups"), false));
    }
    for (dir, recursive) in dirs {
        match ferrum_core::sweep_stale_partials(&dir, ferrum_core::STALE_PARTIAL_MAX_AGE, recursive)
        {
            Ok(_) => {}
            Err(err) => {
                tracing::warn!(
                    dir = %dir.display(),
                    error = %err,
                    "stale partial sweep failed"
                );
            }
        }
    }
}

/// Open the configured database and run the baseline, shared and crate migrations when
/// `[database] run_migrations` is on. Used by the server and by `ferrum beacon-index`.
pub async fn open_database(
    cfg: &ferrum_core::FerrumConfig,
    embed_mode: EmbedMode,
) -> Result<ferrum_core::FerrumPool, Box<dyn std::error::Error + Send + Sync>> {
    let pool = match embed_mode {
        #[cfg(feature = "postgres")]
        EmbedMode::Full => {
            let storage = PostgresStorage::connect(cfg).await?;
            if cfg.database.run_migrations {
                storage.migrate().await?;
                ferrum_core::migrate::run_crate_migrations(
                    storage.pool(),
                    crate::crate_migration_sets(),
                )
                .await?;
            }
            storage.pool().clone()
        }
        #[cfg(not(feature = "postgres"))]
        EmbedMode::Full => {
            tracing::warn!(
                "postgres/full embed mode requested but this binary was built without the postgres feature; using SQLite"
            );
            open_sqlite(cfg).await?
        }
        EmbedMode::Sqlite | EmbedMode::Auto => open_sqlite(cfg).await?,
    };
    Ok(pool)
}

async fn open_sqlite(
    cfg: &ferrum_core::FerrumConfig,
) -> Result<ferrum_core::FerrumPool, Box<dyn std::error::Error + Send + Sync>> {
    let storage = SqliteStorage::connect(cfg).await?;
    if cfg.database.run_migrations {
        storage.migrate().await?;
        ferrum_core::migrate::run_crate_migrations(storage.pool(), crate::crate_migration_sets())
            .await?;
    }
    Ok(storage.pool().clone())
}

/// `ferrum beacon-index` (ADR-044 profile `beacon`): read a VCF into a Beacon dataset from
/// the command line, with the gateway's configuration and database. Returns the number of
/// variants written.
#[cfg(feature = "beacon")]
pub async fn beacon_index(
    dataset: &str,
    name: Option<&str>,
    assembly: &str,
    access_level: Option<&str>,
    path: &std::path::Path,
) -> Result<usize, Box<dyn std::error::Error + Send + Sync>> {
    let level = match access_level {
        Some(raw) => Some(ferrum_beacon::repo::AccessLevel::parse(raw).ok_or_else(|| {
            format!("access level {raw:?}: use public, registered or controlled")
        })?),
        None => None,
    };
    let default_bind = ferrum_core::default_bind_for_profile(!cfg!(feature = "full"));
    let mut cfg = ferrum_core::FerrumConfig::load_with_bind_default(default_bind)?;
    cfg.apply_embedded_defaults();
    if !path.is_file() {
        return Err(format!("{} is not a file", path.display()).into());
    }
    let pool = open_database(&cfg, EmbedMode::resolve(&cfg)).await?;
    let repo = ferrum_beacon::repo::BeaconRepo::new(pool.clone());
    repo.ensure_dataset(
        dataset,
        name.unwrap_or(dataset),
        None,
        assembly,
        level.unwrap_or(ferrum_beacon::repo::AccessLevel::Controlled),
    )
    .await?;
    if let Some(level) = level {
        repo.set_dataset_access(dataset, level).await?;
    }
    let n = ferrum_beacon::vcf_index::index_vcf_path(&pool, dataset, path).await?;
    Ok(n)
}

pub async fn run_gateway_server() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    const EDGE_BUILD: bool = !cfg!(feature = "full");

    tracing_subscriber::registry()
        .with(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "ferrum_gateway=info,tower_http=info".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        // try_init: an embedding host may start the gateway more than once.
        .try_init()
        .ok();

    let default_bind = ferrum_core::default_bind_for_profile(EDGE_BUILD);
    // A discovered config.toml that fails to parse used to be discarded here
    // (`.ok()`), and the process then listened on 0.0.0.0:8080. Fail closed.
    let mut config = match ferrum_core::FerrumConfig::load_with_bind_default(default_bind) {
        Ok(cfg) => Some(cfg),
        Err(err) => {
            eprintln!(
                "ferrum: configuration error: {err}\nferrum: refusing to start. A configuration file on the default search path failed to parse. The process will not fall back to {default_bind}."
            );
            return Err(err.into());
        }
    };
    if let Some(ref mut cfg) = config {
        cfg.apply_embedded_defaults();
        if let Ok(data_dir) = ensure_data_dirs(cfg) {
            let disk_path = cfg
                .storage
                .base_path
                .as_ref()
                .map(PathBuf::from)
                .unwrap_or_else(|| data_dir.join("objects"));
            ferrum_core::set_health_data_path(disk_path);
            sweep_interrupted_writes(cfg);
            if let Some(ref africa) = cfg.africa {
                let ntp = africa
                    .ntp_host
                    .clone()
                    .unwrap_or_else(|| ferrum_core::DEFAULT_NTP_HOST.to_string());
                let skew = africa
                    .clock_max_skew_secs
                    .unwrap_or(ferrum_core::DEFAULT_MAX_SKEW_SECS);
                ferrum_core::set_health_clock_config(ntp, skew);
            }
        }
        if (EDGE_BUILD || cfg.is_offline_first())
            && cfg.africa.as_ref().and_then(|a| a.max_memory_mb).is_none()
        {
            if let Some(cap_mb) = ferrum_embed::suggested_memory_cap_mb() {
                let africa = cfg.africa.get_or_insert_with(Default::default);
                africa.max_memory_mb = Some(cap_mb);
                tracing::info!(
                    cap_mb,
                    "auto-set memory cap to 80% of detected RAM (override with [africa] max_memory_mb)"
                );
            }
        }
    }

    log_platform_startup(EDGE_BUILD);

    let offline_first = config.as_ref().is_some_and(|c| c.is_offline_first());
    let embed_mode = config
        .as_ref()
        .map(EmbedMode::resolve)
        .unwrap_or(EmbedMode::Sqlite);

    if embed_mode == EmbedMode::Sqlite {
        tracing::info!("starting in Edge mode (SQLite + local storage)");
    }

    if let Some(ref cfg) = config {
        probe_auth_endpoints(cfg, offline_first).await;
        let auth_cfg = ferrum_core::AuthMiddlewareConfig::from_crate_config(&cfg.auth);
        ferrum_core::warm_jwks_cache(&auth_cfg).await;
    }

    let _memory_guard = config
        .as_ref()
        .and_then(|c| c.africa.as_ref())
        .and_then(|a| a.max_memory_mb)
        .map(|mb| MemoryCapGuard::spawn_monitor(MemoryCapState::new(mb)));

    let bind: SocketAddr = match config.as_ref().map(|c| c.bind.parse::<SocketAddr>()) {
        Some(Ok(addr)) => addr,
        Some(Err(err)) => {
            let raw = config.as_ref().map(|c| c.bind.as_str()).unwrap_or("");
            eprintln!(
                "ferrum: configuration error: bind {raw:?} is not a socket address ({err}). Refusing to start."
            );
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("invalid bind address: {err}"),
            )
            .into());
        }
        None => default_bind
            .parse()
            .expect("built-in bind address is a socket address"),
    };

    let ferrum_pool: Option<ferrum_core::FerrumPool> = match config {
        Some(ref cfg) => Some(open_database(cfg, embed_mode).await?),
        None => None,
    };

    #[cfg(feature = "postgres")]
    let pg_pool: Option<sqlx::PgPool> = if embed_mode == EmbedMode::Full {
        if let Some(ref cfg) = config {
            ferrum_core::postgres_pool_from_config(&cfg.database)
                .await
                .ok()
        } else if let Ok(url) = std::env::var("FERRUM_DATABASE__URL") {
            sqlx::PgPool::connect(&url).await.ok()
        } else {
            None
        }
    } else {
        None
    };

    if let Some(ref pool) = ferrum_pool {
        let drs_count: Result<i64, _> = ferrum_core::ferrum_db!(pool, |p| {
            sqlx::query_scalar("SELECT COUNT(*) FROM drs_objects")
                .fetch_one(p)
                .await
        });
        if let Ok(n) = drs_count {
            tracing::info!(drs_objects = n, dialect = ?pool.dialect(), "Gateway database ready");
        }
        if let Some(ref cfg) = config {
            if cfg.ops.verify_checksums_on_startup {
                let objects_root = ferrum_core::resolve_objects_root(cfg);
                let opener = ferrum_core::crypt4gh_key_dir(cfg).map(|dir| {
                    ferrum_crypt4gh::NodeKeyOpener::new(
                        dir,
                        cfg.encryption.crypt4gh_master_key_id.clone(),
                    )
                });
                match ferrum_ops::verify_local_checksums(
                    pool,
                    &objects_root,
                    opener
                        .as_ref()
                        .map(|o| o as &dyn ferrum_core::PlaintextOpener),
                )
                .await
                {
                    Ok(report) if report.is_clean() => {
                        tracing::info!(
                            checked = report.checked,
                            ok = report.ok,
                            "startup checksum verification passed"
                        );
                    }
                    Ok(report) => {
                        for err in &report.errors {
                            tracing::error!(error = %err, "startup checksum verification failed");
                        }
                        return Err(format!(
                            "startup checksum verification failed: {} mismatch(es), {} missing file(s)",
                            report.checksum_mismatches, report.missing_files
                        )
                        .into());
                    }
                    Err(e) => {
                        return Err(format!("startup checksum verification error: {e}").into());
                    }
                }
            }
        }
    }

    let drs_hostname =
        std::env::var("FERRUM_DRS_HOSTNAME").unwrap_or_else(|_| "localhost".to_string());
    #[cfg_attr(
        not(any(feature = "htsget", feature = "wes", feature = "discovery")),
        allow(unused_variables)
    )]
    let public_base_url = std::env::var("FERRUM_PUBLIC_BASE_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("https://{}", drs_hostname))
        .trim_end_matches('/')
        .to_string();

    let ads_introspect = config.as_ref().and_then(|cfg| {
        let ads_base = cfg
            .auth
            .ads_url
            .clone()
            .filter(|u| !u.trim().is_empty())
            .or_else(|| {
                cfg.auth
                    .issuer
                    .as_ref()
                    .map(|issuer| format!("{}/ads/v1", issuer.trim_end_matches('/')))
            });
        ads_base.and_then(|url| {
            ferrum_access::AdsIntrospectClient::from_env(&url, &cfg.auth.ads_api_key_env)
                .ok()
                .map(Arc::new)
        })
    });

    let solum_consent = config
        .as_ref()
        .and_then(|cfg| ferrum_access::SolumConsentClient::from_config(&cfg.solum).map(Arc::new));

    // D1: pseudonymous requesters and retention of the residency chain.
    if let Some(cfg) = config.as_ref() {
        if cfg.audit.pseudonymize_requesters {
            let path = cfg.audit.pseudonym_key_file.clone().ok_or(
                "ferrum: [audit] pseudonymize_requesters = true needs [audit] pseudonym_key_file",
            )?;
            let key = ferrum_audit::load_or_create_pseudonym_key(std::path::Path::new(&path))
                .map_err(|e| format!("ferrum: residency pseudonym key {path}: {e}"))?;
            ferrum_audit::set_pseudonym_key(key);
            tracing::info!("residency log: requesters stored as node-keyed pseudonyms");
        }
        if let (Some(pool), Some(days), Some(dir)) = (
            ferrum_pool.clone(),
            (cfg.audit.retention_days > 0).then_some(cfg.audit.retention_days),
            cfg.audit.archive_dir.clone(),
        ) {
            tokio::spawn(async move {
                let log = ferrum_audit::ResidencyAuditLog::new(pool);
                loop {
                    let cutoff =
                        time::OffsetDateTime::now_utc() - time::Duration::days(i64::from(days));
                    match log
                        .archive_older_than(cutoff, std::path::Path::new(&dir))
                        .await
                    {
                        Ok(Some(cp)) => tracing::info!(
                            archive = %cp.archive_name,
                            entries = cp.entry_count,
                            "residency log: segment archived"
                        ),
                        Ok(None) => {}
                        Err(e) => tracing::error!(error = %e, "residency log: archive failed"),
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(24 * 3600)).await;
                }
            });
        }
    }

    #[cfg(feature = "postgres")]
    let provenance_store: Option<Arc<dyn ferrum_core::Provenance>> = pg_pool.clone().map(|pool| {
        Arc::new(ferrum_provenance::ProvenanceStore::new(pool)) as Arc<dyn ferrum_core::Provenance>
    });
    #[cfg(not(feature = "postgres"))]
    let provenance_store: Option<Arc<dyn ferrum_core::Provenance>> = None;

    #[cfg(feature = "drs")]
    let drs_state: Option<crate::DrsState> = if let Some(ref pool) = ferrum_pool {
        let repo = Arc::new(ferrum_drs::repo::DrsRepo::new(
            pool.clone(),
            drs_hostname.clone(),
        ));
        let merged_storage = merged_storage_config(config.as_ref().map(|c| &c.storage));
        let object_storage_backend = merged_storage.backend.clone();
        let ingest = config
            .as_ref()
            .map(|c| c.ingest.clone())
            .unwrap_or_default();
        let storage: Option<Arc<dyn ferrum_storage::ObjectStorage>> =
            build_object_storage(&merged_storage).await;
        let crypt4gh_key_dir = ferrum_core::crypt4gh_key_dir_for(
            &config
                .as_ref()
                .map(|c| c.encryption.clone())
                .unwrap_or_default(),
            &merged_storage,
        );
        if let Some(dir) = crypt4gh_key_dir
            .as_deref()
            .filter(|d| ferrum_core::key_dir_is_with_the_data(d, &merged_storage))
        {
            tracing::warn!(
                key_dir = %dir.display(),
                "the Crypt4GH secret key lies in the same folder as the stored objects: whoever takes that folder, its disk or its backup can read them. Set FERRUM_ENCRYPTION__CRYPT4GH_KEY_DIR to a folder on another disk and move the key there (docs/CRYPT4GH.md)"
            );
        }
        let crypt4gh_master_key_id = config
            .as_ref()
            .map(|c| c.encryption.crypt4gh_master_key_id.clone())
            .unwrap_or_else(|| "node".to_string());
        let crypt4gh_decrypt_stream = config
            .as_ref()
            .map(|c| c.encryption.crypt4gh_decrypt_stream)
            .unwrap_or(true);

        let bandwidth_cfg = config
            .as_ref()
            .map(|c| c.bandwidth.clone())
            .unwrap_or_default();
        let bandwidth = Arc::new(ferrum_storage::BandwidthMonitor::new(bandwidth_cfg));
        let transfer_queue = Arc::new(ferrum_storage::TransferQueue::new(300));
        let residency_audit = Arc::new(ferrum_audit::ResidencyAuditLog::new(pool.clone()));
        let background_gate = ferrum_power::node_background_gate();

        let anonymous_read = anonymous_read(pool, config.as_ref().map(|c| &c.auth)).await;

        Some(ferrum_drs::AppState {
            repo,
            storage,
            s3_presigner: None,
            provenance_store: provenance_store.clone(),
            crypt4gh_key_dir,
            crypt4gh_master_key_id,
            crypt4gh_decrypt_stream,
            ingest,
            object_storage_backend,
            bandwidth: Some(bandwidth),
            transfer_queue: Some(transfer_queue),
            residency_audit: Some(residency_audit),
            denied_audit: None,
            background_gate: Some(background_gate),
            ingest_require_auth: ferrum_core::require_auth_from_env_or(
                config.as_ref().map(|c| c.auth.require_auth).unwrap_or(true),
            ),
            public_base_url: Some(public_base_url.clone()),
            workflow_input_secret: config
                .as_ref()
                .and_then(|c| c.drs.workflow_input_secret.clone()),
            // ADR-048: the roots the operator declared as safe to hard-link a workflow input
            // from. Empty, which is the default, means no path is ever handed over.
            workflow_input_local_roots: config
                .as_ref()
                .map(|c| {
                    c.drs
                        .workflow_input_local_roots
                        .iter()
                        .map(std::path::PathBuf::from)
                        .collect()
                })
                .unwrap_or_default(),
            require_passport_for_bytes: anonymous_read != ferrum_core::AnonymousRead::All,
            require_sign_in_for_metadata: anonymous_read == ferrum_core::AnonymousRead::None,
            metadata_store_enabled: config
                .as_ref()
                .map(|c| c.metadata_store.enabled)
                .unwrap_or(false),
            pipeline: config
                .as_ref()
                .map(|c| c.pipeline.clone())
                .unwrap_or_default(),
            object_events: ferrum_core::ObjectEventHooks::new(),
            access_policies: Default::default(),
        })
    } else {
        None
    };
    // DRS × Beacon: index new VCF objects (ADR-043 hook; DRS does not depend on Beacon).
    #[cfg(feature = "drs")]
    let drs_state = drs_state.map(|mut s| {
        #[cfg(feature = "drs-beacon")]
        {
            let indexer = Arc::new(ferrum_drs_beacon::VcfBeaconIndexer::for_drs(&s));
            s.object_events.push(indexer);
        }
        // Who may read or create objects (ADR-043 hook): dataset/workspace binding,
        // Outbreak Mode download approval, Solum consent.
        s.access_policies = ferrum_drs_policy::policies(
            s.repo.clone(),
            ads_introspect.clone(),
            config
                .as_ref()
                .filter(|c| c.outbreak.enabled)
                .zip(ferrum_pool.as_ref())
                .map(|(c, pool)| {
                    Arc::new(ferrum_outbreak::OutbreakService::new(
                        pool.clone(),
                        c.outbreak.clone(),
                    ))
                }),
            solum_consent.clone(),
            config.as_ref().map(|c| &c.pathogen_access),
        );
        // Owner isolation (BRA standalone): `[drs.isolation] mode = user | team | open`.
        if let Some(c) = config.as_ref() {
            s.access_policies = ferrum_drs_policy::with_owner_isolation(
                std::mem::take(&mut s.access_policies),
                s.repo.clone(),
                &c.drs.isolation,
            );
        }
        s
    });
    // ADR-044: a build without DRS (profiles trs, beacon, wes, tes) mounts no DRS route.
    #[cfg(not(feature = "drs"))]
    let drs_state: Option<crate::DrsState> = {
        let _ = (
            &drs_hostname,
            &ads_introspect,
            &solum_consent,
            &provenance_store,
        );
        None
    };

    #[cfg(feature = "htsget")]
    let htsget_state = drs_state.as_ref().map(|s| {
        Arc::new(ferrum_htsget::HtsgetState {
            repo: s.repo.clone(),
            public_base_url: public_base_url.clone(),
            storage: s.storage.clone(),
            crypt4gh_key_dir: s.crypt4gh_key_dir.clone(),
            crypt4gh_master_key_id: s.crypt4gh_master_key_id.clone(),
            crypt4gh_decrypt_stream: s.crypt4gh_decrypt_stream,
            byte_access: std::sync::Arc::new(s.clone())
                as std::sync::Arc<dyn ferrum_core::ObjectByteAccess>,
        })
    });
    #[cfg(not(feature = "htsget"))]
    let htsget_state: crate::HtsgetRouterParams = None;

    #[cfg(all(feature = "wes", feature = "postgres"))]
    fn wes_trs_register_url(resolved_trs: Option<String>) -> Option<String> {
        let disabled = matches!(
            std::env::var("FERRUM_WES_TRS_AUTO_REGISTER")
                .unwrap_or_else(|_| "true".to_string())
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "0" | "false" | "no" | "off"
        );
        if disabled {
            return None;
        }
        std::env::var("FERRUM_WES_TRS_REGISTER_URL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or(resolved_trs)
            .or_else(|| Some("http://127.0.0.1:8080/ga4gh/trs/v2".to_string()))
    }

    #[cfg(all(feature = "discovery", feature = "wes", feature = "postgres"))]
    let resolved_urls = if let Some(ref cfg) = config {
        ferrum_discovery::resolve_service_urls(cfg, &public_base_url).await
    } else {
        ferrum_discovery::ResolvedServiceUrls::local_defaults(&public_base_url)
    };

    // A WDL engine that is configured but not present stops the gateway here, with the
    // setting named, rather than letting the first run fail. Does nothing unless the operator
    // set FERRUM_WES_WDL_ENGINE or FERRUM_WES_CROMWELL_JAR. No published image carries a WDL
    // engine, which is how 2026-12-28's full-infra surprise happened.
    #[cfg(feature = "wes")]
    ferrum_wes::preflight_wdl_engine()?;

    #[cfg(all(feature = "wes", feature = "postgres"))]
    let wes_params = pg_pool.clone().map(|pool| {
        let work_dir = std::env::var("FERRUM_WES_WORK_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir().join("wes-runs"));
        let default_tes = format!("{}/ga4gh/tes/v1", public_base_url.trim_end_matches('/'));
        #[cfg(feature = "discovery")]
        let tes_url = std::env::var("FERRUM_WES_TES_URL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or(resolved_urls.tes.clone())
            .unwrap_or(default_tes);
        #[cfg(not(feature = "discovery"))]
        let tes_url = std::env::var("FERRUM_WES_TES_URL").unwrap_or(default_tes);
        // FERRUM_WES_EXECUTOR=local: runs execute in this process's environment
        // (Nextflow, Snakemake, cwltool, … on PATH) instead of going to TES.
        let tes_url = (!wes_executor_is_local()).then_some(tes_url);
        if tes_url.is_none()
            && ferrum_core::require_auth_from_env_or(
                config.as_ref().map(|c| c.auth.require_auth).unwrap_or(true),
            )
            && wes_allowed_workflow_sources(config.as_ref()).is_empty()
        {
            tracing::warn!(
                "FERRUM_WES_EXECUTOR=local and no allowed_workflow_sources: a workflow runs with this gateway's own rights, so everyone who may submit a run can read every stored file and the node's secret key. List the workflows you allow in FERRUM_WES_ALLOWED_WORKFLOW_SOURCES, or use a TES (docs/WES-WORKFLOW-ENGINES.md)"
            );
        }
        #[cfg(feature = "discovery")]
        let trs_url = wes_trs_register_url(resolved_urls.trs.clone());
        #[cfg(not(feature = "discovery"))]
        let trs_url = wes_trs_register_url(None);
        (
            pool,
            Some(work_dir),
            tes_url,
            trs_url,
            provenance_store.clone(),
            None,
            None,
            None,
            wes_allowed_workflow_sources(config.as_ref()),
            ads_introspect.clone(),
            solum_consent.clone(),
        )
    });

    #[cfg(all(feature = "tes", feature = "postgres"))]
    let tes_params = pg_pool.clone().map(|pool| {
        let backend = std::env::var("FERRUM_TES_BACKEND").unwrap_or_else(|_| "noop".to_string());
        let work_dir = std::env::var("FERRUM_TES_WORK_DIR").ok().map(PathBuf::from);
        (pool, Some(backend), work_dir)
    });

    #[cfg(not(all(feature = "wes", feature = "postgres")))]
    let wes_params = None;
    #[cfg(not(all(feature = "tes", feature = "postgres")))]
    let tes_params = None;
    #[cfg(all(feature = "trs", feature = "postgres"))]
    let trs_params = pg_pool.clone();
    #[cfg(not(all(feature = "trs", feature = "postgres")))]
    let trs_params = None;
    #[cfg(all(feature = "passports", feature = "postgres"))]
    let passport_params = pg_pool.clone();
    #[cfg(not(all(feature = "passports", feature = "postgres")))]
    let passport_params = None;
    #[cfg(all(feature = "cohorts", feature = "postgres"))]
    let cohort_params = pg_pool.clone();
    #[cfg(not(all(feature = "cohorts", feature = "postgres")))]
    let cohort_params = None;
    #[cfg(all(feature = "workspaces", feature = "postgres"))]
    let workspaces_pool = pg_pool.clone();
    #[cfg(not(all(feature = "workspaces", feature = "postgres")))]
    let workspaces_pool = None;

    run(
        bind,
        config,
        drs_state,
        htsget_state,
        wes_params,
        tes_params,
        trs_params,
        ferrum_pool.clone(),
        passport_params,
        cohort_params,
        workspaces_pool,
        #[cfg(feature = "full")]
        pg_pool,
    )
    .await?;

    Ok(())
}

/// `FERRUM_WES_EXECUTOR=local`: WES runs workflows itself instead of sending them to TES.
#[cfg(all(feature = "wes", feature = "postgres"))]
fn wes_executor_is_local() -> bool {
    std::env::var("FERRUM_WES_EXECUTOR")
        .map(|v| v.trim().eq_ignore_ascii_case("local"))
        .unwrap_or(false)
}

/// A08 allowlist for WES `workflow_url`: `[services.wes] allowed_workflow_sources`, or
/// `FERRUM_WES_ALLOWED_WORKFLOW_SOURCES` (comma-separated prefixes). Empty allows all.
/// Before v0.5.3 the configured list was not passed to WES.
#[cfg(all(feature = "wes", feature = "postgres"))]
fn wes_allowed_workflow_sources(config: Option<&ferrum_core::AppConfig>) -> Vec<String> {
    if let Ok(v) = std::env::var("FERRUM_WES_ALLOWED_WORKFLOW_SOURCES") {
        let list: Vec<String> = v
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if !list.is_empty() {
            return list;
        }
    }
    config
        .and_then(|c| c.services.wes.as_ref())
        .map(|w| w.allowed_workflow_sources.clone())
        .unwrap_or_default()
}

/// What callers who are not signed in may read (ADR-049). A database that cannot answer
/// closes the node for them: the operator can open it with one setting, but nobody can
/// take back a file that was read.
#[cfg(feature = "drs")]
async fn anonymous_read(
    pool: &ferrum_core::FerrumPool,
    auth: Option<&ferrum_core::AuthConfig>,
) -> ferrum_core::AnonymousRead {
    use ferrum_core::AnonymousRead;
    let chosen = auth.and_then(|a| a.chosen_anonymous_read());
    let require_auth =
        ferrum_core::require_auth_from_env_or(auth.map(|a| a.require_auth).unwrap_or(true));
    match ferrum_drs::anonymous_read::decide(pool, chosen, require_auth).await {
        Ok(decision) => {
            if decision.warn_open {
                tracing::warn!(
                    "objects without a dataset or workspace can be read by everyone who reaches this node, also without signing in. This node is from before v0.5.24, so that was not changed. Set FERRUM_AUTH__ANONYMOUS_READ=none to close it, or =all to keep it and silence this warning (docs/GA4GH.md)"
                );
            }
            tracing::info!(level = decision.level.as_str(), "anonymous reads");
            decision.level
        }
        Err(err) => {
            tracing::error!(
                error = %err,
                "cannot read what this node decided about anonymous reads, so nobody reads without signing in. Were all migrations applied? FERRUM_AUTH__ANONYMOUS_READ=none|metadata|all sets it directly"
            );
            AnonymousRead::None
        }
    }
}
