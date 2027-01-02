// SPDX-License-Identifier: Apache-2.0
//! Layered configuration: defaults, /etc/ferrum, ~/.ferrum, FERRUM_ env, optional --config file.

use crate::pipeline::PipelineConfig;
use serde::Deserialize;
use std::path::{Path, PathBuf};

pub mod watch;

/// Root Ferrum configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct FerrumConfig {
    #[serde(default = "default_bind")]
    pub bind: String,
    pub database: DatabaseConfig,
    #[serde(default)]
    pub auth: AuthConfig,
    #[serde(default)]
    pub services: ServicesConfig,
    #[serde(default)]
    pub storage: StorageConfig,
    #[serde(default)]
    pub encryption: EncryptionConfig,
    #[serde(default)]
    pub pricing: PricingConfig,
    /// A05: CORS. If absent or empty, no wildcard — demo allows localhost UI only when auth is off.
    #[serde(default)]
    pub security: Option<SecurityConfig>,
    /// Workspace invite emails (SMTP). If absent, invites are stored but not emailed.
    #[serde(default)]
    pub email: Option<EmailConfig>,
    /// Lab Kit / machine ingest: upload defaults and limits (`/api/v1/ingest/*`).
    #[serde(default)]
    pub ingest: IngestConfig,
    /// MII Connect (FHIR MII-KDS conformance checks).
    #[serde(default)]
    pub mii_connect: MiiConnectConfig,
    /// Resource-constrained / offline-first deployment profile (Africa laptop mode).
    #[serde(default)]
    pub africa: Option<AfricaProfile>,
    /// Outbreak Mode: policy-based emergency Beacon access (opt-in, disabled by default).
    #[serde(default)]
    pub outbreak: OutbreakConfig,
    /// P2P federated Beacon (opt-in, disabled by default).
    #[serde(default)]
    pub federation: FederationConfig,
    /// Solar/battery-aware operating modes.
    #[serde(default)]
    pub power: PowerConfig,
    /// Bandwidth-adaptive transfer thresholds.
    #[serde(default)]
    pub bandwidth: BandwidthConfig,
    /// GA4GH Service Registry discovery (ga4gh-infra integration).
    #[serde(default)]
    pub discovery: DiscoveryConfig,
    /// Field sync queue: enqueue/push policy for Edge → hub upload.
    #[serde(default)]
    pub sync: SyncConfig,
    /// Post-ingest analysis pipeline (QC, Beacon index, htsget metadata).
    #[serde(default)]
    pub pipeline: PipelineConfig,
    /// Field operations: backup, integrity checks (Phase 6).
    #[serde(default)]
    pub ops: OperationsConfig,
    /// Optional Solum sidecar consent checks (H2.1 Teeth). Env: `FERRUM_SOLUM__*`.
    #[serde(default)]
    pub solum: SolumConfig,
    /// Optional Metadata Store HTTP API (`/api/v1/metadata/*`). Env: `FERRUM_METADATA_STORE__ENABLED`.
    #[serde(default)]
    pub metadata_store: MetadataStoreConfig,
    /// Residency audit extras (denied events, anonymous IP minimization). ADR-032.
    #[serde(default)]
    pub audit: AuditConfig,
    /// DRS object rules (ADR-043). Env: `FERRUM_DRS__ISOLATION__MODE`, …
    #[serde(default)]
    pub drs: DrsConfig,
    /// F2: data-use conditions for pathogen datasets, as DUO codes.
    #[serde(default)]
    pub pathogen_access: PathogenAccessConfig,
}

/// F2: the pathogen route. Human genomes are reached through a DAC: a committee decides,
/// and the node checks the grant it issued. Pathogen data is not like that. There is no
/// individual to consent, and the conditions come from the country that submitted the
/// isolate -- published as DUO codes beside the data, not as a grant for one reader.
///
/// So a node needs its own way to read those conditions and refuse by them. This is it:
/// per dataset, the DUO codes that apply, and what each needs. Datasets listed here go
/// through this route; everything else goes through the dataset-grant route as before, so
/// a node can serve both kinds of data without one deciding for the other.
///
/// The rule that matters: a code this node cannot decide is a refusal, never a pass. An
/// unknown condition means nobody has said what it requires, and silence is not consent.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct PathogenAccessConfig {
    /// One entry per dataset. A dataset not listed is not on this route.
    pub dataset: Vec<PathogenDataset>,
}

/// The conditions on one pathogen dataset.
#[derive(Debug, Clone, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct PathogenDataset {
    /// `drs_objects.dataset_id` of the objects these conditions cover.
    pub dataset_id: String,
    /// The DUO codes the submitter published, e.g. `["DUO:0000004"]`. Written as the
    /// ontology writes them; `DUO:0000004` and `duo:0000004` are the same code here.
    #[serde(deserialize_with = "de_string_list")]
    pub duo: Vec<String>,
    /// For DUO:0000026 (user-specific restriction): the subjects allowed, as `sub` claims.
    #[serde(deserialize_with = "de_string_list")]
    pub users: Vec<String>,
    /// For DUO:0000027 (project-specific restriction): the projects allowed. A reader
    /// proves one with the scope `project:<id>`, which their broker issues; a project
    /// named by the reader alone proves nothing.
    #[serde(deserialize_with = "de_string_list")]
    pub projects: Vec<String>,
    /// For DUO:0000025 (time limit on use): the last day this dataset may be read,
    /// `YYYY-MM-DD`. A missing or unreadable date refuses, rather than reading forever.
    pub use_until: Option<String>,
}

/// DRS settings beyond the GA4GH specification.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct DrsConfig {
    /// Who may see objects created by whom (owner isolation, e.g. BRA standalone).
    pub isolation: DrsIsolationConfig,
    /// Signs the short-lived capability a workflow engine gets for each `drs://` input
    /// (ADR-047). Env: `FERRUM_DRS__WORKFLOW_INPUT_SECRET`; may be `file:///path`.
    ///
    /// Must NOT be `auth.jwt_secret`: a token signed with the secret this node validates
    /// incoming Passports with would be accepted as a Passport. Unset, `drs://` inputs
    /// are refused and the refusal names this setting, rather than a run starting with
    /// inputs no engine can open.
    pub workflow_input_secret: Option<String>,

    /// Storage roots whose files a workflow engine sharing this filesystem may be hard-linked
    /// from (ADR-048). Empty, the default, means no path is ever handed over and every input
    /// resolves to a URL. Ferrum cannot check that the engine's mount is read-only or that the
    /// run directory is not shared with someone else's work, so the operator states where this
    /// is true instead of a global switch.
    #[serde(default)]
    #[serde(deserialize_with = "de_string_list")]
    pub workflow_input_local_roots: Vec<String>,
}

/// Owner isolation for DRS objects, the same modes as BRA's `ISOLATION_MODE`:
/// - `off` (default): no owner rule; workspaces and datasets decide as before.
/// - `user`: callers see objects they created.
/// - `team`: callers see objects created by anyone in their team.
/// - `open`: everyone sees everything (development and demos only).
///
/// The team comes from the token in BRA's order: the first `AffiliationAndRole`
/// visa (`org:<value>`), the first group in `groups_claim` (prefixed with
/// `groups_prefix`), the organisation claim (`org:<value>`), else `user:<sub>`.
/// Set the claim names to BRA's IdP profile so both compute the same team.
/// Objects without a recorded owner are hidden unless the mode is `open`; admins
/// see everything.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct DrsIsolationConfig {
    pub mode: DrsIsolationMode,
    pub groups_claim: String,
    pub groups_prefix: String,
    pub organization_claim: String,
}

impl Default for DrsIsolationConfig {
    fn default() -> Self {
        Self {
            mode: DrsIsolationMode::Off,
            groups_claim: "groups".into(),
            groups_prefix: "group:".into(),
            organization_claim: "organization".into(),
        }
    }
}

/// See [`DrsIsolationConfig`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DrsIsolationMode {
    #[default]
    Off,
    User,
    Team,
    Open,
}

/// Residency audit operator knobs (ADR-031 / ADR-032).
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct AuditConfig {
    /// How to record client addresses on anonymous `authorization_denied` events.
    /// `omit` (default) | `truncated` (/24 IPv4, /32 IPv6) | `full`.
    pub anonymous_client_ip: String,
    /// Max `authorization_denied` appends per minute (process-wide). 0 = disable denied logging.
    pub denied_events_per_minute: u32,
    /// Jurisdiction this node declares for its data (ISO 3166-1 alpha-2, e.g. `DE`). Shown in
    /// the residency proof; the operator declares it, Ferrum does not detect it (R1).
    pub jurisdiction: Option<String>,
    /// Human-readable node name in the residency proof (R1).
    pub node_name: Option<String>,
    /// Name of the environment variable holding the shared token of in-node compute readers
    /// (an execution gate or TES worker on the same node). A `/stream` read that carries
    /// `X-Ferrum-Compute-Run` and this token is logged as `compute_input_read` with
    /// `data_left_node = false` instead of `data_downloaded` (R1). Unset or empty: off.
    pub compute_token_env: String,
    /// Store requesters as node-keyed pseudonyms (`psn:` + HMAC of the subject) instead of
    /// subjects (D1). Destroying the key file makes them unlinkable to people.
    /// Env: `FERRUM_AUDIT__PSEUDONYMIZE_REQUESTERS`.
    pub pseudonymize_requesters: bool,
    /// Key file for the pseudonyms (32 bytes, created mode 0600 on first start).
    pub pseudonym_key_file: Option<String>,
    /// Archive residency entries older than this many days into `archive_dir` and remove
    /// them from the database, keeping a verifiable checkpoint (D1). 0 = keep forever.
    pub retention_days: u32,
    /// Where archived segments go (JSON Lines, one file per segment).
    pub archive_dir: Option<String>,
}

