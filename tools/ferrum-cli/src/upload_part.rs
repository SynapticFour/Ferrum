// SPDX-License-Identifier: Apache-2.0
//! Multipart file parts that stream from disk, so uploading a 5 GB file costs no more
//! memory than a 5 MB one.

use std::path::Path;

/// A multipart `file` part read from `path` while it is sent.
pub async fn file_part(path: &Path, file_name: &str) -> Result<reqwest::multipart::Part, String> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|e| format!("open {}: {e}", path.display()))?;
    let len = file
        .metadata()
        .await
        .map_err(|e| format!("stat {}: {e}", path.display()))?
        .len();
    let body = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::with_capacity(
        file,
        256 * 1024,
    ));
    Ok(reqwest::multipart::Part::stream_with_length(body, len).file_name(file_name.to_string()))
}
