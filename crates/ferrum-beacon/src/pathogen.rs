// SPDX-License-Identifier: Apache-2.0
//! Pathogen Beacon filters (ADR-039).
//!
//! Spec form, Beacon v2 `filters`:
//! - ontology filter `{ "id": "NCBITaxon:666" }` (GET: `filters=NCBITaxon:666`) for the organism;
//! - alphanumeric filters `{ "id": "organism" | "amrGene" | "serotype", "operator": "=", "value": "…" }`
//!   and `{ "id": "qScore", "operator": ">=", "value": 12 }`.
//!
//! Legacy form (deprecated, removed in the next release): `requestParameters` / GET query
//! fields `organism`, `amrGene`, `serotype`, `minQscore`, and the filter id `PathoGenFilter`.

use crate::error::BeaconError;
use crate::handlers::{BeaconFilter, BeaconFilterExpr, PathogenFilterParams};

/// Alphanumeric filter ids this Beacon understands, as listed at `/filtering_terms`.
pub const ALPHANUMERIC_TERMS: &[(&str, &str)] = &[
    (
        "organism",
        "Organism name, compared after normalization (operator =)",
    ),
    (
        "amrGene",
        "Antimicrobial resistance gene symbol, e.g. blaNDM-1 (operator =)",
    ),
    ("serotype", "Serotype (operator =)"),
    (
        "qScore",
        "Minimum ONT read Q-score of the sequencing run (operator >= or >)",
    ),
];

const MAX_TERM_LEN: usize = 128;

/// Merge pathogen constraints from Beacon v2 `filters` into `base` (which already holds
/// any legacy `requestParameters`). Sets `base.legacy` when the deprecated
/// `PathoGenFilter` id is used.
pub fn merge_pathogen_params(
    mut base: PathogenFilterParams,
    filters: &[BeaconFilterExpr],
) -> Result<PathogenFilterParams, BeaconError> {
    for expr in filters {
        match expr {
            BeaconFilterExpr::Single(f) => merge_from_beacon_filter(&mut base, f)?,
            BeaconFilterExpr::OrGroup(group) => {
                if group.iter().any(is_pathogen_filter) {
                    return Err(BeaconError::Validation(
                        "pathogen filters cannot be combined with OR; send them as separate filters (AND)"
                            .into(),
                    ));
                }
            }
        }
    }
    Ok(base)
}

/// True for a filter this module handles (so it must not reach the variant-type path).
pub fn is_pathogen_filter(f: &BeaconFilter) -> bool {
    f.id.eq_ignore_ascii_case("PathoGenFilter")
        || is_ncbi_taxon(&f.id)
        || (f.operator.is_some() && ALPHANUMERIC_TERMS.iter().any(|(id, _)| *id == f.id))
}

fn is_ncbi_taxon(id: &str) -> bool {
    id.len() > "NCBITaxon:".len() && id[.."NCBITaxon:".len()].eq_ignore_ascii_case("NCBITaxon:")
}

fn merge_from_beacon_filter(
    out: &mut PathogenFilterParams,
    f: &BeaconFilter,
) -> Result<(), BeaconError> {
    if f.id.eq_ignore_ascii_case("PathoGenFilter") {
        out.legacy = true;
        if f.organism.is_some() {
            out.organism = f.organism.clone();
        }
        if f.amr_gene.is_some() {
            out.amr_gene = f.amr_gene.clone();
        }
        if f.serotype.is_some() {
            out.serotype = f.serotype.clone();
        }
        if f.min_qscore.is_some() {
            out.min_qscore = f.min_qscore;
        }
        return Ok(());
    }
    if is_ncbi_taxon(&f.id) {
        let taxon = ferrum_core::parse_taxon_id(&f.id).ok_or_else(|| {
            BeaconError::Validation(format!("invalid NCBITaxon CURIE '{}'", f.id))
        })?;
        out.organism = Some(format!("NCBITaxon:{taxon}"));
        return Ok(());
    }
    let Some(op) = f.operator.as_deref().map(str::trim) else {
        // Not a pathogen filter (variant-type or nucleotide selector); handled elsewhere.
        return Ok(());
    };
    match f.id.as_str() {
        "organism" | "amrGene" | "serotype" => {
            if op != "=" {
                return Err(BeaconError::Validation(format!(
                    "filter '{}' supports operator '=' only",
                    f.id
                )));
            }
            let value = text_value(f)?;
            match f.id.as_str() {
                "organism" => out.organism = Some(value),
                "amrGene" => out.amr_gene = Some(value),
                _ => out.serotype = Some(value),
            }
        }
        "qScore" => {
            if op != ">=" && op != ">" {
                return Err(BeaconError::Validation(
                    "filter 'qScore' supports operators '>=' and '>' only".into(),
                ));
            }
            out.min_qscore = Some(number_value(f)?);
        }
        other => {
            return Err(BeaconError::Validation(format!(
                "unsupported alphanumeric filter '{other}'; see /filtering_terms"
            )))
        }
    }
    Ok(())
}

