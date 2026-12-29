// SPDX-License-Identifier: Apache-2.0
//! Error types for Ferrum using thiserror, with axum IntoResponse.

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, FerrumError>;

#[derive(Error, Debug)]
pub enum FerrumError {
    #[error("not found: {0}")]
    NotFound(String),

    #[error("unauthorized: {0}")]
    Unauthorized(String),

    #[error("forbidden: {0}")]
    Forbidden(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("database error: {0}")]
    DatabaseError(#[from] sqlx::Error),

    #[error("migration error: {0}")]
    MigrationError(#[from] sqlx::migrate::MigrateError),

    #[error("storage error: {0}")]
    StorageError(#[source] anyhow::Error),

    #[error("encryption error: {0}")]
    EncryptionError(#[source] anyhow::Error),

    #[error("workflow error: {0}")]
    WorkflowError(String),

    #[error("validation error: {0}")]
    ValidationError(String),

    #[error("config error: {0}")]
    Config(#[from] config::ConfigError),

    #[error("internal error: {0}")]
    Internal(#[source] anyhow::Error),

    #[error("path traversal blocked")]
    PathTraversal,

    #[error("SSRF blocked: {0}")]
    SsrfBlocked(String),
}

#[derive(Serialize)]
struct ErrorBody {
    error: String,
    message: Option<String>,
}

/// Cap an error's text before it is logged. A decryption failure can carry a whole
/// block of bytes in its message, which once cost 300 kB of log per failed request;
/// `ferrum_crypt4gh::brief_error` caps the same way, but `ferrum-core` cannot depend
/// on that crate.
fn capped(full: &str) -> String {
    const MAX: usize = 200;
    match full.char_indices().nth(MAX) {
        None => full.to_string(),
        Some((cut, _)) => format!("{}… ({} more characters)", &full[..cut], full.len() - cut),
    }
}

impl IntoResponse for FerrumError {
    fn into_response(self) -> Response {
        let (status, message) = match &self {
            FerrumError::NotFound(_) => (StatusCode::NOT_FOUND, self.to_string()),
            FerrumError::Unauthorized(_) => (StatusCode::UNAUTHORIZED, self.to_string()),
            FerrumError::Forbidden(_) => (StatusCode::FORBIDDEN, self.to_string()),
            FerrumError::Conflict(_) => (StatusCode::CONFLICT, self.to_string()),
            // The client is told nothing beyond "500": an error from the database, the
            // storage or the key handling can carry a key id, a bucket name or a query.
            // The operator is told everything, because a 500 that leaves no trace cannot
            // be diagnosed afterwards -- it is the only record that the failure happened.
            FerrumError::DatabaseError(_)
            | FerrumError::MigrationError(_)
            | FerrumError::StorageError(_)
            | FerrumError::EncryptionError(_) => {
                tracing::error!(error = %capped(&self.to_string()), "request failed");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Internal server error".to_string(),
                )
            }
            FerrumError::WorkflowError(_) => (StatusCode::BAD_REQUEST, self.to_string()),
            FerrumError::ValidationError(_) => (StatusCode::BAD_REQUEST, self.to_string()),
            FerrumError::Config(_) => {
                tracing::error!(error = %capped(&self.to_string()), "request failed");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Configuration error".to_string(),
                )
            }
            FerrumError::Internal(_) => {
                tracing::error!(error = %capped(&self.to_string()), "request failed");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Internal server error".to_string(),
                )
            }
            FerrumError::PathTraversal => (
                StatusCode::BAD_REQUEST,
                "Path traversal blocked".to_string(),
            ),
            FerrumError::SsrfBlocked(_) => (StatusCode::BAD_REQUEST, self.to_string()),
        };
        (
            status,
            Json(ErrorBody {
                error: status.as_str().to_string(),
                message: Some(message),
            }),
        )
            .into_response()
    }
}
