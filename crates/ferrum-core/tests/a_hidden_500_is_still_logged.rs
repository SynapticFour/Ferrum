// SPDX-License-Identifier: Apache-2.0
//! A 500 tells the client nothing, by design: the error can carry a key id, a bucket
//! name or a query. That makes the log the only record that the failure happened, so
//! the log must carry the reason -- and the reply must not.
//!
//! Written after a DRS ingest answered 500 with not one line in the gateway's log,
//! which left the failure undiagnosable from the running stack.

use axum::response::IntoResponse;
use ferrum_core::FerrumError;
use std::sync::{Arc, Mutex};
use tracing_subscriber::fmt::MakeWriter;

/// Collects everything the subscriber writes, so the test can read the log back.
#[derive(Clone, Default)]
struct Collected(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Collected {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Collected {
    type Writer = Self;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// Turn the error into a response with a subscriber listening, and give back
/// (what was logged, the response's status, the response's body).
async fn respond(error: FerrumError) -> (String, u16, String) {
    let log = Collected::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(log.clone())
        .with_ansi(false)
        .finish();
    // Scoped to this thread, so tests do not race over a process-wide subscriber.
    let response = tracing::subscriber::with_default(subscriber, || error.into_response());
    let status = response.status().as_u16();
    let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("read body");
    let written = String::from_utf8_lossy(&log.0.lock().unwrap()).to_string();
    (written, status, String::from_utf8_lossy(&body).to_string())
}

#[tokio::test]
async fn a_storage_failure_reaches_the_log_and_not_the_client() {
    let error = FerrumError::StorageError(anyhow::anyhow!("bucket ferrum: key node/42 is gone"));
    let (logged, status, body) = respond(error).await;

    assert_eq!(status, 500, "the client still gets a plain 500");
    assert!(
        logged.contains("key node/42 is gone"),
        "the operator must be able to see why; log was: {logged}"
    );
    assert!(
        !body.contains("node/42"),
        "the client must not be told the key; body was: {body}"
    );
}

#[tokio::test]
async fn a_database_failure_is_logged_too() {
    let error = FerrumError::DatabaseError(sqlx::Error::RowNotFound);
    let (logged, status, _) = respond(error).await;

    assert_eq!(status, 500);
    assert!(logged.contains("no rows returned"), "log was: {logged}");
}

#[tokio::test]
async fn a_huge_error_is_capped_before_it_is_logged() {
    // A decryption failure once carried a whole block of bytes: 300 kB of log per
    // failed request. The reason is still logged, but not the whole block.
    let huge = "x".repeat(300_000);
    let error = FerrumError::EncryptionError(anyhow::anyhow!("{huge}"));
    let (logged, status, _) = respond(error).await;

    assert_eq!(status, 500);
    assert!(
        logged.len() < 2_000,
        "one failure must not cost kilobytes of log; it wrote {} bytes",
        logged.len()
    );
    assert!(
        logged.contains("more characters"),
        "the cap must say how much it left out; log was: {}",
        &logged[..logged.len().min(400)]
    );
}
