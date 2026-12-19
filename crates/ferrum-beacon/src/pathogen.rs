// SPDX-License-Identifier: Apache-2.0
//! Pathogen Beacon filters (ADR-042).
//!
//! Spec form, Beacon v2 `filters`:
//! - ontology filter `{ "id": "NCBITaxon:666" }` (GET: `filters=NCBITaxon:666`) for the organism;
//! - alphanumeric filters `{ "id": "organism" | "amrGene" | "serotype", "operator": "=", "value": "…" }`
//!   and `{ "id": "qScore", "operator": ">=", "value": 12 }`;
//! - sample metadata (F1): `collectionDate` with `=`, `>=`, `>`, `<=`, `<` and an ISO day
//!   `YYYY-MM-DD` (several filters narrow one inclusive range), `country` (ISO 3166-1
//!   alpha-2), `host` (name or `NCBITaxon:<id>`; not an ontology filter, because a bare
//!   `NCBITaxon` filter means the pathogen) and `sampleType`, each with `=`.
//!
//! The v0.4.x legacy form (`requestParameters` / GET fields `organism`, `amrGene`,
//! `serotype`, `minQscore`, filter id `PathoGenFilter`) was removed in v0.5.0 (G7).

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
    (
        "collectionDate",
        "Sample collection day YYYY-MM-DD (operators =, >=, >, <=, <)",
    ),
    (
        "country",
        "Country of collection, ISO 3166-1 alpha-2, e.g. KE (operator =)",
    ),
    (
        "host",
        "Host organism name or NCBITaxon:<id>, e.g. NCBITaxon:9606 (operator =)",
    ),
    (
        "sampleType",
        "Sample type, e.g. stool, blood, environmental water (operator =)",
    ),
];

const MAX_TERM_LEN: usize = 128;

/// Merge pathogen constraints from Beacon v2 `filters` into `base`.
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
    is_ncbi_taxon(&f.id)
        || (f.operator.is_some() && ALPHANUMERIC_TERMS.iter().any(|(id, _)| *id == f.id))
}

fn is_ncbi_taxon(id: &str) -> bool {
    id.len() > "NCBITaxon:".len() && id[.."NCBITaxon:".len()].eq_ignore_ascii_case("NCBITaxon:")
}