impl Default for AuditConfig {
    fn default() -> Self {
        Self {
            anonymous_client_ip: "omit".into(),
            denied_events_per_minute: 30,
            jurisdiction: None,
            node_name: None,
            compute_token_env: "FERRUM_RESIDENCY_COMPUTE_TOKEN".into(),
            pseudonymize_requesters: false,
            pseudonym_key_file: None,
            retention_days: 0,
            archive_dir: None,
        }
    }
}

/// Optional ferrum-meta submission management API ([metadata_store] config).
///
/// When disabled (default), routes under `/api/v1/metadata` return 501.
/// Ingest-time storage via `metadata_submissions` remains available either way.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct MetadataStoreConfig {
    /// Mount read/write Metadata Store API. Default: false (opt-in).
    /// Env: `FERRUM_METADATA_STORE__ENABLED`.
    pub enabled: bool,
}

/// Solum sidecar integration for purpose-bound DRS/WES deny (H2.1).
///
/// Feature is off when [`SolumConfig::base_url`] is unset/empty. Env prefix:
/// `FERRUM_SOLUM__BASE_URL`, `FERRUM_SOLUM__SIDECAR_TOKEN`,
/// `FERRUM_SOLUM__DEFAULT_SUBJECT`, `FERRUM_SOLUM__DEFAULT_PURPOSE`,
/// `FERRUM_SOLUM__TIMEOUT_SECS`. Token may also come from `SOLUM_SIDECAR_TOKEN`.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct SolumConfig {
    /// Sidecar base URL (e.g. `http://127.0.0.1:8787`). Empty/absent disables checks.
    #[serde(default)]
    pub base_url: Option<String>,
    /// Shared secret for `X-Solum-Sidecar-Token`.
    #[serde(default)]
    pub sidecar_token: Option<String>,
    /// Default Solum subject when object/run tags omit `solum_subject`.
    #[serde(default)]
    pub default_subject: Option<String>,
    /// Default Solum purpose when object/run tags omit `solum_purpose`.
    #[serde(default)]
    pub default_purpose: Option<String>,
    /// HTTP timeout for status checks (seconds).
    #[serde(default = "default_solum_timeout_secs")]
    pub timeout_secs: u64,
}

fn default_solum_timeout_secs() -> u64 {
    5
}

/// Upload/register ingest limits for [`FerrumConfig::ingest`].
#[derive(Debug, Clone, Deserialize)]
pub struct IngestConfig {
    /// Multipart uploads are Crypt4GH-encrypted to the node public key when the client omits
    /// `encrypt`. **Default: true** (ADR-041). Set `false` to store uploads as plaintext; the
    /// gateway logs a warning at start. Env: `FERRUM_INGEST__DEFAULT_ENCRYPT_UPLOAD`.
    #[serde(default = "default_true")]
    pub default_encrypt_upload: bool,
    /// Max accepted upload body size in bytes (0 = use built-in default 1 GiB).
    #[serde(default)]
    pub max_upload_bytes: Option<u64>,
    /// What ingest does when an upload is not what its name or MIME type says (Q1):
    /// `off`, `warn` (default: store and record the finding), `quarantine` (store, withhold
    /// the bytes until an admin releases the object) or `reject` (refuse with 422).
    /// Env: `FERRUM_INGEST__CONTENT_CHECK`.
    #[serde(default)]
    pub content_check: ContentCheckMode,
    /// Workspaces whose uploads must say where the sample came from (form field
    /// `sample_origin`, a JSON object): their ids, or `"*"` for every upload (P2). Empty =
    /// optional everywhere. Env: `FERRUM_INGEST__REQUIRE_SAMPLE_ORIGIN` (comma-separated).
    #[serde(default, deserialize_with = "de_string_list")]
    pub require_sample_origin: Vec<String>,
}

impl IngestConfig {
    /// Whether an upload into `workspace_id` must carry `sample_origin`.
    pub fn sample_origin_required(&self, workspace_id: Option<&str>) -> bool {
        self.require_sample_origin
            .iter()
            .any(|w| w == "*" || workspace_id.is_some_and(|ws| ws == w.as_str()))
    }
}

/// A list given as a TOML array or as one comma-separated string (env overlay).
fn de_string_list<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum ListOrString {
        List(Vec<String>),
        One(String),
    }
    Ok(match ListOrString::deserialize(d)? {
        ListOrString::List(v) => v,
        ListOrString::One(s) => s
            .split(',')
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect(),
    })
}

/// As [`de_string_list`]; an empty text is no list at all.
fn de_optional_string_list<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<String>>, D::Error> {
    Ok(Some(de_string_list(d)?).filter(|v| !v.is_empty()))
}

/// A table of issuers from a file, or the pairs of [`parse_trusted_issuers`] as one text, which
/// is all that an environment variable can hold.
fn de_trusted_issuers<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Vec<TrustedIssuer>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum ListOrString {
        List(Vec<TrustedIssuer>),
        One(String),
    }
    Ok(match ListOrString::deserialize(d)? {
        ListOrString::List(v) => v,
        ListOrString::One(s) => parse_trusted_issuers(&s),
    })
}

/// See [`IngestConfig::content_check`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ContentCheckMode {
    Off,
    #[default]
    Warn,
    Quarantine,
    Reject,
}

impl Default for IngestConfig {
    fn default() -> Self {
        Self {
            default_encrypt_upload: true,
            max_upload_bytes: None,
            content_check: ContentCheckMode::default(),
            require_sample_origin: Vec::new(),
        }
    }
}

impl IngestConfig {
    /// Effective max upload size (defaults to 1 GiB when unset or zero).
    pub fn effective_max_upload_bytes(&self) -> u64 {
        const DEFAULT: u64 = 1 << 30;
        self.max_upload_bytes.filter(|&n| n > 0).unwrap_or(DEFAULT)
    }
}

/// MII Connect configuration for offline-first KDS profile validation.
#[derive(Debug, Clone, Deserialize)]
pub struct MiiConnectConfig {
    /// Enable MII validation checks.
    #[serde(default)]
    pub enabled: bool,
    /// Active module set (MII default-17 profile defaults).
    #[serde(default = "default_mii_modules")]
    #[serde(deserialize_with = "de_string_list")]
    pub modules: Vec<String>,
    /// Version tag of vendored profile set.
    #[serde(default = "default_mii_profile_set_version")]
    pub profile_set_version: String,
    /// Strict mode fails on warnings that indicate gaps.
    #[serde(default)]
    pub strict_mode: bool,
    /// Optional cap for maximum per-run errors before short-circuit.
    #[serde(default)]
    pub max_errors: Option<usize>,
    /// Keep validation offline-only unless explicitly disabled.
    #[serde(default = "default_true")]
    pub offline_only: bool,
    /// Path to vendored manifest json.
    #[serde(default = "default_mii_manifest_path")]
    pub manifest_path: String,
}

impl Default for MiiConnectConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            modules: default_mii_modules(),
            profile_set_version: default_mii_profile_set_version(),
            strict_mode: false,
            max_errors: None,
            offline_only: true,
            manifest_path: default_mii_manifest_path(),
        }
    }
}

fn default_mii_modules() -> Vec<String> {
    vec![
        "person".to_string(),
        "encounter".to_string(),
        "consent".to_string(),
        "diagnosis".to_string(),
        "procedure".to_string(),
        "laboratory".to_string(),
        "medication".to_string(),
        "oncology".to_string(),
        "pathology_report".to_string(),
        "molecular_genetic_report".to_string(),
        "molecular_tumor_board".to_string(),
        "microbiology".to_string(),
        "imaging".to_string(),
        "intensive_care".to_string(),
        "biobank".to_string(),
        "document".to_string(),
        "research_study".to_string(),
    ]
}

fn default_mii_profile_set_version() -> String {
    "mii-kds-default17-v1".to_string()
}

fn default_mii_manifest_path() -> String {
    "profiles/mii/manifest.json".to_string()
}

#[cfg(test)]
mod ingest_config_tests {
    use super::{FerrumConfig, IngestConfig, MiiConnectConfig};
    use std::fs;
    use std::io::Write;

    #[test]
    fn effective_max_upload_bytes_default_one_gib() {
        let c = IngestConfig::default();
        assert_eq!(c.effective_max_upload_bytes(), 1 << 30);
    }

    #[test]
    fn crypt4gh_is_on_by_default() {
        assert!(IngestConfig::default().default_encrypt_upload);
        assert!(crate::EncryptionConfig::default().generate_node_key);
        let ingest: IngestConfig = serde_json::from_str("{}").unwrap();
        assert!(ingest.default_encrypt_upload);
        let enc: crate::EncryptionConfig = serde_json::from_str("{}").unwrap();
        assert!(enc.generate_node_key);
    }

    #[test]
    fn effective_max_upload_bytes_custom() {
        let c = IngestConfig {
            default_encrypt_upload: false,
            max_upload_bytes: Some(1024),
            ..Default::default()
        };
        assert_eq!(c.effective_max_upload_bytes(), 1024);
    }

