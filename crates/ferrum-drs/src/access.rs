// SPDX-License-Identifier: Apache-2.0
//! DRS access checks (ADR-043): the generic rules live here, everything
//! feature-specific (workspaces, dataset grants and ADS, Outbreak Mode, Solum
//! consent) comes in through the [`AccessPolicies`](ferrum_core::AccessPolicies)
//! registered in [`AppState::access_policies`].
//!
//! Fail closed: an object bound to a dataset or workspace is refused when no
//! policy is registered, because nothing would then enforce its binding.

use crate::error::{DrsError, Result};
use crate::state::AppState;
use ferrum_core::{
    AccessDenied, AuthClaims, CreateRequest, DeniedReason, ObjectAccess, ReadRequest,
};

fn record_denied(state: &AppState, reason: DeniedReason, subject: Option<String>) {
    if let Some(sink) = state.denied_audit.as_ref() {
        std::sync::Arc::clone(sink).record_spawn(reason, subject, None, None);
    }
}

fn missing_bearer(state: &AppState, msg: impl Into<String>) -> DrsError {
    record_denied(state, DeniedReason::MissingBearer, None);
    DrsError::Unauthorized(msg.into())
}

/// Map a refusal on the read path, recording it in the denial audit (ADR-032).
fn read_denied(state: &AppState, denied: AccessDenied) -> DrsError {
    match denied {
        AccessDenied::MissingBearer(msg) => missing_bearer(state, msg),
        AccessDenied::Forbidden { message, subject } => {
            record_denied(state, DeniedReason::Forbidden, subject);
            DrsError::Forbidden(message)
        }
        AccessDenied::Internal(e) => internal(e),
    }
}

/// Policies built on this crate pass its errors through unchanged.
fn internal(e: anyhow::Error) -> DrsError {
    e.downcast::<DrsError>().unwrap_or_else(DrsError::Other)
}

/// Map a refusal on the create path (not audited, as before ADR-043).
pub fn create_denied(denied: AccessDenied) -> DrsError {
    match denied {
        AccessDenied::MissingBearer(msg) => DrsError::Unauthorized(msg),
        AccessDenied::Forbidden { message, .. } => DrsError::Forbidden(message),
        AccessDenied::Internal(e) => internal(e),
    }
}

/// Dataset- or workspace-bound objects need a policy to enforce the binding.
async fn is_bound(state: &AppState, canonical_object_id: &str) -> Result<bool> {
    Ok(state
        .repo
        .get_dataset_id(canonical_object_id)
        .await?
        .is_some()
        || state
            .repo
            .get_workspace_id(canonical_object_id)
            .await?
            .is_some())
}

async fn check_read(
    state: &AppState,
    canonical_object_id: &str,
    access: ObjectAccess,
    auth: Option<&AuthClaims>,
    federated_ads_base: Option<&str>,
) -> Result<()> {
    if state.access_policies.is_empty() {
        if is_bound(state, canonical_object_id).await? {
            record_denied(state, DeniedReason::Forbidden, None);
            return Err(DrsError::Forbidden(
                "access-controlled object: no access policy configured".into(),
            ));
        }
        return Ok(());
    }
    state
        .access_policies
        .check_read(&ReadRequest {
            object_id: canonical_object_id,
            access,
            auth,
            federated_ads_base,
        })
        .await
        .map_err(|d| read_denied(state, d))
}

/// Would [`check_object_metadata_access`] let `auth` see this object? Same rules,
/// but nothing is written to the denial audit: a listing hides the objects the
/// caller may not see instead of refusing the request, and one denial per hidden
/// row would flood the audit. Failures of a check itself are still errors.
pub async fn is_object_visible(
    state: &AppState,
    canonical_object_id: &str,
    auth: Option<&AuthClaims>,
) -> Result<bool> {
    if state.access_policies.is_empty() {
        return Ok(!is_bound(state, canonical_object_id).await?);
    }
    if state.require_passport_for_bytes
        && auth.is_none()
        && is_bound(state, canonical_object_id).await?
    {
        return Ok(false);
    }
    match state
        .access_policies
        .check_read(&ReadRequest {
            object_id: canonical_object_id,
            access: ObjectAccess::Metadata,
            auth,
            federated_ads_base: None,
        })
        .await
    {
        Ok(()) => Ok(true),
        Err(AccessDenied::Internal(e)) => Err(internal(e)),
        Err(AccessDenied::MissingBearer(_) | AccessDenied::Forbidden { .. }) => Ok(false),
    }
}

/// Byte access (`/access/*`, stream, view): optional Passport for all objects
/// (ADR-030), then the registered policies.
pub async fn check_object_byte_access(
    state: &AppState,
    canonical_object_id: &str,
    auth: Option<&AuthClaims>,
    federated_ads_base: Option<&str>,
) -> Result<()> {
    if state.require_passport_for_bytes && auth.is_none() {
        return Err(missing_bearer(
            state,
            "Bearer authentication required for object byte access",
        ));
    }
    check_read(
        state,
        canonical_object_id,
        ObjectAccess::Bytes,
        auth,
        federated_ads_base,
    )
    .await?;
    check_not_quarantined(state, canonical_object_id, auth).await
}

