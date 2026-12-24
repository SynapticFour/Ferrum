// SPDX-License-Identifier: Apache-2.0
//! The files the archive asked for, and a manifest saying where they came from.

use crate::profile::{FileKind, Profile};
use crate::{value_at, Record, SubmissionError};
use sha2::{Digest, Sha256};

/// One built package: the archive's files, and the manifest that travels with them.
pub struct Package {
    /// `.tar.gz` bytes.
    pub bytes: Vec<u8>,
    /// File name inside the archive -> SHA-256 of its bytes, manifest.json included.
    pub digests: Vec<(String, String)>,
}

/// Build the package. Fields with no value are written empty: see the crate docs.
pub fn build(profile: &Profile, records: &[Record]) -> Result<Package, SubmissionError> {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for file in &profile.files {
        let body = match file.kind {
            FileKind::Table => table(file, records),
            FileKind::Keyvalue => keyvalue(file, records)?,
            FileKind::Fasta => fasta(file, records)?,
            FileKind::Xml => xml(file, records)?,
        };
        files.push((file.name.clone(), body.into_bytes()));
    }

    let mut digests: Vec<(String, String)> = files
        .iter()
        .map(|(name, data)| (name.clone(), hex::encode(Sha256::digest(data))))
        .collect();

    let manifest = serde_json::json!({
        "profile": profile.id,
        "archive": profile.archive,
        "title": profile.title,
        "status": profile.status,
        "specification": {
            "url": profile.source.url,
            "retrieved": profile.source.retrieved,
            "section": profile.source.section,
        },
        "records": records.len(),
        "files": digests
            .iter()
            .map(|(name, sha)| serde_json::json!({ "name": name, "sha256": sha }))
            .collect::<Vec<_>>(),
        "built_by": "ferrum-submission",
        "note": "Empty fields are fields nobody recorded. Nothing here was filled in by Ferrum.",
    });
    let manifest_bytes = (serde_json::to_string_pretty(&manifest)
        .map_err(|e| SubmissionError::Package(e.to_string()))?
        + "\n")
        .into_bytes();
    digests.push((
        "manifest.json".into(),
        hex::encode(Sha256::digest(&manifest_bytes)),
    ));
    files.push(("manifest.json".into(), manifest_bytes));

    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut tar = tar::Builder::new(encoder);
    for (name, data) in &files {
        let mut header = tar::Header::new_gnu();
        header
            .set_path(name)
            .map_err(|e| SubmissionError::Package(e.to_string()))?;
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(0);
        header.set_cksum();
        tar.append(&header, data.as_slice())
            .map_err(|e| SubmissionError::Package(e.to_string()))?;
    }
    tar.finish()
        .map_err(|e| SubmissionError::Package(e.to_string()))?;
    let bytes = tar
        .into_inner()
        .map_err(|e| SubmissionError::Package(e.to_string()))?
        .finish()
        .map_err(|e| SubmissionError::Package(e.to_string()))?;
    Ok(Package { bytes, digests })
}

/// A value as it goes into a separated file: the separator and the line breaks that would
/// break the file are replaced by a space, so one odd value cannot shift every column.
fn escaped(value: &str, separator: &str) -> String {
    let mut out = value.replace(['\n', '\r'], " ");
    if !separator.is_empty() {
        out = out.replace(separator, " ");
    }
    out.trim().to_string()
}

fn table(file: &crate::profile::FileSpec, records: &[Record]) -> String {
    let sep = file.separator();
    let mut out = String::new();
    if file.has_header() {
        let names: Vec<&str> = file.fields.iter().map(|f| f.name.as_str()).collect();
        out.push_str(&names.join(sep));
        out.push('\n');
    }
    for record in records {
        let cells: Vec<String> = file
            .fields
            .iter()
            .map(|f| {
                let raw = f
                    .constant
                    .clone()
                    .or_else(|| f.from.as_deref().and_then(|p| value_at(record, p)))
                    .unwrap_or_default();
                escaped(&raw, sep)
            })
            .collect();
        out.push_str(&cells.join(sep));
        out.push('\n');
    }
    out
}

