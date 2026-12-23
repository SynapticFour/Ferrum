// SPDX-License-Identifier: Apache-2.0
//! F14: `sync push` over HTTP (`POST /api/v1/sync/push`, `GET /api/v1/sync/push`).
//!
//! Pushing to the hub was a command line only, so a tour, a field tablet or anyone else's
//! own interface had to shell into the node to do the one thing a field node is for.
//!
//! It does **not** block the request. A field node pushes over whatever link it has, and a
//! whole queue can take minutes; an HTTP call that waits for that is a call that times out
//! on the far side while the upload keeps going, which is the worst of both. So the POST
//! starts the push and answers `202` with what it is about to attempt, and the caller
//! watches it two ways:
//!
//! - `GET /api/v1/sync/status` — the queue itself, which the push updates item by item.
//!   That existed already, and it is the honest source: it is the node's own state, not a
//!   report about it.
//! - `GET /api/v1/sync/push` — this run: when it started, against which target, whether it
//!   is still going, and the per-item outcome once it has finished.
//!
//! One push at a time per node. A second POST while one is running answers `409` and names
//! the run that holds it, rather than pushing the same items twice over a link that is
//! already busy.
//!
//! The last finished run is kept in memory only. A node that restarts mid-push loses the
//! report and not the work: the queue rows carry the state, so the next push picks up what
//! was left, and `GET /api/v1/sync/status` says what that is.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use ferrum_drs::state::AppState;
use ferrum_sync::{push_pending_items, PushOptions};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, OnceLock};

use crate::sync_api::ExportSettings;

#[derive(Deserialize)]
pub struct PushQuery {
    /// Hub to push to; defaults to `[sync] default_target_url`.
    pub target: Option<String>,
    /// Walk the queue and report what would be sent, without sending it.
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Clone, Serialize)]
pub struct PushItemReport {
    pub item_id: String,
    pub object_id: String,
    pub success: bool,
    pub message: String,
}

#[derive(Clone, Serialize)]
pub struct PushRun {
    /// `running`, `finished` or `failed`. `failed` is the push itself failing, not an item.
    pub state: String,
    pub target: String,
    pub dry_run: bool,
    pub started_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// How many queue items were pending for this target when the run started.
    pub pending_at_start: usize,
    pub succeeded: usize,
    pub failed: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub items: Vec<PushItemReport>,
}

/// The current or last push. One per process: a node pushes one queue to one hub at a time.
fn runs() -> &'static Mutex<Option<PushRun>> {
    static RUNS: OnceLock<Mutex<Option<PushRun>>> = OnceLock::new();
    RUNS.get_or_init(|| Mutex::new(None))
}

/// Does an existing run hold the slot? A pure decision, so the tests do not have to write
/// to the shared static and therefore cannot fail each other -- the trap that cost a day's
/// red CI in ferrum-core's visa cache tests on 23 Dec 2026.
fn holds_the_slot(current: Option<&PushRun>) -> bool {
    current.is_some_and(|run| run.state == "running")
}

fn now() -> String {
    // The same wire format every other timestamp in this crate uses (ADR-040).
    ferrum_core::timefmt::WireTime::wire_rfc3339(&time::OffsetDateTime::now_utc())
}

fn may_sync(c: Option<&ferrum_core::AuthClaims>) -> bool {
    c.is_some_and(|c| c.can_sync())
}

fn forbidden() -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::FORBIDDEN,
        Json(serde_json::json!({
            "code": "forbidden",
            "message": "pushing to a hub requires ferrum:sync_operator or ferrum:admin",
        })),
    )
}

