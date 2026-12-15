// SPDX-License-Identifier: Apache-2.0
//! Outbreak Mode: policy activation, emergency Beacon access, audit trail, GISAID packaging.

use crate::config::{OutbreakConfig, OutbreakPolicy};
use crate::error::{FerrumError, Result};
use crate::gisaid::missing_gisaid_fields;
use crate::pool::FerrumPool;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Activation request body.
#[derive(Debug, Deserialize)]
pub struct ActivateRequest {
    pub policy: String,
    pub activated_by: String,
}

/// Deactivation request body.
#[derive(Debug, Deserialize)]
pub struct DeactivateRequest {
    pub policy: String,
    pub reason: String,
}

/// Download approval request body.
#[derive(Debug, Deserialize)]
pub struct ApproveDownloadRequest {
    pub recipient: String,
    pub approved_by: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActivationRecord {
    pub id: String,
    pub policy_name: String,
    pub trigger_pathogen: String,
    pub activated_by: String,
    pub active: bool,
}

/// One activation as the read API returns it.
#[derive(Debug, Clone, Serialize)]
pub struct ActivationView {
    pub id: String,
    pub policy_name: String,
    pub trigger_pathogen: String,
    pub activated_by: String,
    pub activated_at: String,
    pub deactivated_at: Option<String>,
    pub deactivated_by: Option<String>,
    pub deactivation_reason: Option<String>,
    pub active: bool,
}

/// One download approval.
#[derive(Debug, Clone, Serialize)]
pub struct DownloadApprovalView {
    pub drs_object_id: String,
    pub policy_name: String,
    pub approved_by: String,
    pub recipient: String,
    pub approved_at: String,
}

/// One `outbreak_audit` entry.
#[derive(Debug, Clone, Serialize)]
pub struct OutbreakAuditView {
    pub id: i64,
    pub policy_name: String,
    pub action: String,
    pub actor: String,
    pub recipient: Option<String>,
    pub pathogen: Option<String>,
    pub drs_object_id: Option<String>,
    pub query_summary: Option<String>,
    pub details: Option<Value>,
    pub created_at: String,
}

pub struct OutbreakService {
    pool: FerrumPool,
    config: OutbreakConfig,
}

impl OutbreakService {
    pub fn new(pool: FerrumPool, config: OutbreakConfig) -> Self {
        Self { pool, config }
    }

    pub fn config(&self) -> &OutbreakConfig {
        &self.config
    }

    pub fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    pub fn policy(&self, name: &str) -> Option<&OutbreakPolicy> {
        self.config.policy_by_name(name)
    }

    /// Activate a configured policy. Requires outbreak mode enabled in config.
    pub async fn activate(&self, req: &ActivateRequest) -> Result<ActivationRecord> {
        if !self.config.enabled {
            return Err(FerrumError::ValidationError(
                "outbreak mode is disabled in configuration".into(),
            ));
        }
        let policy = self.config.policy_by_name(&req.policy).ok_or_else(|| {
            FerrumError::ValidationError(format!("unknown outbreak policy '{}'", req.policy))
        })?;
        let id = ulid::Ulid::new().to_string();
        let sql = "INSERT INTO outbreak_activations (id, policy_name, trigger_pathogen, activated_by, active)
                   VALUES ($1, $2, $3, $4, TRUE)";
        match &self.pool {
            FerrumPool::Postgres(p) => {
                sqlx::query(sql)
                    .bind(&id)
                    .bind(&policy.name)
                    .bind(&policy.trigger_pathogen)
                    .bind(&req.activated_by)
                    .execute(p)
                    .await?;
            }
            FerrumPool::Sqlite(p) => {
                sqlx::query(sql)
                    .bind(&id)
                    .bind(&policy.name)
                    .bind(&policy.trigger_pathogen)
                    .bind(&req.activated_by)
                    .execute(p)
                    .await?;
            }
        }
        self.audit(
            &policy.name,
            "activate",
            &req.activated_by,
            None,
            Some(&policy.trigger_pathogen),
            None,
            None,
            None,
        )
        .await?;
        Ok(ActivationRecord {
            id,
            policy_name: policy.name.clone(),
            trigger_pathogen: policy.trigger_pathogen.clone(),
            activated_by: req.activated_by.clone(),
            active: true,
        })
    }

