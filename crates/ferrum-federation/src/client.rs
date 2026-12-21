// SPDX-License-Identifier: Apache-2.0
//! Federated Beacon query fan-out.

use crate::rate_limit::PeerRateLimiter;
use crate::types::{FederationRuntime, PeerQueryResult};
use ferrum_core::config::AggregateStrategy;
use reqwest::Client;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

pub struct FederationClient {
    runtime: FederationRuntime,
    http: Client,
    rate_limiter: Arc<PeerRateLimiter>,
}

impl FederationClient {
    pub fn new(runtime: FederationRuntime) -> Self {
        let budget = runtime.peer_requests_per_minute;
        Self {
            runtime,
            http: Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .expect("reqwest client"),
            rate_limiter: Arc::new(PeerRateLimiter::new(budget)),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.runtime.enabled && !self.runtime.peers.is_empty()
    }

    pub fn runtime(&self) -> &FederationRuntime {
        &self.runtime
    }

    /// Fan out a Beacon g_variants query envelope to configured peers, as given.
    pub async fn query_peers(&self, envelope: &Value) -> Vec<PeerQueryResult> {
        self.fan_out(envelope, None, false).await
    }

    /// Fan out a Beacon `g_variants` query: the Beacon v2 envelope (`start`/`end` as
    /// arrays), with a one-release fallback to the pre-v0.5.8 Ferrum envelope for peers
    /// that refuse it. Peers with `forward_filters = false` skip queries with filters.
    pub async fn query_peers_for(&self, params: &BeaconQueryParams) -> Vec<PeerQueryResult> {
        let envelope = query_envelope_from_params(params);
        let legacy = legacy_envelope_from_params(params);
        let has_filters = !pathogen_filters(params).is_empty();
        self.fan_out(&envelope, legacy.as_ref(), has_filters).await
    }

    async fn fan_out(
        &self,
        envelope: &Value,
        legacy: Option<&Value>,
        has_filters: bool,
    ) -> Vec<PeerQueryResult> {
        if !self.is_enabled() {
            return Vec::new();
        }
        let mut results = Vec::new();
        let mut asked = Vec::new();
        for peer in &self.runtime.peers {
            if has_filters && !peer.forward_filters {
                results.push(PeerQueryResult::skipped(
                    &peer.name,
                    "this peer takes no filtered queries (forward_filters = false)",
                ));
            } else {
                asked.push(peer.clone());
            }
        }
        if self.runtime.fan_out_parallel {
            let mut handles = Vec::new();
            for peer in asked {
                let envelope = envelope.clone();
                let legacy = legacy.cloned();
                let http = self.http.clone();
                let limiter = Arc::clone(&self.rate_limiter);
                handles.push(tokio::spawn(async move {
                    query_one_peer(&http, &limiter, &peer, &envelope, legacy.as_ref()).await
                }));
            }
            for h in handles {
                if let Ok(r) = h.await {
                    results.push(r);
                }
            }
        } else {
            for peer in &asked {
                results.push(
                    query_one_peer(&self.http, &self.rate_limiter, peer, envelope, legacy).await,
                );
            }
        }
        results
    }

    pub fn aggregate(
        &self,
        local_exists: Option<bool>,
        local_count: Option<i64>,
        peer_results: &[PeerQueryResult],
    ) -> (Option<bool>, Option<i64>, Vec<String>) {
        let mut warnings = Vec::new();
        for pr in peer_results {
            if let Some(ref err) = pr.error {
                warnings.push(format!("peer '{}' unavailable: {}", pr.peer_name, err));
            }
        }
        let peer_exists: Vec<bool> = peer_results
            .iter()
            .filter(|p| p.error.is_none())
            .filter_map(|p| p.exists)
            .collect();
        let peer_counts: Vec<i64> = peer_results
            .iter()
            .filter(|p| p.error.is_none())
            .filter_map(|p| p.count)
            .collect();

        let exists = match self.runtime.aggregate_strategy {
            AggregateStrategy::Union => {
                // With requestedGranularity=count a node may report only a count.
                // A positive count from any responder means the variant exists.
                let local = local_exists.unwrap_or(false) || local_count.is_some_and(|c| c > 0);
                let any_peer = peer_exists.iter().any(|&e| e) || peer_counts.iter().any(|&c| c > 0);
                Some(local || any_peer)
            }
            AggregateStrategy::Intersection => {
                let local = local_exists.unwrap_or(false);
                if peer_exists.is_empty() {
                    Some(local)
                } else {
                    Some(local && peer_exists.iter().all(|&e| e))
                }
            }
            AggregateStrategy::LocalFirst => local_exists,
        };

        let count = match self.runtime.aggregate_strategy {
            AggregateStrategy::Union => {
                let lc = local_count.unwrap_or(0);
                let pc: i64 = peer_counts.iter().sum();
                if local_count.is_some() || !peer_counts.is_empty() {
                    Some(lc + pc)
                } else {
                    None
                }
            }
            AggregateStrategy::Intersection => {
                if peer_counts.is_empty() {
                    local_count
                } else {
                    let mut min = local_count.unwrap_or(i64::MAX);
                    for c in peer_counts {
                        min = min.min(c);
                    }
                    Some(min)
                }
            }
            AggregateStrategy::LocalFirst => local_count,
        };

        (exists, count, warnings)
    }
}

async fn query_one_peer(
    http: &Client,
    limiter: &PeerRateLimiter,
    peer: &crate::types::FerrumPeer,
    envelope: &Value,
    legacy: Option<&Value>,
) -> PeerQueryResult {
    if !limiter.allow(&peer.name) {
        return PeerQueryResult::failed(&peer.name, "rate limit exceeded");
    }
    // Beacon v2 POST goes to the entry-type path. Peers before ADR-042 only answer the
    // older `g_variants/query`; fall back to it on 404/405 during the migration release.
    let timeout = Duration::from_millis(peer.timeout_ms.max(100));
    let send = |path: &'static str, body: &Value| {
        let url = peer
            .beacon_endpoint
            .join(path)
            .unwrap_or_else(|_| peer.beacon_endpoint.clone());
        let mut req = http.post(url).json(body).timeout(timeout);
        if let Some(ref token) = peer.service_token {
            req = req.bearer_auth(token);
        }
        req.send()
    };
    let mut path = "g_variants";
    let mut result = send(path, envelope).await;
    if matches!(&result, Ok(r) if r.status() == reqwest::StatusCode::NOT_FOUND
        || r.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED)
    {
        path = "g_variants/query";
        result = send(path, envelope).await;
    }
    // Ferrum before v0.5.8 refuses `start`/`end` arrays (400/422); ask once more in its
    // old shape. Only offered when the query has no bracket and no variantType, which
    // that shape cannot carry.
    if let Some(legacy) = legacy {
        if matches!(&result, Ok(r) if r.status() == reqwest::StatusCode::BAD_REQUEST
            || r.status() == reqwest::StatusCode::UNPROCESSABLE_ENTITY)
        {
            result = send(path, legacy).await;
        }
    }
    match result {
        Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
            Ok(body) => {
                // Beacon v2 summary first; `response.*` is the older Ferrum shape.
                let exists = body
                    .pointer("/responseSummary/exists")
                    .and_then(|v| v.as_bool())
                    .or_else(|| body.pointer("/response/exists").and_then(|v| v.as_bool()));
                let count = body
                    .pointer("/responseSummary/numTotalResults")
                    .and_then(|v| v.as_i64())
                    .or_else(|| body.pointer("/response/count").and_then(|v| v.as_i64()));
                PeerQueryResult {
                    peer_name: peer.name.clone(),
                    exists,
                    count,
                    error: None,
                    skipped: None,
                }
            }
            Err(e) => PeerQueryResult::failed(&peer.name, format!("invalid JSON: {e}")),
        },
        Ok(resp) => PeerQueryResult::failed(&peer.name, format!("HTTP {}", resp.status())),
        Err(e) => PeerQueryResult::failed(&peer.name, e.to_string()),
    }
}