    #[test]
    fn mii_connect_default_is_offline_default17_disabled() {
        let m = MiiConnectConfig::default();
        assert!(!m.enabled);
        assert!(m.offline_only);
        assert_eq!(m.modules.len(), 17);
        assert_eq!(m.profile_set_version, "mii-kds-default17-v1");
        assert_eq!(m.manifest_path, "profiles/mii/manifest.json");
    }

    #[test]
    fn database_url_from_env_enables_postgres_mode() {
        let home = std::env::temp_dir().join("ferrum-config-env-test-home");
        let _ = fs::create_dir_all(&home);
        std::env::set_var("HOME", home.as_os_str());
        std::env::set_var(
            "FERRUM_DATABASE__URL",
            "postgres://ferrum:ferrum@postgres:5432/ferrum",
        );
        std::env::set_var("FERRUM_DATABASE__RUN_MIGRATIONS", "false");
        std::env::set_var("FERRUM_STORAGE__BACKEND", "s3");

        let cfg = FerrumConfig::load().expect("load config from env");
        assert_eq!(
            cfg.database.url.as_deref(),
            Some("postgres://ferrum:ferrum@postgres:5432/ferrum")
        );
        assert!(!cfg.is_offline_first());

        std::env::remove_var("FERRUM_DATABASE__URL");
        std::env::remove_var("FERRUM_DATABASE__RUN_MIGRATIONS");
        std::env::remove_var("FERRUM_STORAGE__BACKEND");
    }

    #[test]
    fn mii_connect_loads_from_file() {
        let file = std::env::temp_dir().join("ferrum-config-mii-test.toml");
        let mut f = fs::File::create(&file).expect("create temp config");
        writeln!(
            f,
            r#"
bind = "0.0.0.0:8080"

[database]
driver = "sqlite"
sqlite_path = "ferrum.db"

[mii_connect]
enabled = true
modules = ["diagnosis", "genomics"]
profile_set_version = "mii-kds-default17-v2"
strict_mode = true
max_errors = 7
offline_only = true
manifest_path = "profiles/mii/custom-manifest.json"
"#
        )
        .expect("write");

        let cfg = FerrumConfig::load_from_path(&file).expect("load config");
        assert!(cfg.mii_connect.enabled);
        assert_eq!(cfg.mii_connect.modules, vec!["diagnosis", "genomics"]);
        assert_eq!(cfg.mii_connect.profile_set_version, "mii-kds-default17-v2");
        assert!(cfg.mii_connect.strict_mode);
        assert_eq!(cfg.mii_connect.max_errors, Some(7));
        assert!(cfg.mii_connect.offline_only);
        assert_eq!(
            cfg.mii_connect.manifest_path,
            "profiles/mii/custom-manifest.json"
        );

        let _ = fs::remove_file(file);
    }

    #[test]
    fn edge_profile_default_bind_is_loopback() {
        assert_eq!(
            super::default_bind_for_profile(true),
            super::EDGE_DEFAULT_BIND
        );
        assert_eq!(super::default_bind_for_profile(false), super::DEFAULT_BIND);
        assert_eq!(super::EDGE_DEFAULT_BIND, "127.0.0.1:8080");
        assert_eq!(super::DEFAULT_BIND, "0.0.0.0:8080");
    }

    #[test]
    fn edge_default_bind_applies_when_no_file_sets_bind() {
        let cfg = FerrumConfig::load_from_sources(&[], super::EDGE_DEFAULT_BIND, false)
            .expect("defaults");
        assert_eq!(cfg.bind, "127.0.0.1:8080");
    }

    #[test]
    fn explicit_bind_overrides_edge_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "bind = \"0.0.0.0:9090\"\n").unwrap();
        let cfg = FerrumConfig::load_from_sources(&[path], super::EDGE_DEFAULT_BIND, false)
            .expect("file bind");
        assert_eq!(cfg.bind, "0.0.0.0:9090");
    }

    #[test]
    fn broken_discovered_config_is_an_error_not_a_default_bind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        // Same shape as the deployment proof: `bind = [` does not parse.
        fs::write(&path, "bind = [\n").unwrap();
        let err = FerrumConfig::load_from_sources(&[path], super::EDGE_DEFAULT_BIND, false)
            .expect_err("parse error must surface");
        let msg = err.to_string();
        assert!(
            msg.to_lowercase().contains("invalid")
                || msg.to_lowercase().contains("parse")
                || msg.to_lowercase().contains("toml")
                || msg.to_lowercase().contains("expected"),
            "error should name the parse failure, got {msg}"
        );
    }
}

/// SMTP configuration for workspace invite emails.
#[derive(Debug, Clone, Deserialize)]
pub struct EmailConfig {
    pub smtp_host: String,
    #[serde(default = "default_smtp_port")]
    pub smtp_port: u16,
    pub smtp_from: String,
    #[serde(default)]
    pub smtp_username: Option<String>,
    #[serde(default)]
    pub smtp_password: Option<String>,
    /// Base URL for invite links (e.g. https://ferrum.institution.edu). Env: FERRUM_EMAIL__BASE_URL
    #[serde(default)]
    pub base_url: Option<String>,
}

fn default_smtp_port() -> u16 {
    587
}

/// A05: Security / CORS configuration. Never use wildcard (*) — it is refused.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SecurityConfig {
    /// Allowed origins (e.g. ["https://ferrum.institution.edu"]). Empty = same-origin only (no permissive CORS).
    #[serde(default)]
    #[serde(deserialize_with = "de_optional_string_list")]
    pub allowed_origins: Option<Vec<String>>,
    #[serde(default)]
    pub allow_credentials: Option<bool>,
}

/// Pricing configuration for run cost estimation (WES/TES).
/// No cloud billing API — cost = wall-clock × configured resource price.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct PricingConfig {
    #[serde(default)]
    pub enabled: bool,
    /// Display currency label only (e.g. "USD").
    #[serde(default = "default_currency")]
    pub currency: String,
    /// USD per CPU-core-hour (e.g. AWS c6i.large reference).
    #[serde(default = "default_cpu_core_hour")]
    pub cpu_core_hour: f64,
    /// USD per GB-hour (memory).
    #[serde(default = "default_memory_gb_hour")]
    pub memory_gb_hour: f64,
    /// USD per GB-month (for DRS storage estimation).
    #[serde(default = "default_storage_gb_month")]
    pub storage_gb_month: f64,
    /// Named compute tiers (e.g. gpu, highmem) override default rates.
    #[serde(default)]
    pub tiers: std::collections::HashMap<String, PricingTier>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct PricingTier {
    #[serde(default)]
    pub cpu_core_hour: Option<f64>,
    #[serde(default)]
    pub memory_gb_hour: Option<f64>,
}

fn default_currency() -> String {
    "USD".to_string()
}
fn default_cpu_core_hour() -> f64 {
    0.048
}
fn default_memory_gb_hour() -> f64 {
    0.006
}
fn default_storage_gb_month() -> f64 {
    0.023
}

/// Full / server profile listen address when `bind` is unset.
pub const DEFAULT_BIND: &str = "0.0.0.0:8080";

/// Edge profile listen address when `bind` is unset.
///
/// The edge binary is one process on a single machine. Loopback is the default
/// so a missing `bind` does not listen on every interface. A file or
/// `FERRUM_BIND` that sets `bind` still wins.
pub const EDGE_DEFAULT_BIND: &str = "127.0.0.1:8080";

/// `edge_profile` is true for the gateway built without the `full` feature.
pub fn default_bind_for_profile(edge_profile: bool) -> &'static str {
    if edge_profile {
        EDGE_DEFAULT_BIND
    } else {
        DEFAULT_BIND
    }
}

fn default_bind() -> String {
    DEFAULT_BIND.to_string()
}

/// Offline-first / laptop deployment profile for resource-constrained environments.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct AfricaProfile {
    /// Enable offline-first mode. Default: false.
    /// When true: SQLite backend, local storage, no external auth probing.
    #[serde(default)]
    pub offline_first: bool,
    /// Maximum RAM Ferrum may use in MB. Default: unlimited.
    #[serde(default)]
    pub max_memory_mb: Option<u64>,
    /// Path for SQLite database file. Default: ~/.ferrum/ferrum.db
    #[serde(default)]
    pub sqlite_path: Option<PathBuf>,
    /// Path for local object storage root. Default: ~/.ferrum/objects/
    #[serde(default)]
    pub objects_path: Option<PathBuf>,
    /// Max clock skew vs NTP before `/health` is degraded (seconds). Default 300.
    #[serde(default)]
    pub clock_max_skew_secs: Option<i64>,
    /// NTP host for clock probe. Default pool.ntp.org
    #[serde(default)]
    pub ntp_host: Option<String>,
}

/// Outbreak Mode configuration (opt-in; disabled by default).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct OutbreakConfig {
    /// Master switch. Must be explicitly enabled.
    #[serde(default)]
    pub enabled: bool,
    /// Policy definitions loaded from config (not stored in DB).
    #[serde(default)]
    pub policies: Vec<OutbreakPolicy>,
}

/// A single outbreak sharing policy (config-driven).
#[derive(Debug, Clone, Deserialize)]
pub struct OutbreakPolicy {
    pub name: String,
    pub trigger_pathogen: String,
    /// Passport issuer domains or explicit recipient identifiers.
    #[serde(default)]
    #[serde(deserialize_with = "de_string_list")]
    pub emergency_recipients: Vec<String>,
    /// `beacon_only` or `full` (full still requires per-object download approval).
    #[serde(default = "default_outbreak_access_level")]
    pub access_level: String,
    #[serde(default)]
    pub gisaid_auto_package: bool,
}

