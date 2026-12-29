// SPDX-License-Identifier: Apache-2.0
//! DRS-specific errors.

use axum::response::IntoResponse;
use ferrum_core::FerrumError;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, DrsError>;

#[derive(Error, Debug)]
pub enum DrsError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("validation: {0}")]
    Validation(String),
    #[error("conflict: {0}")]
    Conflict(String),
    /// The stored bytes are not the ones the catalogue describes: 409.
    #[error("stored object changed: {0}")]
    Changed(String),
    #[error("transfer queued: {0}")]
    TransferQueued(String),
    /// The request asks for more bytes than an endpoint reads in memory (F4 sequence
    /// slices): 413, with the cap in the message.
    #[error("too large: {0}")]
    TooLarge(String),
    /// The upload is not what it claims to be (content check, `reject` mode): 422 with the
    /// inspection as details.
    #[error("content check: {message}")]
    ContentRejected {
        message: String,
        details: serde_json::Value,
    },
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    #[error("{0}")]
    Other(#[from] anyhow::Error),
}

impl From<DrsError> for FerrumError {
    fn from(e: DrsError) -> Self {
        match e {
            DrsError::NotFound(s) => FerrumError::NotFound(s),
            DrsError::Unauthorized(s) => FerrumError::Unauthorized(s),
            DrsError::Forbidden(s) => FerrumError::Forbidden(s),
            DrsError::Validation(s) => FerrumError::ValidationError(s),
            DrsError::Conflict(s) => FerrumError::ValidationError(s),
            DrsError::Changed(s) => FerrumError::ValidationError(s),
            DrsError::TransferQueued(s) => FerrumError::ValidationError(s),
            DrsError::TooLarge(s) => FerrumError::ValidationError(s),
            DrsError::ContentRejected { message, .. } => FerrumError::ValidationError(message),
            DrsError::Database(se) => FerrumError::DatabaseError(se),
            DrsError::Other(o) => FerrumError::Internal(o),
        }
    }
}

impl From<FerrumError> for DrsError {
    fn from(e: FerrumError) -> Self {
        DrsError::Other(anyhow::anyhow!("{}", e))
    }
}

impl From<DrsError> for axum::response::Response {
    fn from(e: DrsError) -> Self {
        if let DrsError::TransferQueued(msg) = &e {
            let mut res = (
                axum::http::StatusCode::TOO_MANY_REQUESTS,
                axum::Json(serde_json::json!({
                    "error": "transfer_queued",
                    "message": msg,
                })),
            )
                .into_response();
            res.headers_mut().insert(
                axum::http::header::RETRY_AFTER,
                axum::http::HeaderValue::from_static("60"),
            );
            return res;
        }
        if let DrsError::Changed(msg) = &e {
            return (
                axum::http::StatusCode::CONFLICT,
                axum::Json(serde_json::json!({
                    "error": "stored_object_changed",
                    "message": msg,
                })),
            )
                .into_response();
        }
        if let DrsError::TooLarge(msg) = &e {
            return (
                axum::http::StatusCode::PAYLOAD_TOO_LARGE,
                axum::Json(serde_json::json!({
                    "error": "too_large",
                    "message": msg,
                })),
            )
                .into_response();
        }
        if let DrsError::ContentRejected { message, details } = &e {
            return (
                axum::http::StatusCode::UNPROCESSABLE_ENTITY,
                axum::Json(serde_json::json!({
                    "error": "content_check_failed",
                    "message": message,
                    "details": details,
                })),
            )
                .into_response();
        }
        FerrumError::from(e).into_response()
    }
}

impl IntoResponse for DrsError {
    fn into_response(self) -> axum::response::Response {
        axum::response::Response::from(self)
    }
}

/// Wrapper so that `Result<Json<T>, DrsError>` can implement `IntoResponse` (orphan rule).
pub struct JsonResult<T>(pub std::result::Result<axum::Json<T>, DrsError>);

impl<T> IntoResponse for JsonResult<T>
where
    axum::Json<T>: IntoResponse,
{
    fn into_response(self) -> axum::response::Response {
        match self.0 {
            Ok(j) => j.into_response(),
            Err(e) => axum::response::Response::from(e),
        }
    }
}

/// Wrapper for GET /objects/{id}/view which returns a raw Response (HTML body).
pub struct ViewResult(pub std::result::Result<axum::response::Response, DrsError>);

impl IntoResponse for ViewResult {
    fn into_response(self) -> axum::response::Response {
        match self.0 {
            Ok(r) => r,
            Err(e) => axum::response::Response::from(e),
        }
    }
}

/// Wrapper for GET /objects/{id}/stream (binary / decrypted stream).
pub struct StreamResult(pub std::result::Result<axum::response::Response, DrsError>);

impl IntoResponse for StreamResult {
    fn into_response(self) -> axum::response::Response {
        match self.0 {
            Ok(r) => r,
            Err(e) => axum::response::Response::from(e),
        }
    }
}
