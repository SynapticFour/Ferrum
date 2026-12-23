// SPDX-License-Identifier: Apache-2.0
//! Field sync queue CLI (ADR-019 / Phase 4).

use ferrum_core::{resolve_objects_root, DatabasePool, FerrumConfig, FerrumPool};
use ferrum_outbreak::{build_gisaid_package, GisaidEntry, OutbreakService};
use ferrum_sync::{
    build_sneakernet_bundle, enqueue_all_local, enqueue_object, list_queue_items,
    normalize_target_url, push_pending_items, PushOptions, STATE_COMPLETED, STATE_FAILED,
    STATE_PENDING,
};
use std::path::{Path, PathBuf};

async fn edge_pool(config: Option<&PathBuf>) -> Result<(FerrumConfig, FerrumPool), String> {
    let mut cfg = config
        .and_then(|p| FerrumConfig::load_from_path(p).ok())
        .or_else(|| FerrumConfig::load().ok())
        .ok_or_else(|| "no Ferrum config found (pass --config or set FERRUM_CONFIG)".to_string())?;
    // Edge gateway already applied embed migrations; avoid re-running core migrations on the same DB.
    cfg.database.run_migrations = false;
    let db = DatabasePool::from_config(&cfg.database)
        .await
        .map_err(|e| e.to_string())?;
    let pool = match db {
        DatabasePool::Postgres(p) => FerrumPool::Postgres(p),
        DatabasePool::Sqlite(p) => FerrumPool::Sqlite(p),
    };
    Ok((cfg, pool))
}

fn resolve_target(cfg: &FerrumConfig, target: Option<&str>) -> Result<String, String> {
    target
        .map(str::to_string)
        .or_else(|| cfg.sync.default_target_url.clone())
        .map(|t| normalize_target_url(&t))
        .ok_or_else(|| {
            "target URL required (--target or [sync] default_target_url in config)".into()
        })
}

pub async fn sync_status(config: Option<&PathBuf>) -> Result<(), String> {
    let (_cfg, pool) = edge_pool(config).await?;
    let items = list_queue_items(&pool, None)
        .await
        .map_err(|e| e.to_string())?;
    if items.is_empty() {
        println!("Sync queue is empty.");
        return Ok(());
    }
    let pending = items.iter().filter(|i| i.state == STATE_PENDING).count();
    let failed = items.iter().filter(|i| i.state == STATE_FAILED).count();
    let done = items.iter().filter(|i| i.state == STATE_COMPLETED).count();
    for item in &items {
        let err = item
            .error_message
            .as_deref()
            .map(|m| format!(" — {m}"))
            .unwrap_or_default();
        println!(
            "{} {} → {} [{}] {}/{} bytes{}",
            item.id,
            item.object_id,
            item.target_url,
            item.state,
            item.bytes_sent,
            item.bytes_total,
            err
        );
    }
    println!("Summary: {pending} pending, {failed} failed, {done} completed");
    Ok(())
}

pub async fn sync_enqueue(
    object_id: Option<&str>,
    all_local: bool,
    target: Option<&str>,
    config: Option<&PathBuf>,
) -> Result<(), String> {
    let (cfg, pool) = edge_pool(config).await?;
    let target_url = resolve_target(&cfg, target)?;
    let policy = cfg.sync.clone();

    if all_local {
        let items = enqueue_all_local(&pool, &target_url, &policy)
            .await
            .map_err(|e| e.to_string())?;
        println!("Enqueued {} object(s) for {target_url}", items.len());
        return Ok(());
    }
    let oid = object_id.ok_or_else(|| "pass --object-id or --all-local".to_string())?;
    let item = enqueue_object(&pool, oid, &target_url, &policy)
        .await
        .map_err(|e| e.to_string())?;
    println!(
        "Enqueued {} ({}) for {}",
        item.object_id, item.id, item.target_url
    );
    Ok(())
}

pub async fn sync_push(
    target: Option<&str>,
    dry_run: bool,
    bearer: Option<&str>,
    config: Option<&PathBuf>,
) -> Result<(), String> {
    let (cfg, pool) = edge_pool(config).await?;
    let target_url = resolve_target(&cfg, target)?;

    if cfg.sync.register_on_push && cfg.discovery.enabled {
        maybe_register_services(&cfg).await;
    }

    let objects_root = resolve_objects_root(&cfg);
    let hub_rewrap = hub_rewrapper(&cfg, Some(&target_url)).await?;
    let opts = PushOptions {
        dry_run,
        bearer_token: bearer.map(str::to_string),
        requester: std::env::var("FERRUM_COLLECTOR").ok(),
        hub_rewrap,
        chunked_threshold: cfg.sync.chunked_threshold_bytes,
    };
    let results = push_pending_items(&pool, &objects_root, &target_url, &opts)
        .await
        .map_err(|e| e.to_string())?;

    if results.is_empty() {
        println!("No pending sync items for {target_url}");
        return Ok(());
    }
    let mut ok = 0;
    for r in &results {
        let mark = if r.success { "OK" } else { "FAIL" };
        println!("{mark} {} — {}", r.object_id, r.message);
        if r.success {
            ok += 1;
        }
    }
    println!("Push complete: {ok}/{} succeeded", results.len());
    if ok < results.len() {
        return Err("one or more sync push items failed".into());
    }
    Ok(())
}

