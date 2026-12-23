// SPDX-License-Identifier: Apache-2.0
//! Access policies for DRS objects (ADR-043). `ferrum-drs` only calls
//! [`AccessPolicies`]; the rules for workspaces, dataset grants, Outbreak Mode
//! Solum consent and owner isolation live here and are registered by the gateway (or any other
//! host) with [`policies`]. Order matters: the first refusal wins, as before.

pub mod duo;

use async_trait::async_trait;
use ferrum_access::{
    is_workspace_editor_or_owner, is_workspace_member, AdsIntrospectClient, SolumConsentClient,
};
use ferrum_core::{
    AccessDenied, AccessPolicies, AccessPolicy, AuthClaims, CreateRequest, DrsIsolationConfig,
    DrsIsolationMode, ReadRequest,
};
use ferrum_drs::repo::DrsRepo;
use ferrum_outbreak::OutbreakService;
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
    /// F2: datasets another route decides. Policies are checked in order and the first
    /// refusal wins, so a dataset on the pathogen route would be refused here, for having
    /// no grant, before its DUO conditions were ever read. These are not this policy's to
    /// decide: it abstains, and PathogenDuoPolicy answers for them.
    decided_elsewhere: std::collections::HashSet<String>,
}

impl ControlledAccessPolicy {
    pub fn new(repo: Arc<DrsRepo>, ads: Option<Arc<AdsIntrospectClient>>) -> Self {
        Self {
            repo,
            ads,
            decided_elsewhere: Default::default(),
        }
    }

