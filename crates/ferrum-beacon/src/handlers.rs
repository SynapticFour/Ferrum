// SPDX-License-Identifier: Apache-2.0
//! Beacon v2 handlers.

use crate::error::{BeaconError, Result};
use crate::repo::{AccessLevel, BeaconRepo, BeaconViewer, DatasetAccess};
use axum::extract::{Extension, Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use utoipa::ToSchema;

/// GA4GH Beacon v2 response meta schema URL.
pub const BEACON_RESPONSE_META_SCHEMA: &str =
    "https://raw.githubusercontent.com/ga4gh-beacon/beacon-v2/main/framework/json/schemas/beaconResponseMeta.json";

fn beacon_meta_base() -> serde_json::Value {
    serde_json::json!({
        "$schema": BEACON_RESPONSE_META_SCHEMA,
        "beaconId": "org.ga4gh.ferrum.beacon",
        "requestedSchemas": [],
        "apiVersion": "v2.0.0",
        "returnedGranularity": "boolean",
        "returnedSchemas": [],
        "receivedRequestSummary": {
            "apiVersion": "v2.0.0",
            "requestedSchemas": [],
            "pagination": { "skip": 0, "limit": 0 },
            "requestedGranularity": "boolean"
        }
    })
}

fn beacon_meta_for_granularity(granularity: VariantGranularity) -> serde_json::Value {
    let g = match granularity {
        VariantGranularity::Boolean => "boolean",
        VariantGranularity::Count => "count",
    };
    let mut meta = beacon_meta_base();
    meta["returnedGranularity"] = serde_json::json!(g);
    meta["receivedRequestSummary"]["requestedGranularity"] = serde_json::json!(g);
    meta
}

pub struct AppState {
    pub repo: Arc<BeaconRepo>,
    /// Outbreak Mode emergency access (ferrum-outbreak).
    pub outbreak: Option<Arc<dyn ferrum_core::EmergencyAccess>>,
    /// Peer fan-out for `GET /api/v1/beacon/federated/g_variants` (ferrum-federation).
    pub federation: Option<Arc<dyn ferrum_core::BeaconFederation>>,
    /// Data-residency audit (ferrum-audit).
    pub residency_audit: Option<Arc<dyn ferrum_core::AuditSink>>,
    /// `info.referenceGenome` (ferrum-reference).
    pub reference: Option<Arc<dyn ferrum_core::ReferenceLookup>>,
    /// This node tells callers who are not signed in nothing beyond public datasets
    /// (`auth.anonymous_read` is not `all`): annotations without a dataset need a sign-in.
    pub anonymous_closed: bool,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct BeaconFilter {
    pub id: String,
    /// Beacon v2 alphanumeric filter operator (`=`, `>=`, …).
    #[serde(default)]
    pub operator: Option<String>,
    /// Beacon v2 alphanumeric filter value (text or number).
    #[serde(default)]
    pub value: Option<serde_json::Value>,
    /// Beacon v2 ontology filter option; accepted, no hierarchy is stored to expand.
    #[serde(rename = "includeDescendantTerms", default)]
    pub include_descendant_terms: Option<bool>,
}

impl BeaconFilter {
    pub fn with_id(id: &str) -> Self {
        Self {
            id: id.to_string(),
            ..Self::default()
        }
    }
}

/// Beacon v2 encodes OR in `query.filters` as nested arrays.
///
/// A filter item can be either:
/// - `{ "id": "..." }` (single filter)
/// - `[{ "id": "..." }, { "id": "..." }]` (OR group; any of the nested filters)
#[derive(Debug, Deserialize, Clone)]
#[serde(untagged)]
pub enum BeaconFilterExpr {
    Single(BeaconFilter),
    OrGroup(Vec<BeaconFilter>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VariantGranularity {
    Boolean,
    Count,
}

fn parse_granularity(granularity: Option<&str>) -> Result<VariantGranularity> {
    let g = granularity
        .map(|s| s.trim().to_lowercase())
        .unwrap_or_else(|| "boolean".to_string());

    match g.as_str() {
        "boolean" => Ok(VariantGranularity::Boolean),
        "count" => Ok(VariantGranularity::Count),
        "record" => Err(crate::error::BeaconError::Validation(
            "record granularity is not supported".into(),
        )),
        other => Err(crate::error::BeaconError::Validation(format!(
            "invalid granularity '{other}' (expected boolean|count|record)"
        ))),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct VariantQueryRequest {
    pub assembly_id: Option<String>,
    pub reference_name: Option<String>,
    pub start: Option<i64>,
    pub end: Option<i64>,
    /// Second value of a bracket `start` (Beacon v2 `start: [from, to]`).
    #[serde(default)]
    pub start_max: Option<i64>,
    /// Second value of a bracket `end`.
    #[serde(default)]
    pub end_max: Option<i64>,
    /// Beacon v2 `variantType`.
    #[serde(default)]
    pub variant_type: Option<String>,
    /// Beacon v2 query: referenceBases for exact match (HelixTest uses it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_bases: Option<String>,
    /// Beacon v2 query: alternateBases for exact match (HelixTest uses it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alternate_bases: Option<String>,
    /// Beacon v2 granularity selector.
    /// Supported here: `boolean` and `count`.
    /// `record` is rejected (Ferrum Beacon currently does not serve records).
    pub granularity: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VariantQueryResponse {
    pub meta: serde_json::Value,
    /// Official Beacon v2 boolean/count summary (`responseSummary.exists`,
    /// `responseSummary.numTotalResults`).
    #[serde(rename = "responseSummary")]
    pub response_summary: BeaconBooleanSummary,
    /// Beacon v2 `info` extension object (e.g. `referenceGenome`, `federation`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub info: Option<serde_json::Value>,
    /// Local result as computed (exists may be unknown). Not serialized: v0.4.x also sent
    /// it as `response.exists` / `response.count`; since v0.5.0 only `responseSummary` (G7).
    #[serde(skip)]
    pub response: VariantQueryResult,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BeaconBooleanSummary {
    pub exists: bool,
    #[serde(rename = "numTotalResults", skip_serializing_if = "Option::is_none")]
    pub num_total_results: Option<i64>,
}

impl VariantQueryResponse {
    pub fn from_parts(meta: serde_json::Value, exists: Option<bool>, count: Option<i64>) -> Self {
        Self {
            meta,
            response_summary: BeaconBooleanSummary {
                exists: exists.unwrap_or(count.unwrap_or(0) > 0),
                num_total_results: count,
            },
            info: None,
            response: VariantQueryResult { exists, count },
        }
    }

    pub(crate) fn info_mut(&mut self) -> &mut serde_json::Map<String, serde_json::Value> {
        let info = self
            .info
            .get_or_insert_with(|| serde_json::Value::Object(Default::default()));
        if !info.is_object() {
            *info = serde_json::Value::Object(Default::default());
        }
        info.as_object_mut().expect("object")
    }

    pub fn into_json_response(self) -> Response {
        Json(self).into_response()
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VariantQueryResult {
    pub exists: Option<bool>,
    pub count: Option<i64>,
}

// Learned from HelixTest: Beacon v2 `/query` payload is wrapped.
// HelixTest sends:
// { "meta": { "apiVersion": "v2.0.0" }, "query": { "requestParameters": {...} } }
// Beacon v2 `beaconRequestBody`: `query` and everything in it is optional, and
// `requestedGranularity` belongs to `query` (Ferrum also reads it from `requestParameters`).
#[derive(Debug, Deserialize)]
pub struct BeaconQueryEnvelope {
    #[serde(default)]
    pub meta: serde_json::Value,
    #[serde(default)]
    pub query: BeaconQuery,
}

#[derive(Debug, Default, Deserialize)]
pub struct BeaconQuery {
    #[serde(rename = "filters")]
    pub filters: Option<Vec<BeaconFilterExpr>>,
    #[serde(rename = "requestParameters", default)]
    pub request_parameters: BeaconRequestParameters,
    #[serde(rename = "requestedGranularity", default)]
    pub requested_granularity: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct BeaconRequestParameters {
    #[serde(rename = "assemblyId")]
    pub assembly_id: Option<String>,
    #[serde(rename = "referenceName")]
    pub reference_name: Option<String>,
    /// Beacon v2: one or two integers (two form a bracket). A single integer, which
    /// Ferrum sent before v0.5.8, is still accepted.
    #[serde(rename = "start", default, deserialize_with = "de_coords")]
    pub start: Option<Vec<i64>>,
    // HelixTest v2 currently only sends `start` for SNV-style existence checks.
    // For our minimal support, we treat missing `end` as `end = start`.
    #[serde(rename = "end", default, deserialize_with = "de_coords")]
    pub end: Option<Vec<i64>>,
    /// Beacon v2 `variantType` (e.g. `EFO:0030067`, `DEL`, `SNV`).
    #[serde(rename = "variantType", default)]
    pub variant_type: Option<String>,
    #[serde(rename = "referenceBases")]
    pub reference_bases: Option<String>,
    #[serde(rename = "alternateBases")]
    pub alternate_bases: Option<String>,
    /// Beacon v2 requested granularity (e.g. "count"). For completeness.
    #[serde(rename = "requestedGranularity")]
    pub requested_granularity: Option<String>,
}

/// Beacon v2 `start`/`end` in a request body: an array of one or two integers, or a
/// single integer (the form Ferrum sent before v0.5.8).
fn de_coords<'de, D>(d: D) -> std::result::Result<Option<Vec<i64>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Coords {
        One(i64),
        Many(Vec<i64>),
    }
    let v = match Option::<Coords>::deserialize(d)? {
        None => return Ok(None),
        Some(Coords::One(x)) => vec![x],
        Some(Coords::Many(v)) => v,
    };
    check_coords(v).map(Some).map_err(serde::de::Error::custom)
}

/// Beacon v2 `start`/`end` in a GET query: `start=100` or the bracket `start=100,200`.
fn de_csv_coords<'de, D>(d: D) -> std::result::Result<Option<Vec<i64>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let Some(raw) = Option::<String>::deserialize(d)? else {
        return Ok(None);
    };
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let v = raw
        .split(',')
        .map(|x| x.trim().parse::<i64>())
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| serde::de::Error::custom("start/end must be integers"))?;
    check_coords(v).map(Some).map_err(serde::de::Error::custom)
}

fn check_coords(v: Vec<i64>) -> std::result::Result<Vec<i64>, &'static str> {
    if v.is_empty() || v.len() > 2 {
        return Err("start/end take one or two integers");
    }
    Ok(v)
}

/// The range a local lookup scans: from the first `start` to the last `end` (or, with no
/// `end`, to the last `start`), so a bracket query covers every position it allows.
fn local_range(
    start: Option<i64>,
    start_max: Option<i64>,
    end: Option<i64>,
    end_max: Option<i64>,
) -> (Option<i64>, Option<i64>) {
    (start, end_max.or(end).or(start_max).or(start))
}

/// Beacon v2 `variantType` as the `variant_type` Ferrum stores. The VCF index stores
/// `SNV`; its synonyms map to it. Other types are matched as given, so a node that holds
/// only sequence variants answers 0 for, say, a deletion query, rather than ignoring it.
pub(crate) fn stored_variant_type(variant_type: &str) -> String {
    let vt = variant_type.trim();
    match vt.to_ascii_uppercase().as_str() {
        "SNV" | "SNP" | "SO:0001483" => "SNV".to_string(),
        _ => vt.to_string(),
    }
}

fn envelope_to_variant_query_with_filters(
    envelope: BeaconQueryEnvelope,
) -> (
    VariantQueryRequest,
    Vec<BeaconFilterExpr>,
    PathogenFilterParams,
) {
    let BeaconQueryEnvelope { query, .. } = envelope;
    let filters = query.filters.unwrap_or_default();
    let mut p = query.request_parameters;
    if query.requested_granularity.is_some() {
        p.requested_granularity = query.requested_granularity;
    }
    // Pathogen constraints come from Beacon v2 `filters` only (G7 removed the
    // `requestParameters` organism/amrGene/serotype/minQscore form).
    let pathogen = PathogenFilterParams::default();
    (
        VariantQueryRequest {
            assembly_id: p.assembly_id,
            reference_name: p.reference_name,
            start: p.start.as_ref().and_then(|v| v.first().copied()),
            end: p.end.as_ref().and_then(|v| v.first().copied()),
            start_max: p.start.as_ref().and_then(|v| v.get(1).copied()),
            end_max: p.end.as_ref().and_then(|v| v.get(1).copied()),
            variant_type: p.variant_type,
            reference_bases: p.reference_bases,
            alternate_bases: p.alternate_bases,
            granularity: p.requested_granularity,
        },
        filters,
        pathogen,
    )
}

#[derive(Debug, Clone, Default)]
pub struct PathogenFilterParams {
    /// Organism name, or `NCBITaxon:<id>`.
    pub organism: Option<String>,
    pub amr_gene: Option<String>,
    pub serotype: Option<String>,
    pub min_qscore: Option<f32>,
    /// First collection day, inclusive (`YYYY-MM-DD`; F1).
    pub collection_date_from: Option<String>,
    /// Last collection day, inclusive (`YYYY-MM-DD`; F1).
    pub collection_date_to: Option<String>,
    /// ISO 3166-1 alpha-2, upper case (F1).
    pub country: Option<String>,
    /// Host name or `NCBITaxon:<id>` (F1).
    pub host: Option<String>,
    /// Lower case (F1).
    pub sample_type: Option<String>,
}

/// Beacon identifier (reverse domain), used in `meta.beaconId` and `/info`.
pub const BEACON_ID: &str = "org.ga4gh.ferrum.beacon";
const BEACON_API_VERSION: &str = "v2.0.0";
const SPEC_LABEL: &str = "Beacon v2.0.0";

/// `prod`, `test`, `dev` or `staging` (Beacon v2 `environment`); `FERRUM_BEACON_ENVIRONMENT`,
/// default `prod`.
fn beacon_environment() -> String {
    match std::env::var("FERRUM_BEACON_ENVIRONMENT")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        e @ ("test" | "dev" | "staging") => e.to_string(),
        _ => "prod".to_string(),
    }
}

fn production_status() -> &'static str {
    match beacon_environment().as_str() {
        "dev" => "DEV",
        "test" | "staging" => "TEST",
        _ => "PROD",
    }
}

/// Public origin for absolute URLs in `/map` (`FERRUM_PUBLIC_BASE_URL`); relative when unset.
fn public_base() -> String {
    std::env::var("FERRUM_PUBLIC_BASE_URL")
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .unwrap_or_default()
}

/// `meta` of Beacon v2 informational responses.
fn informational_meta() -> serde_json::Value {
    serde_json::json!({
        "beaconId": BEACON_ID,
        "apiVersion": BEACON_API_VERSION,
        "returnedSchemas": []
    })
}

/// Entry types this Beacon serves (Beacon v2 default model).
fn entry_types() -> serde_json::Value {
    serde_json::json!({
        "genomicVariant": {
            "id": "genomicVariant",
            "name": "Genomic Variants",
            "description": "Genomic variants; pathogen annotations are queried here with Beacon filters (see /filtering_terms).",
            "ontologyTermForThisType": { "id": "ENSGLOSSARY:0000092", "label": "Variant" },
            "partOfSpecification": SPEC_LABEL,
            "defaultSchema": {
                "id": "ga4gh-beacon-variant-v2.0.0",
                "name": "Default schema for a genomic variation",
                "referenceToSchemaDefinition": "https://raw.githubusercontent.com/ga4gh-beacon/beacon-v2/main/models/json/beacon-v2-default-model/genomicVariations/defaultSchema.json",
                "schemaVersion": "v2.0.0"
            },
            "nonFilteredQueriesAllowed": true
        }
    })
}

/// GA4GH service-info of the Beacon (`type` group `org.ga4gh`, artifact `beacon`).
#[utoipa::path(get, path = "/service-info", responses((status = 200)))]
pub async fn get_service_info() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "id": "ferrum-beacon",
        "name": "Ferrum Beacon v2",
        "type": { "group": "org.ga4gh", "artifact": "beacon", "version": BEACON_API_VERSION },
        "organization": { "name": "Ferrum", "url": "https://github.com/SynapticFour/Ferrum" },
        "version": env!("CARGO_PKG_VERSION"),
        "environment": beacon_environment(),
    }))
}

