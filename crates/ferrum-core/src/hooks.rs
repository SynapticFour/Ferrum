// SPDX-License-Identifier: Apache-2.0
//! Hook traits standard crates call and extensions implement (ADR-043).
//!
//! A standard crate (for example `ferrum-drs`) calls the hooks it is given and
//! knows nothing about who implements them. With no hooks registered it behaves
//! as its specification alone. Cross-standard features (Beacon indexing of new
//! VCF objects, Outbreak Mode, residency audit, …) live in their own code and
//! plug in here, so the standard crate does not depend on them.
//!
//! Keep this module small: a hook is added when a standard crate needs it, not
//! in advance.

use async_trait::async_trait;
use std::sync::Arc;

/// A data object was created (by ingest, upload or registration).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectCreated {
    pub object_id: String,
    pub name: Option<String>,
    pub mime_type: Option<String>,
}

/// Reacts to object lifecycle events. Called after the object is committed;
/// implementations run their own work (spawn it if it is slow) and must not
/// fail the request that created the object.
#[async_trait]
pub trait ObjectEvents: Send + Sync {
    async fn object_created(&self, event: &ObjectCreated);
}

/// Registered object-event hooks, called in order.
#[derive(Clone, Default)]
pub struct ObjectEventHooks(Vec<Arc<dyn ObjectEvents>>);

impl ObjectEventHooks {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, hook: Arc<dyn ObjectEvents>) -> Self {
        self.0.push(hook);
        self
    }

    pub fn push(&mut self, hook: Arc<dyn ObjectEvents>) {
        self.0.push(hook);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub async fn object_created(&self, event: &ObjectCreated) {
        for hook in &self.0 {
            hook.object_created(event).await;
        }
    }
}

impl std::fmt::Debug for ObjectEventHooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ObjectEventHooks({} registered)", self.0.len())
    }
}

/// What a requester wants from an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectAccess {
    /// Object metadata (`GET /objects/{id}`, bundle contents, catalog).
    Metadata,
    /// Object bytes (`/access/*`, stream, view).
    Bytes,
}

/// May `auth` read `object_id`?
#[derive(Debug, Clone, Copy)]
pub struct ReadRequest<'a> {
    pub object_id: &'a str,
    pub access: ObjectAccess,
    pub auth: Option<&'a crate::AuthClaims>,
    /// Federated ADS base URL for dataset checks (today always `None`, see `federated_ads_base`).
    pub federated_ads_base: Option<&'a str>,
}

/// May `auth` create an object bound to `workspace_id`?
#[derive(Debug, Clone, Copy)]
pub struct CreateRequest<'a> {
    pub workspace_id: Option<&'a str>,
    pub auth: Option<&'a crate::AuthClaims>,
}

/// Why a policy refused, or that it could not decide.
#[derive(Debug)]
pub enum AccessDenied {
    /// No bearer token where one is required (401). Audited as `missing_bearer`.
    MissingBearer(String),
    /// Refused (403). `subject` is what the denial audit records.
    Forbidden {
        message: String,
        subject: Option<String>,
    },
    /// The check itself failed (database, upstream service): 500.
    Internal(anyhow::Error),
}

impl AccessDenied {
    /// 403 that the audit records without a subject.
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::Forbidden {
            message: message.into(),
            subject: None,
        }
    }

    /// 403 that the audit records with the requester's subject.
    pub fn forbidden_for(claims: &crate::AuthClaims, message: impl Into<String>) -> Self {
        Self::Forbidden {
            message: message.into(),
            subject: claims.sub().map(str::to_string),
        }
    }

    pub fn internal(e: impl Into<anyhow::Error>) -> Self {
        Self::Internal(e.into())
    }
}

/// Restricts who may read or create objects (workspaces, dataset grants,
/// Outbreak Mode, consent, …). Each policy only refuses; a request passes when
/// every registered policy lets it pass. Both checks default to "no objection".
#[async_trait]
pub trait AccessPolicy: Send + Sync {
    async fn check_read(&self, _req: &ReadRequest<'_>) -> Result<(), AccessDenied> {
        Ok(())
    }

    async fn check_create(&self, _req: &CreateRequest<'_>) -> Result<(), AccessDenied> {
        Ok(())
    }

    /// The team a new object of this caller belongs to, recorded with the object
    /// (owner isolation). `None`: this policy has no notion of teams.
    fn owner_team(&self, _claims: &crate::AuthClaims) -> Option<String> {
        None
    }
}

/// Registered access policies, checked in order; the first refusal wins.
#[derive(Clone, Default)]
pub struct AccessPolicies(Vec<Arc<dyn AccessPolicy>>);

impl AccessPolicies {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, policy: Arc<dyn AccessPolicy>) -> Self {
        self.0.push(policy);
        self
    }

    pub fn push(&mut self, policy: Arc<dyn AccessPolicy>) {
        self.0.push(policy);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub async fn check_read(&self, req: &ReadRequest<'_>) -> Result<(), AccessDenied> {
        for policy in &self.0 {
            policy.check_read(req).await?;
        }
        Ok(())
    }

    pub async fn check_create(&self, req: &CreateRequest<'_>) -> Result<(), AccessDenied> {
        for policy in &self.0 {
            policy.check_create(req).await?;
        }
        Ok(())
    }

    /// The first team a registered policy derives for this caller.
    pub fn owner_team(&self, claims: &crate::AuthClaims) -> Option<String> {
        self.0.iter().find_map(|p| p.owner_team(claims))
    }
}

impl std::fmt::Debug for AccessPolicies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AccessPolicies({} registered)", self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Recorder(Mutex<Vec<String>>);

    #[async_trait]
    impl ObjectEvents for Recorder {
        async fn object_created(&self, event: &ObjectCreated) {
            self.0.lock().unwrap().push(event.object_id.clone());
        }
    }

    struct Deny;

    #[async_trait]
    impl AccessPolicy for Deny {
        async fn check_read(&self, _req: &ReadRequest<'_>) -> Result<(), AccessDenied> {
            Err(AccessDenied::forbidden("no"))
        }
    }

    struct Pass;

    #[async_trait]
    impl AccessPolicy for Pass {}

    #[tokio::test]
    async fn access_policies_pass_when_none_registered_and_first_refusal_wins() {
        let read = ReadRequest {
            object_id: "o1",
            access: ObjectAccess::Bytes,
            auth: None,
            federated_ads_base: None,
        };
        let create = CreateRequest {
            workspace_id: Some("ws"),
            auth: None,
        };
        assert!(AccessPolicies::new().check_read(&read).await.is_ok());
        let p = AccessPolicies::new()
            .with(Arc::new(Pass))
            .with(Arc::new(Deny));
        assert!(matches!(
            p.check_read(&read).await,
            Err(AccessDenied::Forbidden { ref message, subject: None }) if message == "no"
        ));
        assert!(p.check_create(&create).await.is_ok());
    }

    #[tokio::test]
    async fn hooks_are_called_in_order_and_empty_is_a_no_op() {
        let ev = ObjectCreated {
            object_id: "o1".into(),
            name: Some("a.vcf".into()),
            mime_type: None,
        };
        ObjectEventHooks::new().object_created(&ev).await;

        let a = Arc::new(Recorder(Mutex::new(vec![])));
        let b = Arc::new(Recorder(Mutex::new(vec![])));
        let hooks = ObjectEventHooks::new().with(a.clone()).with(b.clone());
        hooks.object_created(&ev).await;
        assert_eq!(*a.0.lock().unwrap(), vec!["o1".to_string()]);
        assert_eq!(*b.0.lock().unwrap(), vec!["o1".to_string()]);
    }
}
