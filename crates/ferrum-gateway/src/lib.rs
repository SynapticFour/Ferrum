// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::result_large_err)] // axum Response as Err (Clippy 1.99)
//! API Gateway: merges all GA4GH service routers under standard paths.
//! A01: Auth middleware on every request. A05: Security headers, CORS from config.

#[cfg(feature = "discovery")]
pub mod access;
#[cfg(feature = "full")]
mod admin;
pub mod audit;
#[cfg(feature = "full")]
mod federation;
pub mod outbreak;
#[cfg(feature = "drs")]
mod outbreak_package;
pub mod power;
#[cfg(feature = "full")]
mod publish;
pub mod server;
pub mod shutdown;
use axum::extract::DefaultBodyLimit;
use axum::http::header;
use axum::response::IntoResponse;
use axum::{routing::get, Router};
use ferrum_core::config::watch::ConfigWatcher;
use ferrum_core::config::FerrumConfig;
use ferrum_core::health::health_router;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tower_http::cors::CorsLayer;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

/// WES router params: pool, work dir base, optional TES URL, optional TRS register URL, optional provenance store, optional pricing config, optional MultiQC config, optional DRS ingest base URL, allowed_workflow_sources, optional ADS introspect, optional Solum consent. When None, WES routes return 503.
#[cfg(feature = "wes")]
pub type WesRouterParams = (
    sqlx::PgPool,
    Option<std::path::PathBuf>,
    Option<String>,
    Option<String>,
    Option<std::sync::Arc<dyn ferrum_core::Provenance>>,
    Option<ferrum_core::PricingConfig>,
    Option<ferrum_core::MultiQCConfig>,
    Option<String>,
    Vec<String>,
    Option<std::sync::Arc<ferrum_access::AdsIntrospectClient>>,
    Option<std::sync::Arc<ferrum_access::SolumConsentClient>>,
);
#[cfg(not(feature = "wes"))]
pub type WesRouterParams = ();

/// TES router params: pool, backend name ("podman" | "slurm"), optional work dir. When None, TES routes return 503.
#[cfg(feature = "tes")]
pub type TesRouterParams = (sqlx::PgPool, Option<String>, Option<std::path::PathBuf>);
#[cfg(not(feature = "tes"))]
pub type TesRouterParams = ();

/// TRS router params: pool. When None, TRS routes return 503.
#[cfg(feature = "trs")]
pub type TrsRouterParams = sqlx::PgPool;
#[cfg(not(feature = "trs"))]
pub type TrsRouterParams = ();

/// Beacon router params: pool. When None, Beacon routes return 503.
pub type BeaconRouterParams = Option<ferrum_core::FerrumPool>;
/// htsget state; without the `htsget` feature this is always `None`.
#[cfg(feature = "htsget")]
pub type HtsgetRouterParams = Option<std::sync::Arc<ferrum_htsget::HtsgetState>>;
#[cfg(not(feature = "htsget"))]
pub type HtsgetRouterParams = Option<std::convert::Infallible>;

/// Passports router params: pool. When None, Passports routes return 503.
#[cfg(feature = "passports")]
pub type PassportRouterParams = Option<sqlx::PgPool>;
#[cfg(not(feature = "passports"))]
pub type PassportRouterParams = Option<()>;

/// Cohorts router params: pool. When None, Cohorts routes return 503.
#[cfg(feature = "cohorts")]
pub type CohortRouterParams = Option<sqlx::PgPool>;
#[cfg(not(feature = "cohorts"))]
pub type CohortRouterParams = Option<()>;

/// Workspaces router params: pool. When None, Workspaces routes return 503.
#[cfg(feature = "workspaces")]
pub type WorkspacesRouterParams = Option<sqlx::PgPool>;
#[cfg(not(feature = "workspaces"))]
pub type WorkspacesRouterParams = Option<()>;

/// DRS state handed to [`app`] and [`run`]. Without the `drs` feature (ADR-044 profiles
/// `trs`, `beacon`, `wes`, `tes`) it is an empty placeholder and no DRS route is mounted.
#[cfg(feature = "drs")]
pub type DrsState = ferrum_drs::AppState;
/// DRS state handed to [`app`] and [`run`]: empty, because this build has no DRS.
#[cfg(not(feature = "drs"))]
#[derive(Clone, Debug, Default)]
pub struct DrsState;

fn cors_layer(cfg: Option<&FerrumConfig>, require_auth: bool) -> CorsLayer {
    let listed = cfg
        .and_then(|c| c.security.as_ref())
        .and_then(|s| s.allowed_origins.clone())
        .unwrap_or_default();
    if listed.iter().any(|o| o.trim() == "*") {
        tracing::error!("refusing wildcard CORS origin '*'; set explicit allowed_origins");
        return CorsLayer::new();
    }
    let origins: Vec<axum::http::HeaderValue> = listed
        .iter()
        .filter_map(|o| axum::http::HeaderValue::try_from(o.as_str()).ok())
        .collect();
    if origins.is_empty() {
        if require_auth {
            return CorsLayer::new();
        }
        return browser_cors().allow_origin([
            axum::http::HeaderValue::from_static("http://localhost:8082"),
            axum::http::HeaderValue::from_static("http://127.0.0.1:8082"),
            axum::http::HeaderValue::from_static("http://localhost:8080"),
        ]);
    }
    let allow_creds = cfg
        .and_then(|c| c.security.as_ref())
        .and_then(|s| s.allow_credentials)
        .unwrap_or(false);
    browser_cors()
        .allow_origin(origins)
        .allow_credentials(allow_creds)
}

