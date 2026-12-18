// SPDX-License-Identifier: Apache-2.0
//! RunHooks (ADR-043): WES asks registered hooks for warnings on POST /runs.

use async_trait::async_trait;
use ferrum_core::{RunHooks, RunSubmission, RunSubmitHooks, RunWarning};
use std::sync::Arc;

struct Warns(&'static str);

#[async_trait]
impl RunSubmitHooks for Warns {
    async fn warnings(&self, run: &RunSubmission<'_>) -> anyhow::Result<Vec<RunWarning>> {
        Ok(vec![RunWarning {
            code: self.0.into(),
            message: format!("params: {}", run.workflow_params),
            reference_used: run.reference_genome.unwrap_or("none").into(),
            suggested_alternatives: vec![],
        }])
    }
}

struct Fails;

#[async_trait]
impl RunSubmitHooks for Fails {
    async fn warnings(&self, _: &RunSubmission<'_>) -> anyhow::Result<Vec<RunWarning>> {
        anyhow::bail!("reference registry unreachable")
    }
}

fn submission(params: &serde_json::Value) -> RunSubmission<'_> {
    RunSubmission {
        reference_genome: Some("GRCh38"),
        workflow_params: params,
    }
}

#[tokio::test]
async fn no_hooks_means_no_warnings() {
    let params = serde_json::json!({});
    assert_eq!(RunHooks::new().warnings(&submission(&params)).await, None);
}

#[tokio::test]
async fn warnings_of_all_hooks_in_order() {
    let params = serde_json::json!({"x": 1});
    let hooks = RunHooks::new()
        .with(Arc::new(Warns("a")))
        .with(Arc::new(Warns("b")));
    let got = hooks.warnings(&submission(&params)).await.unwrap();
    assert_eq!(
        got.iter().map(|w| w.code.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert_eq!(got[0].reference_used, "GRCh38");
}

#[tokio::test]
async fn a_failing_hook_is_skipped_not_fatal() {
    let params = serde_json::json!({});
    let hooks = RunHooks::new()
        .with(Arc::new(Fails))
        .with(Arc::new(Warns("kept")));
    let got = hooks.warnings(&submission(&params)).await.unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].code, "kept");
}

#[test]
fn warning_json_shape_is_unchanged() {
    // Same fields as the published WesReferenceWarning.
    let w = RunWarning {
        code: "c".into(),
        message: "m".into(),
        reference_used: "GRCh38".into(),
        suggested_alternatives: vec!["H3Africa".into()],
    };
    assert_eq!(
        serde_json::to_value(&w).unwrap(),
        serde_json::json!({
            "code": "c",
            "message": "m",
            "reference_used": "GRCh38",
            "suggested_alternatives": ["H3Africa"]
        })
    );
}
