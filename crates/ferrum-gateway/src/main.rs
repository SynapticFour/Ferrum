// SPDX-License-Identifier: Apache-2.0
//! Ferrum API Gateway binary: single entrypoint for all GA4GH services.

use clap::{Parser, Subcommand};
use ferrum_gateway::server::run_gateway_server;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Parser)]
#[command(
    name = "ferrum",
    version,
    about = "Ferrum GA4GH Bioinformatics Platform"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Manage the demo stack
    Demo {
        #[command(subcommand)]
        action: DemoAction,
    },
    /// Start the gateway server (default)
    Start,
    /// Read a VCF (plain or gzip) into a Beacon dataset, using this gateway's configuration
    /// and database. For builds without DRS (profile `beacon`), where no upload route feeds
    /// Beacon. The dataset is created when missing (access level `controlled`).
    #[cfg(feature = "beacon")]
    BeaconIndex {
        /// Beacon dataset id; queries without an assemblyId read the "default" dataset
        #[arg(long, default_value = "default")]
        dataset: String,
        /// Name shown at /datasets (default: the id)
        #[arg(long)]
        name: Option<String>,
        /// Assembly of the VCF
        #[arg(long, default_value = "GRCh38")]
        assembly: String,
        /// Who may see the dataset: public, registered or controlled (default: keep the
        /// current level; new datasets are controlled)
        #[arg(long)]
        access_level: Option<String>,
        /// The VCF file
        path: PathBuf,
    },
}

#[derive(Subcommand)]
enum DemoAction {
    /// Start the full demo stack (PostgreSQL + Gateway + UI), or Edge mode when unavailable
    Start {
        /// Force embedded SQLite + local storage (no Docker)
        #[arg(long, alias = "offline")]
        edge: bool,
    },
    /// Stop the demo stack
    Stop,
    /// Show demo stack status
    Status,
}

fn demo_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
    let relative = exe.parent().unwrap_or(&exe).join("..").join("demo");
    if relative.exists() {
        return relative;
    }
    if let Ok(home) = std::env::var("HOME") {
        let installed = PathBuf::from(home).join(".ferrum").join("demo");
        if installed.exists() {
            return installed;
        }
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("demo")
}

fn docker_available() -> bool {
    Command::new("docker")
        .arg("info")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn full_demo_compose() -> Option<PathBuf> {
    if let Ok(repo) = std::env::var("FERRUM_REPO") {
        let compose = PathBuf::from(repo)
            .join("deploy")
            .join("docker-compose.yml");
        if compose.is_file() {
            return Some(compose);
        }
    }
    let cwd = std::env::current_dir().ok()?;
    for ancestor in cwd.ancestors() {
        let compose = ancestor.join("deploy").join("docker-compose.yml");
        if compose.is_file() {
            return Some(compose);
        }
    }
    None
}

/// Where a demo without Docker notes its process id, so `demo stop` and `demo status` find it.
fn edge_pid_file() -> Option<PathBuf> {
    ferrum_embed::default_ferrum_home().map(|home| home.join("demo-edge.pid"))
}

/// Process id of a running demo without Docker. The name is compared, because the system
/// gives the number of a finished process to another one.
fn edge_demo_pid() -> Option<String> {
    let pid = std::fs::read_to_string(edge_pid_file()?).ok()?;
    let pid: u32 = pid.trim().parse().ok()?;
    let found = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "comm="])
        .output()
        .ok()?;
    String::from_utf8_lossy(&found.stdout)
        .contains("ferrum")
        .then(|| pid.to_string())
}