/// What a page on another address may send and read: reading with a token and a byte range
/// (genome viewers such as igv.js do this over htsget), and posting JSON.
fn browser_cors() -> CorsLayer {
    use axum::http::Method;
    CorsLayer::new()
        .allow_methods([Method::GET, Method::HEAD, Method::POST])
        .allow_headers([
            header::ACCEPT,
            header::AUTHORIZATION,
            header::CACHE_CONTROL,
            header::CONTENT_TYPE,
            header::RANGE,
        ])
        .expose_headers([
            header::ACCEPT_RANGES,
            header::CONTENT_LENGTH,
            header::CONTENT_RANGE,
        ])
}

/// Build the unified gateway app with all GA4GH routes.
/// Config can be used to enable/disable services via `config.services`.
/// When DRS is enabled, pass Some(drs_state) with DB/storage; None returns 503 for DRS routes.
/// When htsget is enabled, pass Some(htsget_state) (same DB as DRS + public base URL for stream links); None returns 503 for htsget.
/// When WES is enabled, pass Some(wes_params); None and enable_wes yields 503 for WES routes.
/// When admin_pool is Some, mounts /admin (token revoke, security events); requires admin auth.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(feature = "full"), allow(unused_variables))]
pub fn app(
    config: Option<&ferrum_core::AppConfig>,
    #[cfg_attr(not(feature = "drs"), allow(unused_mut))] mut drs_state: Option<DrsState>,
    htsget_state: HtsgetRouterParams,
    wes_params: Option<WesRouterParams>,
    tes_params: Option<TesRouterParams>,
    trs_params: Option<TrsRouterParams>,
    beacon_params: BeaconRouterParams,
    passport_params: PassportRouterParams,
    cohort_params: CohortRouterParams,
    workspaces_pool: WorkspacesRouterParams,
    #[cfg(feature = "full")] admin_pool: Option<sqlx::PgPool>,
    shutdown_coordinator: Arc<shutdown::ShutdownCoordinator>,
    config_watch_rx: Option<watch::Receiver<Arc<FerrumConfig>>>,
) -> Router {
    let cfg = config;
    let hot_reload = config_watch_rx.is_some();

    // Resolve auth: config → strict env → fail-closed (demo only if FERRUM_DEMO=1).
    let mut resolved_auth = cfg
        .map(|c| ferrum_core::AuthMiddlewareConfig::from_crate_config(&c.auth))
        .or_else(ferrum_core::AuthMiddlewareConfig::from_env_strict)
        .unwrap_or_else(|| {
            let demo = std::env::var("FERRUM_DEMO")
                .ok()
                .map(|v| {
                    matches!(
                        v.trim().to_ascii_lowercase().as_str(),
                        "1" | "true" | "yes" | "on"
                    )
                })
                .unwrap_or(false);
            if demo {
                ferrum_core::AuthMiddlewareConfig::demo()
            } else {
                ferrum_core::AuthMiddlewareConfig::fail_closed()
            }
        });

    if let Ok(override_value) = std::env::var("FERRUM_AUTH__REQUIRE_AUTH") {
        let parsed = override_value.trim().to_ascii_lowercase();
        match parsed.as_str() {
            "true" => resolved_auth.require_auth = true,
            "false" => resolved_auth.require_auth = false,
            _ => tracing::warn!(
                value = %override_value,
                "invalid FERRUM_AUTH__REQUIRE_AUTH value; expected true/false"
            ),
        }
    }

    ferrum_core::set_require_auth_runtime(resolved_auth.require_auth);

    if !resolved_auth.require_auth {
        tracing::warn!(
            "authentication is running in demo mode (require_auth=false); this is intended for local/demo deployments only"
        );
    }
    let require_auth = resolved_auth.require_auth;

    // R1: node identity in residency proofs, and the in-node compute reader's token.
    {
        let audit_cfg = cfg.map(|c| c.audit.clone()).unwrap_or_default();
        ferrum_core::residency_node::set_node_identity(
            audit_cfg.node_name.as_deref(),
            audit_cfg.jurisdiction.as_deref(),
        );
        if ferrum_core::residency_node::install_compute_token_from_env(&audit_cfg.compute_token_env)
        {
            tracing::info!("residency: in-node compute reads are logged as compute_input_read");
        }
    }

    // ADR-032: authorization_denied residency events (middleware: invalid/revoked tokens).
    // Disabled when no residency audit log is available.
    #[cfg(feature = "drs")]
    let drs_audit = drs_state.as_ref().and_then(|s| s.residency_audit.clone());
    #[cfg(not(feature = "drs"))]
    let drs_audit: Option<Arc<dyn ferrum_core::AuditSink>> = None;
    let denied_audit_log = drs_audit.or_else(|| {
        beacon_params.clone().map(|pool| {
            Arc::new(ferrum_audit::ResidencyAuditLog::new(pool)) as Arc<dyn ferrum_core::AuditSink>
        })
    });
    if let Some(log) = denied_audit_log {
        let audit_cfg = cfg.map(|c| c.audit.clone()).unwrap_or_default();
        let sink: Arc<dyn ferrum_core::DeniedAccessSink> =
            Arc::new(ferrum_audit::DeniedAuditSink::new(log, &audit_cfg));
        resolved_auth.denied_audit = Some(Arc::clone(&sink));
        // Share the same rate-limited sink with DRS access / mutation denial paths (ADR-032).
        #[cfg(feature = "drs")]
        if let Some(ref mut ds) = drs_state {
            ds.denied_audit = Some(sink);
        }
    }

    let auth_config = Arc::new(resolved_auth);
    let cors = cors_layer(cfg, require_auth);

    let mut app = Router::new()
        .merge(health_router())
        .layer(TraceLayer::new_for_http());

    // GA4GH standard paths (add all nests first)
    #[cfg(feature = "drs")]
    if hot_reload || cfg.map(|c| c.services.enable_drs).unwrap_or(true) {
        match &drs_state {
            Some(state) => {
                app = ferrum_core::mount_service(
                    app,
                    "/ga4gh/drs/v1",
                    "/api/v1/drs",
                    ferrum_drs_ext::routers(state.clone()),
                );
                app = app.nest(
                    "/api/v1/ingest",
                    ferrum_drs_ext::ingest_api_v1_router(std::sync::Arc::new(state.clone())),
                );
                app = app.nest(
                    "/api/v1/sync",
                    ferrum_drs_ext::sync_api_router_configured(
                        std::sync::Arc::new(state.clone()),
                        cfg.map(ferrum_drs_ext::ExportSettings::from_config),
                    ),
                );
                if cfg.map(|c| c.metadata_store.enabled).unwrap_or(false) {
                    app = app.nest(
                        "/api/v1/metadata",
                        ferrum_drs_ext::metadata_api_router(std::sync::Arc::new(state.clone())),
                    );
                } else {
                    app = app.nest(
                        "/api/v1/metadata",
                        ferrum_drs_ext::metadata_api_router_disabled(),
                    );
                }
            }
            None => {
                app = ferrum_core::mount_service(
                    app,
                    "/ga4gh/drs/v1",
                    "/api/v1/drs",
                    ferrum_drs_ext::routers_unconfigured(),
                );
                app = app.nest(
                    "/api/v1/ingest",
                    ferrum_drs_ext::ingest_api_v1_router_unconfigured(),
                );
                app = app.nest(
                    "/api/v1/sync",
                    ferrum_drs_ext::sync_api_router_unconfigured(),
                );
                app = app.nest(
                    "/api/v1/metadata",
                    ferrum_drs_ext::metadata_api_router_disabled(),
                );
            }
        }
    }
    #[cfg(feature = "trs")]
    if hot_reload || cfg.map(|c| c.services.enable_trs).unwrap_or(true) {
        let trs_routers = match trs_params {
            Some(pool) => ferrum_trs::routers(pool),
            None => ferrum_trs::routers_unconfigured(),
        };
        app = ferrum_core::mount_service(app, "/ga4gh/trs/v2", "/api/v1/trs", trs_routers);
    }
    #[cfg(feature = "wes")]
    if hot_reload || cfg.map(|c| c.services.enable_wes).unwrap_or(true) {
        // ADR-047: the DRS state resolves a run's drs:// inputs, under the submitter's
        // own claims. Same shape as the htsget injection: WES depends on ferrum-core
        // only, and the gateway is what puts the two together.
        #[cfg(feature = "drs")]
        let workflow_input_resolver: Option<
            std::sync::Arc<dyn ferrum_core::WorkflowInputResolver>,
        > = drs_state
            .as_ref()
            .map(|s| std::sync::Arc::new(s.clone()) as _);
        // A build without DRS has no objects to resolve against, so a drs:// input is
        // refused with a message saying exactly that.
        #[cfg(not(feature = "drs"))]
        let workflow_input_resolver: Option<
            std::sync::Arc<dyn ferrum_core::WorkflowInputResolver>,
        > = None;
        let wes_router = match &wes_params {
            Some((
                pool,
                work_dir,
                tes_url,
                trs_register_url,
                provenance_store,
                pricing,
                multiqc_config,
                drs_ingest_base_url,
                allowed_workflow_sources,
                ads_introspect,
                solum_consent,
            )) => ferrum_wes::routers(
                pool.clone(),
                work_dir.clone(),
                tes_url.clone(),
                trs_register_url.clone(),
                provenance_store.clone(),
                pricing.clone(),
                multiqc_config.clone(),
                drs_ingest_base_url.clone(),
                allowed_workflow_sources.clone(),
                Some(std::sync::Arc::new(ferrum_access::WesAccess::new(
                    ferrum_core::FerrumPool::Postgres(pool.clone()),
                    ads_introspect.clone(),
                    solum_consent.clone(),
                ))
                    as std::sync::Arc<dyn ferrum_core::RunAccessPolicy>),
                wes_run_hooks(pool),
                workflow_input_resolver.clone(),
                #[cfg(feature = "discovery")]
                cfg.map(|c| std::sync::Arc::new(c.clone())),
            ),
            None => ferrum_wes::routers_unconfigured(),
        };
        app = ferrum_core::mount_service(app, "/ga4gh/wes/v1", "/api/v1/wes", wes_router);
    }
    #[cfg(feature = "tes")]
    if hot_reload || cfg.map(|c| c.services.enable_tes).unwrap_or(true) {
        let tes_routers = match tes_params {
            Some((pool, backend, work_dir)) => ferrum_tes::routers(pool, backend, work_dir),
            None => ferrum_tes::routers_unconfigured(),
        };
        app = ferrum_core::mount_service(app, "/ga4gh/tes/v1", "/api/v1/tes", tes_routers);
    }
    #[cfg(feature = "beacon")]
    if hot_reload || cfg.map(|c| c.services.enable_beacon).unwrap_or(true) {
        let outbreak_service = cfg
            .filter(|c| c.outbreak.enabled)
            .zip(beacon_params.clone())
            .map(|(c, pool)| {
                Arc::new(ferrum_outbreak::OutbreakService::new(
                    pool,
                    c.outbreak.clone(),
                ))
            });
        let residency_audit = beacon_params
            .clone()
            .map(|pool| Arc::new(ferrum_audit::ResidencyAuditLog::new(pool)));
        let federation = cfg.zip(beacon_params.clone()).and_then(|(c, _)| {
            if !c.federation.enabled {
                return None;
            }
            ferrum_federation::FederationRuntime::from_config(&c.federation)
                .ok()
                .map(ferrum_federation::FederationClient::new)
                .map(Arc::new)
        });
        #[cfg(feature = "drs")]
        let drs_reference_pool = drs_state.as_ref().map(|ds| ds.repo.pool().clone());
        #[cfg(not(feature = "drs"))]
        let drs_reference_pool: Option<ferrum_core::FerrumPool> = None;
        let reference_registry = drs_reference_pool
            .map(|pool| Arc::new(ferrum_reference::ReferenceRegistry::new(pool)))
            .or_else(|| {
                beacon_params
                    .clone()
                    .map(|pool| Arc::new(ferrum_reference::ReferenceRegistry::new(pool)))
            });
        // A node that hides its files from anonymous callers does not answer them which
        // organisms it has found either (ADR-049). Public datasets still answer.
        #[cfg(feature = "drs")]
        let beacon_closed = drs_state
            .as_ref()
            .is_some_and(|ds| ds.require_passport_for_bytes);
        #[cfg(not(feature = "drs"))]
        let beacon_closed = false;
        let beacon_routers = match beacon_params {
            Some(pool) => ferrum_beacon::routers_with_options(
                pool,
                outbreak_service
                    .clone()
                    .map(|s| s as Arc<dyn ferrum_core::EmergencyAccess>),
                federation.map(|client| {
                    Arc::new(ferrum_federation::BeaconPeerFederation::new(
                        client,
                        residency_audit
                            .clone()
                            .map(|a| a as Arc<dyn ferrum_core::AuditSink>),
                    )) as Arc<dyn ferrum_core::BeaconFederation>
                }),
                residency_audit
                    .clone()
                    .map(|a| a as Arc<dyn ferrum_core::AuditSink>),
                reference_registry
                    .clone()
                    .map(|r| r as Arc<dyn ferrum_core::ReferenceLookup>),
                beacon_closed,
            ),
            None => ferrum_beacon::routers_unconfigured(),
        };
        app = ferrum_core::mount_service(app, "/ga4gh/beacon/v2", "/api/v1/beacon", beacon_routers);
        if let Some(svc) = outbreak_service {
            app = app.nest(
                "/api/v1/outbreak",
                outbreak::outbreak_router(
                    svc,
                    residency_audit.clone(),
                    #[cfg(feature = "drs")]
                    drs_state.as_ref().map(|s| std::sync::Arc::new(s.clone())),
                ),
            );
        }
        if let Some(audit) = residency_audit {
            app = app.nest(
                "/api/v1/audit",
                audit::audit_router(audit, auth_config.denied_audit.clone()),
            );
        }
        if let Some(registry) = reference_registry {
            app = app.nest(
                "/api/v1/references",
                ferrum_reference::reference_api_v1_router(registry),
            );
        }
    }
    #[cfg(feature = "passports")]
    if hot_reload
        || cfg
            .map(|c| c.services.enable_passports && !c.auth.is_external())
            .unwrap_or(true)
    {
        let passport_router = match passport_params {
            Some(pool) => ferrum_passports::router(pool),
            None => ferrum_passports::router_unconfigured(),
        };
        app = app.nest("/passports/v1", passport_router);
    }
    // Crypt4GH belongs to the object store: builds without DRS (ADR-044) leave it out.
    #[cfg(feature = "drs")]
    if hot_reload || cfg.map(|c| c.services.enable_crypt4gh).unwrap_or(true) {
        // Crypt4GH is a GA4GH file format, not an API: the whole router is Ferrum-only.
        app = app.nest("/api/v1/crypt4gh", ferrum_crypt4gh::router());
    }
    #[cfg(feature = "htsget")]
    if hot_reload || cfg.map(|c| c.services.enable_htsget).unwrap_or(true) {
        let hts_router = match htsget_state {
            Some(state) => ferrum_htsget::router(state),
            None => ferrum_htsget::router_unconfigured(),
        };
        app = app.nest("/ga4gh/htsget/v1", hts_router);
    }
    #[cfg(feature = "cohorts")]
    if let Some(pool) = cohort_params {
        app = app.nest("/cohorts/v1", ferrum_cohorts::router(pool));
    }
    #[cfg(feature = "workspaces")]
    if let Some(pool) = workspaces_pool {
        let (email_sender, invite_base_url) = match cfg.and_then(|c| c.email.as_ref()) {
            Some(email_cfg) => {
                let url = email_cfg.base_url.clone();
                #[cfg(feature = "workspaces_email")]
                let sender = ferrum_workspaces::email::SmtpEmailSender::new(email_cfg)
                    .ok()
                    .map(|s| Arc::new(s) as Arc<dyn ferrum_workspaces::email::EmailSender>);
                #[cfg(not(feature = "workspaces_email"))]
                let sender = None;
                (sender, url)
            }
            None => (None, None),
        };
        app = app.nest(
            "/workspaces/v1",
            ferrum_workspaces::router(pool, email_sender, invite_base_url),
        );
    }
    #[cfg(feature = "full")]
    {
        app = app
            .nest("/admin/federation", federation::federation_router(cfg))
            .nest("/admin", admin::admin_router(admin_pool.as_ref(), cfg));
    }
    #[cfg(feature = "discovery")]
    if let Some(cfg) = config {
        if cfg.auth.is_external() || cfg.auth.ads_url.is_some() || cfg.discovery.enabled {
            app = app.nest("/access/v1", access::access_router(cfg));
        }
    }
    #[cfg(feature = "full")]
    if let (Some(pool), Some(cfg)) = (
        admin_pool.clone().or_else(|| {
            wes_params
                .as_ref()
                .map(|(pool, _, _, _, _, _, _, _, _, _, _)| pool.clone())
        }),
        config,
    ) {
        let federation_client = if cfg.federation.enabled {
            ferrum_federation::FederationRuntime::from_config(&cfg.federation)
                .ok()
                .map(ferrum_federation::FederationClient::new)
                .map(Arc::new)
        } else {
            None
        };
        app = app.nest(
            "/api/v1",
            publish::publish_router(
                pool,
                cfg,
                drs_state.as_ref().and_then(|s| s.background_gate.clone()),
                federation_client,
            ),
        );
    }

    // UI: static files from services/ui (when built/present)
    let ui_path = std::path::Path::new("services/ui");
    if ui_path.exists() {
        app = app.nest_service("/ui", tower_http::services::ServeDir::new(ui_path));
    } else {
        app = app
            .route("/ui", get(ui_placeholder))
            .route("/ui/*path", get(ui_placeholder));
    }

    // Bodies that are read into memory (JSON, small forms): axum's default is 2 MB. File
    // uploads stream to disk and turn this limit off on their own routes (capped by
    // ingest.max_upload_bytes). Layer must come after all `.nest()` routes (an early
    // `.layer()` only wraps routes registered before it — see axum Router docs).
    app = app.layer(DefaultBodyLimit::max(64 * 1024 * 1024));

    // Lesson 9: graceful shutdown for long-running transfers.
    // We reject new DRS stream requests with 503 and track in-flight streams until body drain ends.
    let shutdown_for_mw = Arc::clone(&shutdown_coordinator);
    app = app.layer(axum::middleware::from_fn(
        move |req: axum::extract::Request, next: axum::middleware::Next| {
            let shutdown = Arc::clone(&shutdown_for_mw);
            async move {
                let path = req.uri().path().to_string();
                let is_drs_stream =
                    req.method() == axum::http::Method::GET && is_drs_stream_path(&path);
                if !is_drs_stream {
                    return next.run(req).await;
                }

                if shutdown.is_shutting_down() {
                    let mut res = (
                        axum::http::StatusCode::SERVICE_UNAVAILABLE,
                        "Service shutting down",
                    )
                        .into_response();
                    res.headers_mut().insert(
                        axum::http::header::RETRY_AFTER,
                        axum::http::HeaderValue::from_static("60"),
                    );
                    return res;
                }

                // Keep the guard alive until the response (including its streaming body) is dropped.
                // http::Extensions are dropped when the Response is dropped by the server runtime.
                let guard = shutdown.register_transfer();
                let mut response = next.run(req).await;
                response.extensions_mut().insert(guard);
                response
            }
        },
    ));

    // A01: Auth middleware wraps the complete router (all nests). Apply last so every request to /workspaces, /cohorts, etc. goes through it.
    let auth_cfg = auth_config.clone();
    app = app.layer(axum::middleware::from_fn(
        move |req: axum::extract::Request, next: axum::middleware::Next| {
            let config = std::sync::Arc::clone(&auth_cfg);
            async move { ferrum_core::auth_middleware_with_config(Some(config), req, next).await }
        },
    ));

    // Config hot-reload gating:
    // Learned from production hot-reload patterns: when config changes, return `503 Service Unavailable`
    // for disabled services without restarting the HTTP server or rebuilding routers.
    // A service this binary was not built with is not "disabled": it falls through to the
    // router and answers 404 (ADR-043 profiles).
    if let Some(config_rx) = config_watch_rx {
        app = app.layer(axum::middleware::from_fn(
            move |req: axum::extract::Request, next: axum::middleware::Next| {
                let rx = config_rx.clone();
                async move {
                    // `tokio::sync::watch::Ref` is not `Send`, so keep it in a tight scope and
                    // compute a plain `bool` before awaiting `next.run(req)`.
                    let enabled = {
                        let cfg = rx.borrow();
                        let path = req.uri().path();

                        if path.starts_with("/ga4gh/drs/v1")
                            || path.starts_with("/api/v1/drs")
                            || path.starts_with("/api/v1/ingest")
                            || path.starts_with("/objects")
                        {
                            cfg.services.enable_drs
                        } else if path.starts_with("/ga4gh/wes/v1")
                            || path.starts_with("/api/v1/wes")
                        {
                            !cfg!(feature = "wes") || cfg.services.enable_wes
                        } else if path.starts_with("/ga4gh/tes/v1")
                            || path.starts_with("/api/v1/tes")
                        {
                            !cfg!(feature = "tes") || cfg.services.enable_tes
                        } else if path.starts_with("/ga4gh/trs/v2")
                            || path.starts_with("/api/v1/trs")
                        {
                            !cfg!(feature = "trs") || cfg.services.enable_trs
                        } else if path.starts_with("/ga4gh/beacon/v2")
                            || path.starts_with("/api/v1/beacon")
                        {
                            !cfg!(feature = "beacon") || cfg.services.enable_beacon
                        } else if path.starts_with("/passports/v1") {
                            !cfg!(feature = "passports") || cfg.services.enable_passports
                        } else if path.starts_with("/api/v1/crypt4gh") {
                            cfg.services.enable_crypt4gh
                        } else if path.starts_with("/ga4gh/htsget/v1") {
                            !cfg!(feature = "htsget") || cfg.services.enable_htsget
                        } else {
                            true
                        }
                    };

                    if enabled {
                        next.run(req).await
                    } else {
                        (
                            axum::http::StatusCode::SERVICE_UNAVAILABLE,
                            "service disabled via hot-reload config",
                        )
                            .into_response()
                    }
                }
            },
        ));
    }

    // A05: Security headers and CORS cover every route, so they come after all `.nest()`
    // calls and outside the auth middleware: a browser's preflight request carries no token,
    // and a 401 needs the CORS header as well, or the page sees only a network error.
    // Before 2027-01-01 they were added first and covered /health and unknown paths only.
    app.layer(cors)
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CONTENT_SECURITY_POLICY,
            axum::http::HeaderValue::from_static(
                "default-src 'self'; script-src 'self'; object-src 'none'; \
                 style-src 'self' 'unsafe-inline'; img-src 'self' data:",
            ),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_FRAME_OPTIONS,
            axum::http::HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            axum::http::HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            axum::http::HeaderValue::from_static("strict-origin-when-cross-origin"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::HeaderName::from_static("permissions-policy"),
            axum::http::HeaderValue::from_static("geolocation=(), camera=(), microphone=()"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::HeaderName::from_static("x-powered-by"),
            axum::http::HeaderValue::from_static("Ferrum"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::SERVER,
            axum::http::HeaderValue::from_static("Ferrum"),
        ))
}

/// Minimal gateway app for Edge/embed integration tests (hides full vs edge `app` arg differences).
pub fn app_edge_embed(
    config: Option<&ferrum_core::AppConfig>,
    drs_state: Option<DrsState>,
    beacon_params: BeaconRouterParams,
    shutdown_coordinator: Arc<shutdown::ShutdownCoordinator>,
) -> Router {
    app(
        config,
        drs_state,
        None,
        None,
        None,
        None,
        beacon_params,
        None,
        None,
        None,
        #[cfg(feature = "full")]
        None,
        shutdown_coordinator,
        None,
    )
}

/// Run-submission hooks for WES (ADR-043): the reference/population check where
/// reference data is built in (`beacon` feature).
#[cfg(feature = "wes")]
#[cfg_attr(not(feature = "beacon"), allow(unused_variables))]
fn wes_run_hooks(pool: &sqlx::PgPool) -> ferrum_core::RunHooks {
    let hooks = ferrum_core::RunHooks::new();
    #[cfg(feature = "beacon")]
    let hooks = hooks.with(Arc::new(ferrum_reference::ReferenceMismatchHook::new(
        ferrum_core::FerrumPool::Postgres(pool.clone()),
    )));
    hooks
}

/// The caller's claims, or 401. `Extension<AuthClaims>` alone answers 500 when nobody is
/// signed in, which reads like a fault of the server.
#[cfg(feature = "full")]
pub(crate) struct SignedIn(pub ferrum_core::AuthClaims);

#[cfg(feature = "full")]
#[axum::async_trait]
impl<S: Send + Sync> axum::extract::FromRequestParts<S> for SignedIn {
    type Rejection = (axum::http::StatusCode, &'static str);

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<ferrum_core::AuthClaims>()
            .cloned()
            .map(Self)
            .ok_or((axum::http::StatusCode::UNAUTHORIZED, "sign-in required"))
    }
}

async fn ui_placeholder() -> &'static str {
    "UI not built. Add frontend to services/ui and rebuild."
}

