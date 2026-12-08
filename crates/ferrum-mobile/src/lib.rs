// SPDX-License-Identifier: Apache-2.0
//! Ferrum Edge for app shells (experimental, ADR-039).
//!
//! iOS does not let an app start a second process, so the gateway runs inside
//! the app: on its own thread with its own Tokio runtime. The C functions here
//! are the whole surface; `include/ferrum_mobile.h` declares them.
//!
//! * `ferrum_mobile_start(config_path)`: start with a config file (edge
//!   profile, SQLite + local files under the app's own directory).
//! * `ferrum_mobile_stop()`: drain and stop, like SIGTERM; waits up to 30 s.
//! * `ferrum_mobile_is_running()`.
//!
//! Battery: the host app writes the `[power] status_file` JSON (for example
//! from `UIDevice.batteryLevel` or Android `BatteryManager`).
//!
//! Worker threads default to 2 (`FERRUM_WORKER_THREADS`): a phone gains little
//! from one thread per core and pays for each one in wake-ups.

use std::ffi::{c_char, CStr};
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Started, or the gateway thread finished.
pub const FERRUM_OK: i32 = 0;
/// `start` while a gateway is already running.
pub const FERRUM_ERR_RUNNING: i32 = 1;
/// Null or non-UTF-8 config path.
pub const FERRUM_ERR_ARG: i32 = 2;
/// Thread or runtime could not be created.
pub const FERRUM_ERR_RUNTIME: i32 = 3;
/// `stop` with nothing running.
pub const FERRUM_ERR_NOT_RUNNING: i32 = 4;
/// `stop` timed out; the thread is still draining.
pub const FERRUM_ERR_TIMEOUT: i32 = 5;

static GATEWAY: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

fn worker_threads() -> usize {
    std::env::var("FERRUM_WORKER_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n >= 1)
        .unwrap_or(2)
}

/// Start the gateway with the config file at `config_path`. Rust entry point
/// behind [`ferrum_mobile_start`].
pub fn start(config_path: &str) -> i32 {
    let mut guard = match GATEWAY.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    if let Some(handle) = guard.as_ref() {
        if !handle.is_finished() {
            return FERRUM_ERR_RUNNING;
        }
    }
    if let Some(old) = guard.take() {
        let _ = old.join();
    }
    // The gateway reads its config path and edge mode from the environment.
    // Set once here, before the gateway thread exists.
    std::env::set_var("FERRUM_CONFIG", config_path);
    std::env::set_var("FERRUM_OFFLINE", "1");
    // Emergency power mode and start-up errors stop the gateway, never the app.
    ferrum_gateway::set_embedded(true);

    let threads = worker_threads();
    let spawned = std::thread::Builder::new()
        .name("ferrum-gateway".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(threads)
                .thread_name("ferrum-worker")
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    eprintln!("ferrum-mobile: runtime: {err}");
                    return;
                }
            };
            if let Err(err) = rt.block_on(ferrum_gateway::server::run_gateway_server()) {
                eprintln!("ferrum-mobile: gateway stopped with error: {err}");
            }
            // Watchers and monitors run as blocking tasks with no end; a plain
            // drop of the runtime would wait for them forever.
            rt.shutdown_timeout(Duration::from_secs(5));
        });
    match spawned {
        Ok(handle) => {
            *guard = Some(handle);
            FERRUM_OK
        }
        Err(_) => FERRUM_ERR_RUNTIME,
    }
}

/// Stop the gateway and wait up to `timeout` for its thread.
pub fn stop(timeout: Duration) -> i32 {
    let mut guard = match GATEWAY.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    let Some(handle) = guard.take() else {
        return FERRUM_ERR_NOT_RUNNING;
    };
    ferrum_gateway::request_shutdown();
    let deadline = Instant::now() + timeout;
    while !handle.is_finished() {
        if Instant::now() >= deadline {
            *guard = Some(handle);
            return FERRUM_ERR_TIMEOUT;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = handle.join();
    FERRUM_OK
}

pub fn is_running() -> bool {
    match GATEWAY.lock() {
        Ok(g) => g.as_ref().is_some_and(|h| !h.is_finished()),
        Err(p) => p.into_inner().as_ref().is_some_and(|h| !h.is_finished()),
    }
}

/// Start the gateway. `config_path` is a NUL-terminated UTF-8 path to a
/// Ferrum TOML config. Returns `FERRUM_OK` or an error code.
///
/// # Safety
/// `config_path` must be null or point to a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn ferrum_mobile_start(config_path: *const c_char) -> i32 {
    if config_path.is_null() {
        return FERRUM_ERR_ARG;
    }
    // SAFETY: the caller guarantees a valid NUL-terminated string.
    let Ok(path) = unsafe { CStr::from_ptr(config_path) }.to_str() else {
        return FERRUM_ERR_ARG;
    };
    start(path)
}

/// Drain and stop the gateway; waits up to 30 s.
#[no_mangle]
pub extern "C" fn ferrum_mobile_stop() -> i32 {
    stop(Duration::from_secs(30))
}

/// 1 while the gateway thread runs, else 0.
#[no_mangle]
pub extern "C" fn ferrum_mobile_is_running() -> i32 {
    i32::from(is_running())
}