/// Beacon v2 filters for the pathogen constraints (ADR-042): `NCBITaxon:<id>` as an
/// ontology filter, names and gene symbols as alphanumeric filters.
pub fn pathogen_filters(params: &BeaconQueryParams) -> Vec<Value> {
    let mut filters = Vec::new();
    if let Some(org) = params.organism.as_deref() {
        match ferrum_core::OrganismFilter::parse(org) {
            Some(ferrum_core::OrganismFilter::Taxon(t)) => {
                filters.push(json!({ "id": format!("NCBITaxon:{t}") }))
            }
            Some(ferrum_core::OrganismFilter::Name(n)) => {
                filters.push(json!({ "id": "organism", "operator": "=", "value": n }))
            }
            None => {}
        }
    }
    if let Some(g) = params.amr_gene.as_deref() {
        filters.push(json!({ "id": "amrGene", "operator": "=", "value": g }));
    }
    if let Some(s) = params.serotype.as_deref() {
        filters.push(json!({ "id": "serotype", "operator": "=", "value": s }));
    }
    if let Some(q) = params.min_qscore {
        filters.push(json!({ "id": "qScore", "operator": ">=", "value": q }));
    }
    // Sample metadata (F1). A peer older than v0.5.5 refuses these filters: that shows as a
    // peer error, never as an unfiltered count.
    if let Some(d) = params.collection_date_from.as_deref() {
        filters.push(json!({ "id": "collectionDate", "operator": ">=", "value": d }));
    }
    if let Some(d) = params.collection_date_to.as_deref() {
        filters.push(json!({ "id": "collectionDate", "operator": "<=", "value": d }));
    }
    if let Some(c) = params.country.as_deref() {
        filters.push(json!({ "id": "country", "operator": "=", "value": c }));
    }
    if let Some(h) = params.host.as_deref() {
        filters.push(json!({ "id": "host", "operator": "=", "value": h }));
    }
    if let Some(t) = params.sample_type.as_deref() {
        filters.push(json!({ "id": "sampleType", "operator": "=", "value": t }));
    }
    filters
}