    /// Warn when `gisaid_auto_package` is enabled but tagged objects lack required metadata.
    pub async fn gisaid_packaging_warnings(&self, policy: &OutbreakPolicy) -> Result<Vec<String>> {
        if !policy.gisaid_auto_package {
            return Ok(Vec::new());
        }
        let rows = self.pathogen_drs_objects(&policy.trigger_pathogen).await?;
        let mut warnings = Vec::new();
        for row in rows {
            let missing = missing_gisaid_fields(row.gisaid_metadata.as_ref());
            if !missing.is_empty() {
                warnings.push(format!(
                    "DRS object {} missing gisaid_metadata fields: {}",
                    row.drs_object_id,
                    missing.join(", ")
                ));
            }
        }
        Ok(warnings)
    }

    /// Deactivate an active policy.
    pub async fn deactivate(&self, req: &DeactivateRequest, actor: &str) -> Result<()> {
        if !self.config.enabled {
            return Err(FerrumError::ValidationError(
                "outbreak mode is disabled in configuration".into(),
            ));
        }
        let _policy = self.config.policy_by_name(&req.policy).ok_or_else(|| {
            FerrumError::ValidationError(format!("unknown outbreak policy '{}'", req.policy))
        })?;
        let sql = "UPDATE outbreak_activations SET active = FALSE, deactivated_at = NOW(),
                   deactivated_by = $1, deactivation_reason = $2
                   WHERE policy_name = $3 AND active = TRUE";
        let sql_sqlite =
            "UPDATE outbreak_activations SET active = 0, deactivated_at = datetime('now'),
                          deactivated_by = $1, deactivation_reason = $2
                          WHERE policy_name = $3 AND active = 1";
        let affected = match &self.pool {
            FerrumPool::Postgres(p) => sqlx::query(sql)
                .bind(actor)
                .bind(&req.reason)
                .bind(&req.policy)
                .execute(p)
                .await?
                .rows_affected(),
            FerrumPool::Sqlite(p) => sqlx::query(sql_sqlite)
                .bind(actor)
                .bind(&req.reason)
                .bind(&req.policy)
                .execute(p)
                .await?
                .rows_affected(),
        };
        if affected == 0 {
            return Err(FerrumError::ValidationError(format!(
                "policy '{}' is not active",
                req.policy
            )));
        }
        self.audit(
            &req.policy,
            "deactivate",
            actor,
            None,
            None,
            None,
            Some(&req.reason),
            None,
        )
        .await?;
        Ok(())
    }

    /// List currently active policy names.
    pub async fn active_policies(&self) -> Result<Vec<String>> {
        let rows: Vec<(String,)> = match &self.pool {
            FerrumPool::Postgres(p) => {
                sqlx::query_as(
                    "SELECT policy_name FROM outbreak_activations WHERE active = TRUE ORDER BY activated_at DESC",
                )
                .fetch_all(p)
                .await?
            }
            FerrumPool::Sqlite(p) => {
                sqlx::query_as(
                    "SELECT policy_name FROM outbreak_activations WHERE active = 1 ORDER BY activated_at DESC",
                )
                .fetch_all(p)
                .await?
            }
        };
        Ok(rows.into_iter().map(|r| r.0).collect())
    }