fn default_outbreak_access_level() -> String {
    "beacon_only".to_string()
}

impl OutbreakConfig {
    pub fn policy_by_name(&self, name: &str) -> Option<&OutbreakPolicy> {
        self.policies.iter().find(|p| p.name == name)
    }
}

/// P2P federated Beacon configuration (opt-in; disabled by default).
#[derive(Debug, Clone, Deserialize)]
pub struct FederationConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub peers: Vec<FerrumPeerConfig>,
    #[serde(default = "default_true")]
    pub fan_out_parallel: bool,
    #[serde(default)]
    pub aggregate_strategy: AggregateStrategy,
    #[serde(default = "default_peer_requests_per_minute")]
    pub peer_requests_per_minute: u32,
}

impl Default for FederationConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            peers: Vec::new(),
            fan_out_parallel: true,
            aggregate_strategy: AggregateStrategy::default(),
            peer_requests_per_minute: default_peer_requests_per_minute(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct FerrumPeerConfig {
    pub name: String,
    pub beacon_endpoint: String,
    #[serde(default)]
    pub public_key: Option<String>,
    #[serde(default = "default_peer_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default)]
    pub service_token: Option<String>,
    /// Send queries that carry filters (pathogen and sample filters) to this peer.
    /// `false` for a Beacon that does not hold such records (e.g. a cancer CNV Beacon):
    /// those queries skip the peer, and the answer lists it as skipped, not failed.
    #[serde(default = "default_true")]
    pub forward_filters: bool,
}

fn default_peer_timeout_ms() -> u64 {
    3000
}

fn default_peer_requests_per_minute() -> u32 {
    10
}

#[derive(Debug, Clone, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AggregateStrategy {
    #[default]
    Union,
    Intersection,
    LocalFirst,
}

/// Solar/battery power monitoring configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct PowerConfig {
    #[serde(default = "default_power_enabled")]
    pub enabled: bool,
    #[serde(default = "default_low_power_threshold")]
    pub low_power_threshold: u8,
    #[serde(default = "default_emergency_threshold")]
    pub emergency_threshold: u8,
    /// JSON battery status written by another process (Android app, Termux
    /// `termux-battery-status`, a UPS daemon). When set, it replaces the
    /// built-in sysfs / pmset reader. Android blocks `/sys/class/power_supply`
    /// for app processes, so this is the phone path. See docs/FIELD-MOBILE.md.
    #[serde(default)]
    pub status_file: Option<std::path::PathBuf>,
    /// A status file older than this is ignored (battery treated as unknown).
    #[serde(default = "default_status_max_age_secs")]
    pub status_max_age_secs: u64,
    /// Enter LowPower when the reported battery temperature is at or above this
    /// value (°C), even on AC. Off when unset. Only sources that report a
    /// temperature (the status file) can trigger it.
    #[serde(default)]
    pub thermal_low_power_celsius: Option<f32>,
}

impl Default for PowerConfig {
    fn default() -> Self {
        Self {
            enabled: default_power_enabled(),
            low_power_threshold: default_low_power_threshold(),
            emergency_threshold: default_emergency_threshold(),
            status_file: None,
            status_max_age_secs: default_status_max_age_secs(),
            thermal_low_power_celsius: None,
        }
    }
}

fn default_power_enabled() -> bool {
    cfg!(any(target_os = "linux", target_os = "android"))
}

fn default_status_max_age_secs() -> u64 {
    300
}

fn default_low_power_threshold() -> u8 {
    50
}

fn default_emergency_threshold() -> u8 {
    10
}

/// Bandwidth classification thresholds (bits per second).
#[derive(Debug, Clone, Deserialize)]
pub struct BandwidthConfig {
    #[serde(default = "default_high_bps")]
    pub high_bps: u64,
    #[serde(default = "default_medium_bps")]
    pub medium_bps: u64,
    #[serde(default = "default_low_bps")]
    pub low_bps: u64,
}

impl Default for BandwidthConfig {
    fn default() -> Self {
        Self {
            high_bps: default_high_bps(),
            medium_bps: default_medium_bps(),
            low_bps: default_low_bps(),
        }
    }
}

fn default_high_bps() -> u64 {
    10_000_000
}

fn default_medium_bps() -> u64 {
    1_000_000
}

fn default_low_bps() -> u64 {
    100_000
}

/// Database configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct DatabaseConfig {
    /// Database URL (overrides driver/params). Env: FERRUM_DATABASE__URL
    pub url: Option<String>,
    /// Max pool size for PostgreSQL (SQLite uses a smaller effective cap).
    /// Default: `max(10, min(100, 2 * available_parallelism))` — production pattern for SSD-backed APIs.
    #[serde(default = "default_max_connections")]
    pub max_connections: u32,
    /// Minimum idle connections to keep open (PostgreSQL). Env: FERRUM_DATABASE__MIN_CONNECTIONS
    #[serde(default = "default_min_connections")]
    pub min_connections: u32,
    /// Seconds to wait for a pool connection before error (PostgreSQL). Env: FERRUM_DATABASE__ACQUIRE_TIMEOUT_SECS
    #[serde(default = "default_acquire_timeout_secs")]
    pub acquire_timeout_secs: u64,
    /// Close idle connections after this many seconds (PostgreSQL). Env: FERRUM_DATABASE__IDLE_TIMEOUT_SECS
    #[serde(default = "default_idle_timeout_secs")]
    pub idle_timeout_secs: u64,
    /// Max lifetime of a connection in seconds (PostgreSQL). Env: FERRUM_DATABASE__MAX_LIFETIME_SECS
    #[serde(default = "default_max_lifetime_secs")]
    pub max_lifetime_secs: u64,
    #[serde(default = "default_true")]
    pub run_migrations: bool,
    /// Driver when url not set: "sqlite" | "postgres"
    #[serde(default = "default_driver")]
    pub driver: String,
    #[serde(default = "default_sqlite_path")]
    pub sqlite_path: String,
    #[serde(default)]
    pub postgres_host: Option<String>,
    #[serde(default = "default_postgres_port")]
    pub postgres_port: u16,
    #[serde(default)]
    pub postgres_db: Option<String>,
    #[serde(default)]
    pub postgres_user: Option<String>,
    #[serde(default)]
    pub postgres_password: Option<String>,
}

fn default_max_connections() -> u32 {
    std::thread::available_parallelism()
        .map(|n| {
            let doubled = (n.get() as u32).saturating_mul(2);
            doubled.clamp(10, 100)
        })
        .unwrap_or(10)
}

fn default_min_connections() -> u32 {
    2
}

fn default_acquire_timeout_secs() -> u64 {
    10
}

fn default_idle_timeout_secs() -> u64 {
    600
}

fn default_max_lifetime_secs() -> u64 {
    1800
}
fn default_driver() -> String {
    "sqlite".to_string()
}
fn default_sqlite_path() -> String {
    "ferrum.db".to_string()
}
fn default_postgres_port() -> u16 {
    5432
}

/// Storage backend configuration.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct StorageConfig {
    #[serde(default = "default_storage_backend")]
    pub backend: String,
    /// Base path for Local backend. Env: FERRUM_STORAGE__BASE_PATH
    #[serde(default)]
    pub base_path: Option<String>,
    /// S3-compatible endpoint (e.g. http://minio:9000). Env: FERRUM_STORAGE__S3_ENDPOINT
    #[serde(default)]
    pub s3_endpoint: Option<String>,
    #[serde(default)]
    pub s3_region: Option<String>,
    #[serde(default)]
    pub s3_bucket: Option<String>,
    #[serde(default)]
    pub s3_access_key_id: Option<String>,
    #[serde(default)]
    pub s3_secret_access_key: Option<String>,
}

fn default_storage_backend() -> String {
    "local".to_string()
}