/// Also with a file name, or a workflow's link, behind `/stream`. Those were not counted as
/// running transfers, so a shutdown did not wait for them.
fn is_drs_stream_path(path: &str) -> bool {
    let rest = path
        .strip_prefix("/api/v1/drs/objects/")
        .or_else(|| path.strip_prefix("/objects/"));
    rest.and_then(|r| r.split('/').nth(1)) == Some("stream")
}

static EXTERNAL_SHUTDOWN_FLAG: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn external_shutdown_notify() -> &'static tokio::sync::Notify {
    static NOTIFY: std::sync::OnceLock<tokio::sync::Notify> = std::sync::OnceLock::new();
    NOTIFY.get_or_init(tokio::sync::Notify::new)
}

static EMBEDDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Mark this process as an embedding host (`ferrum-mobile`). The gateway then
/// never ends the process itself: emergency power mode stops the gateway only.
pub fn set_embedded(embedded: bool) {
    EMBEDDED.store(embedded, std::sync::atomic::Ordering::SeqCst);
}

/// True after [`set_embedded`]`(true)`.
pub fn is_embedded() -> bool {
    EMBEDDED.load(std::sync::atomic::Ordering::SeqCst)
}

/// Ask a running gateway to drain and stop, as SIGTERM does. For embedding
/// hosts (`ferrum-mobile`) that cannot send a signal to their own process.
/// Safe to call from any thread, before or after the server started.
pub fn request_shutdown() {
    EXTERNAL_SHUTDOWN_FLAG.store(true, std::sync::atomic::Ordering::SeqCst);
    external_shutdown_notify().notify_waiters();
}