/// Start a push. Answers 202 and gets out of the way.
#[utoipa::path(
    post,
    tag = "sync",
    path = "/push",
    responses(
        (status = 202, description = "The push has started; watch it with GET /api/v1/sync/push or /status"),
        (status = 400, description = "No target, here or in [sync] default_target_url"),
        (status = 403, description = "Needs ferrum:sync_operator or ferrum:admin"),
        (status = 409, description = "A push is already running on this node"),
        (status = 503, description = "This node has no sync settings")
    )
)]
pub async fn post_sync_push(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    Query(q): Query<PushQuery>,
    settings: Option<ExportSettings>,
) -> Result<(StatusCode, Json<PushRun>), (StatusCode, Json<serde_json::Value>)> {
    if !may_sync(auth.as_ref().map(|e| &e.0)) {
        return Err(forbidden());
    }
    let settings = settings.ok_or((
        StatusCode::SERVICE_UNAVAILABLE,
        Json(serde_json::json!({
            "code": "not_configured",
            "message": "this node has no [sync] settings, so it has nowhere to push to",
        })),
    ))?;
    let target = crate::sync_api::resolve_target_public(q.target).map_err(|(code, message)| {
        (
            code,
            Json(serde_json::json!({"code": "bad_request", "message": message})),
        )
    })?;

    let pending = ferrum_sync::list_pending_for_target(state.repo.pool(), &target)
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"code": "internal", "message": e.to_string()})),
            )
        })?
        .len();

    let run = PushRun {
        state: "running".into(),
        target: target.clone(),
        dry_run: q.dry_run,
        started_at: now(),
        finished_at: None,
        pending_at_start: pending,
        succeeded: 0,
        failed: 0,
        detail: None,
        items: Vec::new(),
    };
    {
        // Claim the slot and release the lock before anything awaits: a second POST has to
        // be refused by this, not by luck.
        let mut slot = runs().lock().unwrap_or_else(|e| e.into_inner());
        if holds_the_slot(slot.as_ref()) {
            let current = slot.as_ref().expect("checked above");
            return Err((
                StatusCode::CONFLICT,
                Json(serde_json::json!({
                    "code": "already_running",
                    "message": format!(
                        "a push to {} started at {} is still running on this node",
                        current.target, current.started_at
                    ),
                })),
            ));
        }
        *slot = Some(run.clone());
    }

    let pool = state.repo.pool().clone();
    let objects_root = settings.objects_root.clone();
    let hub_rewrap = settings.hub_rewrap.clone();
    let bearer = auth
        .as_ref()
        .and_then(|e| e.0.raw_token().map(str::to_owned));
    let requester = auth.as_ref().and_then(|e| e.0.sub().map(str::to_owned));
    let chunked = ferrum_core::FerrumConfig::load()
        .ok()
        .and_then(|c| c.sync.chunked_threshold_bytes);
    let dry_run = q.dry_run;
    let run_target = target.clone();

    tokio::spawn(async move {
        let opts = PushOptions {
            dry_run,
            // The caller's own token, so the hub records who pushed rather than the node.
            bearer_token: bearer,
            requester,
            hub_rewrap,
            chunked_threshold: chunked,
        };
        let outcome = push_pending_items(&pool, &objects_root, &run_target, &opts).await;
        let mut slot = runs().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(current) = slot.as_mut() {
            current.finished_at = Some(now());
            match outcome {
                Ok(results) => {
                    current.succeeded = results.iter().filter(|r| r.success).count();
                    current.failed = results.len() - current.succeeded;
                    current.items = results
                        .into_iter()
                        .map(|r| PushItemReport {
                            item_id: r.item_id,
                            object_id: r.object_id,
                            success: r.success,
                            message: r.message,
                        })
                        .collect();
                    current.state = "finished".into();
                }
                Err(err) => {
                    // The push itself could not run. That is not the same as items failing,
                    // and the state says which it was.
                    current.state = "failed".into();
                    current.detail = Some(err.to_string());
                }
            }
        }
    });

    Ok((StatusCode::ACCEPTED, Json(run)))
}

/// The current or last push on this node.
#[utoipa::path(
    get,
    tag = "sync",
    path = "/push",
    responses(
        (status = 200, body = serde_json::Value, description = "The run, or none since this node started"),
        (status = 403, description = "Needs ferrum:sync_operator or ferrum:admin")
    )
)]
pub async fn get_sync_push(
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if !may_sync(auth.as_ref().map(|e| &e.0)) {
        return Err(forbidden());
    }
    let slot = runs().lock().unwrap_or_else(|e| e.into_inner());
    Ok(Json(match slot.as_ref() {
        Some(run) => serde_json::to_value(run).unwrap_or_else(|_| serde_json::json!({})),
        // Not an error: nothing has been pushed since this node started, and the queue in
        // /api/v1/sync/status says what is waiting.
        None => serde_json::json!({
            "state": "none",
            "message": "no push has run since this node started; /api/v1/sync/status has the queue",
        }),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(state: &str) -> PushRun {
        PushRun {
            state: state.into(),
            target: "https://hub.example/".into(),
            dry_run: false,
            started_at: "2026-12-23T12:00:00Z".into(),
            finished_at: None,
            pending_at_start: 3,
            succeeded: 0,
            failed: 0,
            detail: None,
            items: Vec::new(),
        }
    }

    #[test]
    fn only_a_running_push_holds_the_slot() {
        assert!(holds_the_slot(Some(&run("running"))));
        assert!(!holds_the_slot(Some(&run("finished"))));
        assert!(!holds_the_slot(Some(&run("failed"))));
        // Nothing has run since this node started: the next push is free to go.
        assert!(!holds_the_slot(None));
    }

    #[test]
    fn a_run_serialises_without_the_fields_it_has_not_got() {
        let text = serde_json::to_string(&run("running")).expect("json");
        assert!(!text.contains("finished_at"), "{text}");
        assert!(!text.contains("detail"), "{text}");
        assert!(text.contains("\"pending_at_start\":3"), "{text}");
    }
}
