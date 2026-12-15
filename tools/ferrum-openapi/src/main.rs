// SPDX-License-Identifier: Apache-2.0

//! `ferrum-openapi [--check] [DIR]` writes (or checks) every committed OpenAPI document
//! in DIR (default `docs/openapi`).

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let check = args.iter().any(|a| a == "--check");
    let mut dir = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("docs/openapi"));
    // Older callers passed the file `docs/openapi/ferrum.openapi.json`.
    if dir.extension().is_some_and(|e| e == "json") {
        dir = dir.parent().map(PathBuf::from).unwrap_or_default();
    }

    let mut stale = Vec::new();
    for (name, json) in ferrum_openapi::all_documents() {
        let path = dir.join(&name);
        if check {
            if fs::read_to_string(&path).ok().as_deref() != Some(json.as_str()) {
                stale.push(path.display().to_string());
            }
            continue;
        }
        if let Err(e) = fs::create_dir_all(&dir).and_then(|_| fs::write(&path, &json)) {
            eprintln!("cannot write {}: {e}", path.display());
            return ExitCode::from(2);
        }
        eprintln!("wrote {}", path.display());
    }
    if !stale.is_empty() {
        for s in &stale {
            eprintln!("{s} is stale or missing");
        }
        eprintln!(
            "Regenerate with: cargo run -p ferrum-openapi -- {}",
            dir.display()
        );
        return ExitCode::from(1);
    }
    if check {
        println!("OpenAPI documents match {}", dir.display());
    }
    ExitCode::SUCCESS
}
