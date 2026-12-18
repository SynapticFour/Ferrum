// SPDX-License-Identifier: Apache-2.0
//! Federated Beacon query helpers.

use crate::handlers::{AppState, VariantQueryResponse, BEACON_RESPONSE_META_SCHEMA};
use ferrum_core::BeaconQueryParams;
use serde_json::{json, Value};

pub async fn maybe_federate_get(
    state: &AppState,
    params: BeaconQueryParams,
    federate: bool,
    local_exists: Option<bool>,
    local_count: Option<i64>,
    requester: Option<&str>,
) -> VariantQueryResponse {
    let meta = json!({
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
    let local = || VariantQueryResponse::from_parts(meta.clone(), local_exists, local_count);
    if !federate {
        return local();
    }
    let Some(ref federation) = state.federation else {
        return local();
    };
    let Some(answer) = federation
        .federate(&params, local_exists, local_count, requester)
        .await
    else {
        return local();
    };
    let mut resp = VariantQueryResponse::from_parts(meta, answer.exists, answer.count);
    if !answer.info.is_empty() {
        resp.info_mut()
            .insert("federation".into(), Value::Object(answer.info));
    }
    resp
}
