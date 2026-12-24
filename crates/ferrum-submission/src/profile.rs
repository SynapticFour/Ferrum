// SPDX-License-Identifier: Apache-2.0
//! What an archive wants, as data.
//!
//! A profile is a TOML file, not Rust: adding an archive, or following a change in one
//! archive's spec, must not mean a release. Each profile names the spec it was written
//! from and the day it was read, so a reader can check it against the archive's own page.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One archive's submission package, as its specification describes it.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    /// Stable id used on the command line, e.g. `ena-reads`.
    pub id: String,
    /// The archive this goes to, in the archive's own words, e.g. "ENA (Webin-CLI)".
    pub archive: String,
    /// One line a submitter understands.
    pub title: String,
    /// `experimental` when the profile was written from a standard the archive builds on
    /// rather than from the archive's own template. Shown by `ferrum submission list` and
    /// written into the package manifest, so nobody mistakes it for the archive's word.
    #[serde(default)]
    pub status: Option<String>,
    /// Where this profile's fields come from.
    pub source: Source,
    /// Notes shown with the report; nothing here is checked.
    #[serde(default)]
    pub notes: Vec<String>,
    /// The files the package holds, in the order they are written.
    pub files: Vec<FileSpec>,
}

/// The published specification a profile was written from.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// Page that documents the fields.
    pub url: String,
    /// The day that page was read, ISO 8601. A spec changes; this says how old this is.
    pub retrieved: String,
    /// Which part of the page, when it covers more than one submission kind.
    #[serde(default)]
    pub section: Option<String>,
}

/// How one file of the package is written.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FileSpec {
    /// Name inside the archive, e.g. `manifest.txt`.
    pub name: String,
    /// `table` (one row per record), `keyvalue` (one `KEY<sep>value` line per field, one
    /// file per record is not supported: a key-value file describes the whole submission
    /// when it has exactly one record), or `fasta` (header + sequence per record).
    pub kind: FileKind,
    /// Column separator for `table`, default `,`. For `keyvalue`, what stands between key
    /// and value, default a single space.
    #[serde(default)]
    pub separator: Option<String>,
    /// Whether a `table` file starts with a header line of the column names. Default true.
    #[serde(default)]
    pub header: Option<bool>,
    /// The fields, in order.
    #[serde(default)]
    pub fields: Vec<Field>,
    /// `fasta` only: where the header line and the sequence come from.
    #[serde(default)]
    pub sequence: Option<Sequence>,
    /// Groups of field names of which at least one must carry a value, e.g. the read file:
    /// FASTQ or BAM or CRAM. Without one of them there is nothing to submit.
    #[serde(default)]
    pub one_of: Vec<Vec<String>>,
    /// `xml` only: the document element, e.g. SAMPLE_SET.
    #[serde(default)]
    pub root: Option<String>,
    /// `xml` only: the element for one record, e.g. SAMPLE.
    #[serde(default)]
    pub record: Option<String>,
    /// `xml` only: where the record element's `alias` attribute comes from. The submitter
    /// chooses the alias, so it is the one value the archive cannot fill in.
    #[serde(default)]
    pub alias_from: Option<String>,
    /// `xml` only: the tag/value block for every field that names no element.
    #[serde(default)]
    pub attributes: Option<Attributes>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    Table,
    Keyvalue,
    Fasta,
    /// One element per record, with an alias attribute, a few nested elements and the
    /// rest as tag/value pairs. That is the shape ENA registers a sample in, and the
    /// shape several archives use: the element names come from the profile, so this
    /// crate does not hard-code one archive's vocabulary.
    Xml,
}

/// `xml` only: the tag/value block an archive hangs its free attributes in. For ENA that
/// is SAMPLE_ATTRIBUTES / SAMPLE_ATTRIBUTE / TAG / VALUE; ENA-CHECKLIST is one such pair
/// and not an XML attribute, which is the detail that makes a hand-written sample XML
/// fail validation.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Attributes {
    /// The element that wraps the pairs.
    pub wrapper: String,
    /// The element for one pair.
    pub item: String,
    /// The element holding the name.
    pub tag: String,
    /// The element holding the value.
    pub value: String,
}

/// One column, or one key-value line.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    /// The name the archive uses, written out exactly.
    pub name: String,
    /// Where the value comes from in a record: a dotted path, e.g. `pathogen.organism`.
    #[serde(default)]
    pub from: Option<String>,
    /// A value every record shares, when the archive expects a fixed word.
    #[serde(default)]
    pub constant: Option<String>,
    /// The archive refuses the submission without it.
    #[serde(default)]
    pub required: bool,
    /// Required only when this other field has no value (e.g. PLATFORM without INSTRUMENT).
    #[serde(default)]
    pub required_unless: Option<String>,
    /// Required only when another field carries a particular value, as a standard's
    /// "required if Infection = 'Infection'" reads.
    #[serde(default)]
    pub required_if: Option<Condition>,
    /// The archive accepts only these values.
    #[serde(default)]
    pub allowed: Vec<String>,
    /// `xml` only: write this field as a nested element rather than a tag/value pair,
    /// e.g. `SAMPLE_NAME/TAXON_ID`. A field without this becomes a tag/value pair.
    #[serde(default)]
    pub element: Option<String>,
    /// Shown in the report when the field is missing, to say where the value would come from.
    #[serde(default)]
    pub note: Option<String>,
    /// Say so when this optional field is empty. Off by default: a report that remarks on
    /// every optional field teaches a submitter to ignore it.
    #[serde(default)]
    pub warn_if_empty: bool,
}

/// "Required when `from` says `equals`".
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    /// Dotted path of the field that decides.
    pub from: String,
    /// The value that makes this field required. Compared case-insensitively, because a
    /// laboratory writes "Infection" and "infection" and means the same thing.
    pub equals: String,
}

/// A FASTA file's two parts.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sequence {
    /// Path to the header line's text (without `>`).
    pub header_from: String,
    /// Path to the bases.
    pub bases_from: String,
}

/// The profiles that ship with Ferrum, by id. Add a file under `profiles/submission/`
/// and name it here; everything else about an archive lives in that file.
const BUILT_IN: &[&str] = &[
    include_str!("../../../profiles/submission/ena-reads.toml"),
    include_str!("../../../profiles/submission/africa-cdc-klebsiella.toml"),
    include_str!("../../../profiles/submission/ena-sample.toml"),
];

/// Profiles that ship with Ferrum, by id.
pub fn built_in() -> BTreeMap<String, Profile> {
    let mut out = BTreeMap::new();
    for raw in BUILT_IN {
        let profile: Profile = toml::from_str(raw).expect("a built-in profile must parse");
        out.insert(profile.id.clone(), profile);
    }
    out
}

/// Read one profile from a file, for an archive Ferrum does not ship a profile for.
pub fn read(path: &std::path::Path) -> Result<Profile, crate::SubmissionError> {
    let raw = std::fs::read_to_string(path)
        .map_err(|e| crate::SubmissionError::Profile(format!("{}: {e}", path.display())))?;
    toml::from_str(&raw)
        .map_err(|e| crate::SubmissionError::Profile(format!("{}: {e}", path.display())))
}

impl FileSpec {
    pub(crate) fn separator(&self) -> &str {
        self.separator.as_deref().unwrap_or(match self.kind {
            FileKind::Table => ",",
            FileKind::Keyvalue => " ",
            FileKind::Fasta => "",
            // XML has no separator: the element names carry the structure.
            FileKind::Xml => "",
        })
    }

    pub(crate) fn has_header(&self) -> bool {
        self.header.unwrap_or(true)
    }
}
