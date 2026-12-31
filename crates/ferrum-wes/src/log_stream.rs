// SPDX-License-Identifier: Apache-2.0
//! Live log streaming: broadcast channel per run and SSE.

use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::broadcast;
use tokio::sync::RwLock as AsyncRwLock;

/// One line of log output (stdout or stderr).
#[derive(Debug, Clone, Serialize)]
pub struct LogEvent {
    pub stream: String,
    pub data: String,
}

impl LogEvent {
    pub fn stdout(data: String) -> Self {
        Self {
            stream: "stdout".to_string(),
            data,
        }
    }
    pub fn stderr(data: String) -> Self {
        Self {
            stream: "stderr".to_string(),
            data,
        }
    }
}

/// Sink given to executors: send log lines and optional file write path.
pub struct LogSink {
    pub tx: broadcast::Sender<LogEvent>,
    pub work_dir: PathBuf,
}

/// Registry of live log streams by run_id. Create on submit, subscribe for SSE.
pub struct LogStreamRegistry {
    /// run_id -> (sender, work_dir for reference)
    streams: AsyncRwLock<std::collections::HashMap<String, (broadcast::Sender<LogEvent>, PathBuf)>>,
    capacity: usize,
}

impl LogStreamRegistry {
    pub fn new(capacity: usize) -> Self {
        Self {
            streams: AsyncRwLock::new(std::collections::HashMap::new()),
            capacity: capacity.max(16),
        }
    }

    /// Create a new log stream for a run. Returns the sink to pass to the executor and stores the sender for subscribe.
    pub async fn create(&self, run_id: &str, work_dir: PathBuf) -> Arc<LogSink> {
        let (tx, _rx) = broadcast::channel(self.capacity);
        self.streams
            .write()
            .await
            .insert(run_id.to_string(), (tx.clone(), work_dir.clone()));
        Arc::new(LogSink { tx, work_dir })
    }

    /// Subscribe to a run's log stream. Returns None if run is not streaming (e.g. not started or already finished).
    pub async fn subscribe(&self, run_id: &str) -> Option<broadcast::Receiver<LogEvent>> {
        self.streams
            .read()
            .await
            .get(run_id)
            .map(|(tx, _)| tx.subscribe())
    }

    /// Remove stream when run ends (terminal state). Call from RunManager.
    pub async fn remove(&self, run_id: &str) {
        self.streams.write().await.remove(run_id);
    }
}

/// Pipe stdout/stderr from a child process: write to work_dir/stdout.txt and stderr.txt, and send to the sink.
/// Spawns two background tasks; call after spawning the process. The tasks end when everything is
/// in the files.
pub fn pipe_child_logs(
    stdout: Option<tokio::process::ChildStdout>,
    stderr: Option<tokio::process::ChildStderr>,
    sink: Arc<LogSink>,
) -> Vec<tokio::task::JoinHandle<()>> {
    let mut tasks = Vec::new();
    if let Some(s) = stdout {
        let sink = Arc::clone(&sink);
        tasks.push(tokio::spawn(write_log(
            s,
            "stdout.txt",
            sink,
            LogEvent::stdout,
        )));
    }
    if let Some(s) = stderr {
        tasks.push(tokio::spawn(write_log(
            s,
            "stderr.txt",
            sink,
            LogEvent::stderr,
        )));
    }
    tasks
}