/// Auth / JWT configuration.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AuthConfig {
    /// Authentication backend: `builtin` (ferrum-passports) or `external` (ga4gh-infra broker).
    #[serde(default)]
    pub mode: AuthMode,
    /// HMAC secret for JWT validation (HS256). Env: FERRUM_AUTH__JWT_SECRET. May be file:///path for Docker/K8s secrets.
    pub jwt_secret: Option<String>,
    /// Expected JWT issuer. Env: FERRUM_AUTH__ISSUER
    pub issuer: Option<String>,
    /// JWKS URL for RS256 validation. Env: FERRUM_AUTH__JWKS_URL
    pub jwks_url: Option<String>,
    /// Local JWKS file for offline validation (path or file://). Env: FERRUM_AUTH__JWKS_FILE
    #[serde(default)]
    pub jwks_file: Option<String>,
    /// JWKS cache TTL in seconds (default 7 days for field offline). Env: FERRUM_AUTH__JWKS_CACHE_TTL_SECS
    #[serde(default = "default_jwks_cache_ttl_secs")]
    pub jwks_cache_ttl_secs: u64,
    /// GA4GH Passport / token endpoints to trust. Env: FERRUM_AUTH__PASSPORT_ENDPOINTS
    #[serde(default)]
    #[serde(deserialize_with = "de_string_list")]
    pub passport_endpoints: Vec<String>,
    /// Expected JWT audience. Env: FERRUM_AUTH__AUDIENCE
    #[serde(default)]
    pub audience: Option<String>,
    #[serde(default = "default_require_auth")]
    pub require_auth: bool,
    /// What a caller who is not signed in may read of objects that belong to no dataset and
    /// no workspace: `none`, `metadata` or `all` (ADR-049). Unset, a new node with
    /// `require_auth` on answers `none`; a node from before v0.5.24 keeps `all` and warns.
    /// Env: `FERRUM_AUTH__ANONYMOUS_READ`.
    #[serde(default)]
    pub anonymous_read: Option<AnonymousRead>,
    /// The older name of part of `anonymous_read` (ADR-030): `true` means `metadata`, `false`
    /// means `all`. `anonymous_read` wins when both are set.
    #[serde(default)]
    pub require_passport_for_bytes: Option<bool>,
    /// When true and `mode = external`, validate Passports via ga4gh-clearinghouse (visa signature verification).
    #[serde(default)]
    pub clearinghouse: bool,
    /// Optional Visa Registry issuer (iss of AffiliationAndRole Visa JWTs). Env: `FERRUM_AUTH__VISA_ISSUER`.
    #[serde(default)]
    pub visa_issuer: Option<String>,
    /// JWKS for [`Self::visa_issuer`]. Env: `FERRUM_AUTH__VISA_JWKS_URL`.
    #[serde(default)]
    pub visa_jwks_url: Option<String>,
    /// N2: further Passport issuers this node trusts, besides [`Self::issuer`]. A node in
    /// one country has to take tokens from the broker of another: without this, a second
    /// node hangs on the first node's broker, and an institute cannot run its own.
    ///
    /// Each entry brings its own JWKS URL. Keys are never shared between issuers, an entry
    /// without both is ignored, and the audience check applies to every issuer alike.
    ///
    /// Env: `FERRUM_AUTH__TRUSTED_ISSUERS`, as `issuer=jwks_url` pairs separated by commas
    /// or whitespace, e.g. `https://broker.za.example=https://broker.za.example/jwks.json`.
    #[serde(default)]
    #[serde(deserialize_with = "de_trusted_issuers")]
    pub trusted_issuers: Vec<TrustedIssuer>,
    /// Optional ADS introspection URL for controlled-access decisions (ga4gh-infra).
    #[serde(default)]
    pub ads_url: Option<String>,
    /// Environment variable holding the DAC API key for ADS introspection.
    #[serde(default = "default_ads_api_key_env")]
    pub ads_api_key_env: String,
    /// A07: Reject tokens older than this many hours (even if not expired). Default 24.
    #[serde(default = "default_max_token_age_hours")]
    pub max_token_age_hours: u32,
}

/// One more Passport issuer a node trusts (N2), with the keys to check it by.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct TrustedIssuer {
    /// The `iss` of tokens from this broker, e.g. `https://broker.za.example`.
    pub issuer: String,
    /// Where that broker publishes its keys. An issuer never borrows another's JWKS.
    pub jwks_url: String,
}

impl TrustedIssuer {
    /// Usable only with both halves, and a JWKS that is fetched over http(s).
    pub fn is_usable(&self) -> bool {
        let issuer = self.issuer.trim();
        let jwks = self.jwks_url.trim();
        !issuer.is_empty()
            && !jwks.is_empty()
            && (jwks.starts_with("https://") || jwks.starts_with("http://"))
    }

    /// `iss` as it is compared: without a trailing slash.
    pub fn normalized_issuer(&self) -> String {
        self.issuer.trim().trim_end_matches('/').to_string()
    }
}

/// `FERRUM_AUTH__TRUSTED_ISSUERS`: `issuer=jwks_url` pairs, separated by commas or
/// whitespace. An entry that is not a usable pair is dropped, loudly.
pub fn parse_trusted_issuers(raw: &str) -> Vec<TrustedIssuer> {
    raw.split([',', '\n', '\t', ' '])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .filter_map(|part| {
            // Split on the first '=' only: a JWKS URL may hold one in its query.
            let (issuer, jwks_url) = part.split_once('=')?;
            let candidate = TrustedIssuer {
                issuer: issuer.trim().to_string(),
                jwks_url: jwks_url.trim().to_string(),
            };
            if candidate.is_usable() {
                Some(candidate)
            } else {
                tracing::warn!(
                    entry = %part,
                    "FERRUM_AUTH__TRUSTED_ISSUERS: not an issuer=https://…/jwks.json pair; ignored"
                );
                None
            }
        })
        .collect()
}

/// Authentication backend selection.
/// Authentication backend selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthMode {
    /// Built-in ferrum-passports broker (standalone Ferrum deployments).
    #[default]
    Builtin,
    /// External ga4gh-infra AAI broker; disables ferrum-passports when combined with discovery.
    External,
}

fn default_jwks_cache_ttl_secs() -> u64 {
    3_600 // 1 hour hub default; field nodes override (see FIELD-AUTH-OFFLINE.md)
}

fn default_require_auth() -> bool {
    true
}

fn default_ads_api_key_env() -> String {
    "ADS_DAC_API_KEY".to_string()
}

/// Edge sync queue policy ([sync] config section).
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct SyncConfig {
    /// Default hub base URL when `ferrum sync enqueue` omits `--target`.
    pub default_target_url: Option<String>,
    /// Re-wrap plaintext objects in Crypt4GH before hub upload.
    pub encrypt_on_push: bool,
    /// The hub's Crypt4GH public key: base64 (32 raw bytes or a Crypt4GH `.pub`
    /// file's content) or a path to its `.pub` file. Encrypted objects are re-wrapped
    /// for this key on `sync push` / `sync export` (ADR-041, decision A). When unset,
    /// `sync push` fetches it from `<hub>/api/v1/ingest/crypt4gh-public-key` and
    /// prints its fingerprint; `sync export` (offline) needs it set.
    pub hub_public_key: Option<String>,
    /// Key id the hub uses for that key (default `node`).
    pub hub_key_id: Option<String>,
    /// Only enqueue when ferrum-meta includes one of these DUO codes (empty = no DUO filter).
    #[serde(deserialize_with = "de_string_list")]
    pub allowed_duo_codes: Vec<String>,
    /// Require `metadata_ref` on objects before enqueue.
    pub require_metadata_ref: bool,
    /// When set, ferrum-meta individuals must include one of these consent types.
    #[serde(deserialize_with = "de_string_list")]
    pub allowed_consent_types: Vec<String>,
    /// Outbreak policy name for GISAID package in `ferrum sync export`.
    pub outbreak_policy_on_export: Option<String>,
    /// Register Ferrum services in ga4gh-infra registry before push when online.
    pub register_on_push: bool,
    /// Uploads larger than this many bytes go to the hub in chunks and resume where a
    /// broken link stopped them (default 8 MiB).
    pub chunked_threshold_bytes: Option<u64>,
}

/// GA4GH Service Registry discovery configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct DiscoveryConfig {
    /// When true, register enabled Ferrum services and resolve peer URLs via service registry.
    #[serde(default)]
    pub enabled: bool,
    /// Base URL of ga4gh-infra service registry (no trailing slash).
    #[serde(default)]
    pub service_registry_url: Option<String>,
    /// Environment variable for the registry registration API key.
    #[serde(default = "default_registry_key_env")]
    pub registration_api_key_env: String,
    /// Register Ferrum services on startup.
    #[serde(default)]
    pub auto_register: bool,
    /// Public base URL used in service-registry entries (defaults to bind address when unset).
    /// Env: `FERRUM_DISCOVERY__REGISTRATION_BASE_URL`. Use `http://ferrum-gateway:8080` in Docker co-deploy.
    #[serde(default)]
    pub registration_base_url: Option<String>,
    /// Static fallback URLs keyed by GA4GH artifact (`drs`, `beacon`, `wes`, …) when registry is offline.
    #[serde(default)]
    pub fallback_urls: std::collections::HashMap<String, String>,
    /// Prefer registry entries whose `environment` matches (e.g. `production`, `africa`).
    #[serde(default)]
    pub preferred_environment: Option<String>,
    /// Prefer registry entries from this organization name (GA4GH `ServiceInfo.organization.name`).
    #[serde(default)]
    pub preferred_organization: Option<String>,
    /// Exact GA4GH service `id` to use when multiple entries share an artifact.
    #[serde(default)]
    pub preferred_service_id: Option<String>,
    /// Peer services this node may call for a caller, besides those the registry lists: base
    /// addresses such as `https://peer.example/ga4gh/drs/v1`. Needed only for peers that are
    /// not registered. Env: `FERRUM_DISCOVERY__ALLOWED_PEER_URLS` (comma-separated).
    #[serde(default, deserialize_with = "de_string_list")]
    pub allowed_peer_urls: Vec<String>,
    /// Seconds between registry re-POSTs while `auto_register` is on. `0` registers once.
    /// Default 300. The registry `stale_after_seconds` should be at least twice this value.
    #[serde(default = "default_heartbeat_interval_secs")]
    pub heartbeat_interval_secs: u64,
}

fn default_registry_key_env() -> String {
    "SERVICE_REGISTRY_REGISTRATION_KEY".to_string()
}

fn default_heartbeat_interval_secs() -> u64 {
    300
}