/// Q1: the bytes of an object the content check quarantined stay withheld until an admin
/// releases it. Admins can still read them, to decide.
async fn check_not_quarantined(
    state: &AppState,
    canonical_object_id: &str,
    auth: Option<&AuthClaims>,
) -> Result<()> {
    if auth.is_some_and(|c| c.is_admin()) {
        return Ok(());
    }
    let record = crate::content_check::load_record(&state.repo, canonical_object_id).await?;
    match record {
        Some(r) if crate::content_check::withholds(&r) => Err(DrsError::Forbidden(format!(
            "object {canonical_object_id} is quarantined by the ingest content check \
             until an administrator releases it"
        ))),
        _ => Ok(()),
    }
}

/// Metadata GET: controlled objects use the same rules as bytes, but
/// `require_passport_for_bytes` does **not** close anonymous catalog/metadata
/// for unbound objects (ADR-030).
pub async fn check_object_metadata_access(
    state: &AppState,
    canonical_object_id: &str,
    auth: Option<&AuthClaims>,
    federated_ads_base: Option<&str>,
) -> Result<()> {
    if state.require_passport_for_bytes
        && auth.is_none()
        && is_bound(state, canonical_object_id).await?
    {
        return Err(missing_bearer(
            state,
            "Bearer authentication required for object byte access",
        ));
    }
    check_read(
        state,
        canonical_object_id,
        ObjectAccess::Metadata,
        auth,
        federated_ads_base,
    )
    .await
}

/// May `auth` create an object (bound to `workspace_id`, if any)? Runs the
/// registered policies on every create; with none registered a workspace binding
/// is refused (fail closed) and everything else is allowed.
pub async fn check_object_create(
    state: &AppState,
    workspace_id: Option<&str>,
    auth: Option<&AuthClaims>,
) -> Result<()> {
    if state.access_policies.is_empty() {
        if workspace_id.is_some() {
            return Err(DrsError::Forbidden(
                "workspace_id: no access policy configured".into(),
            ));
        }
        return Ok(());
    }
    state
        .access_policies
        .check_create(&CreateRequest { workspace_id, auth })
        .await
        .map_err(create_denied)
}

/// Record one upload in the provenance graph (P2): an ingest node with who, when and
/// over which channel, and an `ingested` edge to the object. Best effort: without a
/// provenance store (edge nodes on SQLite) nothing is recorded, and a failure is
/// logged, never returned, so it never fails an upload that already succeeded.
pub async fn record_ingest(
    state: &AppState,
    object_id: &str,
    auth: Option<&AuthClaims>,
    channel: ferrum_core::provenance::IngestChannel,
    fill: impl FnOnce(&mut ferrum_core::provenance::IngestRecord),
) {
    let Some(store) = state.provenance_store.as_ref() else {
        return;
    };
    let by = auth.and_then(|c| c.sub()).map(str::to_string);
    let team = auth.and_then(|c| state.access_policies.owner_team(c));
    let mut record = ferrum_core::provenance::IngestRecord::new(channel, by, team);
    fill(&mut record);
    if let Err(e) = store.record_ingest(object_id, &record).await {
        tracing::warn!(object_id = %object_id, error = %e, "provenance: ingest node not recorded");
    }
}

/// Record the creator of a new object: the caller's subject and the team a
/// registered policy derives for them. Anonymous creates record nothing.
pub async fn record_owner(
    state: &AppState,
    object_id: &str,
    auth: Option<&AuthClaims>,
) -> Result<()> {
    let Some(claims) = auth else {
        return Ok(());
    };
    let Some(sub) = claims.sub() else {
        return Ok(());
    };
    let team = state.access_policies.owner_team(claims);
    state
        .repo
        .set_owner(object_id, Some(sub), team.as_deref())
        .await
}
/// One object's byte decision, for anything outside DRS that serves bytes (htsget).
///
/// The same `check_object_byte_access` the DRS handlers call, so there is one rule
/// and not a copy. The error is translated into the shape `ferrum-core` defines,
/// which keeps 401 ("bring a Passport") apart from 403 ("this Passport is not
/// enough") -- a caller that cannot tell those apart cannot act on either.
#[async_trait::async_trait]
impl ferrum_core::ObjectByteAccess for AppState {
    async fn check_object_bytes(
        &self,
        canonical_object_id: &str,
        auth: Option<&AuthClaims>,
    ) -> std::result::Result<(), ferrum_core::AccessDenied> {
        match check_object_byte_access(self, canonical_object_id, auth, None).await {
            Ok(()) => Ok(()),
            Err(DrsError::Unauthorized(m)) => Err(ferrum_core::AccessDenied::MissingBearer(m)),
            Err(DrsError::Forbidden(m)) => Err(ferrum_core::AccessDenied::forbidden(m)),
            Err(e) => Err(ferrum_core::AccessDenied::Internal(anyhow::anyhow!(
                e.to_string()
            ))),
        }
    }
}
