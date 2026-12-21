// SPDX-License-Identifier: Apache-2.0
//! [`ferrum_core::BeaconFederation`] for Beacon: fans a `g_variants` query out to the
//! configured peers (ADR-014) and merges their answers with the local one.

use crate::client::FederationClient;
use async_trait::async_trait;
use ferrum_core::{AuditSink, BeaconFederation, BeaconQueryParams, FederatedBeaconAnswer};
use serde_json::{json, Value};
use std::sync::Arc;

/// The hook the gateway registers with Beacon when federation is configured.
pub struct BeaconPeerFederation {
    client: Arc<FederationClient>,
    residency_audit: Option<Arc<dyn AuditSink>>,
}

impl BeaconPeerFederation {
    pub fn new(client: Arc<FederationClient>, residency_audit: Option<Arc<dyn AuditSink>>) -> Self {
        Self {
            client,
            residency_audit,
        }
    }
}

#[async_trait]
impl BeaconFederation for BeaconPeerFederation {
    async fn federate(
        &self,
        query: &BeaconQueryParams,
        local_exists: Option<bool>,
        local_count: Option<i64>,
        requester: Option<&str>,
    ) -> Option<FederatedBeaconAnswer> {
        if !self.client.is_enabled() {
            return None;
        }
        let peer_results = self.client.query_peers_for(query).await;

        if let Some(ref audit) = self.residency_audit {
            for pr in peer_results
                .iter()
                .filter(|p| p.error.is_none() && p.skipped.is_none())
            {
                audit
                    .append_warn(
                        "peer_query_sent",
                        None,
                        requester,
                        Some(&pr.peer_name),
                        false,
                        None,
                    )
                    .await;
            }
        }

        let (exists, count, warnings) =
            self.client
                .aggregate(local_exists, local_count, &peer_results);

        // Beacon v2 `meta` has no place for these; they go to `info.federation` (G7).
        let mut info = serde_json::Map::new();
        if !warnings.is_empty() {
            info.insert("warnings".into(), json!(warnings));
        }
        // Each peer's own answer, under every strategy, so a client can show where the
        // hits came from (a peer's answer is what that peer's Beacon returns anyway).
        let peers: Vec<Value> = peer_results
            .iter()
            .map(|p| {
                json!({
                    "peer": p.peer_name,
                    "exists": p.exists,
                    "count": p.count,
                    "error": p.error,
                    "skipped": p.skipped,
                })
            })
            .collect();
        info.insert("peerResults".into(), json!(peers));
        info.insert(
            "local".into(),
            json!({ "exists": local_exists, "count": local_count }),
        );
        Some(FederatedBeaconAnswer {
            exists,
            count,
            info,
        })
    }
}