/// Beacon v2 `beaconInfoResponse` (root `/` and `/info`).
#[utoipa::path(get, path = "/info", responses((status = 200)))]
pub async fn get_info() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "meta": informational_meta(),
        "response": {
            "id": BEACON_ID,
            "name": "Ferrum Beacon",
            "apiVersion": BEACON_API_VERSION,
            "environment": beacon_environment(),
            "organization": { "id": "ferrum", "name": "Ferrum", "welcomeUrl": "https://github.com/SynapticFour/Ferrum" },
            "description": "GA4GH Beacon v2 of a Ferrum node.",
            "version": env!("CARGO_PKG_VERSION")
        }
    }))
}

/// Beacon v2 `beaconConfigurationResponse`.
#[utoipa::path(get, path = "/configuration", responses((status = 200)))]
pub async fn get_configuration(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    // Beacon v2 securityLevels: the levels this node's datasets use (PUBLIC always), in
    // order of strictness.
    let used: Vec<AccessLevel> = state
        .repo
        .list_dataset_access()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|d| d.access_level)
        .collect();
    let levels: Vec<&str> = [
        AccessLevel::Public,
        AccessLevel::Registered,
        AccessLevel::Controlled,
    ]
    .into_iter()
    .filter(|l| *l == AccessLevel::Public || used.contains(l))
    .map(AccessLevel::beacon_security_level)
    .collect();
    Json(serde_json::json!({
        "meta": informational_meta(),
        "response": {
            "$schema": "https://raw.githubusercontent.com/ga4gh-beacon/beacon-v2/main/framework/json/configuration/beaconConfigurationSchema.json",
            "maturityAttributes": { "productionStatus": production_status() },
            "securityAttributes": { "defaultGranularity": "boolean", "securityLevels": levels },
            "entryTypes": entry_types()
        }
    }))
}

