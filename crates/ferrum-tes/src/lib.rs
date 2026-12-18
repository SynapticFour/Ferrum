// SPDX-License-Identifier: Apache-2.0
//! GA4GH Task Execution Service (TES) 1.1.

pub mod bind_policy;
pub mod error;
pub mod executor;
pub mod executors;
pub mod handlers;
pub mod image_allowlist;
pub mod repo;
pub mod state;
pub mod types;

use axum::routing::{get, post};
use axum::Router;
use ferrum_core::openapi::BearerAuth;
use std::path::PathBuf;
use std::sync::Arc;
use utoipa::OpenApi;
use utoipa_swagger_ui::{Config, SwaggerUi};

use crate::executor::ExecutorBackend;
use crate::executors::{PodmanExecutor, SlurmExecutor};
use crate::handlers::{
    cancel_task, create_task, demo_echo_output, get_service_info, get_task, list_tasks,
    post_task_action,
};
use crate::repo::TesRepo;
use crate::state::AppState;
use crate::types::{
    CreateTaskRequest, CreateTaskResponse, Task, TaskListResponse, TaskSummary, TesServiceInfo,
};

#[derive(OpenApi)]
#[openapi(
    modifiers(&BearerAuth),
    paths(
        handlers::get_service_info,
        handlers::create_task,
        handlers::list_tasks,
        handlers::get_task,
        handlers::post_task_action,
    ),
    components(schemas(
        TesServiceInfo,
        CreateTaskRequest,
        CreateTaskResponse,
        TaskListResponse,
        TaskSummary,
        Task,
        types::TesExecutor,
        types::TesInput,
        types::TesOutput,
        types::TaskLog,
        handlers::ListTasksQuery,
    ))
)]
pub struct TesApiDoc;

/// Operations in [`TesApiDoc`] that are Ferrum-only (served under `/api/v1/tes`, ADR-042).
/// Everything else in the document is defined by the GA4GH specification.
pub const EXT_OPERATIONS: ferrum_core::openapi::ExtOperations = &[];

/// The GA4GH part of [`TesApiDoc`], as served at `/ga4gh/.../openapi.json`.
pub fn spec_openapi() -> utoipa::openapi::OpenApi {
    ferrum_core::openapi::spec_only(
        ferrum_core::openapi::publish_openapi(TesApiDoc::openapi()),
        EXT_OPERATIONS,
    )
}

/// Backend selector: "podman" | "slurm" | "docker" (if feature enabled).
pub fn make_executor(backend: &str, work_dir: Option<PathBuf>) -> ExecutorBackend {
    let work_dir = work_dir.unwrap_or_else(|| std::env::temp_dir().join("tes-jobs"));
    match backend.to_lowercase().as_str() {
        "noop" => Arc::new(crate::executors::NoopExecutor::new()),
        "slurm" => Arc::new(SlurmExecutor::new(work_dir)),
        #[cfg(feature = "docker")]
        "docker" => match crate::executors::DockerExecutor::connect_default() {
            Ok(d) => Arc::new(d),
            Err(e) => {
                tracing::error!(
                    error = %e,
                    "Docker connection failed; TES docker backend will not silently fall back to podman"
                );
                panic!(
                    "FERRUM_TES_BACKEND=docker but the Docker daemon is unreachable: {e}. \
                     Do not fall back to another executor."
                );
            }
        },
        _ => Arc::new(PodmanExecutor::new()),
    }
}

/// Returns a router that responds 503 for all TES routes (used when gateway has TES enabled but no DB).
pub fn routers_unconfigured() -> ferrum_core::ServiceRouters {
    let unconfigured = || {
        Router::new().fallback(|| async {
            (
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "TES not configured",
            )
        })
    };
    ferrum_core::ServiceRouters::unconfigured(unconfigured(), unconfigured())
}

/// Returns the TES routers (ADR-042). `spec` (TES 1.1) is mounted at `/ga4gh/tes/v1`,
/// including `POST /tasks/{id}:cancel`; `ext` (the demo echo output and the older
/// `POST /tasks/{id}/cancel` form) at `/api/v1/tes`.
/// Requires a PostgreSQL pool and optional backend ("podman" | "slurm").
pub fn routers(
    pool: sqlx::PgPool,
    backend: Option<String>,
    work_dir: Option<PathBuf>,
) -> ferrum_core::ServiceRouters {
    let backend = backend.as_deref().unwrap_or("podman");
    let executor = make_executor(backend, work_dir);
    let repo = Arc::new(TesRepo::new(pool));
    let state = Arc::new(AppState { repo, executor });
    let spec = Router::new()
        .route("/service-info", get(get_service_info))
        .route("/tasks", get(list_tasks).post(create_task))
        // TES 1.1 cancels with `POST /tasks/{id}:cancel`. Axum cannot split `:cancel` off a
        // path parameter, so the POST on `/tasks/:id` checks for that suffix.
        .route("/tasks/:id", get(get_task).post(post_task_action))
        .merge(
            SwaggerUi::new("/swagger-ui")
                .url("/openapi.json", spec_openapi())
                .config(Config::new(["/ga4gh/tes/v1/openapi.json"])),
        )
        .with_state(state.clone());
    let ext = Router::new()
        .route("/demo/echo-output", get(demo_echo_output))
        .route("/tasks/:id/cancel", post(cancel_task))
        .with_state(state);
    ferrum_core::ServiceRouters::new(spec, ext)
}

/// This crate's migrations after the v0.5.3 baseline (ADR-043 point 3); the gateway
/// runs them when this crate is built in.
pub fn migrations() -> ferrum_core::migrate::CrateMigrations {
    ferrum_core::crate_migrations!("ferrum-tes")
}
