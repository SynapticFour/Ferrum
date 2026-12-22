// SPDX-License-Identifier: Apache-2.0
//! `ferrum submission`: what an archive needs, and the package it asks for.
//!
//! Until 22 Dec 2026 docs/OUTBREAK-MODE.md told operators to run `ferrum outbreak
//! package`. No such command existed: the packaging function was reachable from the
//! library and from nowhere else. This is the command, and it works for any archive that
//! has a profile under `profiles/submission/`.

use ferrum_submission::{build, built_in, check, read, Profile, Report, Severity};
use std::path::{Path, PathBuf};

pub struct CheckOpts {
    pub profile: String,
    pub records: PathBuf,
}

pub struct PackageOpts {
    pub profile: String,
    pub records: PathBuf,
    pub output: PathBuf,
    /// Build even when the archive would refuse it, with those columns empty.
    pub force: bool,
    /// One package per record. ENA's manifest describes one run, so ten runs are ten
    /// packages: output-1.tar.gz … output-10.tar.gz beside the name given.
    pub split: bool,
}

/// One JSON object, or an array of them.
pub fn read_records(path: &Path) -> Result<Vec<serde_json::Value>, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let parsed: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(match parsed {
        serde_json::Value::Array(items) => items,
        other => vec![other],
    })
}

/// A built-in profile by id, or a profile file by path.
pub fn load_profile(which: &str) -> Result<Profile, String> {
    if let Some(profile) = built_in().remove(which) {
        return Ok(profile);
    }
    let path = Path::new(which);
    if path.is_file() {
        return read(path).map_err(|e| e.to_string());
    }
    Err(format!(
        "no profile `{which}`: this build ships {}, and no file of that name exists",
        built_in().keys().cloned().collect::<Vec<_>>().join(", ")
    ))
}

pub fn list() {
    for (id, profile) in built_in() {
        let status = match profile.status.as_deref() {
            Some(s) => format!("  [{s}]"),
            None => String::new(),
        };
        println!("{id}  {}  {}{status}", profile.archive, profile.title);
        println!(
            "    from {} (read {})",
            profile.source.url, profile.source.retrieved
        );
    }
}

pub fn print_report(report: &Report) {
    println!(
        "{} record(s) against {} ({}{})",
        report.records,
        report.archive,
        report.profile,
        report
            .status
            .as_deref()
            .map(|s| format!(", {s}"))
            .unwrap_or_default()
    );
    for note in &report.notes {
        println!("  note: {note}");
    }
    for issue in &report.issues {
        let what = match issue.severity {
            Severity::Error => "the archive refuses",
            Severity::Warning => "worth filling in",
        };
        match issue.record {
            Some(n) => println!("  record {n}: {what}: {}", issue.message),
            None => println!("  {what}: {}", issue.message),
        }
    }
    println!(
        "{} error(s), {} warning(s)",
        report.errors(),
        report.warnings()
    );
}

/// `Ok(false)` = the archive would refuse this; the caller turns that into an exit code,
/// so a script can act on it.
pub fn run_check(opts: CheckOpts) -> Result<bool, String> {
    let profile = load_profile(&opts.profile)?;
    let records = read_records(&opts.records)?;
    let report = check(&profile, &records);
    print_report(&report);
    Ok(report.passes())
}

fn numbered(output: &Path, n: usize) -> PathBuf {
    let name = output
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let (stem, suffix) = match name.find('.') {
        Some(i) => (name[..i].to_string(), name[i..].to_string()),
        None => (name.clone(), String::new()),
    };
    output.with_file_name(format!("{stem}-{n}{suffix}"))
}

pub fn run_package(opts: PackageOpts) -> Result<bool, String> {
    let profile = load_profile(&opts.profile)?;
    let records = read_records(&opts.records)?;
    if opts.split {
        let mut all_passed = true;
        for (i, record) in records.iter().enumerate() {
            let one = [record.clone()];
            let report = check(&profile, &one);
            print_report(&report);
            if !report.passes() && !opts.force {
                eprintln!("record {}: not building, see above.", i + 1);
                all_passed = false;
                continue;
            }
            let package = build(&profile, &one).map_err(|e| e.to_string())?;
            let path = numbered(&opts.output, i + 1);
            std::fs::write(&path, &package.bytes)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            println!("wrote {} ({} bytes)", path.display(), package.bytes.len());
        }
        return Ok(all_passed);
    }
    let report = check(&profile, &records);
    print_report(&report);
    if !report.passes() && !opts.force {
        eprintln!(
            "not building: the archive would refuse this. Fill the fields in, pass --force \
             to build it with those columns empty, or --split when this archive takes one \
             package per record."
        );
        return Ok(false);
    }
    let package = build(&profile, &records).map_err(|e| e.to_string())?;
    std::fs::write(&opts.output, &package.bytes)
        .map_err(|e| format!("{}: {e}", opts.output.display()))?;
    println!(
        "wrote {} ({} bytes)",
        opts.output.display(),
        package.bytes.len()
    );
    for (name, sha) in &package.digests {
        println!("  {sha}  {name}");
    }
    Ok(true)
}