impl Default for DiscoveryConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            service_registry_url: None,
            registration_api_key_env: String::new(),
            auto_register: false,
            registration_base_url: None,
            fallback_urls: std::collections::HashMap::new(),
            preferred_environment: None,
            preferred_organization: None,
            preferred_service_id: None,
            allowed_peer_urls: Vec::new(),
            heartbeat_interval_secs: default_heartbeat_interval_secs(),
        }
    }
}

impl DiscoveryConfig {
    /// Resolve the registration API key from the configured environment variable.
    pub fn registration_api_key(&self) -> Result<String, std::env::VarError> {
        std::env::var(&self.registration_api_key_env)
    }
}

/// What a caller who is not signed in may read of unbound objects (ADR-049).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnonymousRead {
    /// Nothing: no names in the list, no details, no bytes.
    None,
    /// The list and the details, no bytes.
    Metadata,
    /// Everything.
    All,
}

impl AnonymousRead {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Metadata => "metadata",
            Self::All => "all",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "none" => Some(Self::None),
            "metadata" => Some(Self::Metadata),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

impl AuthConfig {
    /// What the operator chose for anonymous reads, by either name; `None` when they did not.
    pub fn chosen_anonymous_read(&self) -> Option<AnonymousRead> {
        self.anonymous_read
            .or(self.require_passport_for_bytes.map(|strict| {
                if strict {
                    AnonymousRead::Metadata
                } else {
                    AnonymousRead::All
                }
            }))
    }

    /// Returns true when Ferrum should use an external ga4gh-infra auth plane.
    pub fn is_external(&self) -> bool {
        self.mode == AuthMode::External
    }
}

/// The file in `sqlite:/a/b.db`, `sqlite:///a/b.db` or `sqlite://b.db?mode=rwc`.
fn sqlite_file_of_url(url: &str) -> Option<String> {
    let scheme = url.get(..7)?;
    if !scheme.eq_ignore_ascii_case("sqlite:") {
        return None;
    }
    let rest = url[7..].split('?').next().unwrap_or_default();
    let path = rest.strip_prefix("//").unwrap_or(rest);
    (!path.is_empty() && path != ":memory:").then(|| path.to_string())
}

fn default_max_token_age_hours() -> u32 {
    24
}

/// Encryption (Crypt4GH) and DRS stream behaviour.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct EncryptionConfig {
    pub enabled: bool,
    /// Directory containing Crypt4GH node private key `{crypt4gh_master_key_id}.sec` (and `.pub`).
    /// Required for `GET .../objects/{id}/stream` when the object has `is_encrypted = true`.
    /// Env: `FERRUM_ENCRYPTION__CRYPT4GH_KEY_DIR`.
    pub crypt4gh_key_dir: Option<String>,
    /// Key id / basename for [LocalKeyStore] (default file `node.sec`). Env: `FERRUM_ENCRYPTION__CRYPT4GH_MASTER_KEY_ID`.
    #[serde(default = "default_crypt4gh_master_key_id")]
    pub crypt4gh_master_key_id: String,
    /// When true, `GET /api/v1/drs/objects/{id}/stream` decrypts Crypt4GH at-rest objects and streams **plaintext** to the client (no Crypt4GH client library needed).
    #[serde(default = "default_true")]
    pub crypt4gh_decrypt_stream: bool,
    /// On first start, create the node key pair when the key directory holds neither
    /// `{id}.sec` nor `{id}.pub` and no stored object is encrypted to that key. Never
    /// replaces a key. **Default: true** (ADR-041). Env: `FERRUM_ENCRYPTION__GENERATE_NODE_KEY`.
    #[serde(default = "default_true")]
    pub generate_node_key: bool,
}

fn default_crypt4gh_master_key_id() -> String {
    "node".to_string()
}

impl Default for EncryptionConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            crypt4gh_key_dir: None,
            crypt4gh_master_key_id: default_crypt4gh_master_key_id(),
            crypt4gh_decrypt_stream: true,
            generate_node_key: true,
        }
    }
}

/// Per-service enable/disable flags.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ServicesConfig {
    #[serde(default = "default_true")]
    pub enable_drs: bool,
    #[serde(default = "default_true")]
    pub enable_trs: bool,
    #[serde(default = "default_true")]
    pub enable_wes: bool,
    #[serde(default = "default_true")]
    pub enable_tes: bool,
    #[serde(default = "default_true")]
    pub enable_passports: bool,
    #[serde(default = "default_true")]
    pub enable_crypt4gh: bool,
    #[serde(default = "default_true")]
    pub enable_beacon: bool,
    #[serde(default = "default_true")]
    pub enable_htsget: bool,
    #[serde(default)]
    pub wes: Option<WesServiceConfig>,
}

/// WES-specific service options (e.g. [services.wes.multiqc], A08 allowed_workflow_sources, A04 limits).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct WesServiceConfig {
    #[serde(default)]
    pub multiqc: Option<MultiQCConfig>,
    /// A08: Allowed workflow URL prefixes (e.g. https://github.com/, file://). Empty = allow all.
    #[serde(default)]
    #[serde(deserialize_with = "de_string_list")]
    pub allowed_workflow_sources: Vec<String>,
    /// A04: Optional limits (max_workflow_url_length, max_concurrent_runs per owner, etc.). Enforcement is service-level.
    #[serde(default)]
    pub limits: Option<WesLimitsConfig>,
}

/// A04: WES rate/limits configuration.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct WesLimitsConfig {
    /// Max length of workflow_url (default no limit when absent).
    pub max_workflow_url_length: Option<u32>,
    /// Max concurrent runs per owner (default no limit when absent).
    pub max_concurrent_runs_per_owner: Option<u32>,
}

/// MultiQC auto-report config: [services.wes.multiqc].
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct MultiQCConfig {
    #[serde(default)]
    pub enabled: bool,
    /// Workflow types to run MultiQC for, or ["*"] for all.
    #[serde(default)]
    #[serde(deserialize_with = "de_string_list")]
    pub run_for: Vec<String>,
    #[serde(default = "default_multiqc_image")]
    pub image: String,
    #[serde(default = "default_scan_patterns")]
    #[serde(deserialize_with = "de_string_list")]
    pub scan_patterns: Vec<String>,
    #[serde(default = "default_report_mime_type")]
    pub report_mime_type: String,
    #[serde(default = "default_report_name_template")]
    pub report_name_template: String,
    #[serde(default = "default_report_tags")]
    #[serde(deserialize_with = "de_string_list")]
    pub report_tags: Vec<String>,
}

fn default_multiqc_image() -> String {
    "multiqc/multiqc:v1.21".to_string()
}
fn default_scan_patterns() -> Vec<String> {
    vec![
        "*_fastqc.zip".into(),
        "*.flagstat".into(),
        "*.idxstats".into(),
        "*.stats".into(),
        "*_metrics.txt".into(),
        "*.log".into(),
        "qualimap_report/".into(),
        "dedup_metrics.txt".into(),
    ]
}
fn default_report_mime_type() -> String {
    "text/html".to_string()
}
fn default_report_name_template() -> String {
    "MultiQC Report — {workflow_type} run {run_id}".to_string()
}
fn default_report_tags() -> Vec<String> {
    vec!["multiqc".into(), "qc-report".into(), "automated".into()]
}

impl Default for MultiQCConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            run_for: vec![],
            image: default_multiqc_image(),
            scan_patterns: default_scan_patterns(),
            report_mime_type: default_report_mime_type(),
            report_name_template: default_report_name_template(),
            report_tags: default_report_tags(),
        }
    }
}

fn default_true() -> bool {
    true
}

impl FerrumConfig {
    /// Default config file paths in layer order (later overrides earlier).
    fn default_paths() -> Vec<PathBuf> {
        let mut paths = vec![
            PathBuf::from("/etc/ferrum/config.toml"),
            PathBuf::from("config.toml"),
        ];
        if let Ok(home) = std::env::var("HOME") {
            paths.push(PathBuf::from(home).join(".ferrum/config.toml"));
        }
        if let Ok(config_path) = std::env::var("FERRUM_CONFIG") {
            paths.push(PathBuf::from(config_path));
        }
        paths
    }

