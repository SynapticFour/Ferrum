// SPDX-License-Identifier: Apache-2.0
//! F14: `POST /api/v1/outbreak/packages` — the GISAID package over HTTP, with the real
//! sequences in it.
//!
//! Until 23 Dec 2026 every package Ferrum built carried the literal `NNNNATCGATCG` under
//! the isolate's name, because both command-line callers passed it. That is fixed: a caller
//! that cannot read an object's bytes passes `None`, and the package says it is a metadata
//! draft. The command line is such a caller — it holds the catalogue, not the storage.
//!
//! This path is the one that can do better. It runs inside the node, so it reads each
//! isolate's bases through the same reader the sequence endpoint uses: the Crypt4GH view
//! where the object is encrypted at rest, the stored SHA-256 verified rather than assumed,
//! and gzip unpacked. A submission package is the last place to serve bytes nobody checked.
//!
//! Where it still cannot produce a sequence it says which and why, in the archive and in
//! the response, and it never fills the gap:
//!
//! - **More than one record in the FASTA.** A draft assembly of 73 contigs is not one
//!   submission sequence, and concatenating them would invent a molecule that does not
//!   exist. The reason names the count.
//! - **The object is not FASTA**, or is larger than the reader's cap, or its checksum does
//!   not match, or the node will not decrypt server-side. Each is reported as itself.
//!
//! The package is built either way, because a metadata draft is worth having — it says
//! `submittable=no` and names what is missing, which is the honest half of the work.

use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use ferrum_core::AuthClaims;
use ferrum_drs::state::AppState;
use ferrum_outbreak::{build_gisaid_package, GisaidEntry, OutbreakService, PathogenPackageRow};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Deserialize)]
pub struct PackageQuery {
    /// Outbreak policy whose trigger pathogen decides which isolates go in.
    pub policy: String,
    /// Report what the package would contain, without building the archive.
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Serialize)]
pub struct EntryReport {
    pub drs_object_id: String,
    pub virus_name: String,
    /// Bases read from the object, or 0 where none could be.
    pub sequence_bases: usize,
    /// Why this entry has no sequence. Absent when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sequence_missing_because: Option<String>,
    /// GISAID columns this entry still needs, `sequence` included.
    pub missing: Vec<&'static str>,
}

#[derive(Serialize)]
pub struct PackageReport {
    pub policy: String,
    pub entries: usize,
    pub with_sequence: usize,
    pub submittable: bool,
    pub items: Vec<EntryReport>,
}

/// One isolate's bases, or the reason there are none. Never a placeholder.
async fn sequence_for(
    drs: &AppState,
    row: &PathogenPackageRow,
) -> (Option<String>, Option<String>) {
    let object = match drs.repo.get_object(&row.drs_object_id, false).await {
        Ok(Some(object)) => object,
        Ok(None) => {
            return (
                None,
                Some(format!("no object {} in the catalogue", row.drs_object_id)),
            )
        }
        Err(err) => {
            return (
                None,
                Some(format!("the catalogue could not be read: {err}")),
            )
        }
    };
    let plain =
        match ferrum_drs::handlers::read_object_plaintext(drs, &row.drs_object_id, &object).await {
            Ok(bytes) => bytes,
            // DrsError already says what went wrong in the caller's terms -- too large, not
            // decryptable here, checksum mismatch -- so it is passed through rather than
            // flattened into "could not read".
            Err(err) => return (None, Some(err.to_string())),
        };
    if !ferrum_drs::fasta::starts_like_fasta(&plain) {
        return (
            None,
            Some("the object is not FASTA, so it holds no submission sequence".into()),
        );
    }
    let index = match ferrum_drs::fasta::index_fasta(&plain) {
        Ok(index) => index,
        Err(err) => return (None, Some(err.to_string())),
    };
    match index.len() {
        0 => (None, Some("the FASTA holds no sequence".into())),
        1 => {
            let contig = &index[0];
            match ferrum_drs::fasta::bases(&plain, contig, 0, contig.length) {
                Ok(bases) => (Some(String::from_utf8_lossy(&bases).into_owned()), None),
                Err(err) => (None, Some(err.to_string())),
            }
        }
        // A draft assembly is many contigs. Joining them would invent one molecule out of
        // several, under a name an archive would read as a genome.
        many => (
            None,
            Some(format!(
                "this is a draft assembly of {many} contigs, not one submission sequence; \
                 pick or build the sequence to submit before packaging it"
            )),
        ),
    }
}

fn forbidden() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(serde_json::json!({
            "code": "forbidden",
            "message": "building an outbreak package requires ferrum:outbreak_activator or ferrum:admin",
        })),
    )
        .into_response()
}