/// Beacon v2 `beaconEntryTypesResponse`.
#[utoipa::path(get, path = "/entry_types", responses((status = 200)))]
pub async fn get_entry_types() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "meta": informational_meta(),
        "response": { "entryTypes": entry_types() }
    }))
}

/// Beacon v2 `beaconMapResponse`.
#[utoipa::path(get, path = "/map", responses((status = 200)))]
pub async fn get_map() -> Json<serde_json::Value> {
    let root = format!("{}/ga4gh/beacon/v2", public_base());
    Json(serde_json::json!({
        "meta": informational_meta(),
        "response": {
            "$schema": "https://raw.githubusercontent.com/ga4gh-beacon/beacon-v2/main/framework/json/configuration/beaconMapSchema.json",
            "endpointSets": {
                "genomicVariant": {
                    "entryType": "genomicVariant",
                    "rootUrl": format!("{root}/g_variants"),
                    "filteringTermsUrl": format!("{root}/filtering_terms")
                }
            }
        }
    }))
}

#[utoipa::path(post, path = "/g_variants", request_body = VariantQueryRequest, responses((status = 200, body = VariantQueryResponse)))]
pub async fn query_variants(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    Json(envelope): Json<BeaconQueryEnvelope>,
) -> Result<Response> {
    let _ = &envelope.meta;
    if let Some(ref audit) = state.residency_audit {
        let requester = auth.as_ref().and_then(|a| a.0.sub());
        audit
            .append_warn("beacon_query", None, requester, None, false, None)
            .await;
    }
    let (body, mut filters_exprs, pathogen_base) = envelope_to_variant_query_with_filters(envelope);
    let pathogen = crate::pathogen::merge_pathogen_params(pathogen_base, &filters_exprs)?;
    // `variantType` narrows like a variant-type filter (the stored `variant_type`).
    if let Some(vt) = body
        .variant_type
        .as_deref()
        .filter(|v| !v.trim().is_empty())
    {
        filters_exprs.push(BeaconFilterExpr::Single(BeaconFilter::with_id(
            &stored_variant_type(vt),
        )));
    }

    if crate::pathogen::has_pathogen_params(&pathogen) {
        let claims = auth.as_ref().map(|e| &e.0);
        let visible = pathogen_visibility(&state, claims, pathogen.organism.as_deref()).await?;
        return Ok(
            run_pathogen_query(&state, &pathogen, body.granularity.as_deref(), &visible)
                .await?
                .into_json_response(),
        );
    }

    let (from, to) = local_range(body.start, body.start_max, body.end, body.end_max);
    let sanitized = crate::query::sanitize::sanitize_query_params(
        body.assembly_id.as_deref(),
        body.reference_name.as_deref(),
        from,
        to,
    )?;

    let dataset_id = variant_dataset(
        &state,
        auth.as_ref().map(|e| &e.0),
        sanitized.assembly_id.as_deref(),
    )
    .await?;

    let chromosome = sanitized.reference_name;
    let start = sanitized.start;
    let end = sanitized.end;

    // HelixTest v2 supplies referenceBases/alternateBases. We sanitize them before any DB
    // interaction (EGA lesson: reject injection vectors early).
    let reference = crate::query::sanitize::sanitize_bases(body.reference_bases.as_deref())?;
    let alternate = crate::query::sanitize::sanitize_bases(body.alternate_bases.as_deref())?;
    let reference_ref = reference.as_deref();
    let alternate_ref = alternate.as_deref();

    match parse_granularity(body.granularity.as_deref())? {
        VariantGranularity::Boolean => {
            let exists = if filters_exprs.is_empty() {
                state
                    .repo
                    .variant_exists(
                        &dataset_id,
                        &chromosome,
                        start,
                        end,
                        reference_ref,
                        alternate_ref,
                    )
                    .await?
            } else {
                // OR semantics from Beacon:
                // - top-level filter items are AND-ed
                // - nested arrays inside `filters` represent OR alternatives
                use std::collections::HashSet;

                let mut current: Option<HashSet<i64>> = None;
                for expr in filters_exprs {
                    let expr_ids: Vec<i64> = match expr {
                        BeaconFilterExpr::Single(f) => {
                            let fid = crate::query::sanitize::sanitize_filter_id(&f.id)?;
                            let fid_up = fid.to_ascii_uppercase();

                            if matches!(fid_up.as_str(), "A" | "C" | "G" | "T" | "N") {
                                // Approximation: nucleotide filters match either reference or alternate.
                                let ids_ref = state
                                    .repo
                                    .variant_match_ids(
                                        &dataset_id,
                                        &chromosome,
                                        start,
                                        end,
                                        Some(fid_up.as_str()),
                                        alternate_ref,
                                        None,
                                    )
                                    .await?;
                                let ids_alt = state
                                    .repo
                                    .variant_match_ids(
                                        &dataset_id,
                                        &chromosome,
                                        start,
                                        end,
                                        reference_ref,
                                        Some(fid_up.as_str()),
                                        None,
                                    )
                                    .await?;
                                ids_ref.into_iter().chain(ids_alt).collect()
                            } else {
                                // Default mapping: treat filter id as variant_type selector.
                                state
                                    .repo
                                    .variant_match_ids(
                                        &dataset_id,
                                        &chromosome,
                                        start,
                                        end,
                                        reference_ref,
                                        alternate_ref,
                                        Some(fid_up.as_str()),
                                    )
                                    .await?
                            }
                        }
                        BeaconFilterExpr::OrGroup(group) => {
                            // OR within group: union of alternatives.
                            let mut out: Vec<i64> = Vec::new();
                            for f in group {
                                let fid = crate::query::sanitize::sanitize_filter_id(&f.id)?;
                                let fid_up = fid.to_ascii_uppercase();

                                if matches!(fid_up.as_str(), "A" | "C" | "G" | "T" | "N") {
                                    let ids_ref = state
                                        .repo
                                        .variant_match_ids(
                                            &dataset_id,
                                            &chromosome,
                                            start,
                                            end,
                                            Some(fid_up.as_str()),
                                            alternate_ref,
                                            None,
                                        )
                                        .await?;
                                    let ids_alt = state
                                        .repo
                                        .variant_match_ids(
                                            &dataset_id,
                                            &chromosome,
                                            start,
                                            end,
                                            reference_ref,
                                            Some(fid_up.as_str()),
                                            None,
                                        )
                                        .await?;
                                    out.extend(ids_ref);
                                    out.extend(ids_alt);
                                } else {
                                    let ids = state
                                        .repo
                                        .variant_match_ids(
                                            &dataset_id,
                                            &chromosome,
                                            start,
                                            end,
                                            reference_ref,
                                            alternate_ref,
                                            Some(fid_up.as_str()),
                                        )
                                        .await?;
                                    out.extend(ids);
                                }
                            }
                            out
                        }
                    };

                    let set: HashSet<i64> = expr_ids.into_iter().collect();
                    current = Some(match current {
                        None => set,
                        Some(prev) => prev.intersection(&set).copied().collect(),
                    });
                }

                current.map(|s| !s.is_empty()).unwrap_or(false)
            };
            Ok(Json(VariantQueryResponse::from_parts(
                beacon_meta_for_granularity(VariantGranularity::Boolean),
                Some(exists),
                None,
            ))
            .into_response())
        }
        VariantGranularity::Count => {
            let count = if filters_exprs.is_empty() {
                state
                    .repo
                    .variant_count(
                        &dataset_id,
                        &chromosome,
                        start,
                        end,
                        reference_ref,
                        alternate_ref,
                    )
                    .await?
            } else {
                use std::collections::HashSet;
                let mut current: Option<HashSet<i64>> = None;

                for expr in filters_exprs {
                    let expr_ids: Vec<i64> = match expr {
                        BeaconFilterExpr::Single(f) => {
                            let fid = crate::query::sanitize::sanitize_filter_id(&f.id)?;
                            let fid_up = fid.to_ascii_uppercase();

                            if matches!(fid_up.as_str(), "A" | "C" | "G" | "T" | "N") {
                                let ids_ref = state
                                    .repo
                                    .variant_match_ids(
                                        &dataset_id,
                                        &chromosome,
                                        start,
                                        end,
                                        Some(fid_up.as_str()),
                                        alternate_ref,
                                        None,
                                    )
                                    .await?;
                                let ids_alt = state
                                    .repo
                                    .variant_match_ids(
                                        &dataset_id,
                                        &chromosome,
                                        start,
                                        end,
                                        reference_ref,
                                        Some(fid_up.as_str()),
                                        None,
                                    )
                                    .await?;
                                ids_ref.into_iter().chain(ids_alt).collect()
                            } else {
                                state
                                    .repo
                                    .variant_match_ids(
                                        &dataset_id,
                                        &chromosome,
                                        start,
                                        end,
                                        reference_ref,
                                        alternate_ref,
                                        Some(fid_up.as_str()),
                                    )
                                    .await?
                            }
                        }
                        BeaconFilterExpr::OrGroup(group) => {
                            let mut out: Vec<i64> = Vec::new();
                            for f in group {
                                let fid = crate::query::sanitize::sanitize_filter_id(&f.id)?;
                                let fid_up = fid.to_ascii_uppercase();

                                if matches!(fid_up.as_str(), "A" | "C" | "G" | "T" | "N") {
                                    let ids_ref = state
                                        .repo
                                        .variant_match_ids(
                                            &dataset_id,
                                            &chromosome,
                                            start,
                                            end,
                                            Some(fid_up.as_str()),
                                            alternate_ref,
                                            None,
                                        )
                                        .await?;
                                    let ids_alt = state
                                        .repo
                                        .variant_match_ids(
                                            &dataset_id,
                                            &chromosome,
                                            start,
                                            end,
                                            reference_ref,
                                            Some(fid_up.as_str()),
                                            None,
                                        )
                                        .await?;
                                    out.extend(ids_ref);
                                    out.extend(ids_alt);
                                } else {
                                    let ids = state
                                        .repo
                                        .variant_match_ids(
                                            &dataset_id,
                                            &chromosome,
                                            start,
                                            end,
                                            reference_ref,
                                            alternate_ref,
                                            Some(fid_up.as_str()),
                                        )
                                        .await?;
                                    out.extend(ids);
                                }
                            }
                            out
                        }
                    };

                    let set: HashSet<i64> = expr_ids.into_iter().collect();
                    current = Some(match current {
                        None => set,
                        Some(prev) => prev.intersection(&set).copied().collect(),
                    });
                }

                current.map(|s| s.len() as i64).unwrap_or(0)
            };
            Ok(Json(VariantQueryResponse::from_parts(
                beacon_meta_for_granularity(VariantGranularity::Count),
                None,
                Some(count),
            ))
            .into_response())
        }
    }
}