async fn external_shutdown_requested() {
    loop {
        let notified = external_shutdown_notify().notified();
        if EXTERNAL_SHUTDOWN_FLAG.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        notified.await;
    }
}

/// Run the gateway server on the given address.
/// Pass Some(drs_state) when DRS is enabled; Some(wes_params) when WES is enabled; Some(tes_params) when TES is enabled.
#[allow(clippy::too_many_arguments)]
pub async fn run(
    bind: SocketAddr,
    config: Option<ferrum_core::AppConfig>,
    drs_state: Option<DrsState>,
    htsget_state: HtsgetRouterParams,
    wes_params: Option<WesRouterParams>,
    tes_params: Option<TesRouterParams>,
    trs_params: Option<TrsRouterParams>,
    beacon_params: BeaconRouterParams,
    passport_params: PassportRouterParams,
    cohort_params: CohortRouterParams,
    workspaces_pool: WorkspacesRouterParams,
    #[cfg(feature = "full")] admin_pool: Option<sqlx::PgPool>,
) -> Result<(), std::io::Error> {
    // A stop request from an earlier embedded run must not stop this one.
    EXTERNAL_SHUTDOWN_FLAG.store(false, std::sync::atomic::Ordering::SeqCst);
    let shutdown_coordinator = Arc::new(shutdown::ShutdownCoordinator::new());
    let drain_timeout_secs: u64 = std::env::var("FERRUM_DRAIN_TIMEOUT_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(300);
    let drain_timeout = Duration::from_secs(drain_timeout_secs);

    // Config hot-reload wiring: spawn ConfigWatcher when a concrete config path is
    // provided via `FERRUM_CONFIG`, and pass the `watch::Receiver` into app-level
    // middleware so it can gate GA4GH routes without a restart.
    let mut config_watch_rx: Option<watch::Receiver<Arc<FerrumConfig>>> = None;
    if let Ok(p) = std::env::var("FERRUM_CONFIG") {
        let path = PathBuf::from(p);
        if path.exists() {
            let (rx, _handle) = ConfigWatcher::spawn(path);
            let mut log_rx = rx.clone();
            config_watch_rx = Some(rx);
            tokio::spawn(async move {
                loop {
                    if log_rx.changed().await.is_err() {
                        break;
                    }
                    let cfg = log_rx.borrow();
                    tracing::info!(
                        bind = %cfg.bind,
                        enable_beacon = cfg.services.enable_beacon,
                        enable_drs = cfg.services.enable_drs,
                        enable_tes = cfg.services.enable_tes,
                        enable_wes = cfg.services.enable_wes,
                        "config reloaded (hot reload listener)"
                    );
                }
            });
        } else {
            tracing::warn!(path = ?path, "FERRUM_CONFIG configured but file does not exist");
        }
    }

    let power_cfg = config.as_ref().map(|c| c.power.clone()).unwrap_or_default();
    let power_state = Arc::new(tokio::sync::Mutex::new(power::PowerState::new(power_cfg)));
    #[cfg(feature = "drs")]
    let background_gate = drs_state
        .as_ref()
        .and_then(|s| s.background_gate.as_ref())
        .map(|_| ferrum_power::node_background_gate());
    #[cfg(not(feature = "drs"))]
    let background_gate = None;
    power::spawn_power_watcher(
        Arc::clone(&power_state),
        beacon_params.clone(),
        background_gate.clone(),
    );

    #[cfg(feature = "drs")]
    if let Some(ref ds) = drs_state {
        if ds.ingest.default_encrypt_upload {
            // ADR-041: uploads are encrypted by default; without a node key the
            // gateway does not start rather than store plaintext.
            let generate = config
                .as_ref()
                .map(|c| c.encryption.generate_node_key)
                .unwrap_or(true);
            match ferrum_drs::ingest::prepare_node_key(ds, generate).await {
                Ok(ferrum_drs::ingest::NodeKeyStatus::Present { dir }) => {
                    tracing::info!(key_dir = %dir.display(), key_id = %ds.crypt4gh_master_key_id, "Crypt4GH node key present; uploads are encrypted by default");
                }
                Ok(ferrum_drs::ingest::NodeKeyStatus::Generated { dir, secret_key }) => {
                    tracing::warn!(
                        key_dir = %dir.display(),
                        secret_key = %secret_key.display(),
                        "generated a new Crypt4GH node key (first start). BACK UP the secret key now: objects encrypted to it cannot be read without it"
                    );
                    eprintln!(
                        "ferrum: generated Crypt4GH node key {}. Back it up now; encrypted objects cannot be read without it.",
                        secret_key.display()
                    );
                }
                Err(e) => {
                    eprintln!("error: Crypt4GH node key not ready: {e}");
                    // An error, not process::exit: an embedding app must survive this.
                    return Err(std::io::Error::other(format!(
                        "Crypt4GH node key not ready: {e}"
                    )));
                }
            }
            if let Err(e) = ferrum_drs::ingest::ensure_crypt4gh_ingest_ready(ds).await {
                eprintln!("error: Crypt4GH keys are not ready: {e}");
                return Err(std::io::Error::other(format!(
                    "Crypt4GH keys are not ready: {e}"
                )));
            }
        } else {
            tracing::warn!(
                "[ingest].default_encrypt_upload = false: uploads without encrypt=true are stored as plaintext"
            );
        }
        let pool = ds.repo.pool().clone();
        let storage = ds.storage.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(3600));
            loop {
                interval.tick().await;
                if let Ok(tokens) = ferrum_drs::checkpoint::purge_stale_upload_sessions(
                    &pool,
                    ferrum_drs::checkpoint::UPLOAD_SESSION_TTL_SECS,
                )
                .await
                {
                    ferrum_drs_ext::ingest_chunk::purge_upload_assemblies(&tokens).await;
                    if let Some(ref st) = storage {
                        for token in tokens {
                            let _ = st.delete(&format!("drs/uploads/{token}")).await;
                        }
                    }
                }
            }
        });
    }

    #[cfg(feature = "drs")]
    if let Some(ref ds) = drs_state {
        if let (Some(bw), Some(tq), Some(gate)) = (
            ds.bandwidth.clone(),
            ds.transfer_queue.clone(),
            ds.background_gate.clone(),
        ) {
            tokio::spawn(async move {
                let mut interval = tokio::time::interval(Duration::from_secs(60));
                loop {
                    interval.tick().await;
                    if !gate.allows_background_work() {
                        continue;
                    }
                    let drained = tq.drain_if_ready(bw.as_ref());
                    if !drained.is_empty() {
                        tracing::info!(
                            count = drained.len(),
                            "transfer queue drained (client should retry deferred transfers)"
                        );
                    }
                }
            });
        }
    }

    #[cfg(feature = "external-auth")]
    let mut registry_shutdown: Option<(ferrum_discovery::ServiceRegistryClient, Vec<String>)> =
        None;

    if let Some(ref cfg) = config {
        #[cfg(feature = "discovery")]
        if cfg.discovery.enabled {
            if let Ok(client) = ferrum_discovery::ServiceRegistryClient::from_config(&cfg.discovery)
            {
                client.warm_cache().await;
            }
        }
        #[cfg(feature = "external-auth")]
        if cfg.discovery.enabled && cfg.discovery.auto_register {
            if let Ok(client) = ferrum_discovery::ServiceRegistryClient::from_config(&cfg.discovery)
            {
                let gateway_base = cfg
                    .discovery
                    .registration_base_url
                    .clone()
                    .or_else(|| std::env::var("FERRUM_PUBLIC_BASE_URL").ok())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| format!("http://{}", bind));
                let services = cfg.services.clone();
                let environment = cfg
                    .africa
                    .as_ref()
                    .map(|_| "africa".to_string())
                    .unwrap_or_else(|| "development".to_string());
                if let Err(err) = ferrum_discovery::register_ferrum_services(
                    &client,
                    &gateway_base,
                    &services,
                    &environment,
                )
                .await
                {
                    tracing::warn!(error = %err, "service registry auto-registration failed");
                }
                let interval = cfg.discovery.heartbeat_interval_secs;
                if interval > 0 {
                    let beat_client = client.clone();
                    let beat_base = gateway_base.clone();
                    let beat_services = services.clone();
                    let beat_env = environment.clone();
                    tokio::spawn(async move {
                        let mut ticker = tokio::time::interval(Duration::from_secs(interval));
                        ticker.tick().await;
                        loop {
                            ticker.tick().await;
                            if let Err(err) = ferrum_discovery::register_ferrum_services(
                                &beat_client,
                                &beat_base,
                                &beat_services,
                                &beat_env,
                            )
                            .await
                            {
                                tracing::warn!(error = %err, "service registry heartbeat failed");
                            }
                        }
                    });
                }
                registry_shutdown = Some((
                    client,
                    ferrum_discovery::enabled_registration_ids(&services),
                ));
            } else {
                tracing::warn!("discovery.auto_register enabled but service registry client could not be built");
            }
        }
        if cfg.auth.is_external() {
            tracing::info!(
                "external auth mode: ferrum-passports disabled; validating Passports via ga4gh-infra broker"
            );
        }
    }

    let app = app(
        config.as_ref(),
        drs_state,
        htsget_state,
        wes_params,
        tes_params,
        trs_params,
        beacon_params,
        passport_params,
        cohort_params,
        workspaces_pool,
        #[cfg(feature = "full")]
        admin_pool,
        Arc::clone(&shutdown_coordinator),
        config_watch_rx,
    );

    let app = app.layer(axum::middleware::from_fn(move |req, next| {
        let ps = Arc::clone(&power_state);
        async move { power::power_limit_middleware(ps, req, next).await }
    }));

    let listener = tokio::net::TcpListener::bind(bind).await?;
    tracing::info!("Gateway listening on {}", bind);

    let shutdown_for_server = Arc::clone(&shutdown_coordinator);
    let server_shutdown = async move {
        // Prefer SIGTERM in production, but fall back to Ctrl+C.
        #[cfg(unix)]
        {
            use tokio::signal::unix::{signal, SignalKind};
            if let Ok(mut term) = signal(SignalKind::terminate()) {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                    _ = external_shutdown_requested() => {}
                }
            } else {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = external_shutdown_requested() => {}
                }
            }
        }
        #[cfg(not(unix))]
        {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = external_shutdown_requested() => {}
            }
        }
        #[cfg(feature = "external-auth")]
        if let Some((client, ids)) = registry_shutdown {
            let deregister = async {
                for id in &ids {
                    if let Err(err) = client.deregister(id).await {
                        tracing::warn!(
                            service_id = %id,
                            error = %err,
                            "service registry deregister failed"
                        );
                    }
                }
            };
            if tokio::time::timeout(Duration::from_secs(3), deregister)
                .await
                .is_err()
            {
                tracing::warn!("service registry deregister timed out");
            }
        }
        shutdown_for_server.shutdown(drain_timeout).await;
    };

    axum::serve(listener, app)
        .with_graceful_shutdown(server_shutdown)
        .await
}

