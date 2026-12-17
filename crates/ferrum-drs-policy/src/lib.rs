// SPDX-License-Identifier: Apache-2.0
//! Access policies for DRS objects (ADR-043). `ferrum-drs` only calls
//! [`AccessPolicies`]; the rules for workspaces, dataset grants, Outbreak Mode
//! and Solum consent live here and are registered by the gateway (or any other
//! host) with [`policies`]. Order matters: the first refusal wins, as before.

use async_trait::async_trait;
use ferrum_core::{
    is_workspace_editor_or_owner, is_workspace_member, AccessDenied, AccessPolicies, AccessPolicy,
    AdsIntrospectClient, AuthClaims, CreateRequest, OutbreakService, ReadRequest,
    SolumConsentClient,
};
use ferrum_drs::repo::DrsRepo;
use std::sync::Arc;

fn internal_drs(e: ferrum_drs::error::DrsError) -> AccessDenied {
    AccessDenied::internal(e)
}

fn internal_core(e: ferrum_core::FerrumError) -> AccessDenied {
    // Same text as the former `From<FerrumError> for DrsError`.
    AccessDenied::internal(anyhow::anyhow!("{}", e))
}

/// Dataset-bound objects need a dataset grant (Passport visa, or an active
/// ADS grant when ADS is configured); workspace-private objects need workspace
/// membership; creating into a workspace needs editor or owner. Admins pass.
pub struct ControlledAccessPolicy {
    repo: Arc<DrsRepo>,
    ads: Option<Arc<AdsIntrospectClient>>,
}

impl ControlledAccessPolicy {
    pub fn new(repo: Arc<DrsRepo>, ads: Option<Arc<AdsIntrospectClient>>) -> Self {
        Self { repo, ads }
    }

    async fn ads_dataset_access(
        &self,
        client: &AdsIntrospectClient,
        dataset_id: &str,
        object_id: &str,
        claims: &AuthClaims,
        federated_ads_base: Option<&str>,
    ) -> Result<(), AccessDenied> {
        if claims.is_admin() || claims.has_published_dataset_access(dataset_id, object_id) {
            return Ok(());
        }
        let token = claims.raw_token().ok_or_else(|| {
            AccessDenied::forbidden_for(claims, "Bearer token required for ADS access check")
        })?;
        let resource = format!("drs:{object_id}");
        let active = if let Some(ads_base) = federated_ads_base {
            let policy = ferrum_core::SsrfPolicy {
                allow_private_networks: false,
                allowed_schemes: vec!["https".into()],
                ..Default::default()
            };
            ferrum_core::validate_url_ssrf_resolved(ads_base, &policy)
                .await
                .map_err(|e| {
                    AccessDenied::forbidden_for(claims, format!("ADS base URL rejected: {e}"))
                })?;
            client
                .introspect_at_base(ads_base, token, &resource, dataset_id)
                .await
        } else {
            client
                .is_dataset_access_active(token, &resource, dataset_id)
                .await
        }
        .map_err(|e| {
            AccessDenied::forbidden_for(claims, format!("ADS access check failed: {e}"))
        })?;
        if !active {
            return Err(AccessDenied::forbidden_for(
                claims,
                "dataset access not granted",
            ));
        }
        Ok(())
    }
}

#[async_trait]
impl AccessPolicy for ControlledAccessPolicy {
    async fn check_read(&self, req: &ReadRequest<'_>) -> Result<(), AccessDenied> {
        let object_id = req.object_id;
        let dataset_id = self
            .repo
            .get_dataset_id(object_id)
            .await
            .map_err(internal_drs)?;
        let workspace_id = self
            .repo
            .get_workspace_id(object_id)
            .await
            .map_err(internal_drs)?;
        if let Some(dataset_id) = dataset_id {
            let claims = req.auth.ok_or_else(|| {
                AccessDenied::forbidden("authentication required for this dataset")
            })?;
            if let Some(client) = self.ads.as_ref() {
                self.ads_dataset_access(
                    client,
                    &dataset_id,
                    object_id,
                    claims,
                    req.federated_ads_base,
                )
                .await?;
            } else if !claims.has_published_dataset_access(&dataset_id, object_id)
                && !claims.is_admin()
            {
                return Err(AccessDenied::forbidden_for(
                    claims,
                    "dataset access not granted",
                ));
            }
        } else if let Some(ws_id) = workspace_id {
            let claims = req.auth.ok_or_else(|| {
                AccessDenied::forbidden("authentication required for workspace-private data")
            })?;
            if !claims.is_admin() {
                let sub = claims.sub().ok_or_else(|| {
                    AccessDenied::forbidden_for(claims, "missing subject in token")
                })?;
                if !is_workspace_member(self.repo.pool(), &ws_id, sub)
                    .await
                    .map_err(internal_core)?
                {
                    return Err(AccessDenied::forbidden_for(
                        claims,
                        "workspace-private object: not a workspace member",
                    ));
                }
            }
        }
        Ok(())
    }

