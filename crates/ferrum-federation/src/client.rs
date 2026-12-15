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

    /// Fan out a Beacon g_variants query envelope to configured peers.
    pub async fn query_peers(&self, envelope: &Value) -> Vec<PeerQueryResult> {
        if !self.is_enabled() {
            return Vec::new();
        }
        if self.runtime.fan_out_parallel {
            let mut handles = Vec::new();
            for peer in &self.runtime.peers {
                let peer = peer.clone();
                let envelope = envelope.clone();
                let http = self.http.clone();
                let limiter = Arc::clone(&self.rate_limiter);
                handles.push(tokio::spawn(async move {
                    query_one_peer(&http, &limiter, &peer, &envelope).await
                }));
            }
            let mut results = Vec::new();
            for h in handles {
                if let Ok(r) = h.await {
                    results.push(r);
                }
            }
            results
        } else {
            let mut results = Vec::new();
            for peer in &self.runtime.peers {
                results.push(query_one_peer(&self.http, &self.rate_limiter, peer, envelope).await);
            }
            results
        }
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
) -> PeerQueryResult {
    if !limiter.allow(&peer.name) {
        return PeerQueryResult {
            peer_name: peer.name.clone(),
            exists: None,
            count: None,
            error: Some("rate limit exceeded".into()),
        };
    }
    // Beacon v2 POST goes to the entry-type path. Peers before ADR-042 only answer the
    // older `g_variants/query`; fall back to it on 404/405 during the migration release.
    let timeout = Duration::from_millis(peer.timeout_ms.max(100));
    let send = |path: &str| {
        let url = peer
            .beacon_endpoint
            .join(path)
            .unwrap_or_else(|_| peer.beacon_endpoint.clone());
        let mut req = http.post(url).json(envelope).timeout(timeout);
        if let Some(ref token) = peer.service_token {
            req = req.bearer_auth(token);
        }
        req.send()
    };
    let mut result = send("g_variants").await;
    if matches!(&result, Ok(r) if r.status() == reqwest::StatusCode::NOT_FOUND
        || r.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED)
    {
        result = send("g_variants/query").await;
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
                }
            }
            Err(e) => PeerQueryResult {
                peer_name: peer.name.clone(),
                exists: None,
                count: None,
                error: Some(format!("invalid JSON: {e}")),
            },
        },
        Ok(resp) => PeerQueryResult {
            peer_name: peer.name.clone(),
            exists: None,
            count: None,
            error: Some(format!("HTTP {}", resp.status())),
        },
        Err(e) => PeerQueryResult {
            peer_name: peer.name.clone(),
            exists: None,
            count: None,
            error: Some(e.to_string()),
        },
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
    filters
}

/// Build a minimal Beacon query envelope for federation fan-out.
///
/// Pathogen constraints go out as Beacon v2 `filters`. During the ADR-042 migration
/// release they are also sent in the old `requestParameters` fields so peers that have
/// not upgraded yet still answer; the next release sends filters only.
pub fn query_envelope_from_params(params: &BeaconQueryParams) -> Value {
    json!({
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
                "organism": params.organism,
                "amrGene": params.amr_gene,
                "serotype": params.serotype,
                "minQscore": params.min_qscore,
            }
        }
    })
}

#[derive(Debug, Clone, Default)]
pub struct BeaconQueryParams {
    pub assembly_id: Option<String>,
    pub reference_name: Option<String>,
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub reference_bases: Option<String>,
    pub alternate_bases: Option<String>,
    pub granularity: Option<String>,
    pub organism: Option<String>,
    pub amr_gene: Option<String>,
    pub serotype: Option<String>,
    pub min_qscore: Option<f32>,
}

#[cfg(test)]
mod pathogen_filter_tests {
    use super::*;

    #[test]
    fn envelope_carries_spec_filters_and_legacy_fields() {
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
        assert_eq!(
            env["query"]["requestParameters"]["organism"],
            "NCBITaxon:666"
        );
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
