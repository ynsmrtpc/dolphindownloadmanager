//! Shared IPC protocol definitions between DDM daemon, desktop UI, CLI, and native browser host.

use ddm_core::{DownloadEvent, DownloadTask, NewDownloadRequest};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// IPC request envelope sent by clients to the DDM engine/daemon.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum IpcRequest {
    Ping,
    AddDownload(NewDownloadRequest),
    PauseDownload { id: Uuid },
    ResumeDownload { id: Uuid },
    CancelDownload { id: Uuid },
    ListDownloads,
}

/// IPC response envelope returned to clients.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IpcResponse {
    Ok { data: serde_json::Value },
    Tasks { tasks: Vec<DownloadTask> },
    Event(DownloadEvent),
    Error { message: String },
}