/// Dataset ids whose pathogen records this requester may see (F11). An emergency recipient
/// under an active Outbreak Mode policy for the queried organism sees controlled datasets;
/// each such query is written to `outbreak_audit`.
async fn pathogen_visibility(
    state: &AppState,
    claims: Option<&ferrum_core::AuthClaims>,
    organism: Option<&str>,
) -> Result<Vec<String>> {
    if state.anonymous_closed && claims.is_none() {
        return Err(crate::error::BeaconError::Unauthorized(
            "sign-in required for pathogen queries on this node".into(),
        ));
    }
    let datasets = state.repo.list_dataset_access().await?;
    let mut viewer = BeaconViewer::default();
    if let Some(claims) = claims.filter(|c| !c.is_injected_demo_user()) {
        viewer.registered = true;
        viewer.admin = claims.is_admin();
        viewer.grants = datasets
            .iter()
            .filter(|d| claims.has_dataset_grant(&d.id))
            .map(|d| d.id.clone())
            .collect();
        let organism_name = resolve_organism_name(state, organism).await;
        if let (Some(outbreak), Some(organism)) =
            (state.outbreak.as_ref(), organism_name.as_deref())
        {
            viewer.emergency = outbreak
                .beacon_emergency(
                    claims.sub().unwrap_or("unknown"),
                    &claims.recipient_identities(),
                    organism,
                    "pathogen_filter",
                )
                .await;
        }
    }
    Ok(datasets
        .into_iter()
        .filter(|d| viewer.may_see(d))
        .map(|d| d.id)
        .collect())
}