    /// Build config from layered sources: defaults, then files (if exist), then env.
    ///
    /// A path that does not exist is skipped. A path that exists and does not
    /// parse fails the build. Callers must not discard that error: the process
    /// has no config, and substituting [`DEFAULT_BIND`] would hide the file.
    fn build_builder(
        explicit_path: Option<&Path>,
        discovered: Option<&[PathBuf]>,
        default_bind: &str,
        include_env: bool,
    ) -> Result<config::Config, config::ConfigError> {
        use config::Environment;

        let mut builder = config::Config::builder()
            .set_default("bind", default_bind)?
            .set_default("auth.require_auth", true)?
            .set_default("audit.anonymous_client_ip", "omit")?
            .set_default("audit.denied_events_per_minute", 30)?
            .set_default("database.max_connections", default_max_connections() as i64)?
            .set_default("database.min_connections", default_min_connections() as i64)?
            .set_default(
                "database.acquire_timeout_secs",
                default_acquire_timeout_secs() as i64,
            )?
            .set_default(
                "database.idle_timeout_secs",
                default_idle_timeout_secs() as i64,
            )?
            .set_default(
                "database.max_lifetime_secs",
                default_max_lifetime_secs() as i64,
            )?
            .set_default("database.run_migrations", true)?
            .set_default("database.driver", "sqlite")?
            .set_default("database.sqlite_path", "ferrum.db")?
            .set_default("storage.backend", "local")?
            .set_default("services.enable_drs", true)?
            .set_default("services.enable_trs", true)?
            .set_default("services.enable_wes", true)?
            .set_default("services.enable_tes", true)?
            .set_default("services.enable_passports", true)?
            .set_default("services.enable_crypt4gh", true)?
            .set_default("services.enable_beacon", true)?
            .set_default("services.enable_htsget", true)?
            .set_default("encryption.crypt4gh_decrypt_stream", true)?
            .set_default("encryption.crypt4gh_master_key_id", "node")?
            .set_default("ingest.default_encrypt_upload", true)?
            .set_default("metadata_store.enabled", false)?
            .set_default("mii_connect.enabled", false)?
            .set_default(
                "mii_connect.modules",
                vec![
                    "person",
                    "encounter",
                    "consent",
                    "diagnosis",
                    "procedure",
                    "laboratory",
                    "medication",
                    "oncology",
                    "pathology_report",
                    "molecular_genetic_report",
                    "molecular_tumor_board",
                    "microbiology",
                    "imaging",
                    "intensive_care",
                    "biobank",
                    "document",
                    "research_study",
                ],
            )?
            .set_default("mii_connect.profile_set_version", "mii-kds-default17-v1")?
            .set_default("mii_connect.strict_mode", false)?
            .set_default("mii_connect.offline_only", true)?
            .set_default("mii_connect.manifest_path", "profiles/mii/manifest.json")?
            .set_default("pricing.enabled", false)?
            .set_default("pricing.currency", "USD")?
            .set_default("pricing.cpu_core_hour", 0.048)?
            .set_default("pricing.memory_gb_hour", 0.006)?
            .set_default("pricing.storage_gb_month", 0.023)?;

        let paths: Vec<PathBuf> = if let Some(p) = explicit_path {
            vec![p.to_path_buf()]
        } else if let Some(paths) = discovered {
            paths.to_vec()
        } else {
            Self::default_paths()
        };

        for path in paths {
            if path.exists() {
                // required(false) skips a missing file. A file that exists and
                // fails to parse still returns Err from `build`.
                builder = builder.add_source(config::File::from(path.clone()).required(false));
            }
        }

        if include_env {
            builder = builder.add_source(
                Environment::with_prefix("FERRUM")
                    .prefix_separator("_")
                    .separator("__")
                    .try_parsing(true),
            );
        }

        builder.build()
    }

    fn finish(built: config::Config) -> Result<Self, config::ConfigError> {
        let mut cfg: Self = built.try_deserialize()?;
        cfg.resolve_file_secrets();
        cfg.apply_embedded_defaults();
        Ok(cfg)
    }

    /// Load config from layered defaults: /etc/ferrum, ~/.ferrum, FERRUM_CONFIG, then FERRUM_* env.
    ///
    /// Parse errors are returned. The gateway must exit on `Err`.
    pub fn load() -> Result<Self, config::ConfigError> {
        Self::load_with_bind_default(DEFAULT_BIND)
    }

    /// Same as [`Self::load`], with `default_bind` used only when no file or
    /// `FERRUM_BIND` sets `bind`. The edge profile passes [`EDGE_DEFAULT_BIND`].
    pub fn load_with_bind_default(default_bind: &str) -> Result<Self, config::ConfigError> {
        let c = Self::build_builder(None, None, default_bind, true)?;
        Self::finish(c)
    }

    /// Load config from an explicit path (e.g. --config path.toml), then apply env overrides.
    pub fn load_from_path<P: AsRef<Path>>(path: P) -> Result<Self, config::ConfigError> {
        Self::load_from_path_with_bind_default(path, DEFAULT_BIND)
    }

    /// [`Self::load_from_path`] with an explicit default bind.
    pub fn load_from_path_with_bind_default<P: AsRef<Path>>(
        path: P,
        default_bind: &str,
    ) -> Result<Self, config::ConfigError> {
        let path = path.as_ref();
        let c = Self::build_builder(Some(path), None, default_bind, true)?;
        Self::finish(c)
    }

    /// Load the given files only.
    ///
    /// Missing paths are skipped. A file that exists and does not parse returns
    /// the parse error and does not yield a config. `include_env` controls
    /// `FERRUM_*` overrides. Tests pass `include_env = false` so the machine
    /// environment cannot hide the file under test.
    pub fn load_from_sources(
        paths: &[PathBuf],
        default_bind: &str,
        include_env: bool,
    ) -> Result<Self, config::ConfigError> {
        let c = Self::build_builder(None, Some(paths), default_bind, include_env)?;
        Self::finish(c)
    }

    /// True when embedded (SQLite + local storage) backends should be used.
    pub fn uses_embedded_backends(&self) -> bool {
        self.is_offline_first()
    }

    /// Offline-first: explicit profile, `FERRUM_OFFLINE=1`, or SQLite without explicit Postgres URL.
    pub fn is_offline_first(&self) -> bool {
        if std::env::var("FERRUM_OFFLINE")
            .ok()
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        {
            return true;
        }
        if self.africa.as_ref().is_some_and(|a| a.offline_first) {
            return true;
        }
        if let Some(ref url) = self.database.url {
            let lower = url.split('?').next().unwrap_or(url).to_lowercase();
            return lower.starts_with("sqlite:") || lower.starts_with("sqlite://");
        }
        self.database.driver.eq_ignore_ascii_case("sqlite")
    }

    /// A `database.url` that names an SQLite file is that file, for the gateway, the migrations
    /// and the field backup alike. They all read `sqlite_path`.
    fn apply_sqlite_url(&mut self) {
        let Some(path) = self.database.url.as_deref().and_then(sqlite_file_of_url) else {
            return;
        };
        let before = std::mem::replace(&mut self.database.sqlite_path, path);
        self.database.driver = "sqlite".to_string();
        let (new, old) = (&self.database.sqlite_path, &before);
        if new != old && !std::path::Path::new(new).exists() && std::path::Path::new(old).exists() {
            tracing::warn!(
                new = %new,
                old = %old,
                "the database named in database.url is new; until v0.5.25 the address was ignored \
                 and the data went to the old file. Stop Ferrum and move it if you need it."
            );
        }
    }

    /// Apply Africa / laptop profile defaults to database and storage when embedded mode is active.
    pub fn apply_embedded_defaults(&mut self) {
        self.apply_sqlite_url();
        if !self.is_offline_first() {
            return;
        }
        if self.database.url.is_none() {
            self.database.driver = "sqlite".to_string();
            if let Some(ref africa) = self.africa {
                if let Some(ref p) = africa.sqlite_path {
                    self.database.sqlite_path = p.to_string_lossy().into_owned();
                }
            }
            if self.database.sqlite_path == "ferrum.db" {
                if let Some(home) = default_ferrum_home() {
                    self.database.sqlite_path =
                        home.join("ferrum.db").to_string_lossy().into_owned();
                }
            }
        }
        if !self.storage.backend.eq_ignore_ascii_case("s3")
            && !self.storage.backend.eq_ignore_ascii_case("minio")
        {
            self.storage.backend = "local".to_string();
            if self.storage.base_path.is_none() {
                let objects = self
                    .africa
                    .as_ref()
                    .and_then(|a| a.objects_path.clone())
                    .or_else(|| default_ferrum_home().map(|h| h.join("objects")));
                if let Some(p) = objects {
                    self.storage.base_path = Some(p.to_string_lossy().into_owned());
                }
            }
        }
    }

    /// A02: Resolve file:// references in secret fields (Docker/K8s secrets pattern).
    pub fn resolve_file_secrets(&mut self) {
        if let Some(ref s) = self.auth.jwt_secret {
            if let Some(resolved) = resolve_file_secret(s) {
                self.auth.jwt_secret = Some(resolved);
            }
        }
        if let Some(ref url) = self.database.url {
            if let Some(resolved) = resolve_file_secret(url) {
                self.database.url = Some(resolved);
            }
        }
        if let Some(ref s) = self.drs.workflow_input_secret {
            if let Some(resolved) = resolve_file_secret(s) {
                self.drs.workflow_input_secret = Some(resolved);
            }
        }
        if let Some(ref s) = self.storage.s3_secret_access_key {
            if let Some(resolved) = resolve_file_secret(s) {
                self.storage.s3_secret_access_key = Some(resolved);
            }
        }
        if let Some(ref mut email) = self.email {
            if let Some(ref s) = email.smtp_password {
                if let Some(resolved) = resolve_file_secret(s) {
                    email.smtp_password = Some(resolved);
                }
            }
        }
    }
}

/// If value is file:///path, read file and return contents (trimmed). Otherwise None.
fn resolve_file_secret(value: &str) -> Option<String> {
    let path = value.strip_prefix("file://")?.trim();
    let path = std::path::Path::new(path);
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
}

fn default_ferrum_home() -> Option<PathBuf> {
    std::env::var("HOME")
        .ok()
        .map(|h| PathBuf::from(h).join(".ferrum"))
}

