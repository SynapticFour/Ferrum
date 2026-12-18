// SPDX-License-Identifier: Apache-2.0
//! WES run access (ADR-043): workspace roles, ADS resource access and Solum consent
//! for runs, behind [`ferrum_core::RunAccessPolicy`]. Moved out of `ferrum-wes`, which
//! now calls only the hook. Messages are the ones WES answered before.

use crate::ads::AdsIntrospectClient;
use crate::solum_consent::SolumConsentClient;
use crate::workspace::{get_workspace_member_role, is_workspace_editor_or_owner};
use async_trait::async_trait;
use ferrum_core::{AccessDenied, AuthClaims, FerrumPool, RunAccessPolicy, RunSubmitAccess};
use std::sync::Arc;

/// The gateway's run access rules for WES.
pub struct WesAccess {
    pool: FerrumPool,
    ads: Option<Arc<AdsIntrospectClient>>,
    solum: Option<Arc<SolumConsentClient>>,
}

impl WesAccess {
    pub fn new(
        pool: FerrumPool,
        ads: Option<Arc<AdsIntrospectClient>>,
        solum: Option<Arc<SolumConsentClient>>,
    ) -> Self {
        Self { pool, ads, solum }
    }
}

fn forbidden(message: impl Into<String>) -> AccessDenied {
    AccessDenied::Forbidden {
        message: message.into(),
        subject: None,
    }
}

/// Runs tagged with `ads_dataset_id` / `ads_compute_pool_id` need ADS access to that
/// resource (admins and holders of the dataset grant pass).
async fn enforce_ads_resource_tags(
    client: Option<&Arc<AdsIntrospectClient>>,
    auth: Option<&AuthClaims>,
    tags: &serde_json::Value,
) -> Result<(), AccessDenied> {
    let Some(client) = client else {
        return Ok(());
    };
    let Some(map) = tags.as_object() else {
        return Ok(());
    };
    let resource_id = map
        .get("ads_dataset_id")
        .or_else(|| map.get("ads_compute_pool_id"))
        .and_then(|v| v.as_str());
    let Some(resource_id) = resource_id else {
        return Ok(());
    };
    let ads_base = map.get("ads_base_url").and_then(|v| v.as_str());
    let claims =
        auth.ok_or_else(|| forbidden("authentication required for ADS-controlled compute"))?;
    if claims.is_admin() || claims.has_dataset_grant(resource_id) {
        return Ok(());
    }
    let token = claims
        .raw_token()
        .ok_or_else(|| forbidden("Bearer token required for ADS access check"))?;
    let resource = format!("wes:run:{resource_id}");
    let active = if let Some(base) = ads_base {
        client
            .introspect_at_base(base, token, &resource, resource_id)
            .await
    } else {
        client
            .is_dataset_access_active(token, &resource, resource_id)
            .await
    }
    .map_err(|e| forbidden(format!("ADS access check failed: {e}")))?;
    if !active {
        return Err(forbidden("ADS resource access not granted for this run"));
    }
    Ok(())
}

#[async_trait]
impl RunAccessPolicy for WesAccess {
    async fn check_submit(&self, req: &RunSubmitAccess<'_>) -> Result<(), AccessDenied> {
        enforce_ads_resource_tags(self.ads.as_ref(), req.claims, req.tags).await?;
        if let Some(client) = self.solum.as_ref() {
            if let Some((subject, purpose)) = client.binding_from_tags(req.tags) {
                client
                    .require_granted(&subject, &purpose)
                    .await
                    .map_err(|e| forbidden(format!("solum consent: {e}")))?;
            }
        }
        Ok(())
    }

    async fn workspace_member(&self, workspace_id: &str, sub: &str) -> ferrum_core::Result<bool> {
        Ok(get_workspace_member_role(&self.pool, workspace_id, sub)
            .await?
            .is_some())
    }

    async fn workspace_editor(&self, workspace_id: &str, sub: &str) -> ferrum_core::Result<bool> {
        is_workspace_editor_or_owner(&self.pool, workspace_id, sub).await
    }
}