/// The dataset a variant query reads: the one for the assembly, else `default`. Of several,
/// the first this caller may see. Until v0.5.23 the access level was checked for pathogen
/// queries only, so a `controlled` dataset answered variant queries of everyone.
async fn variant_dataset(
    state: &AppState,
    claims: Option<&ferrum_core::AuthClaims>,
    assembly: Option<&str>,
) -> Result<String> {
    let datasets = state.repo.list_dataset_access().await?;
    let claims = claims.filter(|c| !c.is_injected_demo_user());
    let mut viewer = BeaconViewer::default();
    if let Some(c) = claims {
        viewer.registered = true;
        viewer.admin = c.is_admin();
        viewer.grants = datasets
            .iter()
            .filter(|d| c.has_dataset_grant(&d.id))
            .map(|d| d.id.clone())
            .collect();
    }
    let candidates: Vec<_> = datasets
        .iter()
        .filter(|d| match assembly {
            Some(aid) => d.assembly_id.as_deref() == Some(aid),
            None => d.id == "default",
        })
        .collect();
    if candidates.is_empty() {
        return match assembly {
            // Beacon conformance: an unknown `assemblyId` is a client error (400), not a
            // missing resource (404).
            Some(aid) => Err(crate::error::BeaconError::Validation(format!(
                "invalid assembly_id '{aid}'"
            ))),
            None => Ok("default".into()),
        };
    }
    match candidates.iter().find(|d| viewer.may_see(d)) {
        Some(d) => Ok(d.id.clone()),
        None if claims.is_none() => Err(crate::error::BeaconError::Unauthorized(
            "sign-in required for this dataset".into(),
        )),
        None => Err(crate::error::BeaconError::Forbidden(
            "no access to this dataset".into(),
        )),
    }
}

