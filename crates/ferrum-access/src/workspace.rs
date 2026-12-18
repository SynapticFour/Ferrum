// SPDX-License-Identifier: Apache-2.0
//! Minimal workspace helpers for DRS/WES integration: membership check only.

use ferrum_core::error::Result;
use ferrum_core::FerrumPool;

/// Returns the member's role if they belong to the workspace, None otherwise.
pub async fn get_workspace_member_role(
    pool: &FerrumPool,
    workspace_id: &str,
    sub: &str,
) -> Result<Option<String>> {
    let row: Option<(String,)> = match pool {
        FerrumPool::Postgres(p) => {
            sqlx::query_as(
                "SELECT role FROM workspace_members WHERE workspace_id = $1 AND sub = $2",
            )
            .bind(workspace_id)
            .bind(sub)
            .fetch_optional(p)
            .await?
        }
        FerrumPool::Sqlite(p) => {
            sqlx::query_as(
                "SELECT role FROM workspace_members WHERE workspace_id = $1 AND sub = $2",
            )
            .bind(workspace_id)
            .bind(sub)
            .fetch_optional(p)
            .await?
        }
    };
    Ok(row.map(|r| r.0))
}

/// Returns true if sub is a member with editor or owner role (can write).
pub async fn is_workspace_editor_or_owner(
    pool: &FerrumPool,
    workspace_id: &str,
    sub: &str,
) -> Result<bool> {
    let role = get_workspace_member_role(pool, workspace_id, sub).await?;
    Ok(role
        .as_deref()
        .map(|r| r == "owner" || r == "editor")
        .unwrap_or(false))
}

/// Returns true if sub is any workspace member (viewer, editor, or owner).
pub async fn is_workspace_member(pool: &FerrumPool, workspace_id: &str, sub: &str) -> Result<bool> {
    Ok(get_workspace_member_role(pool, workspace_id, sub)
        .await?
        .is_some())
}