fn text_value(f: &BeaconFilter) -> Result<String, BeaconError> {
    let v = match &f.value {
        Some(serde_json::Value::String(s)) => s.trim().to_string(),
        Some(serde_json::Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    if v.is_empty() || v.len() > MAX_TERM_LEN || v.chars().any(char::is_control) {
        return Err(BeaconError::Validation(format!(
            "filter '{}' needs a text value of 1 to {MAX_TERM_LEN} characters",
            f.id
        )));
    }
    Ok(v)
}

fn number_value(f: &BeaconFilter) -> Result<f32, BeaconError> {
    let n = match &f.value {
        Some(serde_json::Value::Number(n)) => n.as_f64(),
        Some(serde_json::Value::String(s)) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    match n {
        Some(n) if n.is_finite() && (0.0..=100.0).contains(&n) => Ok(n as f32),
        _ => Err(BeaconError::Validation(format!(
            "filter '{}' needs a numeric value between 0 and 100",
            f.id
        ))),
    }
}

/// GET `filters=` (comma-separated ids). Only ontology ids are meaningful here.
pub fn filters_from_get_param(raw: Option<&str>) -> Vec<BeaconFilterExpr> {
    raw.map(|s| {
        s.split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(|id| BeaconFilterExpr::Single(BeaconFilter::with_id(id)))
            .collect()
    })
    .unwrap_or_default()
}

pub fn has_pathogen_params(p: &PathogenFilterParams) -> bool {
    p.organism.is_some() || p.amr_gene.is_some() || p.serotype.is_some() || p.min_qscore.is_some()
}

/// Text placed in the response `info` when the deprecated form was used.
pub const LEGACY_NOTICE: &str = "Deprecated pathogen query form (requestParameters organism/amrGene/serotype/minQscore or filter id PathoGenFilter). Use Beacon filters: NCBITaxon:<id>, and alphanumeric organism, amrGene, serotype (=) and qScore (>=). See /filtering_terms. The old form is removed in the next release (ADR-039).";

#[cfg(test)]
mod tests {
    use super::*;

    fn alnum(id: &str, op: &str, value: serde_json::Value) -> BeaconFilterExpr {
        let mut f = BeaconFilter::with_id(id);
        f.operator = Some(op.into());
        f.value = Some(value);
        BeaconFilterExpr::Single(f)
    }

    #[test]
    fn spec_filters_fill_params_without_legacy_flag() {
        let filters = vec![
            BeaconFilterExpr::Single(BeaconFilter::with_id("ncbitaxon:666")),
            alnum("amrGene", "=", serde_json::json!("blaNDM-1")),
            alnum("serotype", "=", serde_json::json!("O1")),
            alnum("qScore", ">=", serde_json::json!(12)),
        ];
        let p = merge_pathogen_params(PathogenFilterParams::default(), &filters).unwrap();
        assert_eq!(p.organism.as_deref(), Some("NCBITaxon:666"));
        assert_eq!(p.amr_gene.as_deref(), Some("blaNDM-1"));
        assert_eq!(p.serotype.as_deref(), Some("O1"));
        assert_eq!(p.min_qscore, Some(12.0));
        assert!(!p.legacy);
    }

    #[test]
    fn organism_name_filter_and_string_qscore() {
        let filters = vec![
            alnum("organism", "=", serde_json::json!("Vibrio cholerae")),
            alnum("qScore", ">", serde_json::json!("9.5")),
        ];
        let p = merge_pathogen_params(PathogenFilterParams::default(), &filters).unwrap();
        assert_eq!(p.organism.as_deref(), Some("Vibrio cholerae"));
        assert_eq!(p.min_qscore, Some(9.5));
    }

    #[test]
    fn pathogen_filter_id_marks_legacy() {
        let mut f = BeaconFilter::with_id("PathoGenFilter");
        f.organism = Some("Vibrio_cholerae".into());
        let p = merge_pathogen_params(
            PathogenFilterParams::default(),
            &[BeaconFilterExpr::Single(f)],
        )
        .unwrap();
        assert!(p.legacy);
        assert_eq!(p.organism.as_deref(), Some("Vibrio_cholerae"));
    }

    #[test]
    fn rejects_bad_operators_values_and_unknown_terms() {
        for filters in [
            vec![alnum("amrGene", ">=", serde_json::json!("x"))],
            vec![alnum("qScore", "=", serde_json::json!(5))],
            vec![alnum("qScore", ">=", serde_json::json!("high"))],
            vec![alnum("serotype", "=", serde_json::json!(""))],
            vec![alnum("colour", "=", serde_json::json!("red"))],
            vec![BeaconFilterExpr::Single(BeaconFilter::with_id(
                "NCBITaxon:abc",
            ))],
            vec![BeaconFilterExpr::OrGroup(vec![
                BeaconFilter::with_id("NCBITaxon:666"),
                BeaconFilter::with_id("NCBITaxon:5833"),
            ])],
        ] {
            assert!(
                merge_pathogen_params(PathogenFilterParams::default(), &filters).is_err(),
                "{filters:?}"
            );
        }
    }

    #[test]
    fn variant_filters_pass_through() {
        let filters = vec![BeaconFilterExpr::Single(BeaconFilter::with_id("SNP"))];
        let p = merge_pathogen_params(PathogenFilterParams::default(), &filters).unwrap();
        assert!(!has_pathogen_params(&p));
    }

    #[test]
    fn get_filters_split_on_commas() {
        let f = filters_from_get_param(Some("NCBITaxon:666, ,NCBITaxon:5833"));
        assert_eq!(f.len(), 2);
    }
}