async fn run_pathogen_query(
    state: &AppState,
    p: &PathogenFilterParams,
    granularity: Option<&str>,
    visible_datasets: &[String],
) -> Result<VariantQueryResponse> {
    let gran = parse_granularity(granularity)?;
    let organism = p.organism.as_deref();
    let organism_name = resolve_organism_name(state, organism).await;
    let (mut meta, reference_genome) =
        beacon_meta_with_reference(state, None, organism_name.as_deref()).await;
    match gran {
        VariantGranularity::Boolean => {}
        VariantGranularity::Count => {
            meta["returnedGranularity"] = serde_json::json!("count");
            meta["receivedRequestSummary"]["requestedGranularity"] = serde_json::json!("count");
        }
    }
    let mut resp = match gran {
        VariantGranularity::Boolean => {
            let exists = state.repo.pathogen_exists(p, visible_datasets).await?;
            VariantQueryResponse::from_parts(meta, Some(exists), None)
        }
        VariantGranularity::Count => {
            let count = state.repo.pathogen_count(p, visible_datasets).await?;
            VariantQueryResponse::from_parts(meta, None, Some(count))
        }
    };
    if let Some(id) = reference_genome {
        resp.info_mut()
            .insert("referenceGenome".into(), serde_json::json!(id));
    }
    Ok(resp)
}

/// Organism name for an organism filter: names pass through; `NCBITaxon:<id>` resolves
/// through stored annotations (for Outbreak Mode policies and the reference registry,
/// which are keyed by name).
async fn resolve_organism_name(state: &AppState, organism: Option<&str>) -> Option<String> {
    let organism = organism?;
    match ferrum_core::OrganismFilter::parse(organism)? {
        ferrum_core::OrganismFilter::Name(name) => Some(name),
        ferrum_core::OrganismFilter::Taxon(taxon) => {
            state.repo.organism_for_taxon(taxon).await.ok().flatten()
        }
    }
}

/// Response meta plus the matching reference genome id. The id goes to `info.referenceGenome`
/// (Beacon v2 extension point), not into `meta` (G7).
async fn beacon_meta_with_reference(
    state: &AppState,
    assembly_id: Option<&str>,
    organism: Option<&str>,
) -> (serde_json::Value, Option<String>) {
    let meta = beacon_meta_base();
    let Some(ref reference) = state.reference else {
        return (meta, None);
    };
    let ref_id = reference.reference_id(assembly_id, organism).await;
    (meta, ref_id)
}

#[derive(Debug, Deserialize)]
pub struct GetVariantsQuery {
    #[serde(default)]
    pub federate: Option<bool>,
    #[serde(rename = "assemblyId")]
    pub assembly_id: Option<String>,
    #[serde(rename = "referenceName")]
    pub reference_name: Option<String>,
    /// `start=100` or the bracket `start=100,200`.
    #[serde(default, deserialize_with = "de_csv_coords")]
    pub start: Option<Vec<i64>>,
    #[serde(default, deserialize_with = "de_csv_coords")]
    pub end: Option<Vec<i64>>,
    #[serde(rename = "referenceBases")]
    pub reference_bases: Option<String>,
    #[serde(rename = "alternateBases")]
    pub alternate_bases: Option<String>,
    #[serde(rename = "variantType", default)]
    pub variant_type: Option<String>,
    #[serde(rename = "requestedGranularity")]
    pub requested_granularity: Option<String>,
    /// Beacon v2 GET filters: comma-separated ids, e.g. `NCBITaxon:666`.
    pub filters: Option<String>,
}

