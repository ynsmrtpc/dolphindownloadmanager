//! Error types for Dolphin Download Manager core operations.

use thiserror::Error;

/// Unified error enum for `ddm-core`.
#[derive(Debug, Error)]
pub enum DdmError {
    /// HTTP or transport-level network failure.
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),

    /// Filesystem or OS I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// SQLite database error.
    #[error("storage error: {0}")]
    Storage(#[from] rusqlite::Error),

    /// JSON serialization/deserialization error.
    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    /// Malformed or unsupported URL.
    #[error("invalid URL: {0}")]
    InvalidUrl(#[from] url::ParseError),

    /// Non-success HTTP status code returned by remote server.
    #[error("HTTP {status}: {message}")]
    HttpStatus { status: u16, message: String },

    /// Invalid state transition or unexpected task/segment state.
    #[error("invalid state: expected {expected}, got {actual}")]
    InvalidState { expected: String, actual: String },

    /// File integrity verification failure.
    #[error("{algo} checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch {
        algo: String,
        expected: String,
        actual: String,
    },

    /// Remote server rejected credentials or requires authentication.
    #[error("authentication required: {0}")]
    AuthRequired(String),

    /// Proxy configuration or connection error.
    #[error("proxy error: {0}")]
    ProxyError(String),

    /// URL scheme or streaming protocol is unsupported.
    #[error("unsupported protocol: {0}")]
    ProtocolUnsupported(String),

    /// Media stream parsing, muxing, or ffmpeg processing error.
    #[error("media error: {0}")]
    MediaError(String),

    /// Download queue scheduling or capacity error.
    #[error("queue error: {0}")]
    QueueError(String),

    /// Requested record was not found in storage or runtime state.
    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },

    /// Conflicting record already exists.
    #[error("{entity} already exists: {id}")]
    AlreadyExists { entity: &'static str, id: String },

    /// Caller supplied invalid configuration or arguments.
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// Operation was explicitly cancelled.
    #[error("operation cancelled")]
    Cancelled,

    /// Operation exceeded its configured timeout.
    #[error("operation timed out: {0}")]
    Timeout(String),

    /// Unexpected internal error (e.g., poisoned lock or channel closed).
    #[error("internal error: {0}")]
    Internal(String),
}

/// Convenience result alias using [`DdmError`].
pub type DdmResult<T> = std::result::Result<T, DdmError>;