/// One element per record: the shape an archive registers a sample in.
///
/// The names all come from the profile. ENA's own documentation is the reason for the
/// two details that are easy to get wrong by hand: the taxon id must be given and the
/// archive fills in the scientific name itself, and ENA-CHECKLIST is a tag/value pair
/// inside the attribute block rather than an attribute of the element. A sample XML that
/// writes the checklist as an XML attribute is accepted by any XML parser and rejected by
/// ENA, which is exactly the kind of afternoon this profile exists to save.
fn xml(file: &crate::profile::FileSpec, records: &[Record]) -> Result<String, SubmissionError> {
    let (Some(root), Some(record_element)) = (file.root.as_deref(), file.record.as_deref()) else {
        return Err(SubmissionError::Package(format!(
            "{} is an XML file, but the profile names no root or record element",
            file.name
        )));
    };
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str(&format!("<{root}>\n"));
    for record in records {
        let alias = file
            .alias_from
            .as_deref()
            .and_then(|p| value_at(record, p))
            .unwrap_or_default();
        // The alias is the submitter's own name for the sample, and the archive cannot
        // invent it. Writing an empty alias would produce a document that parses and then
        // fails at the archive, so say it here instead.
        if alias.is_empty() {
            return Err(SubmissionError::Package(format!(
                "{}: no alias for a record, and {} needs one per {record_element}",
                file.name,
                file.alias_from.as_deref().unwrap_or("the profile")
            )));
        }
        out.push_str(&format!(
            "  <{record_element} alias=\"{}\">\n",
            xml_escape(&alias)
        ));

        // Nested elements first, in the order the profile lists them, grouped by parent:
        // SAMPLE_NAME/TAXON_ID and SAMPLE_NAME/SCIENTIFIC_NAME share one SAMPLE_NAME.
        let mut nested: Vec<(Vec<String>, String)> = Vec::new();
        let mut pairs: Vec<(String, String)> = Vec::new();
        for field in &file.fields {
            let value = field
                .constant
                .clone()
                .or_else(|| field.from.as_deref().and_then(|p| value_at(record, p)));
            let Some(value) = value else {
                continue;
            };
            if value.is_empty() {
                continue;
            }
            match field.element.as_deref() {
                Some(path) => nested.push((path.split('/').map(str::to_string).collect(), value)),
                None => pairs.push((field.name.clone(), value)),
            }
        }
        let mut open: Vec<String> = Vec::new();
        for (path, value) in &nested {
            let (parents, leaf) = path.split_at(path.len().saturating_sub(1));
            while open.len() > parents.len() || (!open.is_empty() && open.as_slice() != parents) {
                let closing = open.pop().expect("open is not empty");
                out.push_str(&format!("{}</{closing}>\n", "  ".repeat(open.len() + 2)));
            }
            for parent in &parents[open.len()..] {
                out.push_str(&format!("{}<{parent}>\n", "  ".repeat(open.len() + 2)));
                open.push(parent.clone());
            }
            let name = leaf.first().map(String::as_str).unwrap_or_default();
            out.push_str(&format!(
                "{}<{name}>{}</{name}>\n",
                "  ".repeat(open.len() + 2),
                xml_escape(value)
            ));
        }
        while let Some(closing) = open.pop() {
            out.push_str(&format!("{}</{closing}>\n", "  ".repeat(open.len() + 2)));
        }

        if !pairs.is_empty() {
            let Some(attributes) = &file.attributes else {
                return Err(SubmissionError::Package(format!(
                    "{} has fields that are not elements, but the profile names no attribute block for them",
                    file.name
                )));
            };
            out.push_str(&format!("    <{}>\n", attributes.wrapper));
            for (name, value) in pairs {
                out.push_str(&format!("      <{}>\n", attributes.item));
                out.push_str(&format!(
                    "        <{t}>{}</{t}>\n",
                    xml_escape(&name),
                    t = attributes.tag
                ));
                out.push_str(&format!(
                    "        <{v}>{}</{v}>\n",
                    xml_escape(&value),
                    v = attributes.value
                ));
                out.push_str(&format!("      </{}>\n", attributes.item));
            }
            out.push_str(&format!("    </{}>\n", attributes.wrapper));
        }
        out.push_str(&format!("  </{record_element}>\n"));
    }
    out.push_str(&format!("</{root}>\n"));
    Ok(out)
}

/// The five characters XML reserves. A sample name with an ampersand in it is not
/// exotic -- "E. coli & K. pneumoniae co-culture" is a real title -- and an unescaped
/// one makes the whole document unparseable at the archive.
fn xml_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn keyvalue(
    file: &crate::profile::FileSpec,
    records: &[Record],
) -> Result<String, SubmissionError> {
    let [record] = records else {
        return Err(SubmissionError::Package(format!(
            "{} describes one submission, but {} records were given",
            file.name,
            records.len()
        )));
    };
    let sep = file.separator();
    let mut out = String::new();
    for field in &file.fields {
        let value = field
            .constant
            .clone()
            .or_else(|| field.from.as_deref().and_then(|p| value_at(record, p)));
        // A key-value manifest lists what is known. An empty line for an optional field
        // would read as "recorded, and empty"; leaving it out says nobody recorded it.
        let Some(value) = value else {
            continue;
        };
        out.push_str(&field.name);
        out.push_str(sep);
        out.push_str(&escaped(&value, "\n"));
        out.push('\n');
    }
    Ok(out)
}

fn fasta(file: &crate::profile::FileSpec, records: &[Record]) -> Result<String, SubmissionError> {
    let Some(sequence) = &file.sequence else {
        return Err(SubmissionError::Package(format!(
            "{} is a FASTA file, but the profile says nothing about where its sequences come from",
            file.name
        )));
    };
    let mut out = String::new();
    for (i, record) in records.iter().enumerate() {
        let header = value_at(record, &sequence.header_from).ok_or_else(|| {
            SubmissionError::Package(format!(
                "record {}: no header for {} (nothing at {})",
                i + 1,
                file.name,
                sequence.header_from
            ))
        })?;
        let bases = value_at(record, &sequence.bases_from).ok_or_else(|| {
            SubmissionError::Package(format!(
                "record {}: no sequence for {} (nothing at {})",
                i + 1,
                file.name,
                sequence.bases_from
            ))
        })?;
        out.push('>');
        out.push_str(&escaped(&header, "\n"));
        out.push('\n');
        for line in bases
            .as_bytes()
            .chunks(60)
            .map(|c| String::from_utf8_lossy(c).to_string())
        {
            out.push_str(line.trim());
            out.push('\n');
        }
    }
    Ok(out)
}