/// Build a minimal Beacon query envelope for federation fan-out.
///
/// Pathogen constraints go out as Beacon v2 `filters` only. v0.4.x also sent them in
/// the old `requestParameters` fields for peers older than v0.4.0; v0.5.0 dropped that (G7).
///
/// `start` and `end` are arrays of one or two integers, as Beacon v2
/// `genomicVariations/requestParameters` defines them (v0.5.8; before, Ferrum sent single
/// integers, which other Beacons such as bycon refuse). Unset parameters are left out.
pub fn query_envelope_from_params(params: &BeaconQueryParams) -> Value {
    let mut rp = serde_json::Map::new();
    let mut put = |k: &str, v: Value| {
        if !v.is_null() {
            rp.insert(k.into(), v);
        }
    };
    put("assemblyId", json!(params.assembly_id));
    put("referenceName", json!(params.reference_name));
    put("start", coordinate_array(params.start, params.start_max));
    put("end", coordinate_array(params.end, params.end_max));
    put("referenceBases", json!(params.reference_bases));
    put("alternateBases", json!(params.alternate_bases));
    put("variantType", json!(params.variant_type));
    put("requestedGranularity", json!(params.granularity));
    let mut query = serde_json::Map::new();
    query.insert("filters".into(), json!(pathogen_filters(params)));
    query.insert("requestParameters".into(), Value::Object(rp));
    if let Some(ref g) = params.granularity {
        query.insert("requestedGranularity".into(), json!(g));
    }
    json!({ "meta": { "apiVersion": "v2.0.0" }, "query": Value::Object(query) })
}

fn coordinate_array(first: Option<i64>, second: Option<i64>) -> Value {
    match (first, second) {
        (Some(a), Some(b)) => json!([a, b]),
        (Some(a), None) => json!([a]),
        _ => Value::Null,
    }
}

/// The envelope Ferrum sent before v0.5.8 (single-integer `start`/`end`), for peers that
/// still expect it. `None` when the query needs a bracket or `variantType`.
pub fn legacy_envelope_from_params(params: &BeaconQueryParams) -> Option<Value> {
    if params.start_max.is_some() || params.end_max.is_some() || params.variant_type.is_some() {
        return None;
    }
    Some(json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": {
            "filters": pathogen_filters(params),
            "requestParameters": {
                "assemblyId": params.assembly_id,
                "referenceName": params.reference_name,
                "start": params.start,
                "end": params.end,
                "referenceBases": params.reference_bases,
                "alternateBases": params.alternate_bases,
                "requestedGranularity": params.granularity,
            }
        }
    }))
}

/// Moved to `ferrum-core` (a Beacon hook type, ADR-043); re-exported here.
pub use ferrum_core::BeaconQueryParams;

#[cfg(test)]
mod pathogen_filter_tests {
    use super::*;

    #[test]
    fn envelope_carries_spec_filters_only() {
        let params = BeaconQueryParams {
            organism: Some("NCBITaxon:666".into()),
            amr_gene: Some("blaNDM-1".into()),
            min_qscore: Some(12.0),
            ..Default::default()
        };
        let env = query_envelope_from_params(&params);
        let filters = env["query"]["filters"].as_array().unwrap();
        assert_eq!(filters[0]["id"], "NCBITaxon:666");
        assert_eq!(filters[1]["id"], "amrGene");
        assert_eq!(filters[1]["operator"], "=");
        assert_eq!(filters[2]["operator"], ">=");
        for old in ["organism", "amrGene", "serotype", "minQscore"] {
            assert!(
                env["query"]["requestParameters"].get(old).is_none(),
                "{old}"
            );
        }
    }

    #[test]
    fn sample_metadata_goes_out_as_filters() {
        let params = BeaconQueryParams {
            collection_date_from: Some("2024-01-01".into()),
            collection_date_to: Some("2024-06-30".into()),
            country: Some("KE".into()),
            host: Some("NCBITaxon:9606".into()),
            sample_type: Some("stool".into()),
            ..Default::default()
        };
        let f = pathogen_filters(&params);
        let ids: Vec<(&str, &str)> = f
            .iter()
            .map(|v| (v["id"].as_str().unwrap(), v["operator"].as_str().unwrap()))
            .collect();
        assert_eq!(
            ids,
            [
                ("collectionDate", ">="),
                ("collectionDate", "<="),
                ("country", "="),
                ("host", "="),
                ("sampleType", "=")
            ]
        );
        assert_eq!(f[0]["value"], "2024-01-01");
        assert_eq!(f[3]["value"], "NCBITaxon:9606");
    }

    #[test]
    fn organism_name_becomes_alphanumeric_filter() {
        let params = BeaconQueryParams {
            organism: Some("Vibrio_cholerae".into()),
            ..Default::default()
        };
        let f = pathogen_filters(&params);
        assert_eq!(f[0]["id"], "organism");
        assert_eq!(f[0]["value"], "Vibrio cholerae");
    }
}