impl GetVariantsQuery {
    fn start_first(&self) -> Option<i64> {
        self.start.as_ref().and_then(|v| v.first().copied())
    }
    fn start_max(&self) -> Option<i64> {
        self.start.as_ref().and_then(|v| v.get(1).copied())
    }
    fn end_first(&self) -> Option<i64> {
        self.end.as_ref().and_then(|v| v.first().copied())
    }
    fn end_max(&self) -> Option<i64> {
        self.end.as_ref().and_then(|v| v.get(1).copied())
    }
    fn local_range(&self) -> (Option<i64>, Option<i64>) {
        local_range(
            self.start_first(),
            self.start_max(),
            self.end_first(),
            self.end_max(),
        )
    }

    fn pathogen(&self) -> Result<PathogenFilterParams> {
        crate::pathogen::merge_pathogen_params(
            PathogenFilterParams::default(),
            &crate::pathogen::filters_from_get_param(self.filters.as_deref()),
        )
    }
}

#[utoipa::path(get, path = "/g_variants", responses((status = 200, body = VariantQueryResponse)))]
pub async fn get_g_variants(
    State(state): State<Arc<AppState>>,
    Query(q): Query<GetVariantsQuery>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Response> {
    // Local only. The federated query is Ferrum API: GET /api/v1/beacon/federated/g_variants.
    g_variants(&state, q, auth, false).await
}

/// Ferrum federated Beacon query (`GET /api/v1/beacon/federated/g_variants`): the same
/// query parameters as Beacon `GET /g_variants`, answered locally and by the configured
/// peers (ADR-014, ADR-042).
pub async fn get_federated_g_variants(
    State(state): State<Arc<AppState>>,
    Query(q): Query<GetVariantsQuery>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Response> {
    g_variants(&state, q, auth, true).await
}

/// Ferrum federated Beacon query with a request body
/// (`POST /api/v1/beacon/federated/g_variants`): the Beacon v2 envelope of
/// `POST /g_variants`, so the alphanumeric pathogen filters (collection date, country,
/// host, sample type, ...) that a GET query cannot carry go to the peers too. Other
/// filters are not forwarded.
pub async fn post_federated_g_variants(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    Json(envelope): Json<BeaconQueryEnvelope>,
) -> Result<Response> {
    let (body, filters_exprs, pathogen_base) = envelope_to_variant_query_with_filters(envelope);
    let pathogen = crate::pathogen::merge_pathogen_params(pathogen_base, &filters_exprs)?;
    let q = GetVariantsQuery {
        federate: Some(true),
        assembly_id: body.assembly_id,
        reference_name: body.reference_name,
        start: body
            .start
            .map(|a| [Some(a), body.start_max].into_iter().flatten().collect()),
        end: body
            .end
            .map(|a| [Some(a), body.end_max].into_iter().flatten().collect()),
        reference_bases: body.reference_bases,
        alternate_bases: body.alternate_bases,
        variant_type: body.variant_type,
        requested_granularity: body.granularity,
        filters: None,
    };
    g_variants_with(&state, q, pathogen, auth, true).await
}

async fn g_variants(
    state: &AppState,
    q: GetVariantsQuery,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    federate: bool,
) -> Result<Response> {
    let pathogen = q.pathogen()?;
    g_variants_with(state, q, pathogen, auth, federate).await
}

async fn g_variants_with(
    state: &AppState,
    q: GetVariantsQuery,
    pathogen: PathogenFilterParams,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    federate: bool,
) -> Result<Response> {
    let requester = auth.as_ref().and_then(|a| a.0.sub());

    if let Some(ref audit) = state.residency_audit {
        audit
            .append_warn("beacon_query", None, requester, None, false, None)
            .await;
    }

    let (local_exists, local_count, info) = local_variant_result(
        state,
        &q,
        &pathogen,
        q.requested_granularity.as_deref(),
        auth.as_ref().map(|e| &e.0),
    )
    .await?;

    let params = ferrum_core::BeaconQueryParams {
        assembly_id: q.assembly_id.clone(),
        reference_name: q.reference_name.clone(),
        start: q.start_first(),
        // A single position keeps `end = start` (what peers expect for an SNV lookup).
        end: q
            .end_first()
            .or_else(|| q.start_max().is_none().then(|| q.start_first()).flatten()),
        start_max: q.start_max(),
        end_max: q.end_max(),
        reference_bases: q.reference_bases.clone(),
        alternate_bases: q.alternate_bases.clone(),
        variant_type: q.variant_type.clone(),
        granularity: q.requested_granularity.clone(),
        organism: pathogen.organism.clone(),
        amr_gene: pathogen.amr_gene.clone(),
        serotype: pathogen.serotype.clone(),
        min_qscore: pathogen.min_qscore,
        collection_date_from: pathogen.collection_date_from.clone(),
        collection_date_to: pathogen.collection_date_to.clone(),
        country: pathogen.country.clone(),
        host: pathogen.host.clone(),
        sample_type: pathogen.sample_type.clone(),
    };

    let mut resp = crate::federation::maybe_federate_get(
        state,
        params,
        federate,
        local_exists,
        local_count,
        requester,
    )
    .await;
    if let Some(serde_json::Value::Object(local)) = info {
        resp.info_mut().extend(local);
    }
    Ok(resp.into_json_response())
}

type LocalResult = (Option<bool>, Option<i64>, Option<serde_json::Value>);

async fn local_variant_result(
    state: &AppState,
    q: &GetVariantsQuery,
    pathogen: &PathogenFilterParams,
    granularity: Option<&str>,
    claims: Option<&ferrum_core::AuthClaims>,
) -> Result<LocalResult> {
    if crate::pathogen::has_pathogen_params(pathogen) {
        let visible = pathogen_visibility(state, claims, pathogen.organism.as_deref()).await?;
        let resp = run_pathogen_query(state, pathogen, granularity, &visible).await?;
        return Ok((resp.response.exists, resp.response.count, resp.info));
    }

    let (from, to) = q.local_range();
    let sanitized = crate::query::sanitize::sanitize_query_params(
        q.assembly_id.as_deref(),
        q.reference_name.as_deref(),
        from,
        to,
    )?;
    let dataset_id = variant_dataset(state, claims, sanitized.assembly_id.as_deref()).await?;
    let reference = crate::query::sanitize::sanitize_bases(q.reference_bases.as_deref())?;
    let alternate = crate::query::sanitize::sanitize_bases(q.alternate_bases.as_deref())?;

    if let Some(vt) = q.variant_type.as_deref().filter(|v| !v.trim().is_empty()) {
        let vt = crate::query::sanitize::sanitize_filter_id(&stored_variant_type(vt))?;
        let granularity = parse_granularity(granularity)?;
        let ids = state
            .repo
            .variant_match_ids(
                &dataset_id,
                &sanitized.reference_name,
                sanitized.start,
                sanitized.end,
                reference.as_deref(),
                alternate.as_deref(),
                Some(vt.as_str()),
            )
            .await?;
        return Ok(match granularity {
            VariantGranularity::Boolean => (Some(!ids.is_empty()), None, None),
            VariantGranularity::Count => (None, Some(ids.len() as i64), None),
        });
    }

    match parse_granularity(granularity)? {
        VariantGranularity::Boolean => {
            let exists = state
                .repo
                .variant_exists(
                    &dataset_id,
                    &sanitized.reference_name,
                    sanitized.start,
                    sanitized.end,
                    reference.as_deref(),
                    alternate.as_deref(),
                )
                .await?;
            Ok((Some(exists), None, None))
        }
        VariantGranularity::Count => {
            let count = state
                .repo
                .variant_count(
                    &dataset_id,
                    &sanitized.reference_name,
                    sanitized.start,
                    sanitized.end,
                    reference.as_deref(),
                    alternate.as_deref(),
                )
                .await?;
            Ok((None, Some(count), None))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_granularity_defaults_to_boolean() {
        assert_eq!(
            parse_granularity(None).unwrap(),
            VariantGranularity::Boolean
        );
    }

    #[test]
    fn test_parse_granularity_count() {
        assert_eq!(
            parse_granularity(Some("count")).unwrap(),
            VariantGranularity::Count
        );
    }

    #[test]
    fn test_parse_granularity_record_rejected() {
        assert!(parse_granularity(Some("record")).is_err());
    }
}

#[utoipa::path(post, path = "/individuals", responses((status = 200)))]
pub async fn query_individuals() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "meta": beacon_meta_base(),
        "response": { "individuals": [] }
    }))
}

