//! Shared IPC and Native Messaging protocol message types.

use ddm_core::NewDownloadRequest;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

/// Chrome/Firefox Native Messaging Host identifier.
pub const NATIVE_HOST_ID: &str = "com.dolphin.downloadmanager";

/// Default port for the localhost HTTP fallback bridge.
pub const DEFAULT_HTTP_BRIDGE_PORT: u16 = 17420;

/// Default socket address string for the localhost HTTP fallback bridge.
pub const DEFAULT_HTTP_BRIDGE_ADDR: &str = "127.0.0.1:17420";

/// Application name returned by `/api/v1/ping` and `Ping` IPC responses.
pub const APP_NAME: &str = "Dolphin Download Manager";

/// Crate/application version returned by `/api/v1/ping` and `Ping` IPC responses.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Maximum allowed length-prefixed JSON frame size (16 MiB).
pub const MAX_FRAME_SIZE: usize = 16 * 1024 * 1024;

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    let opt = Option::deserialize(deserializer)?;
    Ok(opt.unwrap_or_default())
}

/// Download metadata sent from a browser extension or external client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserDownloadPayload {
    pub url: String,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub referer: Option<String>,
    #[serde(default)]
    pub user_agent: Option<String>,
    #[serde(default)]
    pub cookies: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub media_type: Option<String>,
    #[serde(default)]
    pub quality: Option<String>,
}

impl BrowserDownloadPayload {
    /// Creates a minimal [`BrowserDownloadPayload`] targeting `url`.
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            filename: None,
            referer: None,
            user_agent: None,
            cookies: None,
            headers: HashMap::new(),
            media_type: None,
            quality: None,
        }
    }

    /// Converts this browser payload into a [`NewDownloadRequest`] for `ddm-core`.
    pub fn to_new_download_request(&self) -> NewDownloadRequest {
        let mut req = NewDownloadRequest::new(self.url.trim());
        req.filename = self
            .filename
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        req.referer = self
            .referer
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        req.user_agent = self
            .user_agent
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        req.cookies = self
            .cookies
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        req.headers = self.headers.clone();
        req.start_immediately = true;
        req
    }
}

impl From<BrowserDownloadPayload> for NewDownloadRequest {
    fn from(payload: BrowserDownloadPayload) -> Self {
        payload.to_new_download_request()
    }
}

impl From<&BrowserDownloadPayload> for NewDownloadRequest {
    fn from(payload: &BrowserDownloadPayload) -> Self {
        payload.to_new_download_request()
    }
}

/// Batch of browser download payloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserBatchPayload {
    pub items: Vec<BrowserDownloadPayload>,
}

/// Live summary of engine activity returned by `GetStatus` and `GET /api/v1/status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StatusSummary {
    pub active_downloads: usize,
    pub total_speed_bps: u64,
}

/// Tagged IPC request envelope matching the Native Messaging JSON contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcRequest {
    Ping,
    AddDownload { payload: BrowserDownloadPayload },
    AddBatch { payload: BrowserBatchPayload },
    GetStatus,
}

/// JSON response envelope shared identically between Native Messaging, local socket IPC, and HTTP bridge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum IpcResponse {
    Pong {
        ok: bool,
        version: String,
        app: String,
    },
    DownloadAdded {
        ok: bool,
        task_id: Uuid,
    },
    BatchAdded {
        ok: bool,
        task_ids: Vec<Uuid>,
    },
    Status {
        ok: bool,
        active_downloads: usize,
        total_speed_bps: u64,
    },
    Error {
        ok: bool,
        error: String,
    },
}

impl IpcResponse {
    /// Creates a standard `Pong` response using crate version and app name.
    pub fn pong() -> Self {
        Self::Pong {
            ok: true,
            version: APP_VERSION.to_string(),
            app: APP_NAME.to_string(),
        }
    }

    /// Creates a `Pong` response with custom version and app name.
    pub fn pong_with(version: impl Into<String>, app: impl Into<String>) -> Self {
        Self::Pong {
            ok: true,
            version: version.into(),
            app: app.into(),
        }
    }

    /// Creates a `DownloadAdded` response.
    pub fn download_added(task_id: Uuid) -> Self {
        Self::DownloadAdded { ok: true, task_id }
    }

    /// Creates a `BatchAdded` response.
    pub fn batch_added(task_ids: Vec<Uuid>) -> Self {
        Self::BatchAdded { ok: true, task_ids }
    }

    /// Creates a `Status` response from a [`StatusSummary`].
    pub fn status(summary: StatusSummary) -> Self {
        Self::Status {
            ok: true,
            active_downloads: summary.active_downloads,
            total_speed_bps: summary.total_speed_bps,
        }
    }

    /// Creates an `Error` response with `ok: false`.
    pub fn error(message: impl Into<String>) -> Self {
        Self::Error {
            ok: false,
            error: message.into(),
        }
    }

    /// Returns whether `ok` is `true` on this response.
    pub fn is_ok(&self) -> bool {
        match self {
            Self::Pong { ok, .. }
            | Self::DownloadAdded { ok, .. }
            | Self::BatchAdded { ok, .. }
            | Self::Status { ok, .. }
            | Self::Error { ok, .. } => *ok,
        }
    }
}
