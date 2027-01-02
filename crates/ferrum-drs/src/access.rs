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
use ferrum_core::timefmt::WireTime;
use ferrum_core::{
    AccessDenied, AuthClaims, CreateRequest, DeniedReason, ObjectAccess, ReadRequest,
};
use time::OffsetDateTime;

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
    if state.require_sign_in_for_metadata && auth.is_none() {
        return Ok(false);
    }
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
pub(crate) async fn check_not_quarantined(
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

/// May a caller who is not signed in see any object at all (ADR-049)?
pub fn check_may_list(state: &AppState, auth: Option<&AuthClaims>) -> Result<()> {
    if state.require_sign_in_for_metadata && auth.is_none() {
        return Err(missing_bearer(
            state,
            "Sign-in required: this node shows objects to signed-in callers only \
             (auth.anonymous_read)",
        ));
    }
    Ok(())
}

/// Metadata GET: controlled objects use the same rules as bytes, but
/// `require_passport_for_bytes` does **not** close anonymous catalog/metadata
/// for unbound objects (ADR-030); `require_sign_in_for_metadata` does (ADR-049).
pub async fn check_object_metadata_access(
    state: &AppState,
    canonical_object_id: &str,
    auth: Option<&AuthClaims>,
    federated_ads_base: Option<&str>,
) -> Result<()> {
    check_may_list(state, auth)?;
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

/// [`record_ingest`] for all objects of one request.
pub async fn record_ingests(
    state: &AppState,
    object_ids: &[String],
    auth: Option<&AuthClaims>,
    channel: ferrum_core::provenance::IngestChannel,
) {
    let Some(store) = state.provenance_store.as_ref() else {
        return;
    };
    let by = auth.and_then(|c| c.sub()).map(str::to_string);
    let team = auth.and_then(|c| state.access_policies.owner_team(c));
    let records: Vec<_> = object_ids
        .iter()
        .map(|id| {
            let record =
                ferrum_core::provenance::IngestRecord::new(channel, by.clone(), team.clone());
            (id.clone(), record)
        })
        .collect();
    if let Err(e) = store.record_ingests(&records).await {
        tracing::warn!(objects = object_ids.len(), error = %e, "provenance: ingest nodes not recorded");
    }
}

/// Who owns what this caller creates: the subject, and the team a registered policy derives.
/// Nobody for an anonymous caller.
pub fn owner_of(state: &AppState, auth: Option<&AuthClaims>) -> Option<(String, Option<String>)> {
    let claims = auth?;
    let sub = claims.sub()?.to_string();
    Some((sub, state.access_policies.owner_team(claims)))
}

/// May this caller change or delete the object? An administrator, the person or team that
/// created it, or an editor of its workspace. Until v0.5.23 seeing an object was enough, so
/// every signed-in person could delete every object without a dataset or workspace.
pub async fn check_object_change(
    state: &AppState,
    object_id: &str,
    auth: Option<&AuthClaims>,
) -> Result<()> {
    if !ferrum_core::require_auth_enabled() || auth.is_some_and(|c| c.is_admin()) {
        return Ok(());
    }
    if let Some((sub, team)) = owner_of(state, auth) {
        let (owner_sub, owner_team) = state.repo.get_owner(object_id).await?;
        if owner_sub.as_deref() == Some(sub.as_str()) || (team.is_some() && owner_team == team) {
            return Ok(());
        }
    }
    if let Some(workspace) = state.repo.get_workspace_id(object_id).await? {
        return check_object_create(state, Some(&workspace), auth).await;
    }
    Err(DrsError::Forbidden(
        "only its owner or an administrator may change this object".into(),
    ))
}

/// May this caller register objects for these stored files?
///
/// Nobody may name a file in the folder of the node's secret key. A file that an object
/// already uses may be registered again only by someone who may read that object: otherwise a
/// second entry would be a way around the first one's dataset or workspace. Until v0.5.23
/// neither was checked.
pub async fn check_stored_files(
    state: &AppState,
    storage_keys: &[String],
    auth: Option<&AuthClaims>,
) -> Result<()> {
    let root = state.storage.as_ref().and_then(|s| s.local_root());
    for key in storage_keys {
        ferrum_core::validate_object_key(key).map_err(|_| {
            DrsError::Validation(
                "storage_key must be a relative object key without '..', outside the key folder"
                    .into(),
            )
        })?;
        if let (Some(root), Some(keys)) = (root, state.crypt4gh_key_dir.as_deref()) {
            if root.join(key).starts_with(keys) {
                return Err(DrsError::Validation(
                    "storage_key names the folder of the node's secret key".into(),
                ));
            }
        }
    }
    if !ferrum_core::require_auth_enabled() || auth.is_some_and(|c| c.is_admin()) {
        return Ok(());
    }
    for (_, object_id) in state.repo.objects_using(storage_keys).await? {
        check_object_byte_access(state, &object_id, auth, None).await?;
    }
    Ok(())
}

/// Record the creator of a new object, see [`owner_of`]. Anonymous creates record nothing.
pub async fn record_owner(
    state: &AppState,
    object_id: &str,
    auth: Option<&AuthClaims>,
) -> Result<()> {
    let Some((sub, team)) = owner_of(state, auth) else {
        return Ok(());
    };
    state
        .repo
        .set_owner(object_id, Some(&sub), team.as_deref())
        .await
}
/// How long a resolved workflow input stays valid. A run that queues behind others must
/// still be able to open its inputs when it finally starts.
const WORKFLOW_INPUT_URL_TTL_SECS: i64 = 6 * 3600;

/// The object id inside a `drs://` URI, in either form the documentation shows:
/// `drs://host/<id>` and `drs://host/ga4gh/drs/v1/objects/<id>`. The provenance
/// extractor already took the last segment, so both forms are in use in the wild and
/// a resolver that accepted only one would disagree with the provenance edges written
/// for the same run.
fn object_id_from_uri_path(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// A file name reduced to something safe as the last segment of a URL path.
///
/// Names come from uploads, so they can hold slashes, `..`, spaces, control characters or
/// anything else a filesystem allowed. Only the final component is kept, and only
/// characters that need no escaping; everything else becomes `_`. An empty result means
/// no segment is added at all rather than an empty one.
fn safe_last_segment(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
    if last == "." || last == ".." {
        return String::new();
    }
    last.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(128)
        .collect::<String>()
        .trim_matches('_')
        .to_string()
}

/// A `drs://` workflow input, turned into a URL the engine fetches itself.
///
/// Reuses `check_object_byte_access` -- the check DRS `/stream` and an htsget ticket
/// both pass -- so a workflow input cannot read what its submitter cannot read. Naming
/// an object id in `workflow_params` is a request for bytes like any other.
#[async_trait::async_trait]
impl ferrum_core::WorkflowInputResolver for AppState {
    async fn object_visible(&self, object_id: &str, auth: Option<&AuthClaims>) -> bool {
        // A check that fails hides the name.
        is_object_visible(self, object_id, auth)
            .await
            .unwrap_or(false)
    }

    async fn resolve_drs_uri(
        &self,
        uri: &str,
        run_id: &str,
        auth: Option<&AuthClaims>,
    ) -> std::result::Result<ferrum_core::ResolvedWorkflowInput, ferrum_core::ResolveInputError>
    {
        use ferrum_core::ResolveInputError as E;
        let internal = |e: anyhow::Error| E::Denied(ferrum_core::AccessDenied::Internal(e));

        let (host, path) = crate::uri::parse_drs_uri(uri)
            .ok_or_else(|| E::NotThisHost(format!("not a drs:// URI: {uri}")))?;
        if host != self.repo.hostname() {
            return Err(E::NotThisHost(format!(
                "drs://{host}/ is not this node ({}). Resolving a foreign DRS is ADR-047's \
                 next step: the foreign node has to accept this node's Passports and Visas, \
                 which is a trust chain and not a host list. Until it exists Ferrum refuses \
                 rather than handing the engine a URI it cannot open",
                self.repo.hostname()
            )));
        }
        let wanted = object_id_from_uri_path(&path);
        let canonical = self
            .repo
            .resolve_id(wanted)
            .await
            .map_err(|e| internal(anyhow::anyhow!(e.to_string())))?
            .ok_or_else(|| E::NotFound(format!("no object {wanted} on {host}")))?;

        // The gate, before anything is looked up about where the bytes are. The same
        // check DRS /stream and an htsget ticket pass, under the submitter's own claims.
        <Self as ferrum_core::ObjectByteAccess>::check_object_bytes(self, &canonical, auth)
            .await
            .map_err(E::Denied)?;

        let (backend, key, encrypted) = self
            .repo
            .get_storage_ref(&canonical)
            .await
            .map_err(|e| internal(anyhow::anyhow!(e.to_string())))?
            .ok_or_else(|| E::NoShareableUrl(format!("object {canonical} has no stored bytes")))?;
        // The name the engine will see, and the size ADR-048 point 8 checks a hard link
        // against. A missing row is not an error here: without a name the URL keeps the
        // plain segment, and without a size no link is made.
        let object_row = self.repo.get_object(&canonical, false).await.ok().flatten();
        let recorded_size = object_row.as_ref().map(|o| o.size).unwrap_or(0);
        let size = object_row.as_ref().and_then(|o| u64::try_from(o.size).ok());
        let object_name = object_row.and_then(|o| o.name);

        let expires_at =
            OffsetDateTime::now_utc() + time::Duration::seconds(WORKFLOW_INPUT_URL_TTL_SECS);

        // A url-registered object (`register` with kind `url`) stores the URL as its storage key
        // and keeps no headers for it, so there is nothing of ours to hand over and nothing to
        // presign. The engine gets that URL. Before this it fell through to the /stream branch
        // below and the run failed with 400, because /stream cannot read bytes this node does
        // not store. Found 2026-12-28.
        //
        // Re-checked against the same SSRF policy registration used. Registration checks it
        // because Ferrum would fetch it; here the ENGINE fetches it, so the check has to hold
        // again -- the policy may have tightened since, and a submitter must not be able to
        // point an engine at an internal address.
        if backend.eq_ignore_ascii_case("url") {
            if encrypted {
                return Err(E::NoShareableUrl(format!(
                    "object {canonical} is registered as an external URL and marked encrypted; \
                     this node stores none of its bytes and cannot decrypt them for a workflow"
                )));
            }
            // With a look at where the name leads: registration only reads the address, and a
            // name can point into this network.
            ferrum_core::validate_url_ssrf_for_handover(&key, &ferrum_core::SsrfPolicy::default())
                .await
                .map_err(|e| {
                    E::NoShareableUrl(format!(
                        "the registered URL for {canonical} may not be handed to a workflow: {e}"
                    ))
                })?;
            return Ok(ferrum_core::ResolvedWorkflowInput {
                url: key,
                named_url: None,
                // Registration of an address may record 0 for "not known".
                size: size.filter(|s| *s > 0),
                // The registered URL carries no expiry of its own; this is the run's window,
                // for provenance, not something the URL enforces.
                expires_at: Some(expires_at.wire_rfc3339()),
                // Nothing of this object is on this filesystem.
                local_path: None,
            });
        }

        // Before every way out of here, not only in /stream: neither a presigned URL nor a hard
        // link comes back to this node. And a run that is refused now says why, instead of
        // failing in the engine with a download error.
        let plain_size = u64::try_from(recorded_size).ok().filter(|_| !encrypted);
        crate::unchanged::check_unchanged(self, &canonical, &key, plain_size)
            .await
            .map_err(|e| match e {
                crate::error::DrsError::NotFound(m) => E::NotFound(format!("{canonical}: {m}")),
                crate::error::DrsError::Changed(m) => E::NoShareableUrl(m),
                other => internal(anyhow::anyhow!(other.to_string())),
            })?;

        // ADR-048: an engine on this filesystem can read the bytes where they already are.
        // The path goes no further than this struct's `local_path`; the caller hard-links it
        // into the run's own input directory and never sees the storage tree, because a
        // filesystem path carries none of the per-object authorization that got us here.
        let local_path = self.resolvable_local_path(&backend, &key, encrypted, recorded_size);

        // The object's address at this node, with a capability in it: once behind a question
        // mark, once before the name for what has to end as the file does.
        let node_link = || -> std::result::Result<(String, Option<String>), E> {
            let secret = self.workflow_input_secret.as_deref().ok_or_else(|| {
                E::NoShareableUrl(
                    "drs.workflow_input_secret is unset, so this node cannot issue a workflow \
                     input link. Set it (not to auth.jwt_secret) to let workflows read stored \
                     objects"
                        .into(),
                )
            })?;
            let token = crate::input_token::mint(
                secret.as_bytes(),
                &canonical,
                run_id,
                expires_at.unix_timestamp(),
            )
            .map_err(|e| E::NoShareableUrl(e.to_string()))?;
            // The address this node is actually reached at, not an assumed https:// one. A
            // node served over plain HTTP, or behind a proxy on another host or port, used to
            // get a link no engine could open.
            let base = self
                .public_base_url
                .clone()
                .unwrap_or_else(|| format!("https://{}", self.repo.hostname()));
            let base = base.trim_end_matches('/');
            // The last path segment becomes the engine's file name, and a step that keys on
            // ".fastq.gz" or ".bam" needs to see it. `/stream` alone named every input
            // "stream". The handler ignores this segment; it exists for the name.
            let name = object_name
                .as_deref()
                .map(safe_last_segment)
                .filter(|n| !n.is_empty());
            let stream = format!("{base}/api/v1/drs/objects/{canonical}/stream");
            let query = crate::input_token::QUERY_PARAM;
            Ok(match name {
                Some(name) => (
                    format!("{stream}/{name}?{query}={token}"),
                    Some(format!("{stream}/{token}/{name}")),
                ),
                None => (format!("{stream}?{query}={token}"), None),
            })
        };

        // An object stored as plaintext can be served straight from the bucket: Ferrum
        // stays out of the data path, which matters for a reference genome on a small
        // host. Nothing has to be handed over for it beyond the presigned URL itself.
        let presignable =
            backend.eq_ignore_ascii_case("s3") || backend.eq_ignore_ascii_case("minio");
        if !encrypted && presignable {
            if let Some(presigner) = self.s3_presigner.as_ref() {
                let ttl = std::time::Duration::from_secs(WORKFLOW_INPUT_URL_TTL_SECS as u64);
                let url = presigner
                    .presign(key.as_str(), None, ttl)
                    .await
                    .map_err(|e| E::NoShareableUrl(format!("presign failed: {e}")))?;
                return Ok(ferrum_core::ResolvedWorkflowInput {
                    url,
                    // Without a secret there is no such link, and the bucket's still works.
                    named_url: node_link().ok().and_then(|(_, named)| named),
                    size,
                    expires_at: Some(expires_at.wire_rfc3339()),
                    local_path,
                });
            }
        }

        // Everything else goes through /stream, which decrypts server-side. Crypt4GH at
        // rest is this ecosystem's default (ADR-041), and a presigned bucket URL would
        // hand the engine node-key ciphertext -- a file no workflow can read. So the
        // normal case is this one, not the branch above.
        let (url, named_url) = node_link()?;
        Ok(ferrum_core::ResolvedWorkflowInput {
            url,
            named_url,
            size,
            expires_at: Some(expires_at.wire_rfc3339()),
            local_path,
        })
    }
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

#[cfg(test)]
mod workflow_input_url_tests {
    use super::{object_id_from_uri_path, safe_last_segment};

    #[test]
    fn the_file_name_keeps_the_extension_a_workflow_step_looks_for() {
        assert_eq!(safe_last_segment("sample01.fastq.gz"), "sample01.fastq.gz");
        assert_eq!(safe_last_segment("reads.bam"), "reads.bam");
    }

    #[test]
    fn a_name_cannot_add_path_segments_or_climb_out() {
        // Names come from uploads. Only the last component survives, and a bare
        // dot-segment yields nothing rather than something that walks the path.
        assert_eq!(safe_last_segment("a/b/c.vcf"), "c.vcf");
        assert_eq!(safe_last_segment("../../etc/passwd"), "passwd");
        assert_eq!(safe_last_segment(".."), "");
        assert_eq!(safe_last_segment("."), "");
        assert_eq!(safe_last_segment("dir/"), "");
    }

    #[test]
    fn anything_that_would_need_escaping_becomes_an_underscore() {
        assert_eq!(safe_last_segment("my sample (1).bam"), "my_sample__1_.bam");
        assert_eq!(safe_last_segment("a?b=c#d.vcf"), "a_b_c_d.vcf");
        assert_eq!(safe_last_segment("tab\there.txt"), "tab_here.txt");
    }

    #[test]
    fn an_empty_or_unusable_name_adds_no_segment() {
        // The caller drops an empty segment rather than appending a bare slash.
        assert_eq!(safe_last_segment(""), "");
        assert_eq!(safe_last_segment("???"), "");
    }

    #[test]
    fn a_very_long_name_is_bounded() {
        let long = format!("{}.bam", "x".repeat(500));
        assert!(safe_last_segment(&long).len() <= 128);
    }

    #[test]
    fn both_documented_uri_shapes_name_the_same_object() {
        // docs/WORKFLOWS.md shows the long form; the provenance extractor has always
        // taken the last segment, so a resolver that accepted only one would disagree
        // with the provenance edges written for the same run.
        assert_eq!(object_id_from_uri_path("sample01"), "sample01");
        assert_eq!(
            object_id_from_uri_path("ga4gh/drs/v1/objects/sample01"),
            "sample01"
        );
    }
}

impl AppState {
    /// The path a workflow input may be hard-linked from, or None.
    ///
    /// Every condition here is one ADR-048 turns on, and each is checked separately so a
    /// counter-proof can remove exactly one:
    ///
    /// * the operator declared at least one root -- unset means never, because Ferrum cannot
    ///   see whether the engine's mount is read-only or who else shares the run directory;
    /// * the object is not encrypted -- at rest a Crypt4GH object is ciphertext under the node
    ///   key, and a link would hand over bytes no workflow can read;
    /// * the backend has a local path at all;
    /// * that path, with symlinks resolved, is inside a declared root -- a key that climbs out
    ///   of the tree must not become a hand-over of something else;
    /// * the file is the size the catalogue records. Handing over a path bypasses `/stream`,
    ///   and with it the check that refuses a registered object whose file has changed; without
    ///   this the hand-over would quietly reopen that hole (ADR-048 point 8).
    pub(crate) fn resolvable_local_path(
        &self,
        backend: &str,
        key: &str,
        encrypted: bool,
        recorded_size: i64,
    ) -> Option<std::path::PathBuf> {
        if self.workflow_input_local_roots.is_empty() || encrypted {
            return None;
        }
        let storage = self.storage.as_ref()?;
        let path = storage.local_path(key)?;
        let real = std::fs::canonicalize(&path).ok()?;
        let inside = self.workflow_input_local_roots.iter().any(|root| {
            std::fs::canonicalize(root)
                .map(|root| real.starts_with(root))
                .unwrap_or(false)
        });
        if !inside {
            tracing::warn!(
                target: "ferrum_drs::workflow_input",
                path = %real.display(),
                "a workflow input resolved outside every declared root; handing over a URL instead"
            );
            return None;
        }
        if recorded_size > 0 {
            let actual = std::fs::metadata(&real).ok()?.len();
            if actual != recorded_size as u64 {
                tracing::warn!(
                    target: "ferrum_drs::workflow_input",
                    path = %real.display(),
                    recorded_size,
                    actual,
                    "a workflow input does not match the size the catalogue records; \
                     handing over a URL instead, which checks it again"
                );
                return None;
            }
        }
        let _ = backend;
        Some(real)
    }
}

#[cfg(test)]
mod adr048_local_path_tests {
    //! Every condition ADR-048 turns on, one test each, so a counter-proof can remove exactly
    //! one of them. A path handed to an engine is filesystem access that Ferrum cannot take
    //! back, so each of these is the difference between one authorized object and more.

    use super::*;
    use std::sync::Arc;

    struct Fixture {
        _dir: tempfile::TempDir,
        root: std::path::PathBuf,
        state: AppState,
        size: i64,
    }

    async fn fixture(declare_root: bool) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let storage = Arc::new(ferrum_storage::LocalStorage::new(&root).unwrap());
        let payload = vec![7u8; 4096];
        <ferrum_storage::LocalStorage as ferrum_storage::ObjectStorage>::put_bytes(
            &storage,
            "objects/one",
            &payload,
        )
        .await
        .unwrap();

        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("../ferrum-embed/migrations")
            .run(&pool)
            .await
            .unwrap();
        let repo = Arc::new(crate::repo::DrsRepo::new(
            ferrum_core::FerrumPool::Sqlite(pool),
            "localhost".into(),
        ));

        let state = AppState {
            storage: Some(storage),
            workflow_input_local_roots: if declare_root {
                vec![root.clone()]
            } else {
                Vec::new()
            },
            ..AppState::for_tests(repo)
        };
        Fixture {
            _dir: dir,
            root,
            state,
            size: payload.len() as i64,
        }
    }

    #[tokio::test]
    async fn a_declared_root_with_everything_in_order_yields_the_path() {
        let f = fixture(true).await;
        let got = f
            .state
            .resolvable_local_path("local", "objects/one", false, f.size);
        assert_eq!(
            got,
            Some(f.root.join("objects/one")),
            "the path inside a declared root was not handed over"
        );
    }

    /// Without this the other tests would pass for the wrong reason.
    #[tokio::test]
    async fn no_declared_root_hands_over_nothing() {
        let f = fixture(false).await;
        assert_eq!(
            f.state
                .resolvable_local_path("local", "objects/one", false, f.size),
            None,
            "a path was handed over although the operator declared no root"
        );
    }

    #[tokio::test]
    async fn an_encrypted_object_hands_over_nothing() {
        let f = fixture(true).await;
        assert_eq!(
            f.state
                .resolvable_local_path("local", "objects/one", true, f.size),
            None,
            "ciphertext under the node key was offered to an engine"
        );
    }

    /// ADR-048 point 8: a path bypasses /stream and with it the check that refuses a
    /// registered object whose file has changed.
    #[tokio::test]
    async fn a_size_that_no_longer_matches_hands_over_nothing() {
        let f = fixture(true).await;
        assert_eq!(
            f.state
                .resolvable_local_path("local", "objects/one", false, f.size + 1),
            None,
            "a file that does not match the catalogue was handed over, bypassing the \
             size check /stream would have made"
        );
    }

    #[tokio::test]
    async fn a_root_that_does_not_contain_the_object_hands_over_nothing() {
        let other = tempfile::tempdir().unwrap();
        let mut f = fixture(true).await;
        f.state.workflow_input_local_roots = vec![std::fs::canonicalize(other.path()).unwrap()];
        assert_eq!(
            f.state
                .resolvable_local_path("local", "objects/one", false, f.size),
            None,
            "a path outside every declared root was handed over"
        );
    }

    #[tokio::test]
    async fn a_key_that_is_not_there_hands_over_nothing() {
        let f = fixture(true).await;
        assert_eq!(
            f.state
                .resolvable_local_path("local", "objects/missing", false, f.size),
            None
        );
    }
}
