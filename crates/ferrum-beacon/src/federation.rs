// SPDX-License-Identifier: Apache-2.0
//! Federated Beacon query helpers.

use crate::handlers::{AppState, VariantQueryResponse, BEACON_RESPONSE_META_SCHEMA};
use ferrum_federation::{query_envelope_from_params, BeaconQueryParams};
use serde_json::{json, Value};

pub async fn maybe_federate_get(
    state: &AppState,
    params: BeaconQueryParams,
    federate: bool,
    local_exists: Option<bool>,
    local_count: Option<i64>,
    requester: Option<&str>,
) -> VariantQueryResponse {
    let mut meta = json!({
        "$schema": BEACON_RESPONSE_META_SCHEMA,
        "beaconId": "org.ga4gh.ferrum.beacon",
        "apiVersion": "v2.0.0",
        "requestedSchemas": [],
        "returnedGranularity": if local_count.is_some() { "count" } else { "boolean" },
        "returnedSchemas": [],
        "receivedRequestSummary": {
            "apiVersion": "v2.0.0",
            "requestedSchemas": [],
            "pagination": { "skip": 0, "limit": 0 },
            "requestedGranularity": if local_count.is_some() { "count" } else { "boolean" }
        }
    });
    if !federate {
        return VariantQueryResponse::from_parts(meta, local_exists, local_count);
    }
    let Some(ref federation) = state.federation else {
        return VariantQueryResponse::from_parts(meta, local_exists, local_count);
    };
    if !federation.is_enabled() {
        return VariantQueryResponse::from_parts(meta, local_exists, local_count);
    }

    let envelope = query_envelope_from_params(&params);
    let peer_results = federation.query_peers(&envelope).await;

    if let Some(ref audit) = state.residency_audit {
        for pr in &peer_results {
            if pr.error.is_none() {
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
    }

    let (exists, count, warnings) = federation.aggregate(local_exists, local_count, &peer_results);

    // Beacon v2 `meta` has no place for these; they go to `info.federation`. The copies in
    // `meta` stay for one release (ADR-042).
    let mut federation_info = serde_json::Map::new();
    if !warnings.is_empty() {
        meta["warnings"] = json!(warnings);
        federation_info.insert("warnings".into(), json!(warnings));
    }
    if federation.runtime().aggregate_strategy == ferrum_core::AggregateStrategy::LocalFirst {
        let peer_payload: Vec<Value> = peer_results
            .iter()
            .map(|p| {
                json!({
                    "peer": p.peer_name,
                    "exists": p.exists,
                    "count": p.count,
                    "error": p.error,
                })
            })
            .collect();
        meta["peerResults"] = json!(peer_payload);
        federation_info.insert("peerResults".into(), json!(peer_payload));
    }

    let mut resp = VariantQueryResponse::from_parts(meta, exists, count);
    if !federation_info.is_empty() {
        resp.info_mut()
            .insert("federation".into(), Value::Object(federation_info));
    }
    resp
}