    /// True when recipient has emergency Beacon access for pathogen under an active policy.
    pub async fn emergency_beacon_access(
        &self,
        recipient_issuer: &str,
        pathogen: &str,
    ) -> Result<bool> {
        if !self.config.enabled {
            return Ok(false);
        }
        let active = self.active_policies().await?;
        for policy_name in active {
            let Some(policy) = self.config.policy_by_name(&policy_name) else {
                continue;
            };
            if !pathogen_matches(&policy.trigger_pathogen, pathogen) {
                continue;
            }
            if policy
                .emergency_recipients
                .iter()
                .any(|r| recipient_matches(r, recipient_issuer))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Record a Beacon query under outbreak mode.
    /// Emergency access for a requester with several identities (issuer, subject, verified
    /// affiliations). One entry per active policy for `pathogen` whose recipients name the
    /// requester; empty when none does.
    pub async fn emergency_access(
        &self,
        identities: &[RecipientIdentity<'_>],
        pathogen: &str,
    ) -> Result<Vec<EmergencyMatch>> {
        let mut out = Vec::new();
        if !self.config.enabled {
            return Ok(out);
        }
        for policy_name in self.active_policies().await? {
            let Some(policy) = self.config.policy_by_name(&policy_name) else {
                continue;
            };
            if !pathogen_matches(&policy.trigger_pathogen, pathogen) {
                continue;
            }
            let hit = policy.emergency_recipients.iter().find_map(|r| {
                identities
                    .iter()
                    .find(|id| identity_matches(r, **id))
                    .map(|id| (r.clone(), id.as_str().to_string()))
            });
            if let Some((recipient, identity)) = hit {
                out.push(EmergencyMatch {
                    policy: policy_name,
                    recipient,
                    identity,
                });
            }
        }
        Ok(out)
    }

    pub async fn audit_beacon_query(
        &self,
        policy_name: &str,
        actor: &str,
        recipient: &str,
        pathogen: &str,
        summary: &str,
    ) -> Result<()> {
        self.audit(
            policy_name,
            "beacon_query",
            actor,
            Some(recipient),
            Some(pathogen),
            None,
            Some(summary),
            None,
        )
        .await
    }

    /// Approve DRS download for emergency recipient under active policy.
    pub async fn approve_download(
        &self,
        policy_name: &str,
        drs_object_id: &str,
        req: &ApproveDownloadRequest,
    ) -> Result<()> {
        if !self.config.enabled {
            return Err(FerrumError::ValidationError(
                "outbreak mode is disabled".into(),
            ));
        }
        let active = self.active_policies().await?;
        if !active.iter().any(|p| p == policy_name) {
            return Err(FerrumError::ValidationError(format!(
                "policy '{policy_name}' is not active"
            )));
        }
        let sql = "INSERT INTO outbreak_download_approvals (drs_object_id, policy_name, approved_by, recipient)
                   VALUES ($1, $2, $3, $4)
                   ON CONFLICT (drs_object_id, policy_name, recipient) DO NOTHING";
        match &self.pool {
            FerrumPool::Postgres(p) => {
                sqlx::query(sql)
                    .bind(drs_object_id)
                    .bind(policy_name)
                    .bind(&req.approved_by)
                    .bind(&req.recipient)
                    .execute(p)
                    .await?;
            }
            FerrumPool::Sqlite(p) => {
                sqlx::query(
                    "INSERT OR IGNORE INTO outbreak_download_approvals (drs_object_id, policy_name, approved_by, recipient)
                     VALUES ($1, $2, $3, $4)",
                )
                .bind(drs_object_id)
                .bind(policy_name)
                .bind(&req.approved_by)
                .bind(&req.recipient)
                .execute(p)
                .await?;
            }
        }
        self.audit(
            policy_name,
            "approve_download",
            &req.approved_by,
            Some(&req.recipient),
            None,
            Some(drs_object_id),
            None,
            None,
        )
        .await?;
        Ok(())
    }

    /// Check if download was approved for recipient under policy.
    pub async fn has_download_approval(
        &self,
        policy_name: &str,
        drs_object_id: &str,
        recipient: &str,
    ) -> Result<bool> {
        let row: Option<(bool,)> = match &self.pool {
            FerrumPool::Postgres(p) => {
                sqlx::query_as(
                    "SELECT TRUE FROM outbreak_download_approvals
                     WHERE drs_object_id = $1 AND policy_name = $2 AND recipient = $3",
                )
                .bind(drs_object_id)
                .bind(policy_name)
                .bind(recipient)
                .fetch_optional(p)
                .await?
            }
            FerrumPool::Sqlite(p) => {
                sqlx::query_as(
                    "SELECT 1 FROM outbreak_download_approvals
                     WHERE drs_object_id = $1 AND policy_name = $2 AND recipient = $3",
                )
                .bind(drs_object_id)
                .bind(policy_name)
                .bind(recipient)
                .fetch_optional(p)
                .await?
            }
        };
        Ok(row.is_some())
    }

    /// Activations, newest first (`only_active` filters to active ones).
    pub async fn list_activations(
        &self,
        only_active: bool,
        limit: i64,
    ) -> Result<Vec<ActivationView>> {
        let limit = limit.clamp(1, 500);
        type Row = (
            String,
            String,
            String,
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            bool,
        );
        let rows: Vec<Row> =
            match &self.pool {
                FerrumPool::Postgres(p) => sqlx::query_as(
                    "SELECT id, policy_name, trigger_pathogen, activated_by, activated_at::text,
                            deactivated_at::text, deactivated_by, deactivation_reason, active
                     FROM outbreak_activations
                     WHERE ($1 = FALSE OR active = TRUE)
                     ORDER BY activated_at DESC LIMIT $2",
                )
                .bind(only_active)
                .bind(limit)
                .fetch_all(p)
                .await?,
                FerrumPool::Sqlite(p) => {
                    sqlx::query_as(
                        "SELECT id, policy_name, trigger_pathogen, activated_by, activated_at,
                            deactivated_at, deactivated_by, deactivation_reason, active != 0
                     FROM outbreak_activations
                     WHERE ($1 = 0 OR active = 1)
                     ORDER BY activated_at DESC LIMIT $2",
                    )
                    .bind(only_active)
                    .bind(limit)
                    .fetch_all(p)
                    .await?
                }
            };
        Ok(rows
            .into_iter()
            .map(|r| ActivationView {
                id: r.0,
                policy_name: r.1,
                trigger_pathogen: r.2,
                activated_by: r.3,
                activated_at: r.4,
                deactivated_at: r.5,
                deactivated_by: r.6,
                deactivation_reason: r.7,
                active: r.8,
            })
            .collect())
    }

    /// Download approvals, newest first, optionally for one policy.
    pub async fn list_download_approvals(
        &self,
        policy: Option<&str>,
        limit: i64,
    ) -> Result<Vec<DownloadApprovalView>> {
        let limit = limit.clamp(1, 500);
        let sql_pg = "SELECT drs_object_id, policy_name, approved_by, recipient, approved_at::text
                      FROM outbreak_download_approvals
                      WHERE ($1::text IS NULL OR policy_name = $1)
                      ORDER BY approved_at DESC LIMIT $2";
        let sql_lite = "SELECT drs_object_id, policy_name, approved_by, recipient, approved_at
                        FROM outbreak_download_approvals
                        WHERE ($1 IS NULL OR policy_name = $1)
                        ORDER BY approved_at DESC LIMIT $2";
        let rows: Vec<(String, String, String, String, String)> = match &self.pool {
            FerrumPool::Postgres(p) => {
                sqlx::query_as(sql_pg)
                    .bind(policy)
                    .bind(limit)
                    .fetch_all(p)
                    .await?
            }
            FerrumPool::Sqlite(p) => {
                sqlx::query_as(sql_lite)
                    .bind(policy)
                    .bind(limit)
                    .fetch_all(p)
                    .await?
            }
        };
        Ok(rows
            .into_iter()
            .map(|r| DownloadApprovalView {
                drs_object_id: r.0,
                policy_name: r.1,
                approved_by: r.2,
                recipient: r.3,
                approved_at: r.4,
            })
            .collect())
    }

    /// Outbreak audit entries, newest first; `before_id` pages backwards.
    pub async fn list_audit(
        &self,
        policy: Option<&str>,
        before_id: Option<i64>,
        limit: i64,
    ) -> Result<Vec<OutbreakAuditView>> {
        let limit = limit.clamp(1, 500);
        type Row = (
            i64,
            String,
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            String,
        );
        let rows: Vec<Row> = match &self.pool {
            FerrumPool::Postgres(p) => {
                sqlx::query_as(
                    "SELECT id, policy_name, action, actor, recipient, pathogen, drs_object_id,
                            query_summary, details::text, created_at::text
                     FROM outbreak_audit
                     WHERE ($1::text IS NULL OR policy_name = $1)
                       AND ($2::bigint IS NULL OR id < $2)
                     ORDER BY id DESC LIMIT $3",
                )
                .bind(policy)
                .bind(before_id)
                .bind(limit)
                .fetch_all(p)
                .await?
            }
            FerrumPool::Sqlite(p) => {
                sqlx::query_as(
                    "SELECT id, policy_name, action, actor, recipient, pathogen, drs_object_id,
                            query_summary, details, created_at
                     FROM outbreak_audit
                     WHERE ($1 IS NULL OR policy_name = $1)
                       AND ($2 IS NULL OR id < $2)
                     ORDER BY id DESC LIMIT $3",
                )
                .bind(policy)
                .bind(before_id)
                .bind(limit)
                .fetch_all(p)
                .await?
            }
        };
        Ok(rows
            .into_iter()
            .map(|r| OutbreakAuditView {
                id: r.0,
                policy_name: r.1,
                action: r.2,
                actor: r.3,
                recipient: r.4,
                pathogen: r.5,
                drs_object_id: r.6,
                query_summary: r.7,
                details: r.8.and_then(|d| serde_json::from_str(&d).ok()),
                created_at: r.9,
            })
            .collect())
    }

    /// Count audit entries (for immutability tests).
    pub async fn audit_count(&self) -> Result<i64> {
        let row: (i64,) = match &self.pool {
            FerrumPool::Postgres(p) => {
                sqlx::query_as("SELECT COUNT(*) FROM outbreak_audit")
                    .fetch_one(p)
                    .await?
            }
            FerrumPool::Sqlite(p) => {
                sqlx::query_as("SELECT COUNT(*) FROM outbreak_audit")
                    .fetch_one(p)
                    .await?
            }
        };
        Ok(row.0)
    }

    /// Fetch DRS object IDs tagged with pathogen for GISAID packaging.
    ///
    /// Matches the normalized organism name exactly, ignoring case (see [`crate::organism`]).
    pub async fn pathogen_drs_objects(&self, pathogen: &str) -> Result<Vec<PathogenPackageRow>> {
        let pathogen = crate::organism::normalize_organism(pathogen);
        if pathogen.is_empty() {
            return Ok(Vec::new());
        }
        match &self.pool {
            FerrumPool::Postgres(p) => {
                let rows: Vec<(String, String, Option<String>, Option<Value>)> = sqlx::query_as(
                    "SELECT pa.drs_object_id, pa.organism, sr.storage_key, d.gisaid_metadata
                     FROM pathogen_annotations pa
                     JOIN storage_references sr ON sr.object_id = pa.drs_object_id
                     JOIN drs_objects d ON d.id = pa.drs_object_id
                     WHERE LOWER(REPLACE(pa.organism, '_', ' ')) = LOWER($1)",
                )
                .bind(&pathogen)
                .fetch_all(p)
                .await?;
                Ok(rows
                    .into_iter()
                    .map(
                        |(drs_object_id, organism, storage_key, gisaid_raw)| PathogenPackageRow {
                            drs_object_id,
                            organism,
                            storage_key,
                            gisaid_metadata: gisaid_raw.filter(|v| !v.is_null()),
                        },
                    )
                    .collect())
            }
            FerrumPool::Sqlite(p) => {
                let rows: Vec<(String, String, Option<String>, Option<String>)> = sqlx::query_as(
                    "SELECT pa.drs_object_id, pa.organism, sr.storage_key, d.gisaid_metadata
                     FROM pathogen_annotations pa
                     JOIN storage_references sr ON sr.object_id = pa.drs_object_id
                     JOIN drs_objects d ON d.id = pa.drs_object_id
                     WHERE LOWER(REPLACE(pa.organism, '_', ' ')) = LOWER($1)",
                )
                .bind(&pathogen)
                .fetch_all(p)
                .await?;
                Ok(rows
                    .into_iter()
                    .map(
                        |(drs_object_id, organism, storage_key, gisaid_raw)| PathogenPackageRow {
                            drs_object_id,
                            organism,
                            storage_key,
                            gisaid_metadata: gisaid_raw
                                .and_then(|raw| serde_json::from_str(&raw).ok()),
                        },
                    )
                    .collect())
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn audit(
        &self,
        policy_name: &str,
        action: &str,
        actor: &str,
        recipient: Option<&str>,
        pathogen: Option<&str>,
        drs_object_id: Option<&str>,
        query_summary: Option<&str>,
        details: Option<Value>,
    ) -> Result<()> {
        let details_json = details
            .as_ref()
            .map(|d| serde_json::to_string(d).unwrap_or_default());
        let sql = "INSERT INTO outbreak_audit (policy_name, action, actor, recipient, pathogen, drs_object_id, query_summary, details)
                   VALUES ($1, $2, $3, $4, $5, $6, $7, $8)";
        match &self.pool {
            FerrumPool::Postgres(p) => {
                sqlx::query(sql)
                    .bind(policy_name)
                    .bind(action)
                    .bind(actor)
                    .bind(recipient)
                    .bind(pathogen)
                    .bind(drs_object_id)
                    .bind(query_summary)
                    .bind(details)
                    .execute(p)
                    .await?;
            }
            FerrumPool::Sqlite(p) => {
                sqlx::query(sql)
                    .bind(policy_name)
                    .bind(action)
                    .bind(actor)
                    .bind(recipient)
                    .bind(pathogen)
                    .bind(drs_object_id)
                    .bind(query_summary)
                    .bind(details_json)
                    .execute(p)
                    .await?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct PathogenPackageRow {
    pub drs_object_id: String,
    pub organism: String,
    pub storage_key: Option<String>,
    pub gisaid_metadata: Option<Value>,
}

fn gisaid_field(meta: Option<&Value>, key: &str, fallback: &str) -> String {
    meta.and_then(|m| m.get(key))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

/// Same organism after normalization; no substring matching (see [`crate::organism`]).
fn pathogen_matches(policy_pathogen: &str, query_pathogen: &str) -> bool {
    crate::organism::organisms_match(policy_pathogen, query_pathogen)
}

/// One identity of a requester, for matching `emergency_recipients`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecipientIdentity<'a> {
    /// Token issuer (`iss`). A domain entry matches its host or a subdomain.
    Issuer(&'a str),
    /// Subject (`sub`). Only an equal entry matches: anyone can choose a subject string.
    Subject(&'a str),
    /// A verified affiliation (`AffiliationAndRole` visa value or broker group), GA4GH form
    /// `role@institution`. A domain entry matches the institution or a subdomain of it.
    Affiliation(&'a str),
}

impl RecipientIdentity<'_> {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Issuer(s) | Self::Subject(s) | Self::Affiliation(s) => s,
        }
    }
}

/// Which policy let a requester in, through which configured recipient and identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmergencyMatch {
    pub policy: String,
    /// The `emergency_recipients` entry that matched.
    pub recipient: String,
    /// The requester's identity that matched it.
    pub identity: String,
}

fn identity_matches(configured: &str, identity: RecipientIdentity<'_>) -> bool {
    match identity {
        RecipientIdentity::Issuer(iss) => recipient_matches(configured, iss),
        RecipientIdentity::Subject(sub) => {
            let (c, s) = (configured.trim(), sub.trim());
            !c.is_empty() && c == s
        }
        RecipientIdentity::Affiliation(aff) => {
            let (c, a) = (configured.trim(), aff.trim());
            if c.is_empty() || a.is_empty() {
                return false;
            }
            if c == a {
                return true;
            }
            match (as_domain(c), a.rsplit_once('@')) {
                (Some(domain), Some((role, institution))) if !role.is_empty() => {
                    let host = institution.trim_end_matches('.').to_ascii_lowercase();
                    is_plain_host(&host) && host_in_domain(&host, &domain)
                }
                _ => false,
            }
        }
    }
}

fn is_plain_host(s: &str) -> bool {
    !s.is_empty()
        && s.contains('.')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// `who.int` (lower-cased) when `configured` is a bare domain, else `None`.
fn as_domain(configured: &str) -> Option<String> {
    let c = configured.trim();
    (!c.contains("://") && !c.contains('/') && is_plain_host(c))
        .then(|| c.trim_end_matches('.').to_ascii_lowercase())
}

fn host_in_domain(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

/// `configured` is an issuer domain (`who.int`) or an exact recipient identifier (issuer URL
/// or `sub`). A domain matches the issuer URL's host or a subdomain of it; anything else
/// must be equal (a trailing `/` ignored). No substring match: `who.int` must not match
/// `https://who.int.evil.example` or `https://evil.example/?who.int`.
fn recipient_matches(configured: &str, issuer: &str) -> bool {
    let configured = configured.trim();
    let issuer = issuer.trim();
    if configured.is_empty() || issuer.is_empty() {
        return false;
    }
    let strip = |s: &str| s.trim_end_matches('/').to_string();
    if strip(configured) == strip(issuer) {
        return true;
    }
    let is_domain = !configured.contains("://")
        && !configured.contains('/')
        && configured.contains('.')
        && configured
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if !is_domain {
        return false;
    }
    let domain = configured.trim_end_matches('.').to_ascii_lowercase();
    let host = match url::Url::parse(issuer) {
        Ok(u) if matches!(u.scheme(), "https" | "http") => match u.host_str() {
            Some(h) => h.trim_end_matches('.').to_ascii_lowercase(),
            None => return false,
        },
        // A bare host as identity (no scheme).
        _ if !issuer.contains('/') && !issuer.contains(':') => {
            issuer.trim_end_matches('.').to_ascii_lowercase()
        }
        _ => return false,
    };
    host == domain || host.ends_with(&format!(".{domain}"))
}

/// Build GISAID EpiCoV-style submission archive (CSV + FASTA) from local FASTA bytes.
pub fn build_gisaid_package(policy_name: &str, entries: &[GisaidEntry]) -> Result<Vec<u8>> {
    let mut csv = String::from(
        "submitter,virus name,type,passage details/history,collection date,location,host,patient age,gender,clade,sequencing technology\n",
    );
    let mut fasta = String::new();
    for (i, e) in entries.iter().enumerate() {
        csv.push_str(&format!(
            "{},{},{},original,{},{},{},unknown,unknown,unknown,ONT\n",
            e.submitting_lab, e.virus_name, e.organism, e.collection_date, e.location, e.host,
        ));
        fasta.push_str(&format!(">{}\n{}\n", e.virus_name, e.sequence));
        let _ = i;
    }
    let enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut tar = tar::Builder::new(enc);
    let meta = format!(
        "policy={policy_name}\ngenerated=ferrum\nentries={}\n",
        entries.len()
    );
    let meta_bytes = meta.into_bytes();
    let csv_bytes = csv.into_bytes();
    let fasta_bytes = fasta.into_bytes();

    for (name, data) in [
        ("metadata.txt", meta_bytes.as_slice()),
        ("gisaid_submission.csv", csv_bytes.as_slice()),
        ("sequences.fasta", fasta_bytes.as_slice()),
    ] {
        let mut header = tar::Header::new_gnu();
        header
            .set_path(name)
            .map_err(|e| FerrumError::Internal(e.into()))?;
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append(&header, data)
            .map_err(|e| FerrumError::Internal(e.into()))?;
    }

    tar.finish().map_err(|e| FerrumError::Internal(e.into()))?;
    let enc = tar
        .into_inner()
        .map_err(|e| FerrumError::Internal(e.into()))?;
    let bytes = enc.finish().map_err(|e| FerrumError::Internal(e.into()))?;
    Ok(bytes)
}

#[derive(Debug, Clone)]
pub struct GisaidEntry {
    pub virus_name: String,
    pub organism: String,
    pub collection_date: String,
    pub location: String,
    pub host: String,
    pub submitting_lab: String,
    pub submitting_lab_address: String,
    pub originating_lab: String,
    pub sequence: String,
}

impl GisaidEntry {
    pub fn from_package_row(row: &PathogenPackageRow, index: usize, sequence: &str) -> Self {
        let meta = row.gisaid_metadata.as_ref();
        Self {
            virus_name: format!(
                "hCoV-19/{}/{}",
                gisaid_field(meta, "location", "Unknown"),
                index + 1
            ),
            organism: row.organism.clone(),
            collection_date: gisaid_field(meta, "collection_date", "2025-01-01"),
            location: gisaid_field(meta, "location", "Unknown/Unknown"),
            host: gisaid_field(meta, "host", "Human"),
            submitting_lab: gisaid_field(meta, "submitting_lab", "Unknown"),
            submitting_lab_address: gisaid_field(meta, "submitting_lab_address", "Unknown"),
            originating_lab: gisaid_field(meta, "originating_lab", "Unknown"),
            sequence: sequence.to_string(),
        }
    }
}

#[cfg(test)]
mod recipient_tests {
    use super::recipient_matches;

    #[test]
    fn domain_matches_issuer_host_and_subdomains_only() {
        assert!(recipient_matches("who.int", "https://who.int"));
        assert!(recipient_matches(
            "who.int",
            "https://login.who.int/realms/x"
        ));
        assert!(recipient_matches("WHO.int", "https://who.int/"));
        assert!(recipient_matches("who.int", "who.int"));
        assert!(!recipient_matches(
            "who.int",
            "https://who.int.evil.example"
        ));
        assert!(!recipient_matches(
            "who.int",
            "https://evil.example/?iss=who.int"
        ));
        assert!(!recipient_matches("who.int", "https://notwho.int"));
        assert!(!recipient_matches("who.int", "researcher@who.int.example"));
    }

    #[test]
    fn exact_identifiers_must_be_equal() {
        assert!(recipient_matches(
            "https://idp.example/realms/a",
            "https://idp.example/realms/a/"
        ));
        assert!(!recipient_matches(
            "https://idp.example/realms/a",
            "https://idp.example/realms/ab"
        ));
        assert!(recipient_matches("researcher-42", "researcher-42"));
        assert!(!recipient_matches("researcher-4", "researcher-42"));
        assert!(!recipient_matches("", "https://who.int"));
    }
}