#[utoipa::path(post, path = "/biosamples", responses((status = 200)))]
pub async fn query_biosamples() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "meta": beacon_meta_base(),
        "response": { "biosamples": [] }
    }))
}

/// Beacon v2 `GET /filtering_terms`: the pathogen filters this Beacon understands.
#[utoipa::path(get, path = "/filtering_terms", responses((status = 200)))]
pub async fn get_filtering_terms(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Json<serde_json::Value>> {
    // Which organisms a laboratory has found is an answer about its data.
    let taxa = if state.anonymous_closed && auth.is_none() {
        Vec::new()
    } else {
        state.repo.pathogen_taxa().await?
    };
    let mut terms: Vec<serde_json::Value> = taxa
        .into_iter()
        .map(|(taxon, organism)| {
            serde_json::json!({
                "type": "ontologyTerm",
                "id": format!("NCBITaxon:{taxon}"),
                "label": organism,
            })
        })
        .collect();
    terms.extend(crate::pathogen::ALPHANUMERIC_TERMS.iter().map(
        |(id, label)| serde_json::json!({ "type": "alphanumeric", "id": id, "label": label }),
    ));
    Ok(Json(serde_json::json!({
        "meta": beacon_meta_base(),
        "response": {
            "resources": [{
                "id": "NCBITaxon",
                "name": "NCBI organismal classification",
                "url": "http://purl.obolibrary.org/obo/ncbitaxon.owl",
                "namespacePrefix": "NCBITaxon",
                "iriPrefix": "http://purl.obolibrary.org/obo/NCBITaxon_"
            }],
            "filteringTerms": terms
        }
    })))
}

/// Body of `PUT /api/v1/beacon/datasets/{id}/access`.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct DatasetAccessUpdate {
    pub access_level: AccessLevel,
}

fn require_admin(auth: &Option<Extension<ferrum_core::AuthClaims>>) -> Result<()> {
    match auth.as_ref().map(|e| &e.0) {
        Some(c) if !c.is_injected_demo_user() && c.is_admin() => Ok(()),
        Some(c) if !c.is_injected_demo_user() => {
            Err(BeaconError::Forbidden("Ferrum admin role required".into()))
        }
        _ => Err(BeaconError::Unauthorized(
            "sign in as a Ferrum admin".into(),
        )),
    }
}

/// Ferrum API: Beacon datasets and their access level (admin).
#[utoipa::path(get, path = "/datasets", responses((status = 200, body = [DatasetAccess]), (status = 401), (status = 403)))]
pub async fn list_dataset_access(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
) -> Result<Json<Vec<DatasetAccess>>> {
    require_admin(&auth)?;
    Ok(Json(state.repo.list_dataset_access().await?))
}

/// Ferrum API: set who may see a Beacon dataset (`public`, `registered`, `controlled`; admin).
#[utoipa::path(put, path = "/datasets/{id}/access", request_body = DatasetAccessUpdate, responses((status = 200, body = DatasetAccess), (status = 401), (status = 403), (status = 404)))]
pub async fn set_dataset_access(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<ferrum_core::AuthClaims>>,
    Path(id): Path<String>,
    Json(body): Json<DatasetAccessUpdate>,
) -> Result<Json<DatasetAccess>> {
    require_admin(&auth)?;
    if !state
        .repo
        .set_dataset_access(&id, body.access_level)
        .await?
    {
        return Err(BeaconError::NotFound(format!("dataset {id}")));
    }
    tracing::info!(
        dataset = %id,
        access_level = body.access_level.as_str(),
        by = auth.as_ref().and_then(|a| a.0.sub()).unwrap_or("unknown"),
        "beacon dataset access level changed"
    );
    let updated = state
        .repo
        .list_dataset_access()
        .await?
        .into_iter()
        .find(|d| d.id == id)
        .ok_or_else(|| BeaconError::NotFound(format!("dataset {id}")))?;
    Ok(Json(updated))
}