/// `demo stop` and `demo status` for a demo without Docker. `None`: none is running, and the
/// question goes to Docker.
fn edge_demo(action: &DemoAction) -> Option<i32> {
    let pid = edge_demo_pid()?;
    match action {
        DemoAction::Start { .. } => None,
        DemoAction::Status => {
            println!("[ferrum] The demo is running without Docker (process {pid}).");
            println!("[ferrum] Stop it with: ferrum demo stop");
            Some(0)
        }
        DemoAction::Stop => {
            let asked = Command::new("kill").arg(&pid).status();
            for _ in 0..50 {
                if edge_demo_pid().is_none() {
                    println!("[ferrum] Stopped. Your files and the key stay where they are.");
                    return Some(0);
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            eprintln!("[ferrum] Process {pid} is still running ({asked:?}).");
            Some(1)
        }
    }
}

async fn start_edge_mode() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if let Some(pid) = edge_demo_pid() {
        eprintln!("[ferrum] The demo is already running (process {pid}).");
        std::process::exit(1);
    }
    println!("[ferrum] Starting in Edge mode (SQLite + local storage).");
    if let Some(home) = ferrum_embed::default_ferrum_home() {
        println!("[ferrum] Data will be stored at {}/", home.display());
    }
    println!("[ferrum] For the full Docker demo (Postgres, object storage, Keycloak, WES): clone Ferrum and run `make up`, or start Docker and run `ferrum demo start` again.");
    println!("[ferrum] To use production backends, set FERRUM_CONFIG=/path/to/config.toml");
    std::env::set_var("FERRUM_OFFLINE", "1");
    std::env::set_var("FERRUM_DEMO", "1");
    // NON-PILOT: `ferrum demo start --edge` is an open local demo. Operators who already
    // set FERRUM_AUTH__REQUIRE_AUTH keep that value (including true for a gated field node).
    if std::env::var("FERRUM_AUTH__REQUIRE_AUTH").is_err() {
        std::env::set_var("FERRUM_AUTH__REQUIRE_AUTH", "false");
        println!("[ferrum] Demo auth is off (FERRUM_AUTH__REQUIRE_AUTH=false). This is NON-PILOT.");
    }
    let pid_file = edge_pid_file();
    if let Some(file) = &pid_file {
        let noted = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(file, std::process::id().to_string()));
        if let Err(e) = noted {
            eprintln!("[ferrum] `ferrum demo stop` will not find this demo: {e}");
        }
    }
    println!("[ferrum] Stop with Ctrl+C here, or with `ferrum demo stop` in another window.");
    let ended = run_gateway_server().await;
    if let Some(file) = &pid_file {
        let _ = std::fs::remove_file(file);
    }
    ended
}

fn run_docker_demo(demo: &Path) -> std::io::Result<std::process::ExitStatus> {
    if let Some(compose) = full_demo_compose() {
        println!("[ferrum] Using full demo stack: {}", compose.display());
        let repo_root = compose
            .parent()
            .and_then(|deploy| deploy.parent())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        return Command::new("docker")
            .args(["compose", "-f"])
            .arg(&compose)
            .arg("up")
            .arg("-d")
            .arg("--build")
            .current_dir(&repo_root)
            .status();
    }
    let start = demo.join("start.sh");
    if start.is_file() {
        return Command::new("sh").arg(start).status();
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "demo/start.sh not found — reinstall with install.sh or clone github.com/SynapticFour/Ferrum",
    ))
}

/// `FERRUM_WORKER_THREADS` caps Tokio worker threads (default: one per core).
/// Phones and the Pi gain little from one per core and pay in wake-ups.
fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut builder = tokio::runtime::Builder::new_multi_thread();
    builder.enable_all();
    if let Some(n) = std::env::var("FERRUM_WORKER_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n >= 1)
    {
        builder.worker_threads(n);
    }
    builder.build()?.block_on(async_main())
}

async fn async_main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let cli = Cli::parse();

    match cli.command {
        Some(Commands::Demo { action }) => {
            if let Some(code) = edge_demo(&action) {
                std::process::exit(code);
            }
            if !matches!(action, DemoAction::Start { .. }) && !docker_available() {
                eprintln!("[ferrum] No demo is running here, and Docker is not running either.");
                std::process::exit(1);
            }
            let demo = demo_dir();
            let status = match action {
                DemoAction::Start { edge } => {
                    if edge {
                        return start_edge_mode().await;
                    }
                    if !docker_available() {
                        eprintln!("[ferrum] Docker is not running. Starting Edge mode instead.");
                        return start_edge_mode().await;
                    }
                    println!("\n  🧬 Ferrum Demo\n");
                    run_docker_demo(&demo)?
                }
                DemoAction::Stop => {
                    if let Some(compose) = full_demo_compose() {
                        let repo_root = compose
                            .parent()
                            .and_then(|deploy| deploy.parent())
                            .map(PathBuf::from)
                            .unwrap_or_else(|| PathBuf::from("."));
                        Command::new("docker")
                            .args(["compose", "-f"])
                            .arg(&compose)
                            .arg("down")
                            .current_dir(&repo_root)
                            .status()?
                    } else {
                        Command::new("sh").arg(demo.join("stop.sh")).status()?
                    }
                }
                DemoAction::Status => {
                    let compose =
                        full_demo_compose().unwrap_or_else(|| demo.join("docker-compose.demo.yml"));
                    Command::new("docker")
                        .args(["compose", "-f"])
                        .arg(compose)
                        .arg("ps")
                        .status()?
                }
            };
            std::process::exit(status.code().unwrap_or(1));
        }
        Some(Commands::Start) | None => {
            run_gateway_server().await?;
        }
        #[cfg(feature = "beacon")]
        Some(Commands::BeaconIndex {
            dataset,
            name,
            assembly,
            access_level,
            path,
        }) => {
            let n = ferrum_gateway::server::beacon_index(
                &dataset,
                name.as_deref(),
                &assembly,
                access_level.as_deref(),
                &path,
            )
            .await?;
            println!("ferrum beacon-index: {n} variants written to dataset {dataset}");
        }
    }
    Ok(())
}
