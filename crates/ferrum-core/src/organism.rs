// SPDX-License-Identifier: Apache-2.0
//! Organism names for pathogen annotations, Beacon pathogen filters and Outbreak Mode.
//!
//! Labs write the same organism in different ways: `Vibrio cholerae`, `Vibrio_cholerae`,
//! `vibrio  cholerae`. Ferrum stores a normalized display form ([`normalize_organism`]) and
//! compares names case-insensitively ([`organisms_match`]). An NCBI Taxonomy ID
//! (`NCBITaxon:666`, `taxid:666` or `666`) is parsed by [`parse_taxon_id`].

/// Display form: trimmed, underscores as spaces, runs of whitespace collapsed to one space.
/// Case is kept (`SARS-CoV-2` stays as written).
pub fn normalize_organism(raw: &str) -> String {
    raw.replace('_', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Comparison key: [`normalize_organism`] in lower case.
pub fn organism_key(raw: &str) -> String {
    normalize_organism(raw).to_lowercase()
}

/// True when both names refer to the same organism after normalization.
/// Empty names never match, and there is no substring matching: a policy for
/// `Vibrio cholerae` does not cover `Vibrio parahaemolyticus`.
pub fn organisms_match(a: &str, b: &str) -> bool {
    let (a, b) = (organism_key(a), organism_key(b));
    !a.is_empty() && a == b
}

/// NCBI Taxonomy ID from `NCBITaxon:666`, `taxid:666` or a bare positive number.
pub fn parse_taxon_id(raw: &str) -> Option<i64> {
    let t = raw.trim();
    let digits = ["ncbitaxon:", "taxid:", "taxon:"]
        .iter()
        .find_map(|p| {
            t.get(..p.len())
                .filter(|head| head.eq_ignore_ascii_case(p))
                .map(|_| t[p.len()..].trim())
        })
        .unwrap_or(t);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<i64>().ok().filter(|n| *n > 0)
}

/// Organism filter as the Beacon pathogen queries bind it: either a name (normalized) or a
/// taxon ID, never both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrganismFilter {
    Name(String),
    Taxon(i64),
}

impl OrganismFilter {
    pub fn parse(raw: &str) -> Option<Self> {
        if let Some(id) = parse_taxon_id(raw) {
            return Some(Self::Taxon(id));
        }
        let name = normalize_organism(raw);
        (!name.is_empty()).then_some(Self::Name(name))
    }

    /// `(organism, taxon_id)` for SQL parameters `$1` and `$5`.
    pub fn binds(filter: Option<&Self>) -> (Option<String>, Option<i64>) {
        match filter {
            Some(Self::Name(n)) => (Some(n.clone()), None),
            Some(Self::Taxon(t)) => (None, Some(*t)),
            None => (None, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_underscores_and_whitespace_and_keeps_case() {
        assert_eq!(normalize_organism("  Vibrio_cholerae "), "Vibrio cholerae");
        assert_eq!(normalize_organism("Vibrio \t  cholerae"), "Vibrio cholerae");
        assert_eq!(normalize_organism("SARS-CoV-2"), "SARS-CoV-2");
        assert_eq!(normalize_organism("   "), "");
    }

    #[test]
    fn matches_spellings_but_not_other_species() {
        assert!(organisms_match("Monkeypox_virus", "monkeypox virus"));
        assert!(organisms_match("Vibrio cholerae", "VIBRIO_CHOLERAE"));
        assert!(!organisms_match("Vibrio", "Vibrio cholerae"));
        assert!(!organisms_match(
            "Vibrio cholerae",
            "Vibrio parahaemolyticus"
        ));
        assert!(!organisms_match("", ""));
    }

    #[test]
    fn parses_taxon_ids() {
        assert_eq!(parse_taxon_id("NCBITaxon:666"), Some(666));
        assert_eq!(parse_taxon_id("ncbitaxon: 1773"), Some(1773));
        assert_eq!(parse_taxon_id("taxid:2697049"), Some(2697049));
        assert_eq!(parse_taxon_id("666"), Some(666));
        assert_eq!(parse_taxon_id("0"), None);
        assert_eq!(parse_taxon_id("Vibrio cholerae"), None);
        assert_eq!(parse_taxon_id("NCBITaxon:"), None);
        assert_eq!(parse_taxon_id("12a"), None);
    }

    #[test]
    fn filter_binds_name_or_taxon() {
        assert_eq!(
            OrganismFilter::binds(OrganismFilter::parse("Vibrio_cholerae").as_ref()),
            (Some("Vibrio cholerae".into()), None)
        );
        assert_eq!(
            OrganismFilter::binds(OrganismFilter::parse("NCBITaxon:666").as_ref()),
            (None, Some(666))
        );
        assert_eq!(OrganismFilter::parse("  "), None);
    }
}
