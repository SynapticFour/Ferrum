// SPDX-License-Identifier: Apache-2.0
//! Start, serve, stop and start again in one process, as an app does.

use std::time::Duration;

// The library holds one gateway per process; tests take turns.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn health_ok(port: u16) -> bool {
    use std::io::{Read, Write};
    let Ok(mut s) = std::net::TcpStream::connect(("127.0.0.1", port)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    if s.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut buf = String::new();
    let _ = s.read_to_string(&mut buf);
    buf.starts_with("HTTP/1.1 200")
}

fn wait_health(port: u16) -> bool {
    (0..100).any(|_| {
        if health_ok(port) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
        false
    })
}

#[test]
fn start_stop_restart() {
    let _serial = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let port = free_port();
    let cfg = dir.path().join("config.toml");
    std::fs::write(
        &cfg,
        format!(
            "bind = \"127.0.0.1:{port}\"\n[auth]\nrequire_auth = false\n[africa]\noffline_first = true\nsqlite_path = \"{db}\"\nobjects_path = \"{obj}\"\n",
            db = dir.path().join("ferrum.db").display(),
            obj = dir.path().join("objects").display(),
        ),
    )
    .unwrap();
    std::env::set_var("HOME", dir.path());
    let path = cfg.to_str().unwrap();

    assert_eq!(ferrum_mobile::start(path), ferrum_mobile::FERRUM_OK);
    assert!(wait_health(port), "first start: /health did not answer");
    assert!(ferrum_mobile::is_running());
    assert_eq!(
        ferrum_mobile::start(path),
        ferrum_mobile::FERRUM_ERR_RUNNING
    );
    assert_eq!(
        ferrum_mobile::stop(Duration::from_secs(30)),
        ferrum_mobile::FERRUM_OK
    );
    assert!(!ferrum_mobile::is_running());

    assert_eq!(ferrum_mobile::start(path), ferrum_mobile::FERRUM_OK);
    assert!(wait_health(port), "restart: /health did not answer");
    assert_eq!(
        ferrum_mobile::stop(Duration::from_secs(30)),
        ferrum_mobile::FERRUM_OK
    );
    assert_eq!(
        ferrum_mobile::stop(Duration::from_secs(1)),
        ferrum_mobile::FERRUM_ERR_NOT_RUNNING
    );
}

#[test]
fn startup_error_stops_gateway_not_process() {
    let _serial = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let port = free_port();
    let cfg = dir.path().join("config.toml");
    // Encryption on upload (the default), no node key, and key generation off:
    // start-up fails closed (ADR-041).
    std::fs::write(
        &cfg,
        format!(
            "bind = \"127.0.0.1:{port}\"\n[auth]\nrequire_auth = false\n[ingest]\ndefault_encrypt_upload = true\n[encryption]\ngenerate_node_key = false\n[africa]\noffline_first = true\nsqlite_path = \"{db}\"\nobjects_path = \"{obj}\"\n",
            db = dir.path().join("ferrum.db").display(),
            obj = dir.path().join("objects").display(),
        ),
    )
    .unwrap();
    std::env::set_var("HOME", dir.path());

    assert_eq!(
        ferrum_mobile::start(cfg.to_str().unwrap()),
        ferrum_mobile::FERRUM_OK
    );
    let stopped = (0..100).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        !ferrum_mobile::is_running()
    });
    assert!(
        stopped,
        "gateway thread should end after the start-up error"
    );
    // Still here: the process was not ended.
    assert!(!health_ok(port));
    let _ = ferrum_mobile::stop(Duration::from_secs(1));
}
