// SPDX-License-Identifier: Apache-2.0
//! `ferrum-checks`: black-box checks of Ferrum-only endpoints (ADR-042).
//!
//! ```text
//! ferrum-checks --base http://127.0.0.1:8080 --suite ont --suite outbreak
//! ferrum-checks --suite all --peer http://peer:8080 --report json
//! ferrum-checks --suite crypt4gh --crypt4gh-key client.sec --crypt4gh-object obj-1
//! export HELIXTEST_PASSPORT=$(ferrum-checks passport --broker http://127.0.0.1:8180)
//! ```
//! Exit code 1 when a check fails; skipped checks do not fail the run.

use clap::{Parser, Subcommand, ValueEnum};
use ferrum_checks::{any_failed, run, table, Crypt4ghOptions, InfraOptions, Options, Suite};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, ValueEnum)]
enum SuiteArg {
    References,
    Ont,
    Outbreak,
    Federation,
    Crypt4gh,
    Infra,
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
    #[command(subcommand)]
    command: Option<Command>,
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

    /// Encrypted DRS object for the crypt4gh suite.
    #[arg(long, env = "CRYPT4GH_ENCRYPTED_DRS_OBJECT_ID")]
    crypt4gh_object: Option<String>,
    /// Client Crypt4GH secret key for the crypt4gh suite.
    #[arg(long, env = "CRYPT4GH_CLIENT_SECRET_KEY_PATH")]
    crypt4gh_key: Option<PathBuf>,
    #[arg(
        long,
        env = "CRYPT4GH_CLIENT_KEY_PASSPHRASE",
        hide_env_values = true,
        default_value = ""
    )]
    crypt4gh_passphrase: String,
    /// Base64 client public key (derived from the secret key when absent).
    #[arg(long, env = "CRYPT4GH_CLIENT_PUBLIC_KEY_B64")]
    crypt4gh_public_key: Option<String>,
    /// URL with the node-decrypted bytes (default: Ferrum /api/v1/drs/objects/{id}/stream).
    #[arg(long, env = "C4_PLAIN_DOWNLOAD_URL")]
    crypt4gh_plain_url: Option<String>,

    /// ga4gh-infra broker for the infra suite and the passport command.
    #[arg(long, env = "GA4GH_BROKER_URL", global = true)]
    broker: Option<String>,
    /// Host:port of the mock IdP as seen from here.
    #[arg(
        long,
        env = "MOCK_IDP_HOST",
        default_value = "127.0.0.1:9100",
        global = true
    )]
    mock_idp_host: String,
    /// DRS object the infra suite reads with the broker Passport.
    #[arg(
        long,
        env = "HELIXTEST_AUTH_OBJECT_ID",
        default_value = "test-object-1"
    )]
    passport_object: String,
    /// Configured Outbreak Mode policy for the outbreak suite (activated, then deactivated).
    #[arg(long, env = "FERRUM_OUTBREAK_POLICY")]
    outbreak_policy: Option<String>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Sign in at the ga4gh-infra broker (mock IdP) and print the Passport, e.g. for
    /// HelixTest `HELIXTEST_PASSPORT`.
    Passport,
}

#[tokio::main]
async fn main() {
    let args = Args::parse();
    let infra = args.broker.clone().map(|broker| InfraOptions {
        broker,
        mock_idp_host: args.mock_idp_host.clone(),
    });
    if let Some(Command::Passport) = args.command {
        let Some(infra) = infra else {
            eprintln!("ferrum-checks passport: set --broker or GA4GH_BROKER_URL");
            std::process::exit(2);
        };
        match ferrum_checks::infra::broker_passport(&reqwest::Client::new(), &infra).await {
            Ok(p) => {
                println!("{p}");
                return;
            }
            Err(e) => {
                eprintln!("ferrum-checks passport: {e}");
                std::process::exit(1);
            }
        }
    }
    let mut suites: Vec<Suite> = Vec::new();
    for s in &args.suites {
        let add: &[Suite] = match s {
            SuiteArg::All => &Suite::ALL,
            SuiteArg::References => &[Suite::References],
            SuiteArg::Ont => &[Suite::Ont],
            SuiteArg::Outbreak => &[Suite::Outbreak],
            SuiteArg::Federation => &[Suite::Federation],
            SuiteArg::Crypt4gh => &[Suite::Crypt4gh],
            SuiteArg::Infra => &[Suite::Infra],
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
        crypt4gh: match (args.crypt4gh_key, args.crypt4gh_object) {
            (Some(secret_key), Some(object_id)) => Some(Crypt4ghOptions {
                object_id,
                secret_key,
                passphrase: args.crypt4gh_passphrase,
                public_key_b64: args.crypt4gh_public_key,
                plain_url: args.crypt4gh_plain_url,
            }),
            _ => None,
        },
        infra,
        passport_object_id: args.passport_object,
        outbreak_policy: args.outbreak_policy,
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
