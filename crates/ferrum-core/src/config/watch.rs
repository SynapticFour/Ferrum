// SPDX-License-Identifier: Apache-2.0
use crate::config::FerrumConfig;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// How often the watcher checks whether the config is still read.
const WATCHER_POLL: std::time::Duration = std::time::Duration::from_millis(500);

/// Minimal config file watcher for "hot reload".
///
/// Learned from production: reload config on file change, validate by parsing,
/// and never publish an invalid config to the application.
pub struct ConfigWatcher;

impl ConfigWatcher {
    /// Spawn a watcher for `path` and return a `watch` receiver with the latest
    /// successfully parsed `FerrumConfig`.
    ///
    /// If the config file cannot be parsed after a change, we keep the previous
    /// config and only log.
    pub fn spawn(path: PathBuf) -> (watch::Receiver<Arc<FerrumConfig>>, JoinHandle<()>) {
        let initial = FerrumConfig::load_from_path(&path)
            .expect("initial config load must succeed for ConfigWatcher");
        let (tx, rx) = watch::channel(Arc::new(initial));

        // Use `spawn_blocking` because the notify event receiver is blocking.
        let handle = tokio::task::spawn_blocking(move || {
            // std channel for notify callback -> async loop.
            let (tx_events, rx_events) = std::sync::mpsc::channel::<notify::Result<Event>>();

            let mut watcher: RecommendedWatcher = notify::recommended_watcher(move |res| {
                // Callback must return `()`. We intentionally ignore send errors because
                // they only happen during shutdown.
                let _ = tx_events.send(res);
            })
            .expect("failed to create notify watcher");

            // Watch the parent directory so editors that "atomic replace" the file still trigger events.
            let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
            if let Err(e) = watcher.watch(parent, RecursiveMode::NonRecursive) {
                tracing::error!(error = %e, path = ?parent, "failed to watch config directory");
                return;
            }

            let mut last_sent = std::time::Instant::now();
            loop {
                // Stop once nobody reads the config any more (the server has shut down).
                // The runtime waits for blocking tasks when it is dropped, so a watcher
                // that blocked on `recv()` forever kept the process alive after SIGTERM.
                if tx.is_closed() {
                    break;
                }
                let ev_res = match rx_events.recv_timeout(WATCHER_POLL) {
                    Ok(ev_res) => ev_res,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                };
                let Ok(ev) = ev_res else {
                    continue;
                };

                if !Self::event_matters(&path, &ev) {
                    continue;
                }

                // Simple debounce to avoid double-sending on some editors.
                if last_sent.elapsed() < std::time::Duration::from_millis(200) {
                    continue;
                }

                if let Ok(new_cfg) = FerrumConfig::load_from_path(&path) {
                    last_sent = std::time::Instant::now();
                    let _ = tx.send(Arc::new(new_cfg));
                } else {
                    tracing::warn!(path = ?path, "config reload failed; keeping previous config");
                }
            }
        });

        (rx, handle)
    }

    fn event_matters(path: &PathBuf, ev: &Event) -> bool {
        match &ev.kind {
            EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) => {}
            _ => return false,
        }

        // notify may report events for multiple files; filter by exact path match.
        let Some(ev_paths) = Some(&ev.paths) else {
            return false;
        };
        ev_paths.iter().any(|p| p == path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn watcher_stops_when_the_receiver_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "bind = \"127.0.0.1:0\"\n").unwrap();
        let (rx, handle) = ConfigWatcher::spawn(path);
        drop(rx);
        tokio::time::timeout(std::time::Duration::from_secs(5), handle)
            .await
            .expect("watcher must stop once nobody reads the config")
            .unwrap();
    }
}
