//! Error types for local IPC and HTTP bridge transport.

use thiserror::Error;

/// Result alias for `ddm-ipc` operations.
pub type IpcResult<T> = Result<T, IpcError>;

/// Errors produced during IPC framing, transport, or request handling.
#[derive(Debug, Error)]
pub enum IpcError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("invalid request: {0}")]
    InvalidRequest(String),

    #[error("IPC message size {size} bytes exceeds maximum allowed {max} bytes")]
    FrameTooLarge { size: usize, max: usize },

    #[error("unexpected EOF while reading IPC frame")]
    UnexpectedEof,

    #[error("HTTP protocol error: {0}")]
    Http(String),

    #[error("handler error: {0}")]
    Handler(String),

    #[error("IPC endpoint unavailable: {0}")]
    Unavailable(String),
}
