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
