// SPDX-License-Identifier: Apache-2.0
//! F7: the experimental Africa CDC profile, and what "required if" means in a report.

use ferrum_submission::{build, built_in, check, Profile, Severity};
use serde_json::json;

fn profile() -> Profile {
    built_in()
        .remove("africa-cdc-klebsiella")
        .expect("built-in africa-cdc-klebsiella")
}

/// Everything the standard asks for, with no host-associated sample and no repeats.
fn complete() -> serde_json::Value {
    json!({
        "submission": {
            "project_accession": "PRJEB12345",
            "collected_by": "Kenya Medical Research Institute",
            "sequenced_by": "Kenya Medical Research Institute",
            "submitted_by": "Kenya Medical Research Institute",
            "custodian": "Kenya Medical Research Institute",
            "lab_contact": "lab@example.invalid",
        },
        "sample": {"accession": "ERS7654321"},
        "assembly": {"accession": "GCA_002186545.1"},
        "isolate": {
            "genome_source": "Isolate WGS",
            "name": "KP-NG-2009-017",
            "collection_year": 2009,
            "country": "Nigeria",
            "city_or_region": "Lagos",
            "source": "blood culture",
            "source_type": "Human",
            "repeat_status": "Primary isolate",
        },
        "sequence": {"repeat_status": "Primary sequence"},
        "host": {"taxon": "Homo sapiens", "associated": "no"},
        "sampling": {
            "purpose": "Surveillance",
            "study_population": "Hospital inpatients",
            "target_epi": "Carriage",
            "selected_by_organism_trait": "Not selected by organism trait",
        },
    })
}

#[test]
fn the_profile_says_it_is_experimental_and_names_where_it_came_from() {
    let profile = profile();
    assert_eq!(profile.status.as_deref(), Some("experimental"));
    assert!(profile.source.url.contains("Klebsiella-genome-metadata"));
    assert!(
        profile.notes.iter().any(|n| n.contains("EXPERIMENTAL")),
        "a submitter must meet the warning in the report, not only in the file"
    );
}

#[test]
fn a_complete_isolate_passes() {
    let report = check(&profile(), &[complete()]);
    assert!(report.passes(), "{:?}", report.issues);
}

#[test]
fn an_accession_is_needed_and_either_kind_will_do() {
    let mut record = complete();
    record["assembly"] = json!({});
    let report = check(&profile(), &[record.clone()]);
    assert!(!report.passes(), "no run and no assembly accession");

    record["run"] = json!({"accession": "ERR1234567"});
    assert!(
        check(&profile(), &[record]).passes(),
        "a run accession is enough"
    );
}

#[test]
fn a_host_associated_isolate_needs_its_host_fields() {
    let mut record = complete();
    record["host"]["associated"] = json!("yes");
    let report = check(&profile(), &[record.clone()]);
    assert!(!report.passes());
    for field in ["Host tissue sampled", "Infection"] {
        let issue = report
            .issues
            .iter()
            .find(|i| i.field == field)
            .unwrap_or_else(|| panic!("an issue for {field}: {:?}", report.issues));
        assert_eq!(issue.severity, Severity::Error);
        assert!(
            issue.message.contains("host.associated"),
            "the report says which field made it required: {}",
            issue.message
        );
    }

    // With an infection recorded, the disease is required too.
    record["host"]["tissue"] = json!("blood");
    record["host"]["infection"] = json!("Infection");
    let report = check(&profile(), &[record.clone()]);
    assert!(report
        .issues
        .iter()
        .any(|i| i.field == "Host disease" && i.message.contains("host.infection")));

    record["host"]["disease"] = json!("Bacteremia");
    assert!(check(&profile(), &[record]).passes());
}

#[test]
fn a_value_outside_the_standards_list_is_refused() {
    let mut record = complete();
    record["isolate"]["genome_source"] = json!("assembly from reads");
    let report = check(&profile(), &[record]);
    let issue = report
        .issues
        .iter()
        .find(|i| i.field == "Genome source")
        .expect("an issue for the genome source");
    assert!(issue.message.contains("Isolate WGS"), "{}", issue.message);
}

#[test]
fn the_table_is_tab_separated_with_the_standards_own_column_names() {
    let package = build(&profile(), &[complete()]).expect("package");
    let text = read_file(&package.bytes, "klebsiella-isolates.tsv");
    let header = text.lines().next().expect("a header line");
    assert!(
        header.starts_with("Project accession\tSample accession\t"),
        "{header}"
    );
    assert!(
        header.contains("\tData custodian organisation name\t"),
        "{header}"
    );
    let row = text.lines().nth(1).expect("one row");
    assert_eq!(
        row.split('\t').count(),
        header.split('\t').count(),
        "one cell per column"
    );
    // Nothing recorded a travel country: the cell is empty, not invented.
    let columns: Vec<&str> = header.split('\t').collect();
    let cells: Vec<&str> = row.split('\t').collect();
    let travel = columns
        .iter()
        .position(|c| *c == "Travel country")
        .expect("a travel country column");
    assert_eq!(cells[travel], "");
}

#[test]
fn the_manifest_carries_the_experimental_status() {
    let package = build(&profile(), &[complete()]).expect("package");
    let manifest: serde_json::Value =
        serde_json::from_str(&read_file(&package.bytes, "manifest.json")).expect("json");
    assert_eq!(manifest["status"], "experimental");
    assert_eq!(manifest["specification"]["retrieved"], "2026-11-10");
}

fn read_file(targz: &[u8], want: &str) -> String {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(targz));
    for entry in archive.entries().expect("entries") {
        let mut entry = entry.expect("entry");
        if entry.path().expect("path").display().to_string() == want {
            let mut out = String::new();
            std::io::Read::read_to_string(&mut entry, &mut out).expect("read");
            return out;
        }
    }
    panic!("{want} is not in the package");
}