    /// Dataset ids decided by another route (F2). Passing the ids rather than the policy
    /// keeps this one from having to know what the other route does.
    pub fn leaving_datasets_to_another_route(
        mut self,
        dataset_ids: impl IntoIterator<Item = String>,
    ) -> Self {
        self.decided_elsewhere = dataset_ids.into_iter().collect();
        self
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
            if self.decided_elsewhere.contains(dataset_id.trim()) {
                // The pathogen route decides this dataset (F2). Say nothing here, so its
                // conditions are the ones the reader is measured against.
                return Ok(());
            }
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
        // Outbreak Mode only restricts its emergency recipients: a reader without an
        // identity cannot be one, so whether they may read is up to the other policies
        // (dataset binding, ADS). Requiring a token here made every pathogen object
        // private the moment `[outbreak] enabled = true`, with or without an active policy.
        let Some(claims) = req.auth else {
            return Ok(());
        };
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

/// Owner isolation (ADR-043 step 5; BRA's `ISOLATION_MODE`): in `user` mode a
/// caller sees the objects they created, in `team` mode those of their team.
/// Objects without a recorded owner stay hidden; admins see everything.
pub struct OwnerIsolationPolicy {
    repo: Arc<DrsRepo>,
    cfg: DrsIsolationConfig,
}

impl OwnerIsolationPolicy {
    pub fn new(repo: Arc<DrsRepo>, cfg: DrsIsolationConfig) -> Self {
        Self { repo, cfg }
    }

    /// The caller's team, in BRA's order (see [`DrsIsolationConfig`]).
    pub fn team_of(&self, claims: &AuthClaims) -> String {
        if let AuthClaims::Passport { visas, .. } = claims {
            if let Some(v) = visas.iter().find(|v| v.r#type == "AffiliationAndRole") {
                return format!("org:{}", v.value);
            }
        }
        let payload = token_payload(claims);
        let claim = |name: &str| payload.as_ref().and_then(|p| p.get(name));
        let first_group = match claim(&self.cfg.groups_claim) {
            Some(serde_json::Value::Array(groups)) => groups
                .iter()
                .filter_map(|g| g.as_str().map(str::trim))
                .find(|g| !g.is_empty())
                .map(str::to_string),
            Some(serde_json::Value::String(g)) if !g.trim().is_empty() => {
                Some(g.trim().to_string())
            }
            _ => None,
        };
        if let Some(group) = first_group {
            let prefix = self.cfg.groups_prefix.as_str();
            return if group.starts_with(prefix) {
                group
            } else {
                format!("{prefix}{group}")
            };
        }
        let org = [self.cfg.organization_claim.as_str(), "organization", "org"]
            .into_iter()
            .find_map(|name| {
                claim(name)
                    .and_then(|v| v.as_str())
                    .filter(|v| !v.is_empty())
            });
        if let Some(org) = org {
            return format!("org:{org}");
        }
        format!("user:{}", claims.sub().unwrap_or("unknown"))
    }

    fn active(&self) -> bool {
        matches!(
            self.cfg.mode,
            DrsIsolationMode::User | DrsIsolationMode::Team
        )
    }
}

/// The verified token's payload (the gateway checked the signature before this).
fn token_payload(claims: &AuthClaims) -> Option<serde_json::Value> {
    use base64::Engine as _;
    let token = claims.raw_token()?;
    let part = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(part.trim_end_matches('='))
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[async_trait]
impl AccessPolicy for OwnerIsolationPolicy {
    async fn check_read(&self, req: &ReadRequest<'_>) -> Result<(), AccessDenied> {
        if !self.active() {
            return Ok(());
        }
        let claims = req
            .auth
            .ok_or_else(|| AccessDenied::forbidden("authentication required (owner isolation)"))?;
        if claims.is_admin() {
            return Ok(());
        }
        let (owner_sub, owner_team) = self
            .repo
            .get_owner(req.object_id)
            .await
            .map_err(internal_drs)?;
        let allowed = match self.cfg.mode {
            DrsIsolationMode::User => owner_sub.is_some() && owner_sub.as_deref() == claims.sub(),
            DrsIsolationMode::Team => owner_team.is_some_and(|t| t == self.team_of(claims)),
            DrsIsolationMode::Off | DrsIsolationMode::Open => true,
        };
        if !allowed {
            return Err(AccessDenied::forbidden_for(
                claims,
                "owner isolation: object belongs to another user or team",
            ));
        }
        Ok(())
    }

    async fn check_create(&self, req: &CreateRequest<'_>) -> Result<(), AccessDenied> {
        if self.active() && req.auth.and_then(|c| c.sub()).is_none() {
            return Err(AccessDenied::forbidden(
                "authentication required to create objects (owner isolation)",
            ));
        }
        Ok(())
    }

    fn owner_team(&self, claims: &AuthClaims) -> Option<String> {
        (self.cfg.mode != DrsIsolationMode::Off).then(|| self.team_of(claims))
    }
}

/// Add [`OwnerIsolationPolicy`] when `cfg.mode` is not `off`.
pub fn with_owner_isolation(
    mut policies: AccessPolicies,
    repo: Arc<DrsRepo>,
    cfg: &DrsIsolationConfig,
) -> AccessPolicies {
    if cfg.mode != DrsIsolationMode::Off {
        policies.push(Arc::new(OwnerIsolationPolicy::new(repo, cfg.clone())));
    }
    policies
}

/// The standard policy set, in the order Ferrum has always checked them:
/// dataset/workspace binding, then Outbreak Mode, then Solum consent.
pub fn policies(
    repo: Arc<DrsRepo>,
    ads: Option<Arc<AdsIntrospectClient>>,
    outbreak: Option<Arc<OutbreakService>>,
    solum_consent: Option<Arc<SolumConsentClient>>,
    pathogen_access: Option<&ferrum_core::PathogenAccessConfig>,
) -> AccessPolicies {
    // F2: the pathogen route is built first, because the dataset-grant policy has to be
    // told which datasets are not its to decide. Both abstain outside their own datasets.
    let pathogen = pathogen_access
        .map(|config| duo::PathogenDuoPolicy::new(repo.clone(), config))
        .filter(|policy| !policy.is_empty());
    let controlled = ControlledAccessPolicy::new(repo.clone(), ads)
        .leaving_datasets_to_another_route(pathogen.iter().flat_map(|p| p.dataset_ids()));
    let mut p = AccessPolicies::new().with(Arc::new(controlled));
    if let Some(policy) = pathogen {
        p.push(Arc::new(policy));
    }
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