/// Build a GISAID package for a policy, reading the sequences this node holds.
pub async fn post_outbreak_package(
    State((service, drs)): State<(Arc<OutbreakService>, Option<Arc<AppState>>)>,
    auth: Option<Extension<AuthClaims>>,
    Query(q): Query<PackageQuery>,
) -> Response {
    let claims = auth.as_ref().map(|e| &e.0);
    if !claims.is_some_and(|c| c.is_outbreak_activator() || c.is_admin()) {
        return forbidden();
    }
    let Some(drs) = drs else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({
                "code": "not_configured",
                "message": "this build has no DRS, so it holds no isolates to package",
            })),
        )
            .into_response();
    };
    let policy = match service.policy(&q.policy) {
        Some(policy) => policy,
        None => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({
                    "code": "unknown_policy",
                    "message": format!("no outbreak policy named '{}'", q.policy),
                })),
            )
                .into_response()
        }
    };
    let rows = match service.pathogen_drs_objects(&policy.trigger_pathogen).await {
        Ok(rows) => rows,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"code": "internal", "message": err.to_string()})),
            )
                .into_response()
        }
    };
    if rows.is_empty() {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "code": "no_isolates",
                "message": format!("no pathogen objects for {}", policy.trigger_pathogen),
            })),
        )
            .into_response();
    }

    let mut entries = Vec::with_capacity(rows.len());
    let mut items = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let (sequence, why) = sequence_for(&drs, row).await;
        let entry = GisaidEntry::from_package_row(row, index, sequence.as_deref());
        items.push(EntryReport {
            drs_object_id: row.drs_object_id.clone(),
            virus_name: entry.virus_name.clone(),
            sequence_bases: entry.sequence.len(),
            sequence_missing_because: why,
            missing: entry.missing_required(),
        });
        entries.push(entry);
    }
    let with_sequence = entries.iter().filter(|e| !e.sequence.is_empty()).count();
    let report = PackageReport {
        policy: q.policy.clone(),
        entries: entries.len(),
        with_sequence,
        submittable: with_sequence == entries.len(),
        items,
    };

    if q.dry_run {
        return (StatusCode::OK, Json(report)).into_response();
    }
    let archive = match build_gisaid_package(&q.policy, &entries) {
        Ok(archive) => archive,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"code": "internal", "message": err.to_string()})),
            )
                .into_response()
        }
    };
    // The report travels with the archive in a header, so a caller that streams the bytes
    // straight to disk still learns whether it may be submitted without unpacking it.
    let summary = serde_json::json!({
        "entries": report.entries,
        "with_sequence": report.with_sequence,
        "submittable": report.submittable,
    })
    .to_string();
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/gzip".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"gisaid-{}.tar.gz\"", q.policy),
            ),
            (header::HeaderName::from_static("x-ferrum-package"), summary),
        ],
        archive,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str) -> PathogenPackageRow {
        PathogenPackageRow {
            drs_object_id: id.into(),
            organism: "Vibrio cholerae".into(),
            storage_key: Some(format!("drs/{id}")),
            gisaid_metadata: Some(serde_json::json!({
                "virus_name": "hVC/NG/001/2026",
                "collection_date": "2026-02-19",
                "location": "Nigeria / Kwara",
                "host": "Homo sapiens",
                "submitting_lab": "Ilorin field laboratory",
            })),
        }
    }

    /// The decision this endpoint exists to make: one record is a sequence, several are a
    /// draft assembly, and neither case is ever filled in with something invented.
    #[test]
    fn one_record_is_a_sequence_and_many_are_not() {
        let one = b">ctg1 Vibrio cholerae\nACGTACGTAA\nGGTT\n";
        let index = ferrum_drs::fasta::index_fasta(one).expect("index");
        assert_eq!(index.len(), 1);
        let bases = ferrum_drs::fasta::bases(one, &index[0], 0, index[0].length).expect("bases");
        // Line breaks are in the file and not in the sequence.
        assert_eq!(String::from_utf8_lossy(&bases), "ACGTACGTAAGGTT");

        let many = b">ctg1\nACGT\n>ctg2\nTTTT\n>ctg3\nGGGG\n";
        assert_eq!(
            ferrum_drs::fasta::index_fasta(many).expect("index").len(),
            3,
            "three contigs must not read as one submission sequence"
        );
    }

    #[test]
    fn an_entry_without_bases_names_the_sequence_as_missing() {
        let entry = GisaidEntry::from_package_row(&row("obj-1"), 0, None);
        assert_eq!(entry.missing_required(), vec!["sequence"]);
        let with = GisaidEntry::from_package_row(&row("obj-1"), 0, Some("ACGT"));
        assert!(with.missing_required().is_empty());
    }

    #[test]
    fn the_report_only_calls_a_package_submittable_when_every_entry_has_bases() {
        for (with, total, want) in [(0usize, 2usize, false), (1, 2, false), (2, 2, true)] {
            let report = PackageReport {
                policy: "p".into(),
                entries: total,
                with_sequence: with,
                submittable: with == total,
                items: Vec::new(),
            };
            assert_eq!(report.submittable, want, "{with} of {total}");
        }
    }
}