fn merge_from_beacon_filter(
    out: &mut PathogenFilterParams,
    f: &BeaconFilter,
) -> Result<(), BeaconError> {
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
        "collectionDate" => merge_collection_date(out, f, op)?,
        "country" => {
            require_eq(f, op)?;
            let raw = text_value(f)?;
            out.country = Some(ferrum_core::normalize_country(&raw).ok_or_else(|| {
                BeaconError::Validation(
                    "filter 'country' needs an ISO 3166-1 alpha-2 code, e.g. KE".into(),
                )
            })?);
        }
        "host" => {
            require_eq(f, op)?;
            let raw = text_value(f)?;
            out.host = Some(match ferrum_core::OrganismFilter::parse(&raw) {
                Some(ferrum_core::OrganismFilter::Taxon(t)) => format!("NCBITaxon:{t}"),
                Some(ferrum_core::OrganismFilter::Name(n)) => n,
                None => {
                    return Err(BeaconError::Validation(
                        "filter 'host' needs a name or NCBITaxon:<id>".into(),
                    ))
                }
            });
        }
        "sampleType" => {
            require_eq(f, op)?;
            let raw = text_value(f)?;
            out.sample_type = Some(ferrum_core::normalize_sample_type(&raw).ok_or_else(|| {
                BeaconError::Validation("filter 'sampleType' needs a text value".into())
            })?);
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

fn require_eq(f: &BeaconFilter, op: &str) -> Result<(), BeaconError> {
    if op == "=" {
        Ok(())
    } else {
        Err(BeaconError::Validation(format!(
            "filter '{}' supports operator '=' only",
            f.id
        )))
    }
}

/// Narrow the inclusive collection-day range. `>` and `<` move the bound by one day.
fn merge_collection_date(
    out: &mut PathogenFilterParams,
    f: &BeaconFilter,
    op: &str,
) -> Result<(), BeaconError> {
    let raw = text_value(f)?;
    let day = ferrum_core::parse_collection_date(&raw).ok_or_else(|| {
        BeaconError::Validation(
            "filter 'collectionDate' needs a full ISO 8601 date YYYY-MM-DD".into(),
        )
    })?;
    let (from, to) = match op {
        "=" => (Some(day), Some(day)),
        ">=" => (Some(day), None),
        ">" => (day.next_day(), None),
        "<=" => (None, Some(day)),
        "<" => (None, day.previous_day()),
        _ => {
            return Err(BeaconError::Validation(
                "filter 'collectionDate' supports operators =, >=, >, <= and <".into(),
            ))
        }
    };
    if let Some(d) = from {
        let d = ferrum_core::format_collection_date(d);
        // ISO days compare correctly as text.
        if out
            .collection_date_from
            .as_deref()
            .is_none_or(|cur| d.as_str() > cur)
        {
            out.collection_date_from = Some(d);
        }
    }
    if let Some(d) = to {
        let d = ferrum_core::format_collection_date(d);
        if out
            .collection_date_to
            .as_deref()
            .is_none_or(|cur| d.as_str() < cur)
        {
            out.collection_date_to = Some(d);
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
    p.organism.is_some()
        || p.amr_gene.is_some()
        || p.serotype.is_some()
        || p.min_qscore.is_some()
        || p.collection_date_from.is_some()
        || p.collection_date_to.is_some()
        || p.country.is_some()
        || p.host.is_some()
        || p.sample_type.is_some()
}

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
    fn spec_filters_fill_params() {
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
    fn pathogen_filter_id_is_not_a_pathogen_filter_any_more() {
        // G7: the v0.4.x `PathoGenFilter` id is gone; without an operator it is not a
        // pathogen filter and constrains nothing here.
        let f = BeaconFilter::with_id("PathoGenFilter");
        assert!(!is_pathogen_filter(&f));
        let p = merge_pathogen_params(
            PathogenFilterParams::default(),
            &[BeaconFilterExpr::Single(f)],
        )
        .unwrap();
        assert!(!has_pathogen_params(&p));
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

    #[test]
    fn sample_metadata_filters_parse_and_normalize() {
        let p = merge_pathogen_params(
            PathogenFilterParams::default(),
            &[
                alnum("country", "=", serde_json::json!("ke")),
                alnum("host", "=", serde_json::json!("Homo_sapiens")),
                alnum("sampleType", "=", serde_json::json!(" Stool ")),
            ],
        )
        .unwrap();
        assert_eq!(p.country.as_deref(), Some("KE"));
        assert_eq!(p.host.as_deref(), Some("Homo sapiens"));
        assert_eq!(p.sample_type.as_deref(), Some("stool"));
        assert!(has_pathogen_params(&p));

        let p = merge_pathogen_params(
            PathogenFilterParams::default(),
            &[alnum("host", "=", serde_json::json!("NCBITaxon:9606"))],
        )
        .unwrap();
        assert_eq!(p.host.as_deref(), Some("NCBITaxon:9606"));
        // A host filter does not set the pathogen organism.
        assert_eq!(p.organism, None);
    }

    #[test]
    fn collection_date_filters_narrow_one_inclusive_range() {
        let p = merge_pathogen_params(
            PathogenFilterParams::default(),
            &[
                alnum("collectionDate", ">=", serde_json::json!("2024-01-01")),
                alnum("collectionDate", ">", serde_json::json!("2024-02-29")),
                alnum("collectionDate", "<", serde_json::json!("2024-06-01")),
                alnum("collectionDate", "<=", serde_json::json!("2024-12-31")),
            ],
        )
        .unwrap();
        assert_eq!(p.collection_date_from.as_deref(), Some("2024-03-01"));
        assert_eq!(p.collection_date_to.as_deref(), Some("2024-05-31"));

        let p = merge_pathogen_params(
            PathogenFilterParams::default(),
            &[alnum(
                "collectionDate",
                "=",
                serde_json::json!("2024-03-07"),
            )],
        )
        .unwrap();
        assert_eq!(p.collection_date_from.as_deref(), Some("2024-03-07"));
        assert_eq!(p.collection_date_to.as_deref(), Some("2024-03-07"));
    }

    #[test]
    fn sample_metadata_filters_refuse_bad_values() {
        for f in [
            alnum("collectionDate", ">=", serde_json::json!("2024-03")),
            alnum("collectionDate", "!", serde_json::json!("2024-03-01")),
            alnum("country", "=", serde_json::json!("Kenya")),
            alnum("country", ">=", serde_json::json!("KE")),
            alnum("host", "=", serde_json::json!("   ")),
            alnum("sampleType", "<", serde_json::json!("stool")),
        ] {
            assert!(
                merge_pathogen_params(PathogenFilterParams::default(), std::slice::from_ref(&f))
                    .is_err(),
                "{f:?}"
            );
        }
    }

    #[test]
    fn sample_metadata_terms_are_listed() {
        for id in ["collectionDate", "country", "host", "sampleType"] {
            assert!(ALPHANUMERIC_TERMS.iter().any(|(t, _)| *t == id), "{id}");
            assert!(is_pathogen_filter(&BeaconFilter {
                operator: Some("=".into()),
                ..BeaconFilter::with_id(id)
            }));
        }
    }
}
