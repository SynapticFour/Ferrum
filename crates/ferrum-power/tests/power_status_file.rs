// SPDX-License-Identifier: Apache-2.0
//! Battery status file (Android / Termux path): parsing, staleness, thermal LowPower.

use ferrum_core::PowerConfig;
use ferrum_power::{
    parse_power_status_json, power_monitor_for, resolve_power_mode, FerrumPowerMode,
    FilePowerMonitor, PowerLevel, PowerMonitor, PowerSource, StubPowerMonitor,
};
use std::time::Duration;

const TERMUX_UNPLUGGED: &str = r#"{
  "health": "GOOD",
  "percentage": 34,
  "plugged": "UNPLUGGED",
  "status": "DISCHARGING",
  "temperature": 31.2,
  "current": -512000
}"#;

fn cfg() -> PowerConfig {
    PowerConfig {
        enabled: true,
        low_power_threshold: 50,
        emergency_threshold: 10,
        ..Default::default()
    }
}

#[test]
fn parses_termux_battery_status() {
    let r = parse_power_status_json(TERMUX_UNPLUGGED).expect("reading");
    assert_eq!(r.source, PowerSource::Battery);
    assert_eq!(r.percent, Some(34));
    assert!((r.temperature_celsius.unwrap() - 31.2).abs() < 0.01);
}

#[test]
fn parses_plugged_usb_as_ac() {
    let r = parse_power_status_json(
        r#"{"percentage": 80, "plugged": "PLUGGED_USB", "status": "CHARGING"}"#,
    )
    .unwrap();
    assert_eq!(r.source, PowerSource::Ac);
}

#[test]
fn parses_generic_shape() {
    let r = parse_power_status_json(
        r#"{"source": "battery", "percent": 7, "temperature_celsius": 40}"#,
    )
    .unwrap();
    assert_eq!(r.source, PowerSource::Battery);
    assert_eq!(r.percent, Some(7));
}

#[test]
fn rejects_garbage_and_empty_objects() {
    assert!(parse_power_status_json("not json").is_none());
    assert!(parse_power_status_json("{}").is_none());
    assert!(parse_power_status_json("[1,2]").is_none());
}

#[test]
fn clamps_out_of_range_percent() {
    let r = parse_power_status_json(r#"{"percentage": 140, "plugged": "UNPLUGGED"}"#).unwrap();
    assert_eq!(r.percent, Some(100));
}

#[test]
fn status_file_drives_low_power_and_emergency() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("battery.json");
    let mut c = cfg();
    c.status_file = Some(path.clone());

    std::fs::write(&path, TERMUX_UNPLUGGED).unwrap();
    let mon = power_monitor_for(&c);
    assert_eq!(
        resolve_power_mode(&c, mon.as_ref()),
        FerrumPowerMode::LowPower
    );

    std::fs::write(&path, r#"{"percentage": 6, "plugged": "UNPLUGGED"}"#).unwrap();
    assert_eq!(
        resolve_power_mode(&c, mon.as_ref()),
        FerrumPowerMode::Emergency
    );

    std::fs::write(&path, r#"{"percentage": 6, "plugged": "PLUGGED_AC"}"#).unwrap();
    assert_eq!(
        resolve_power_mode(&c, mon.as_ref()),
        FerrumPowerMode::HighPerformance
    );
}

#[test]
fn missing_or_stale_file_is_unknown_not_emergency() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("battery.json");
    let mon = FilePowerMonitor::new(&path, Duration::from_secs(300));
    assert_eq!(mon.source(), PowerSource::Unknown);
    assert_eq!(mon.battery_percent(), None);

    std::fs::write(&path, r#"{"percentage": 3, "plugged": "UNPLUGGED"}"#).unwrap();
    let stale = FilePowerMonitor::new(&path, Duration::from_secs(0));
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(stale.battery_percent(), None);
    assert_eq!(
        resolve_power_mode(&cfg(), &stale),
        FerrumPowerMode::HighPerformance
    );
}

#[test]
fn thermal_limit_forces_low_power_even_on_ac() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("battery.json");
    std::fs::write(
        &path,
        r#"{"percentage": 90, "plugged": "PLUGGED_AC", "temperature": 44.5}"#,
    )
    .unwrap();
    let mut c = cfg();
    c.status_file = Some(path);
    let mon = power_monitor_for(&c);
    assert_eq!(
        resolve_power_mode(&c, mon.as_ref()),
        FerrumPowerMode::HighPerformance
    );
    c.thermal_low_power_celsius = Some(42.0);
    assert_eq!(
        resolve_power_mode(&c, mon.as_ref()),
        FerrumPowerMode::LowPower
    );
}

#[test]
fn thermal_does_not_soften_emergency() {
    let mut c = cfg();
    c.thermal_low_power_celsius = Some(42.0);
    let stub = StubPowerMonitor {
        source: PowerSource::Battery,
        level: PowerLevel::Critical,
        battery_percent: Some(5),
    };
    assert_eq!(resolve_power_mode(&c, &stub), FerrumPowerMode::Emergency);
}

#[test]
fn toml_config_accepts_new_fields() {
    #[derive(serde::Deserialize)]
    struct Wrap {
        power: PowerConfig,
    }
    let w: Wrap = config::Config::builder()
        .add_source(config::File::from_str(
            "[power]\nenabled = true\nstatus_file = \"/data/data/com.termux/files/home/.ferrum/battery.json\"\nthermal_low_power_celsius = 42\n",
            config::FileFormat::Toml,
        ))
        .build()
        .unwrap()
        .try_deserialize()
        .unwrap();
    assert_eq!(w.power.status_max_age_secs, 300);
    assert_eq!(w.power.thermal_low_power_celsius, Some(42.0));
    assert!(w.power.status_file.is_some());
}
