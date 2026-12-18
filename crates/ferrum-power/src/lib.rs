// SPDX-License-Identifier: Apache-2.0
//! Moved out of `ferrum-core` (ADR-043 phase 3). Tables are still created by the core migrations.

pub mod power;

pub use power::{
    allows_background_work, checkpoint_path, default_power_monitor, max_concurrent_requests,
    node_background_gate, parse_power_status_json, power_monitor_for, resolve_power_mode,
    write_emergency_checkpoint, AcpiPowerMonitor, BackgroundWorkGate, FerrumPowerMode,
    FilePowerMonitor, FilePowerReading, LinuxPowerMonitor, MacOsPowerMonitor, PowerLevel,
    PowerMonitor, PowerSource, StubPowerMonitor,
};
