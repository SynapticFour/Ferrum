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
