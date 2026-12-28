// SPDX-License-Identifier: Apache-2.0
//! Errors for ferrum-crypt4gh.

use ferrum_core::FerrumError;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, Crypt4GHError>;

/// Cap an error's text. `crypt4gh`'s own Display prints the offending block with `{:?}` --
/// `#[error("Could not decrypt block: {0:?}, {1:?}")]` -- so one failed 64 KiB segment renders
/// about 290 kB of decimal numbers. The bytes say nothing a reader can act on: which segment
/// failed and why is in the variant name. Found 2026-12-28 by flipping a bit in a stored object;
/// capping only inside `DecryptingReader` was not enough, because `/stream` logs the error from
/// `stream_decrypt` and reached the raw text that way. Capping the Display of this variant covers
/// every path, including log sites not yet written.
pub fn brief_error(full: &str) -> String {
    const MAX: usize = 200;
    match full.char_indices().nth(MAX) {
        None => full.to_string(),
        Some((cut, _)) => format!("{}… ({} more characters)", &full[..cut], full.len() - cut),
    }
}

#[derive(Error, Debug)]
pub enum Crypt4GHError {
    #[error("crypt4gh: {}", brief_error(&.0.to_string()))]
    Crypto(#[from] crypt4gh::error::Crypt4GHError),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("key error: {0}")]
    KeyError(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Other(#[from] anyhow::Error),
}

impl From<Crypt4GHError> for FerrumError {
    fn from(e: Crypt4GHError) -> Self {
        match &e {
            Crypt4GHError::NotFound(_) => FerrumError::NotFound(e.to_string()),
            Crypt4GHError::Forbidden(_) => FerrumError::Forbidden(e.to_string()),
            _ => FerrumError::EncryptionError(e.into()),
        }
    }
}

impl axum::response::IntoResponse for Crypt4GHError {
    fn into_response(self) -> axum::response::Response {
        FerrumError::from(self).into_response()
    }
}
