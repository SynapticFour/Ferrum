// SPDX-License-Identifier: Apache-2.0
//! `ferrum-checks`: black-box checks of Ferrum-only endpoints (ADR-042).
//!
//! ```text
//! ferrum-checks --base http://127.0.0.1:8080 --suite ont --suite outbreak
//! ferrum-checks --suite all --peer http://peer:8080 --report json
//! ```
//! Exit code 1 when a check fails; skipped checks do not fail the run.

use clap::{Parser, ValueEnum};
use ferrum_checks::{any_failed, run, table, Options, Suite};

#[derive(Clone, Copy, Debug, ValueEnum)]
enum SuiteArg {
    References,
    Ont,
    Outbreak,
    Federation,
    All,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ReportArg {
    Table,
    Json,
}

#[derive(Parser, Debug)]
#[command(
    name = "ferrum-checks",
    about = "Check Ferrum-only endpoints (/api/v1) of a running gateway. GA4GH conformance: HelixTest."
)]
struct Args {
    /// Gateway origin.
    #[arg(long, env = "FERRUM_BASE", default_value = "http://127.0.0.1:8080")]
    base: String,
    /// Suites to run (repeatable).
    #[arg(long = "suite", value_enum, default_values_t = [SuiteArg::All])]
    suites: Vec<SuiteArg>,
    /// Second gateway for the federation suite.
    #[arg(long, env = "FERRUM_PEER_URL")]
    peer: Option<String>,
    /// Bearer token for ingest, Outbreak Mode and audit when authentication is on.
    #[arg(long, env = "FERRUM_BEARER", hide_env_values = true)]
    bearer: Option<String>,
    /// Minimum number of seeded reference genomes.
    #[arg(long, default_value_t = 6)]
    min_references: usize,
    #[arg(long, value_enum, default_value_t = ReportArg::Table)]
    report: ReportArg,
}

#[tokio::main]
async fn main() {
    let args = Args::parse();
    let mut suites: Vec<Suite> = Vec::new();
    for s in &args.suites {
        let add: &[Suite] = match s {
            SuiteArg::All => &Suite::ALL,
            SuiteArg::References => &[Suite::References],
            SuiteArg::Ont => &[Suite::Ont],
            SuiteArg::Outbreak => &[Suite::Outbreak],
            SuiteArg::Federation => &[Suite::Federation],
        };
        for x in add {
            if !suites.contains(x) {
                suites.push(*x);
            }
        }
    }
    let opts = Options {
        base: args.base,
        peer: args.peer,
        bearer: args.bearer,
        min_references: args.min_references,
    };
    let results = run(&suites, &opts).await;
    match args.report {
        ReportArg::Table => print!("{}", table(&results)),
        ReportArg::Json => println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "base": opts.base,
                "suites": suites.iter().map(|s| s.name()).collect::<Vec<_>>(),
                "results": results,
            }))
            .expect("json")
        ),
    }
    if any_failed(&results) {
        std::process::exit(1);
    }
}