    async fn check_create(&self, req: &CreateRequest<'_>) -> Result<(), AccessDenied> {
        let Some(ws_id) = req.workspace_id else {
            return Ok(());
        };
        let sub = req
            .auth
            .and_then(|c| c.sub())
            .ok_or_else(|| AccessDenied::forbidden("workspace_id requires authentication"))?;
        let ok = is_workspace_editor_or_owner(self.repo.pool(), ws_id, sub)
            .await
            .map_err(|e| AccessDenied::internal(anyhow::Error::from(e)))?;
        if !ok {
            return Err(AccessDenied::forbidden("not a workspace editor or owner"));
        }
        Ok(())
    }
}

/// Outbreak Mode (ADR-013): pathogen objects under an active `full` policy
/// need a per-object download approval for the requesting recipient.
pub struct OutbreakDownloadPolicy {
    repo: Arc<DrsRepo>,
    outbreak: Arc<OutbreakService>,
}

impl OutbreakDownloadPolicy {
    pub fn new(repo: Arc<DrsRepo>, outbreak: Arc<OutbreakService>) -> Self {
        Self { repo, outbreak }
    }
}

#[async_trait]
impl AccessPolicy for OutbreakDownloadPolicy {
    async fn check_read(&self, req: &ReadRequest<'_>) -> Result<(), AccessDenied> {
        if !self.outbreak.is_enabled() {
            return Ok(());
        }
        let object_id = req.object_id;
        let Some(organism) = self
            .repo
            .pathogen_organism(object_id)
            .await
            .map_err(internal_drs)?
        else {
            return Ok(());
        };
        let claims = req.auth.ok_or_else(|| {
            AccessDenied::forbidden("authentication required for outbreak-controlled pathogen data")
        })?;
        let identities = claims.recipient_identities();
        for m in self
            .outbreak
            .emergency_access(&identities, &organism)
            .await
            .map_err(internal_core)?
        {
            // An approval names either the configured recipient or the requester's identity.
            let approved = self
                .outbreak
                .has_download_approval(&m.policy, object_id, &m.recipient)
                .await
                .map_err(internal_core)?
                || self
                    .outbreak
                    .has_download_approval(&m.policy, object_id, &m.identity)
                    .await
                    .map_err(internal_core)?;
            if !approved {
                return Err(AccessDenied::forbidden_for(
                    claims,
                    format!(
                        "outbreak mode: DRS download for '{object_id}' requires POST /api/v1/outbreak/approve-download/{object_id}"
                    ),
                ));
            }
        }
        Ok(())
    }
}

/// Solum consent (H2.1): objects whose metadata binds a consent subject and
/// purpose are readable only while Solum reports the consent as granted.
pub struct SolumConsentPolicy {
    repo: Arc<DrsRepo>,
    client: Arc<SolumConsentClient>,
}

impl SolumConsentPolicy {
    pub fn new(repo: Arc<DrsRepo>, client: Arc<SolumConsentClient>) -> Self {
        Self { repo, client }
    }
}

#[async_trait]
impl AccessPolicy for SolumConsentPolicy {
    async fn check_read(&self, req: &ReadRequest<'_>) -> Result<(), AccessDenied> {
        let metadata = self
            .repo
            .get_metadata(req.object_id)
            .await
            .map_err(internal_drs)?;
        let Some((subject, purpose)) = self.client.binding_from_metadata(&metadata) else {
            return Ok(());
        };
        self.client
            .require_granted(&subject, &purpose)
            .await
            .map_err(|e| AccessDenied::forbidden(format!("solum consent: {e}")))
    }
}

/// The standard policy set, in the order Ferrum has always checked them:
/// dataset/workspace binding, then Outbreak Mode, then Solum consent.
pub fn policies(
    repo: Arc<DrsRepo>,
    ads: Option<Arc<AdsIntrospectClient>>,
    outbreak: Option<Arc<OutbreakService>>,
    solum_consent: Option<Arc<SolumConsentClient>>,
) -> AccessPolicies {
    let mut p =
        AccessPolicies::new().with(Arc::new(ControlledAccessPolicy::new(repo.clone(), ads)));
    if let Some(outbreak) = outbreak {
        p.push(Arc::new(OutbreakDownloadPolicy::new(
            repo.clone(),
            outbreak,
        )));
    }
    if let Some(client) = solum_consent {
        p.push(Arc::new(SolumConsentPolicy::new(repo, client)));
    }
    p
}
