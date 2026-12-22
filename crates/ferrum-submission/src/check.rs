// SPDX-License-Identifier: Apache-2.0
//! What the archive would refuse, said before anything is sent.

use crate::profile::{Field, FileKind, Profile};
use crate::{value_at, Record};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// The archive refuses the submission.
    Error,
    /// The submission goes through, but something a curator will ask about is missing.
    Warning,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Issue {
    pub severity: Severity,
    /// Which record, counted from 1 in the order given; `None` for the submission as a whole.
    pub record: Option<usize>,
    /// The archive's own field name.
    pub field: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub profile: String,
    pub archive: String,
    /// `experimental` when the profile was not written from the archive's own template.
    pub status: Option<String>,
    pub records: usize,
    pub issues: Vec<Issue>,
    /// Lines from the profile worth showing a submitter; nothing here was checked.
    pub notes: Vec<String>,
}

impl Report {
    /// Would the archive take it? Warnings do not stop a submission.
    pub fn passes(&self) -> bool {
        !self.issues.iter().any(|i| i.severity == Severity::Error)
    }

    pub fn errors(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == Severity::Error)
            .count()
    }

    pub fn warnings(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == Severity::Warning)
            .count()
    }
}

/// Check every record against the profile.
pub fn check(profile: &Profile, records: &[Record]) -> Report {
    let mut issues = Vec::new();
    if records.is_empty() {
        issues.push(Issue {
            severity: Severity::Error,
            record: None,
            field: String::new(),
            message: "no records: there is nothing to submit".into(),
        });
    }
    for file in &profile.files {
        match file.kind {
            FileKind::Fasta => {
                let Some(seq) = &file.sequence else {
                    continue;
                };
                for (i, record) in records.iter().enumerate() {
                    for (what, path) in [("header", &seq.header_from), ("bases", &seq.bases_from)] {
                        if value_at(record, path).is_none() {
                            issues.push(Issue {
                                severity: Severity::Error,
                                record: Some(i + 1),
                                field: file.name.clone(),
                                message: format!("no {what} for {}: nothing at {path}", file.name),
                            });
                        }
                    }
                }
            }
            FileKind::Keyvalue if records.len() != 1 => {
                issues.push(Issue {
                    severity: Severity::Error,
                    record: None,
                    field: file.name.clone(),
                    message: format!(
                        "{} describes one submission, but {} records were given",
                        file.name,
                        records.len()
                    ),
                });
            }
            _ => {
                for (i, record) in records.iter().enumerate() {
                    for field in &file.fields {
                        check_field(field, record, i, &mut issues);
                    }
                    for group in &file.one_of {
                        let filled = group.iter().any(|name| {
                            file.fields
                                .iter()
                                .find(|f| &f.name == name)
                                .and_then(|f| f.from.as_deref())
                                .and_then(|p| value_at(record, p))
                                .is_some()
                        });
                        if !filled {
                            issues.push(Issue {
                                severity: Severity::Error,
                                record: Some(i + 1),
                                field: group.join(" or "),
                                message: format!(
                                    "the archive needs one of {}; none of them has a value",
                                    group.join(", ")
                                ),
                            });
                        }
                    }
                }
            }
        }
    }
    Report {
        profile: profile.id.clone(),
        archive: profile.archive.clone(),
        status: profile.status.clone(),
        records: records.len(),
        issues,
        notes: profile.notes.clone(),
    }
}

fn check_field(field: &Field, record: &Record, index: usize, issues: &mut Vec<Issue>) {
    if field.constant.is_some() {
        return;
    }
    let value = field.from.as_deref().and_then(|p| value_at(record, p));
    match &value {
        None => {
            let alternative = field
                .required_unless
                .as_deref()
                .map(|other| value_at(record, other).is_some());
            if alternative == Some(true) {
                // The field it stands in for is there: this one is not expected at all.
                return;
            }
            let missing_alternative = alternative == Some(false);
            let condition_met = field.required_if.as_ref().map(|c| {
                value_at(record, &c.from)
                    .map(|v| v.trim().eq_ignore_ascii_case(c.equals.trim()))
                    .unwrap_or(false)
            });
            if field.required || missing_alternative || condition_met == Some(true) {
                let mut message = match (&field.from, &field.required_unless) {
                    (Some(path), _) if condition_met == Some(true) => {
                        let c = field.required_if.as_ref().expect("checked above");
                        format!(
                            "the archive needs {} when {} is \"{}\"; nothing at {path}",
                            field.name, c.from, c.equals
                        )
                    }
                    (Some(path), Some(other)) => format!(
                        "the archive needs {} or {other}; nothing at {path} either",
                        field.name
                    ),
                    (Some(path), None) => {
                        format!("the archive needs {}; nothing at {path}", field.name)
                    }
                    (None, _) => format!(
                        "the archive needs {}, and the profile says nowhere to read it from",
                        field.name
                    ),
                };
                if let Some(note) = &field.note {
                    message.push_str(&format!(" ({note})"));
                }
                issues.push(Issue {
                    severity: Severity::Error,
                    record: Some(index + 1),
                    field: field.name.clone(),
                    message,
                });
            } else if field.warn_if_empty {
                issues.push(Issue {
                    severity: Severity::Warning,
                    record: Some(index + 1),
                    field: field.name.clone(),
                    message: format!(
                        "{} is empty ({})",
                        field.name,
                        field.note.as_deref().unwrap_or_default()
                    ),
                });
            }
        }
        Some(text) => {
            if !field.allowed.is_empty() && !field.allowed.iter().any(|a| a == text) {
                issues.push(Issue {
                    severity: Severity::Error,
                    record: Some(index + 1),
                    field: field.name.clone(),
                    message: format!(
                        "{} is \"{text}\"; the archive takes only: {}",
                        field.name,
                        field.allowed.join(", ")
                    ),
                });
            }
        }
    }
}
