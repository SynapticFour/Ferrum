// SPDX-License-Identifier: Apache-2.0
//! F7: the check tells a submitter what is missing, and the package carries no invented value.

use ferrum_submission::{build, built_in, check, Severity};
use serde_json::json;

fn complete() -> serde_json::Value {
    json!({
        "submission": {"study": "PRJEB12345"},
        "sample": {"accession": "ERS7654321"},
        "experiment": {
            "name": "typhi-gh-2023-run1",
            "instrument": "Oxford Nanopore MinION",
            "library_source": "GENOMIC",
            "library_selection": "RANDOM",
            "library_strategy": "WGS",
            "description": "Isolate from a blood culture",
        },
        "files": {"fastq": "SRR31394468_1.fastq.gz"},
    })
}

fn profile() -> ferrum_submission::Profile {
    built_in().remove("ena-reads").expect("built-in ena-reads")
}

#[test]
fn a_complete_record_passes_and_needs_no_platform() {
    let report = check(&profile(), &[complete()]);
    assert!(report.passes(), "{:?}", report.issues);
    // PLATFORM is required only without INSTRUMENT, and this record has an instrument.
    assert!(
        !report.issues.iter().any(|i| i.field == "PLATFORM"),
        "{:?}",
        report.issues
    );
}

#[test]
fn a_missing_required_field_is_named_with_the_path_it_would_come_from() {
    let mut record = complete();
    record["experiment"]["library_strategy"] = json!("");
    let report = check(&profile(), &[record]);
    assert!(!report.passes());
    let issue = report
        .issues
        .iter()
        .find(|i| i.field == "LIBRARY_STRATEGY")
        .expect("an issue for the missing strategy");
    assert_eq!(issue.severity, Severity::Error);
    assert_eq!(issue.record, Some(1));
    assert!(
        issue.message.contains("experiment.library_strategy"),
        "{}",
        issue.message
    );
}

#[test]
fn platform_is_required_when_no_instrument_is_recorded() {
    let mut record = complete();
    record["experiment"]["instrument"] = json!(null);
    let report = check(&profile(), &[record]);
    assert!(!report.passes());
    let issue = report
        .issues
        .iter()
        .find(|i| i.field == "PLATFORM")
        .expect("an issue for the missing platform");
    assert!(issue.message.contains("INSTRUMENT"), "{}", issue.message);
}

#[test]
fn an_empty_submission_is_an_error_not_an_empty_package() {
    let report = check(&profile(), &[]);
    assert!(!report.passes());
    assert!(report.issues[0].message.contains("nothing to submit"));
}

#[test]
fn the_manifest_leaves_out_what_nobody_recorded() {
    let package = build(&profile(), &[complete()]).expect("package");
    let text = read_file(&package.bytes, "manifest.txt");
    assert!(text.contains("STUDY PRJEB12345\n"), "{text}");
    assert!(
        text.contains("INSTRUMENT Oxford Nanopore MinION\n"),
        "{text}"
    );
    // Nothing recorded a platform, a library name or an insert size: no line claims one.
    for absent in ["PLATFORM", "LIBRARY_NAME", "INSERT_SIZE", "BAM", "CRAM"] {
        assert!(
            !text.contains(&format!("{absent} ")),
            "{absent} should not be in the manifest: {text}"
        );
    }
}

#[test]
fn the_package_says_which_specification_it_was_built_from() {
    let package = build(&profile(), &[complete()]).expect("package");
    let manifest: serde_json::Value =
        serde_json::from_str(&read_file(&package.bytes, "manifest.json")).expect("json");
    assert_eq!(manifest["profile"], "ena-reads");
    assert_eq!(manifest["records"], 1);
    assert!(manifest["specification"]["url"]
        .as_str()
        .expect("url")
        .starts_with("https://ena-docs.readthedocs.io/"));
    assert_eq!(manifest["specification"]["retrieved"], "2026-12-22");
    // Every file carries its SHA-256, manifest.json included.
    let files = manifest["files"].as_array().expect("files");
    assert_eq!(files.len(), 1, "one manifest.txt beside manifest.json");
    assert_eq!(
        files[0]["sha256"].as_str().expect("sha").len(),
        64,
        "a SHA-256 is 64 hex digits"
    );
    assert_eq!(package.digests.len(), 2);
}

#[test]
fn a_value_holding_the_separator_cannot_shift_the_file() {
    let mut record = complete();
    record["experiment"]["description"] = json!("two lines\nand a space, kept readable");
    let package = build(&profile(), &[record]).expect("package");
    let text = read_file(&package.bytes, "manifest.txt");
    let description = text
        .lines()
        .find(|l| l.starts_with("DESCRIPTION "))
        .expect("a description line");
    assert!(!description.contains('\n'));
    assert!(
        description.contains("two lines and a space"),
        "{description}"
    );
}

fn read_file(targz: &[u8], want: &str) -> String {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(targz));
    for entry in archive.entries().expect("entries") {
        let mut entry = entry.expect("entry");
        let path = entry.path().expect("path").display().to_string();
        if path == want {
            let mut out = String::new();
            std::io::Read::read_to_string(&mut entry, &mut out).expect("read");
            return out;
        }
    }
    panic!("{want} is not in the package");
}

#[test]
fn a_submission_without_a_read_file_is_refused() {
    let mut record = complete();
    record["files"] = json!({});
    let report = check(&profile(), &[record]);
    assert!(!report.passes());
    let issue = report
        .issues
        .iter()
        .find(|i| i.field.contains("FASTQ"))
        .expect("an issue naming the read file");
    assert!(issue.message.contains("one of"), "{}", issue.message);
}

#[test]
fn every_built_in_profile_names_the_specification_it_came_from() {
    for (id, profile) in built_in() {
        assert!(!profile.archive.is_empty(), "{id}: no archive");
        assert!(
            profile.source.url.starts_with("https://"),
            "{id}: the source must be a page anyone can open"
        );
        assert!(
            profile.source.retrieved.len() == 10 && profile.source.retrieved.starts_with("20"),
            "{id}: the source needs the day it was read, as 2026-12-22"
        );
        assert!(!profile.files.is_empty(), "{id}: no files");
        for file in &profile.files {
            for group in &file.one_of {
                for name in group {
                    assert!(
                        file.fields.iter().any(|f| &f.name == name),
                        "{id}: one_of names {name}, which is not a field of {}",
                        file.name
                    );
                }
            }
        }
    }
}

/// `notes` once stood after `[source]` in both shipped profiles, which made it a key of
/// that table; serde dropped it without a word and no submitter ever saw the notes.
#[test]
fn every_built_in_profile_still_carries_its_notes() {
    for (id, profile) in built_in() {
        assert!(
            !profile.notes.is_empty(),
            "{id}: notes are gone — is `notes` below a [table] header in the TOML?"
        );
    }
    let report = check(&profile(), &[complete()]);
    assert!(
        report.notes.iter().any(|n| n.contains("Webin-CLI")),
        "the report shows the profile's notes: {:?}",
        report.notes
    );
}
