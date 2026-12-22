// SPDX-License-Identifier: Apache-2.0
//! Submission packages for archives: check first, then build.
//!
//! Two things a submitter needs, in this order. **Check**: against the profile of the
//! archive they are submitting to, which fields are missing and which values the archive
//! will not accept — before anything is sent. **Build**: the files that archive asks for,
//! in one `.tar.gz`, with a manifest that names the profile, the specification it was
//! written from, and the SHA-256 of every file.
//!
//! A field with no value is written empty. This crate never invents one: a package that
//! claims a sequencing platform nobody recorded is worse than one that leaves the column
//! blank, because only the second can be noticed and filled in.

mod build;
mod check;
pub mod profile;

pub use build::{build, Package};
pub use check::{check, Issue, Report, Severity};
pub use profile::{
    built_in, read, Condition, Field, FileKind, FileSpec, Profile, Sequence, Source,
};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum SubmissionError {
    #[error("profile: {0}")]
    Profile(String),
    #[error("packaging: {0}")]
    Package(String),
}

/// One record = one row of a table, one sequence of a FASTA, or the whole submission for a
/// key-value file. Values are read by dotted path, e.g. `pathogen.organism`.
pub type Record = serde_json::Value;

/// The value at a dotted path, as text. Numbers and booleans come out as written; an
/// absent path, a null, or an empty string are all "no value".
pub fn value_at(record: &Record, path: &str) -> Option<String> {
    let mut node = record;
    for part in path.split('.') {
        node = node.get(part)?;
    }
    let text = match node {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        _ => return None,
    };
    (!text.trim().is_empty()).then_some(text)
}
