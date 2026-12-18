// SPDX-License-Identifier: Apache-2.0
//! Power source detection and Ferrum operating modes for solar/battery deployments.

use async_trait::async_trait;
use ferrum_core::config::PowerConfig;
use ferrum_core::timefmt::WireTime;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerSource {
    Ac,
    Battery,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerLevel {
    Full,
    Low,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FerrumPowerMode {
    HighPerformance,
    LowPower,
    Emergency,
}

#[async_trait]
pub trait PowerMonitor: Send + Sync {
    fn source(&self) -> PowerSource;
    fn level(&self) -> PowerLevel;
    fn battery_percent(&self) -> Option<u8>;
    /// Battery temperature in °C, when the source reports one.
    fn temperature_celsius(&self) -> Option<f32> {
        None
    }
}

pub struct LinuxPowerMonitor;

impl LinuxPowerMonitor {
    pub fn new() -> Self {
        Self
    }

    fn read_sysfs_battery() -> Option<(PowerSource, u8)> {
        let base = Path::new("/sys/class/power_supply");
        if !base.exists() {
            return None;
        }
        let entries = std::fs::read_dir(base).ok()?;
        for entry in entries.flatten() {
            let path = entry.path();
            let type_path = path.join("type");
            let type_str = std::fs::read_to_string(&type_path).ok()?;
            if !type_str.trim().eq_ignore_ascii_case("Battery") {
                continue;
            }
            let status = std::fs::read_to_string(path.join("status"))
                .unwrap_or_default()
                .to_lowercase();
            let capacity = std::fs::read_to_string(path.join("capacity"))
                .ok()
                .and_then(|s| s.trim().parse::<u8>().ok())
                .unwrap_or(100);
            let source = if status.contains("discharg") {
                PowerSource::Battery
            } else if status.contains("charg") || status.contains("full") {
                PowerSource::Ac
            } else {
                PowerSource::Unknown
            };
            return Some((source, capacity));
        }
        None
    }
}

impl Default for LinuxPowerMonitor {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl PowerMonitor for LinuxPowerMonitor {
    fn source(&self) -> PowerSource {
        Self::read_sysfs_battery()
            .map(|(s, _)| s)
            .unwrap_or(PowerSource::Unknown)
    }

    fn level(&self) -> PowerLevel {
        Self::read_sysfs_battery()
            .map(|(_, pct)| classify_level(pct))
            .unwrap_or(PowerLevel::Full)
    }

    fn battery_percent(&self) -> Option<u8> {
        Self::read_sysfs_battery().map(|(_, pct)| pct)
    }
}

pub struct AcpiPowerMonitor;

#[async_trait]
impl PowerMonitor for AcpiPowerMonitor {
    fn source(&self) -> PowerSource {
        LinuxPowerMonitor::read_sysfs_battery()
            .map(|(s, _)| s)
            .unwrap_or(PowerSource::Unknown)
    }

    fn level(&self) -> PowerLevel {
        LinuxPowerMonitor::read_sysfs_battery()
            .map(|(_, pct)| classify_level(pct))
            .unwrap_or(PowerLevel::Full)
    }

    fn battery_percent(&self) -> Option<u8> {
        LinuxPowerMonitor::read_sysfs_battery().map(|(_, pct)| pct)
    }
}

pub struct MacOsPowerMonitor;

impl MacOsPowerMonitor {
    fn parse_pmset() -> Option<(PowerSource, u8)> {
        let output = Command::new("pmset").arg("-g").arg("batt").output().ok()?;
        let text = String::from_utf8_lossy(&output.stdout);
        let lower = text.to_lowercase();
        let source = if lower.contains("battery power") {
            PowerSource::Battery
        } else if lower.contains("ac power") {
            PowerSource::Ac
        } else {
            PowerSource::Unknown
        };
        let pct = text
            .split('%')
            .next()
            .and_then(|s| s.split_whitespace().last())
            .and_then(|n| n.trim_end_matches(';').parse::<u8>().ok())
            .unwrap_or(100);
        Some((source, pct))
    }
}

#[async_trait]
impl PowerMonitor for MacOsPowerMonitor {
    fn source(&self) -> PowerSource {
        Self::parse_pmset()
            .map(|(s, _)| s)
            .unwrap_or(PowerSource::Unknown)
    }

    fn level(&self) -> PowerLevel {
        Self::parse_pmset()
            .map(|(_, pct)| classify_level(pct))
            .unwrap_or(PowerLevel::Full)
    }

    fn battery_percent(&self) -> Option<u8> {
        Self::parse_pmset().map(|(_, pct)| pct)
    }
}

pub struct StubPowerMonitor {
    pub source: PowerSource,
    pub level: PowerLevel,
    pub battery_percent: Option<u8>,
}

#[async_trait]
impl PowerMonitor for StubPowerMonitor {
    fn source(&self) -> PowerSource {
        self.source
    }

    fn level(&self) -> PowerLevel {
        self.level
    }

    fn battery_percent(&self) -> Option<u8> {
        self.battery_percent
    }
}

/// Reads battery state from a JSON file that another process keeps current.
///
/// Android does not let app processes read `/sys/class/power_supply`. On a
/// phone, the companion app (or `termux-battery-status` in a loop) writes the
/// file and Ferrum reads it. Two shapes are accepted:
///
/// * `termux-battery-status` output: `percentage`, `plugged`
///   (`UNPLUGGED`, `PLUGGED_AC`, `PLUGGED_USB`, `PLUGGED_WIRELESS`),
///   `status`, `temperature`.
/// * A generic shape: `percent`, `source` (`ac` or `battery`),
///   `temperature_celsius`.
///
/// A missing, unreadable or stale file (older than `max_age`) yields no
/// reading. `resolve_power_mode` then treats the battery as unknown, which is
/// the same as a machine without a battery.
pub struct FilePowerMonitor {
    path: std::path::PathBuf,
    max_age: std::time::Duration,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilePowerReading {
    pub source: PowerSource,
    pub percent: Option<u8>,
    pub temperature_celsius: Option<f32>,
}

impl FilePowerMonitor {
    pub fn new(path: impl Into<std::path::PathBuf>, max_age: std::time::Duration) -> Self {
        Self {
            path: path.into(),
            max_age,
        }
    }

    pub fn read(&self) -> Option<FilePowerReading> {
        let meta = std::fs::metadata(&self.path).ok()?;
        if let Ok(modified) = meta.modified() {
            if let Ok(age) = std::time::SystemTime::now().duration_since(modified) {
                if age > self.max_age {
                    return None;
                }
            }
        }
        let text = std::fs::read_to_string(&self.path).ok()?;
        parse_power_status_json(&text)
    }
}

/// Parse a battery status JSON document (see [`FilePowerMonitor`]).
pub fn parse_power_status_json(text: &str) -> Option<FilePowerReading> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let obj = v.as_object()?;
    let percent = obj
        .get("percentage")
        .or_else(|| obj.get("percent"))
        .and_then(|p| p.as_f64())
        .map(|p| p.clamp(0.0, 100.0).round() as u8);
    let plugged = obj
        .get("plugged")
        .and_then(|p| p.as_str())
        .map(|s| s.to_ascii_uppercase());
    let status = obj
        .get("status")
        .and_then(|p| p.as_str())
        .map(|s| s.to_ascii_uppercase());
    let generic = obj
        .get("source")
        .and_then(|p| p.as_str())
        .map(|s| s.to_ascii_lowercase());
    let source = match (plugged.as_deref(), generic.as_deref(), status.as_deref()) {
        (Some("UNPLUGGED"), _, _) => PowerSource::Battery,
        (Some(p), _, _) if p.starts_with("PLUGGED") => PowerSource::Ac,
        (_, Some("battery"), _) => PowerSource::Battery,
        (_, Some("ac"), _) => PowerSource::Ac,
        (_, _, Some("DISCHARGING")) => PowerSource::Battery,
        (_, _, Some("CHARGING")) | (_, _, Some("FULL")) => PowerSource::Ac,
        _ => PowerSource::Unknown,
    };
    let temperature_celsius = obj
        .get("temperature")
        .or_else(|| obj.get("temperature_celsius"))
        .and_then(|t| t.as_f64())
        .map(|t| t as f32);
    if percent.is_none() && source == PowerSource::Unknown && temperature_celsius.is_none() {
        return None;
    }
    Some(FilePowerReading {
        source,
        percent,
        temperature_celsius,
    })
}

#[async_trait]
impl PowerMonitor for FilePowerMonitor {
    fn source(&self) -> PowerSource {
        self.read()
            .map(|r| r.source)
            .unwrap_or(PowerSource::Unknown)
    }

    fn level(&self) -> PowerLevel {
        self.read()
            .and_then(|r| r.percent)
            .map(classify_level)
            .unwrap_or(PowerLevel::Full)
    }

    fn battery_percent(&self) -> Option<u8> {
        self.read().and_then(|r| r.percent)
    }

    fn temperature_celsius(&self) -> Option<f32> {
        self.read().and_then(|r| r.temperature_celsius)
    }
}

fn classify_level(pct: u8) -> PowerLevel {
    if pct < 10 {
        PowerLevel::Critical
    } else if pct < 50 {
        PowerLevel::Low
    } else {
        PowerLevel::Full
    }
}

pub fn default_power_monitor() -> Arc<dyn PowerMonitor> {
    if cfg!(target_os = "macos") {
        Arc::new(MacOsPowerMonitor)
    } else if cfg!(any(target_os = "linux", target_os = "android")) {
        // On Android the sysfs read usually fails (SELinux); the monitor then
        // reports Unknown, as before. Use `[power] status_file` on phones.
        Arc::new(LinuxPowerMonitor::new())
    } else {
        Arc::new(StubPowerMonitor {
            source: PowerSource::Unknown,
            level: PowerLevel::Full,
            battery_percent: None,
        })
    }
}

/// Pick the monitor for this config: the status file when `[power] status_file`
/// is set, otherwise the platform default.
pub fn power_monitor_for(config: &PowerConfig) -> Arc<dyn PowerMonitor> {
    match config.status_file.as_ref() {
        Some(path) => Arc::new(FilePowerMonitor::new(
            path.clone(),
            std::time::Duration::from_secs(config.status_max_age_secs),
        )),
        None => default_power_monitor(),
    }
}

pub fn resolve_power_mode(config: &PowerConfig, monitor: &dyn PowerMonitor) -> FerrumPowerMode {
    if let Ok(mode) = std::env::var("FERRUM_POWER_MODE") {
        return match mode.trim().to_lowercase().as_str() {
            "low_power" | "low-power" => FerrumPowerMode::LowPower,
            "emergency" => FerrumPowerMode::Emergency,
            _ => FerrumPowerMode::HighPerformance,
        };
    }
    if !config.enabled {
        return FerrumPowerMode::HighPerformance;
    }
    let pct = monitor.battery_percent().unwrap_or(100);
    let battery_mode = if monitor.source() == PowerSource::Ac {
        FerrumPowerMode::HighPerformance
    } else if pct <= config.emergency_threshold {
        FerrumPowerMode::Emergency
    } else if pct <= config.low_power_threshold {
        FerrumPowerMode::LowPower
    } else {
        FerrumPowerMode::HighPerformance
    };
    if battery_mode == FerrumPowerMode::HighPerformance {
        if let (Some(limit), Some(temp)) = (
            config.thermal_low_power_celsius,
            monitor.temperature_celsius(),
        ) {
            if temp >= limit {
                return FerrumPowerMode::LowPower;
            }
        }
    }
    battery_mode
}

pub fn max_concurrent_requests(mode: FerrumPowerMode) -> usize {
    match mode {
        FerrumPowerMode::HighPerformance => 256,
        FerrumPowerMode::LowPower => 4,
        FerrumPowerMode::Emergency => 0,
    }
}

/// Whether background indexing, checksum jobs, and transfer-queue drains may run.
pub fn allows_background_work(mode: FerrumPowerMode) -> bool {
    !matches!(mode, FerrumPowerMode::LowPower | FerrumPowerMode::Emergency)
}

/// Shared gate updated by the gateway power watcher; DRS uses it to pause background work.
/// The node's background-work gate: the power watcher sets it, DRS and the gateway read
/// it (through [`ferrum_core::BackgroundWork`]). One per process.
pub fn node_background_gate() -> std::sync::Arc<BackgroundWorkGate> {
    static GATE: std::sync::OnceLock<std::sync::Arc<BackgroundWorkGate>> =
        std::sync::OnceLock::new();
    GATE.get_or_init(|| std::sync::Arc::new(BackgroundWorkGate::default()))
        .clone()
}

pub struct BackgroundWorkGate {
    mode: std::sync::atomic::AtomicU8,
}

impl BackgroundWorkGate {
    pub fn new(mode: FerrumPowerMode) -> Self {
        Self {
            mode: std::sync::atomic::AtomicU8::new(mode as u8),
        }
    }

    pub fn set_mode(&self, mode: FerrumPowerMode) {
        self.mode
            .store(mode as u8, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn current_mode(&self) -> FerrumPowerMode {
        match self.mode.load(std::sync::atomic::Ordering::SeqCst) {
            1 => FerrumPowerMode::LowPower,
            2 => FerrumPowerMode::Emergency,
            _ => FerrumPowerMode::HighPerformance,
        }
    }

    pub fn allows_background_work(&self) -> bool {
        allows_background_work(self.current_mode())
    }
}

impl Default for BackgroundWorkGate {
    fn default() -> Self {
        Self::new(FerrumPowerMode::HighPerformance)
    }
}

pub fn checkpoint_path() -> Option<std::path::PathBuf> {
    std::env::var("HOME").ok().map(|h| {
        std::path::PathBuf::from(h)
            .join(".ferrum")
            .join("CHECKPOINT")
    })
}

/// Write the emergency shutdown note at `~/.ferrum/CHECKPOINT`.
///
/// Startup does not read this file. `resolve_power_mode` does not read it,
/// and gateway start does not load it as recovery. It records that emergency
/// mode wrote a note and then exited. It is not a restart checkpoint.
///
/// Bytes go to a temporary file in the same directory, then `fsync`, then
/// `rename` onto `CHECKPOINT`. A crash cannot leave a 0-byte file at the
/// final name. A `.ferrum-partial-*` sibling may remain until startup removes
/// ones older than one hour. It is not the note.
pub async fn write_emergency_checkpoint(last_tx_id: Option<i64>) -> std::io::Result<()> {
    let path = checkpoint_path().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "no home dir for checkpoint")
    })?;
    let payload = serde_json::json!({
        "timestamp": time::OffsetDateTime::now_utc().wire_rfc3339(),
        "last_transaction_id": last_tx_id,
        "message": "FERRUM_EMERGENCY_SHUTDOWN: checkpoint written",
    });
    let bytes = serde_json::to_vec_pretty(&payload)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    ferrum_core::durable_write(&path, &bytes)?;
    eprintln!(
        "FERRUM_EMERGENCY_SHUTDOWN: checkpoint written to {}",
        path.display()
    );
    Ok(())
}

impl ferrum_core::BackgroundWork for BackgroundWorkGate {
    fn allows_background_work(&self) -> bool {
        BackgroundWorkGate::allows_background_work(self)
    }
}
