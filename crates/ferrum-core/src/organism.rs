// SPDX-License-Identifier: Apache-2.0
//! Organism names for pathogen annotations, Beacon pathogen filters and Outbreak Mode.
//!
//! Labs write the same organism in different ways: `Vibrio cholerae`, `Vibrio_cholerae`,
//! `vibrio  cholerae`. Ferrum stores a normalized display form ([`normalize_organism`]) and
//! compares names case-insensitively ([`organisms_match`]). An NCBI Taxonomy ID
//! (`NCBITaxon:666`, `taxid:666` or `666`) is parsed by [`parse_taxon_id`].
//!
//! Sample metadata of a pathogen annotation (F1) is normalized here too, so the DRS write
//! path and the Beacon filters agree: collection date ([`parse_collection_date`]), country
//! ([`normalize_country`]) and sample type ([`normalize_sample_type`]). The host is an
//! organism name or taxon ID like the pathogen itself.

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

/// Longest sample type accepted (characters).
pub const SAMPLE_TYPE_MAX_LEN: usize = 128;

/// Collection date as a full ISO 8601 calendar date `YYYY-MM-DD`. Partial dates (`2024`,
/// `2024-03`) are refused: Beacon date filters compare whole days.
pub fn parse_collection_date(raw: &str) -> Option<time::Date> {
    let t = raw.trim();
    let b = t.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i32> {
        let part = t.get(r)?;
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let month = time::Month::try_from(u8::try_from(m).ok()?).ok()?;
    time::Date::from_calendar_date(y, month, u8::try_from(d).ok()?).ok()
}

/// `YYYY-MM-DD` form of a date, as stored and as bound in SQL.
pub fn format_collection_date(d: time::Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

/// Country as an ISO 3166-1 alpha-2 code in upper case (`ke` → `KE`). Other forms
/// (names, alpha-3) are refused so that filters compare one spelling.
pub fn normalize_country(raw: &str) -> Option<String> {
    let t = raw.trim();
    (t.len() == 2 && t.bytes().all(|b| b.is_ascii_alphabetic())).then(|| t.to_ascii_uppercase())
}

/// Sample type (`stool`, `blood`, `environmental water`): trimmed, whitespace collapsed,
/// lower case. `None` when empty, too long or containing control characters.
pub fn normalize_sample_type(raw: &str) -> Option<String> {
    if raw.chars().any(|c| c.is_control() && !c.is_whitespace()) {
        return None;
    }
    let v = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    (!v.is_empty() && v.chars().count() <= SAMPLE_TYPE_MAX_LEN).then_some(v)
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

    #[test]
    fn collection_dates_are_full_iso_days() {
        let d = parse_collection_date(" 2024-03-07 ").unwrap();
        assert_eq!(format_collection_date(d), "2024-03-07");
        assert!(parse_collection_date("2024-02-29").is_some());
        assert!(parse_collection_date("2023-02-29").is_none());
        assert!(parse_collection_date("2024-03").is_none());
        assert!(parse_collection_date("2024").is_none());
        assert!(parse_collection_date("2024-13-01").is_none());
        assert!(parse_collection_date("2024/03/07").is_none());
        assert!(parse_collection_date("+024-03-07").is_none());
    }

    #[test]
    fn countries_are_alpha2_upper_case() {
        assert_eq!(normalize_country(" ke ").as_deref(), Some("KE"));
        assert_eq!(normalize_country("ZA").as_deref(), Some("ZA"));
        assert_eq!(normalize_country("KEN"), None);
        assert_eq!(normalize_country("Kenya"), None);
        assert_eq!(normalize_country("K1"), None);
        assert_eq!(normalize_country(""), None);
    }

    #[test]
    fn sample_types_are_lower_case_and_bounded() {
        assert_eq!(
            normalize_sample_type("  Environmental   Water ").as_deref(),
            Some("environmental water")
        );
        assert_eq!(normalize_sample_type("   "), None);
        assert_eq!(normalize_sample_type("stool\u{0}"), None);
        assert_eq!(
            normalize_sample_type(&"x".repeat(SAMPLE_TYPE_MAX_LEN + 1)),
            None
        );
    }
}