/// Node key directory (ADR-041): `FERRUM_ENCRYPTION__CRYPT4GH_KEY_DIR`, then
/// `[encryption].crypt4gh_key_dir`, then [`default_key_dir`] when the object storage is
/// local. S3-compatible storage has no default.
///
/// `storage` must be the effective storage config (environment applied); the
/// gateway passes its merged config, [`crypt4gh_key_dir`] applies the two
/// variables that matter here.
pub fn crypt4gh_key_dir_for(enc: &EncryptionConfig, storage: &StorageConfig) -> Option<PathBuf> {
    if let Some(dir) = std::env::var("FERRUM_ENCRYPTION__CRYPT4GH_KEY_DIR")
        .ok()
        .filter(|d| !d.trim().is_empty())
    {
        return Some(PathBuf::from(dir));
    }
    if let Some(dir) = enc
        .crypt4gh_key_dir
        .as_ref()
        .filter(|d| !d.trim().is_empty())
    {
        return Some(PathBuf::from(dir));
    }
    let backend = storage.backend.trim().to_ascii_lowercase();
    if matches!(backend.as_str(), "s3" | "minio" | "s3-compatible") {
        return None;
    }
    let base = storage.base_path.as_deref().unwrap_or("./ferrum-blobs");
    Some(default_key_dir(std::path::Path::new(base)))
}

/// Name of the key folder inside the objects root, its place until v0.5.23. No object may
/// name a file in it (`validate_object_key`).
pub const KEY_DIR_IN_OBJECTS: &str = ".crypt4gh-keys";

/// Where the node key goes when nobody said so: beside the objects root, in `<root>-keys`.
/// Who copies the objects folder then does not have the key.
///
/// It stays inside the root, in `.crypt4gh-keys`, where
/// - a key already lies there (installations from before 0.5.24), or
/// - the root is a mount of its own. The folder beside it would be on another file system,
///   in a container one that is gone after the next start, and the objects with it, or
/// - Ferrum may not create a folder beside it.
pub fn default_key_dir(objects_root: &std::path::Path) -> PathBuf {
    let inside = objects_root.join(KEY_DIR_IN_OBJECTS);
    if inside.exists() {
        return inside;
    }
    let root = objects_root
        .canonicalize()
        .or_else(|_| std::path::absolute(objects_root))
        .unwrap_or_else(|_| objects_root.to_path_buf());
    let (Some(parent), Some(name)) = (root.parent(), root.file_name()) else {
        return inside;
    };
    let mut beside_name = name.to_os_string();
    beside_name.push("-keys");
    let beside = parent.join(beside_name);
    if beside.exists() || can_hold_the_key(parent, &root) {
        beside
    } else {
        inside
    }
}

/// Whether a folder beside `root` lasts as long as `root` and can be created. A parent that
/// does not exist yet is judged by the folder it will be created in.
#[cfg(unix)]
fn can_hold_the_key(parent: &std::path::Path, root: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Some(there) = parent.ancestors().find(|p| p.exists()) else {
        return false;
    };
    let Ok(beside) = there.metadata() else {
        return false;
    };
    let same_file_system = match root.metadata() {
        Ok(objects) => objects.dev() == beside.dev(),
        Err(_) => true,
    };
    same_file_system
        && rustix::fs::access(
            there,
            rustix::fs::Access::WRITE_OK | rustix::fs::Access::EXEC_OK,
        )
        .is_ok()
}

#[cfg(not(unix))]
fn can_hold_the_key(_parent: &std::path::Path, _root: &std::path::Path) -> bool {
    false
}

/// Whether the secret key lies inside the folder of the objects it opens. Encryption at rest
/// then protects a single stolen file, but not a stolen disk or backup. `..` and links are
/// followed where the folders exist.
pub fn key_dir_is_with_the_data(key_dir: &std::path::Path, storage: &StorageConfig) -> bool {
    let backend = storage.backend.trim().to_ascii_lowercase();
    if matches!(backend.as_str(), "s3" | "minio" | "s3-compatible") {
        return false;
    }
    let real = |p: &std::path::Path| {
        p.canonicalize()
            .or_else(|_| std::path::absolute(p))
            .unwrap_or_else(|_| p.to_path_buf())
    };
    let base = storage.base_path.as_deref().unwrap_or("./ferrum-blobs");
    real(key_dir).starts_with(real(std::path::Path::new(base)))
}

/// [`crypt4gh_key_dir_for`] for a loaded config, resolved the way the gateway does at
/// start: edge defaults applied (objects root from `[africa].objects_path` or
/// `~/.ferrum/objects`), then `FERRUM_STORAGE__BACKEND` / `FERRUM_STORAGE__BASE_PATH`.
pub fn crypt4gh_key_dir(cfg: &FerrumConfig) -> Option<PathBuf> {
    let mut resolved = cfg.clone();
    resolved.apply_embedded_defaults();
    let mut storage = resolved.storage;
    if let Some(v) = std::env::var("FERRUM_STORAGE__BACKEND")
        .ok()
        .filter(|v| !v.trim().is_empty())
    {
        storage.backend = v.trim().to_string();
    }
    if let Some(v) = std::env::var("FERRUM_STORAGE__BASE_PATH")
        .ok()
        .filter(|v| !v.trim().is_empty())
    {
        storage.base_path = Some(v.trim().to_string());
    }
    crypt4gh_key_dir_for(&resolved.encryption, &storage)
}

/// Backward-compatible alias.
pub type AppConfig = FerrumConfig;

/// Resolve local object storage root from config paths.
pub fn resolve_objects_root(cfg: &FerrumConfig) -> std::path::PathBuf {
    if let Some(ref africa) = cfg.africa {
        if let Some(ref p) = africa.objects_path {
            return p.clone();
        }
    }
    if let Some(ref p) = cfg.storage.base_path {
        return std::path::PathBuf::from(p);
    }
    if let Ok(home) = std::env::var("HOME") {
        return std::path::PathBuf::from(home).join(".ferrum/objects");
    }
    std::path::PathBuf::from("objects")
}

/// Operations & resilience settings for Edge deployments.
#[derive(Debug, Clone, serde::Deserialize, Default)]
#[serde(default)]
pub struct OperationsConfig {
    /// When true, verify local object SHA-256 checksums against DRS metadata on gateway startup.
    pub verify_checksums_on_startup: bool,
}

#[cfg(test)]
mod key_place_tests {
    use super::*;

    #[test]
    fn the_default_key_folder_lies_with_the_data_and_another_does_not() {
        let tmp = std::env::temp_dir().join(format!("ferrum-key-place-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("objects")).unwrap();
        std::fs::create_dir_all(tmp.join("objects-keys")).unwrap();
        let mut storage = StorageConfig {
            backend: "local".into(),
            base_path: Some(tmp.join("objects").display().to_string()),
            ..Default::default()
        };
        let beside = tmp.join("objects/.crypt4gh-keys");
        assert!(key_dir_is_with_the_data(&beside, &storage));
        std::fs::create_dir_all(&beside).unwrap();
        assert!(key_dir_is_with_the_data(&beside, &storage));
        // A name that only begins alike is another folder.
        assert!(!key_dir_is_with_the_data(
            &tmp.join("objects-keys"),
            &storage
        ));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&beside, tmp.join("looks-elsewhere")).unwrap();
            assert!(key_dir_is_with_the_data(
                &tmp.join("looks-elsewhere"),
                &storage
            ));
        }
        storage.backend = "s3".into();
        assert!(!key_dir_is_with_the_data(&beside, &storage));
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_new_key_goes_beside_the_objects_and_an_old_one_stays_where_it_is() {
        let tmp = std::env::temp_dir().join(format!("ferrum-key-default-{}", std::process::id()));
        let root = tmp.join("objects");
        std::fs::create_dir_all(&tmp).unwrap();
        let tmp = tmp.canonicalize().unwrap();
        let beside = tmp.join("objects-keys");
        // Before the first start the objects root does not exist. The answer is the same after it.
        assert_eq!(default_key_dir(&root), beside);
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(default_key_dir(&root), beside);
        // A path with a slash at its end, or several folders still to be created.
        assert_eq!(default_key_dir(&tmp.join("objects/")), beside);
        assert_eq!(
            default_key_dir(&tmp.join("a/b/objects")),
            tmp.join("a/b/objects-keys")
        );
        // An installation that already has its key keeps it, also when both folders exist.
        let inside = root.join(".crypt4gh-keys");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&beside).unwrap();
        assert_eq!(default_key_dir(&root), inside);
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_mounted_objects_root_keeps_its_key_inside() {
        // /dev/shm is a file system of its own, as a volume in a container is.
        let shm = std::path::Path::new("/dev/shm");
        if !shm.is_dir() || shm.join(".crypt4gh-keys").exists() {
            return;
        }
        assert_eq!(default_key_dir(shm), shm.join(".crypt4gh-keys"));
    }

    #[cfg(unix)]
    #[test]
    fn a_parent_that_cannot_be_written_keeps_the_key_inside() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = std::env::temp_dir().join(format!("ferrum-key-locked-{}", std::process::id()));
        let root = tmp.join("objects");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o555)).unwrap();
        // root may write everywhere, so there is nothing to see as root.
        if std::fs::create_dir(tmp.join("probe")).is_err() {
            assert_eq!(default_key_dir(&root), root.join(".crypt4gh-keys"));
        }
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}

#[cfg(test)]
mod sqlite_url_tests {
    use super::*;

    #[test]
    fn a_database_address_names_the_file_that_is_opened() {
        for (url, file) in [
            ("sqlite:/data/f.db", Some("/data/f.db")),
            ("sqlite:///data/f.db", Some("/data/f.db")),
            ("sqlite://f.db?mode=rwc", Some("f.db")),
            ("sqlite::memory:", None),
            ("postgres://h/db", None),
            ("", None),
        ] {
            assert_eq!(sqlite_file_of_url(url).as_deref(), file, "{url}");
        }
    }
}
