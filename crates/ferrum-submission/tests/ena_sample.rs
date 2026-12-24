// SPDX-License-Identifier: Apache-2.0
//! F7: the step before the reads -- registering the sample.
//!
//! ena-reads needs a SAMPLE that already exists at ENA; its own notes say so. Until this
//! profile there was nothing for that step, so a lab following Ferrum could write the
//! manifest for step two and had to hand-write the XML for step one. These tests cover
//! the two things that make a hand-written sample XML fail at the archive after parsing
//! cleanly everywhere else: the checklist written as an XML attribute instead of a
//! tag/value pair, and an unescaped ampersand in a title.

use ferrum_submission::{build, built_in, check};
use serde_json::json;

fn record() -> serde_json::Value {
    json!({
        "sample": {
            "alias": "KP-ILORIN-2026-014",
            "title": "Klebsiella pneumoniae from a blood culture",
            "taxon_id": "573",
            "checklist": "ERC000028",
            "collection_date": "2026-11-18",
            "country": "Nigeria",
        }
    })
}

fn profile() -> ferrum_submission::Profile {
    built_in()
        .remove("ena-sample")
        .expect("built-in ena-sample")
}

fn sample_xml(records: &[serde_json::Value]) -> String {
    let package = match build(&profile(), records) {
        Ok(package) => package,
        Err(error) => panic!("the package must build: {error}"),
    };
    let tar = flate2::read::GzDecoder::new(&package.bytes[..]);
    let mut archive = tar::Archive::new(tar);
    for entry in archive.entries().expect("entries") {
        let mut entry = entry.expect("entry");
        let path = entry.path().expect("path").to_string_lossy().to_string();
        if path.ends_with("sample.xml") {
            let mut body = String::new();
            std::io::Read::read_to_string(&mut entry, &mut body).expect("read");
            return body;
        }
    }
    panic!("the package carries no sample.xml");
}

#[test]
fn a_complete_record_passes_the_check() {
    let report = check(&profile(), &[record()]);
    assert!(report.passes(), "{:?}", report.issues);
}

#[test]
fn the_taxon_id_is_a_nested_element_and_the_checklist_is_a_tag_value_pair() {
    let xml = sample_xml(&[record()]);
    assert!(
        xml.contains("<SAMPLE_NAME>") && xml.contains("<TAXON_ID>573</TAXON_ID>"),
        "the taxon id must sit inside SAMPLE_NAME:\n{xml}"
    );
    // The detail this profile exists for. ENA-CHECKLIST as an XML attribute parses
    // everywhere and is refused at the archive.
    assert!(
        !xml.contains("ENA-CHECKLIST=\""),
        "the checklist must not be an XML attribute:\n{xml}"
    );
    assert!(
        xml.contains("<TAG>ENA-CHECKLIST</TAG>") && xml.contains("<VALUE>ERC000028</VALUE>"),
        "the checklist must be a tag/value pair:\n{xml}"
    );
    // ENA fills the scientific name in itself, so the profile writes none: a wrong one
    // beside a right taxon id is a contradiction the archive has to resolve.
    assert!(
        !xml.contains("SCIENTIFIC_NAME"),
        "the scientific name is ENA's to fill in:\n{xml}"
    );
    assert!(
        xml.contains("<SAMPLE alias=\"KP-ILORIN-2026-014\">"),
        "{xml}"
    );
}

#[test]
fn the_five_reserved_characters_are_escaped() {
    let mut odd = record();
    odd["sample"]["title"] = json!("E. coli & K. pneumoniae <co-culture>");
    odd["sample"]["alias"] = json!("KP\"2026\"");
    let xml = sample_xml(&[odd]);
    assert!(
        xml.contains("E. coli &amp; K. pneumoniae &lt;co-culture&gt;"),
        "a title with an ampersand must be escaped, or the document is unparseable:\n{xml}"
    );
    assert!(xml.contains("alias=\"KP&quot;2026&quot;\""), "{xml}");
    assert!(
        !xml.contains("& K."),
        "a bare ampersand is left in the document:\n{xml}"
    );
}

#[test]
fn a_record_without_an_alias_is_refused_rather_than_written_empty() {
    let mut without = record();
    without["sample"]["alias"] = json!("");
    let text = match build(&profile(), &[without]) {
        Ok(_) => panic!("an empty alias must not build a document"),
        Err(error) => error.to_string(),
    };
    assert!(
        text.contains("alias"),
        "the error must say what is missing, got: {text}"
    );
}

#[test]
fn several_samples_land_in_one_document() {
    let mut second = record();
    second["sample"]["alias"] = json!("KP-ILORIN-2026-015");
    let xml = sample_xml(&[record(), second]);
    assert_eq!(xml.matches("<SAMPLE alias=").count(), 2, "{xml}");
    assert_eq!(xml.matches("<SAMPLE_SET>").count(), 1, "{xml}");
}