pub async fn sync_export(
    output: &Path,
    policy: Option<&str>,
    config: Option<&PathBuf>,
) -> Result<(), String> {
    let (cfg, pool) = edge_pool(config).await?;
    let objects_root = resolve_objects_root(&cfg);

    let gisaid = if let Some(policy_name) = policy.or(cfg.sync.outbreak_policy_on_export.as_deref())
    {
        Some(build_gisaid_for_policy(&cfg, &pool, policy_name).await?)
    } else {
        None
    };

    // Offline: the hub key must be pinned in [sync] hub_public_key.
    let hub_rewrap = hub_rewrapper(&cfg, None).await?;
    let manifest = build_sneakernet_bundle(&pool, &objects_root, output, gisaid, hub_rewrap)
        .await
        .map_err(|e| e.to_string())?;
    println!(
        "Wrote sneakernet bundle to {} ({} objects, {} metadata refs)",
        output.display(),
        manifest.object_ids.len(),
        manifest.metadata_refs.len()
    );
    Ok(())
}

/// The hub's Crypt4GH key for re-wrapping encrypted objects (ADR-041, decision A):
/// `[sync] hub_public_key` when set, else fetched from `<hub>/api/v1/ingest/crypt4gh-public-key`
/// when a hub URL is given. `None` when this node has no key directory or the key is
/// unknown; encrypted objects then fail with a clear message, plaintext ones still go.
async fn hub_rewrapper(
    cfg: &FerrumConfig,
    hub: Option<&str>,
) -> Result<Option<std::sync::Arc<dyn ferrum_core::HubRewrap>>, String> {
    let Some(node_dir) = ferrum_core::crypt4gh_key_dir(cfg) else {
        return Ok(None);
    };
    let node_id = cfg.encryption.crypt4gh_master_key_id.clone();
    let (raw, key_id, source) = if let Some(ref v) = cfg.sync.hub_public_key {
        let raw = ferrum_crypt4gh::parse_hub_public_key(v)
            .map_err(|e| format!("[sync] hub_public_key: {e}"))?;
        (
            raw,
            cfg.sync.hub_key_id.clone().unwrap_or_else(|| "node".into()),
            "[sync] hub_public_key".to_string(),
        )
    } else if let Some(hub) = hub {
        let url = format!(
            "{}/api/v1/ingest/crypt4gh-public-key",
            hub.trim_end_matches('/')
        );
        let resp = match reqwest::get(&url).await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                eprintln!("note: hub Crypt4GH key not available ({} from {url}); encrypted objects cannot be pushed", r.status());
                return Ok(None);
            }
            Err(e) => {
                eprintln!("note: hub Crypt4GH key not reachable ({e}); encrypted objects cannot be pushed");
                return Ok(None);
            }
        };
        let doc: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| format!("hub key response: {e}"))?;
        let b64 = doc["public_key"]
            .as_str()
            .ok_or("hub key response has no public_key")?;
        let raw =
            ferrum_crypt4gh::parse_hub_public_key(b64).map_err(|e| format!("hub key: {e}"))?;
        let key_id = cfg
            .sync
            .hub_key_id
            .clone()
            .or_else(|| doc["key_id"].as_str().map(str::to_string))
            .unwrap_or_else(|| "node".into());
        (raw, key_id, url)
    } else {
        return Ok(None);
    };
    let rw = ferrum_crypt4gh::HubRewrapper::new(node_dir, node_id, &raw, key_id.clone())
        .map_err(|e| e.to_string())?;
    println!(
        "Hub Crypt4GH key '{key_id}' fingerprint sha256:{} (from {source})",
        rw.hub_fingerprint()
    );
    Ok(Some(std::sync::Arc::new(rw)))
}

async fn build_gisaid_for_policy(
    cfg: &FerrumConfig,
    pool: &FerrumPool,
    policy_name: &str,
) -> Result<Vec<u8>, String> {
    let policy = cfg
        .outbreak
        .policy_by_name(policy_name)
        .ok_or_else(|| format!("unknown outbreak policy '{policy_name}'"))?;
    let svc = OutbreakService::new(pool.clone(), cfg.outbreak.clone());
    let rows = svc
        .pathogen_drs_objects(&policy.trigger_pathogen)
        .await
        .map_err(|e| e.to_string())?;
    let entries: Vec<GisaidEntry> = rows
        .into_iter()
        .enumerate()
        // None, not a placeholder: this path has the catalogue but not the object bytes, so it
        // cannot read the isolate's sequence. The package says so in its own metadata and
        // the lines below name it, rather than carrying bases nobody sequenced.
        .map(|(i, row)| GisaidEntry::from_package_row(&row, i, None))
        .collect();
    if entries.is_empty() {
        return Err(format!(
            "no pathogen objects for GISAID export (policy {policy_name})"
        ));
    }
    build_gisaid_package(policy_name, &entries).map_err(|e| e.to_string())
}

async fn maybe_register_services(cfg: &FerrumConfig) {
    use ferrum_discovery::{register_ferrum_services, ServiceRegistryClient};

    let Ok(client) = ServiceRegistryClient::from_config(&cfg.discovery) else {
        tracing::warn!("sync push: discovery enabled but registry client unavailable");
        return;
    };
    let base = cfg
        .discovery
        .registration_base_url
        .clone()
        .unwrap_or_else(|| format!("http://{}", cfg.bind));
    let env = cfg
        .discovery
        .preferred_environment
        .clone()
        .unwrap_or_else(|| "africa".into());
    if let Err(e) = register_ferrum_services(&client, &base, &cfg.services, &env).await {
        tracing::warn!("sync push: service registration failed: {e}");
    } else {
        println!("Registered Ferrum services with ga4gh-infra registry ({base})");
    }
}