/// Migrations of the crates this gateway was built with, after the baseline (ADR-043
/// point 3). Order: core features first, then standards, then extensions.
pub fn crate_migration_sets() -> Vec<ferrum_core::migrate::CrateMigrations> {
    #[allow(unused_mut)]
    let mut sets = vec![ferrum_audit::migrations()];
    #[cfg(feature = "drs")]
    {
        sets.push(ferrum_drs::migrations());
        sets.push(ferrum_drs_ext::migrations());
    }
    sets.push(ferrum_outbreak::migrations());
    #[cfg(feature = "drs")]
    sets.push(ferrum_sync::migrations());
    #[cfg(feature = "postgres")]
    sets.push(ferrum_provenance::migrations());
    #[cfg(feature = "beacon")]
    {
        sets.push(ferrum_beacon::migrations());
        sets.push(ferrum_reference::migrations());
    }
    #[cfg(feature = "wes")]
    sets.push(ferrum_wes::migrations());
    #[cfg(feature = "tes")]
    sets.push(ferrum_tes::migrations());
    #[cfg(feature = "trs")]
    sets.push(ferrum_trs::migrations());
    #[cfg(feature = "passports")]
    sets.push(ferrum_passports::migrations());
    #[cfg(feature = "cohorts")]
    sets.push(ferrum_cohorts::migrations());
    #[cfg(feature = "workspaces")]
    sets.push(ferrum_workspaces::migrations());
    sets
}

#[cfg(test)]
mod stream_path_tests {
    #[test]
    fn every_form_of_a_download_counts_as_one() {
        for yes in ["stream", "stream/a.bam", "stream/fwi1.x.y/a.fastq.gz"] {
            assert!(super::is_drs_stream_path(&format!(
                "/api/v1/drs/objects/01A/{yes}"
            )));
        }
        for no in [
            "/api/v1/drs/objects/stream",
            "/api/v1/drs/objects/01A/provenance",
            "/x/stream",
        ] {
            assert!(!super::is_drs_stream_path(no), "{no}");
        }
    }
}