/// Copy one stream to its file, byte for byte, and line by line to whoever watches.
///
/// It reads to the end whatever happens. One byte that is not UTF-8, or a full disk, used to end
/// it, and an engine whose output nobody reads any more is stopped by the operating system.
async fn write_log(
    stream: impl tokio::io::AsyncRead + Unpin,
    name: &str,
    sink: Arc<LogSink>,
    event: fn(String) -> LogEvent,
) {
    use tokio::io::AsyncWriteExt;
    let path = sink.work_dir.join(name);
    let mut file = match tokio::fs::File::create(&path).await {
        Ok(f) => Some(f),
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "cannot keep the engine's output");
            None
        }
    };
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    while matches!(reader.read_until(b'\n', &mut line).await, Ok(n) if n > 0) {
        if let Some(f) = file.as_mut() {
            // `flush` waits for the write itself: without it the file can still lack the line.
            let written = match f.write_all(&line).await {
                Ok(()) => f.flush().await,
                Err(e) => Err(e),
            };
            if let Err(e) = written {
                tracing::warn!(path = %path.display(), error = %e, "the engine's output is cut off here");
                file = None;
            }
        }
        let _ = sink
            .tx
            .send(event(String::from_utf8_lossy(&line).into_owned()));
        line.clear();
    }
}

/// An engine that Ferrum started, and the tasks that write its output.
///
/// It has ended when the process is gone AND its output is in the files. A client that saw COMPLETE
/// and asked for stdout at once could get it without the last lines (looked for
/// after one CWL conformance test in about 1,500 runs had failed for no other reason).
pub struct Engine {
    pub child: tokio::process::Child,
    logs: Vec<tokio::task::JoinHandle<()>>,
    gone_since: Option<std::time::Instant>,
}

/// A program the engine left running can hold the stream open for good. Do not wait for that.
const LOGS_AFTER_EXIT: std::time::Duration = std::time::Duration::from_secs(10);

impl Engine {
    pub fn new(mut child: tokio::process::Child, sink: Option<&Arc<LogSink>>) -> Self {
        let logs = match sink {
            Some(sink) => {
                pipe_child_logs(child.stdout.take(), child.stderr.take(), Arc::clone(sink))
            }
            None => Vec::new(),
        };
        Self {
            child,
            logs,
            gone_since: None,
        }
    }

    /// How it ended, or None as long as something is still to come.
    pub fn ended(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        let Some(status) = self.child.try_wait()? else {
            return Ok(None);
        };
        let since = *self.gone_since.get_or_insert_with(std::time::Instant::now);
        let written = self.logs.iter().all(|task| task.is_finished());
        Ok((written || since.elapsed() > LOGS_AFTER_EXIT).then_some(status))
    }
}

#[cfg(test)]
mod engine_tests {
    use super::*;
    use std::process::Stdio;

    async fn run(script: &str) -> (tempfile::TempDir, std::time::Duration) {
        let dir = tempfile::tempdir().unwrap();
        let sink = LogStreamRegistry::new(16)
            .create("r", dir.path().to_path_buf())
            .await;
        let child = tokio::process::Command::new("sh")
            .args(["-c", script])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut engine = Engine::new(child, Some(&sink));
        let start = std::time::Instant::now();
        while engine.ended().unwrap().is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        (dir, start.elapsed())
    }

    /// The process is gone after a moment, its output comes a second later.
    #[tokio::test]
    async fn an_engine_has_not_ended_before_its_output_is_in_the_file() {
        let (dir, _) = run("(sleep 1; echo last) & echo first").await;
        let text = std::fs::read_to_string(dir.path().join("stdout.txt")).unwrap();
        assert_eq!(text, "first\nlast\n");
    }

    #[tokio::test]
    async fn a_program_left_behind_does_not_hold_the_run_for_ever() {
        let (_dir, took) = run("sleep 40 & echo done").await;
        assert!(
            took > LOGS_AFTER_EXIT && took < LOGS_AFTER_EXIT * 2,
            "{took:?}"
        );
    }

    #[tokio::test]
    async fn output_is_kept_byte_for_byte_and_to_the_end() {
        let (dir, _) = run("printf 'M\\374ller\\nnext\\nno newline'; echo oops >&2").await;
        let out = std::fs::read(dir.path().join("stdout.txt")).unwrap();
        assert_eq!(out, b"M\xfcller\nnext\nno newline");
        let err = std::fs::read(dir.path().join("stderr.txt")).unwrap();
        assert_eq!(err, b"oops\n");
    }
}
