//! Shared IPC and Native Messaging protocol message types.

use ddm_core::{NewDownloadRequest, Protocol, SubtitleTrack};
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
    pub audio_url: Option<String>,
    #[serde(default)]
    pub quality: Option<String>,
    #[serde(default)]
    pub show_dialog: Option<bool>,
    #[serde(default)]
    pub page_title: Option<String>,
    #[serde(default)]
    pub playlist_text: Option<String>,
    #[serde(default)]
    pub audio_playlist_text: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub subtitles: Vec<SubtitleTrack>,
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
            audio_url: None,
            quality: None,
            show_dialog: None,
            page_title: None,
            playlist_text: None,
            audio_playlist_text: None,
            subtitles: Vec::new(),
        }
    }

    /// Converts this browser payload into a [`NewDownloadRequest`] for `ddm-core`.
    pub fn to_new_download_request(&self) -> NewDownloadRequest {
        let mut req = NewDownloadRequest::new(self.url.trim());
        req.protocol = self
            .media_type
            .as_deref()
            .and_then(protocol_from_media_type);
        req.audio_url = self
            .audio_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        req.playlist_text = self
            .playlist_text
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string);
        req.audio_playlist_text = self
            .audio_playlist_text
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string);
        req.subtitles = self
            .subtitles
            .iter()
            .filter(|s| {
                !s.url.trim().is_empty()
                    || s.content.as_deref().is_some_and(|c| !c.trim().is_empty())
            })
            .cloned()
            .collect();
        let raw_filename = self
            .filename
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                self.page_title.as_deref().and_then(|title| {
                    derive_filename_from_page_title(
                        title,
                        &self.url,
                        self.media_type.as_deref(),
                        self.quality.as_deref(),
                    )
                })
            });
        req.filename = raw_filename.map(|name| {
            if matches!(req.protocol, Some(Protocol::Hls | Protocol::Dash)) {
                normalize_streaming_mp4_filename(&name)
            } else {
                name
            }
        });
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
        if let Some(q) = self
            .quality
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            req.headers
                .insert("X-DDM-Quality".to_string(), q.to_string());
        }
        if let Some(mt) = self
            .media_type
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            req.headers
                .insert("X-DDM-Media-Type".to_string(), mt.to_string());
        }
        req.start_immediately = true;
        req
    }
}

fn derive_filename_from_page_title(
    raw_title: &str,
    url: &str,
    media_type: Option<&str>,
    quality: Option<&str>,
) -> Option<String> {
    let replaced: String = raw_title
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                ' '
            } else {
                c
            }
        })
        .collect();

    let collapsed = replaced
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let trimmed = collapsed.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return None;
    }

    let truncated = if trimmed.chars().count() > 120 {
        let end = trimmed
            .char_indices()
            .nth(120)
            .map(|(idx, _)| idx)
            .unwrap_or(trimmed.len());
        trimmed[..end].trim_end_matches(|c: char| c == '.' || c.is_whitespace())
    } else {
        trimmed
    };

    if truncated.is_empty() {
        return None;
    }

    if let Some(ext) = infer_extension(url, media_type, quality) {
        let suffix = format!(".{ext}");
        if truncated
            .to_ascii_lowercase()
            .ends_with(&suffix.to_ascii_lowercase())
        {
            Some(truncated.to_string())
        } else {
            Some(format!("{truncated}{suffix}"))
        }
    } else {
        Some(truncated.to_string())
    }
}

fn protocol_from_media_type(media_type: &str) -> Option<Protocol> {
    let mt = media_type.trim().to_ascii_lowercase();
    if matches!(
        mt.as_str(),
        "hls"
            | "m3u8"
            | "m3u"
            | "application/vnd.apple.mpegurl"
            | "application/x-mpegurl"
            | "audio/mpegurl"
            | "audio/x-mpegurl"
    ) {
        Some(Protocol::Hls)
    } else if matches!(mt.as_str(), "dash" | "mpd" | "application/dash+xml") {
        Some(Protocol::Dash)
    } else {
        None
    }
}

fn normalize_streaming_mp4_filename(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return "video.mp4".to_string();
    }
    let lower = trimmed.to_ascii_lowercase();
    for bad_ext in [".m3u8", ".m3u", ".mpd", ".txt"] {
        if lower.ends_with(bad_ext) {
            let stem = trimmed[..trimmed.len() - bad_ext.len()].trim_end_matches('.');
            return if stem.is_empty() {
                "video.mp4".to_string()
            } else {
                format!("{stem}.mp4")
            };
        }
    }
    if std::path::Path::new(trimmed).extension().is_none() {
        format!("{trimmed}.mp4")
    } else {
        trimmed.to_string()
    }
}

fn infer_extension(url: &str, media_type: Option<&str>, quality: Option<&str>) -> Option<String> {
    if let Some(mt) = media_type {
        if matches!(
            protocol_from_media_type(mt),
            Some(Protocol::Hls | Protocol::Dash)
        ) {
            return Some("mp4".to_string());
        }
        if mt.trim().eq_ignore_ascii_case("ytdlp") {
            if quality.is_some_and(|q| q.trim().eq_ignore_ascii_case("audio")) {
                return Some("m4a".to_string());
            }
            return Some("mp4".to_string());
        }
    }

    let without_frag = url.trim().split('#').next().unwrap_or("");
    let without_query = without_frag.split('?').next().unwrap_or("");
    let path_part = if let Some((_, rest)) = without_query.split_once("://") {
        rest.split_once('/').map(|(_, p)| p).unwrap_or("")
    } else {
        without_query
    };
    if let Some(last) = path_part.rsplit('/').find(|p| !p.is_empty()) {
        if let Some((_, ext)) = last.rsplit_once('.') {
            let lower = ext.to_ascii_lowercase();
            if matches!(lower.as_str(), "m3u8" | "m3u" | "mpd") {
                return Some("mp4".to_string());
            }
            if (1..=6).contains(&lower.len())
                && lower.chars().all(|c| c.is_ascii_alphanumeric())
                && !matches!(
                    lower.as_str(),
                    "php" | "html" | "htm" | "asp" | "aspx" | "jsp" | "cgi"
                )
            {
                return Some(lower);
            }
        }
    }

    let mt = media_type?.trim().to_ascii_lowercase();
    match mt.as_str() {
        "hls" | "dash" | "video" | "mp4" | "video/mp4" => Some("mp4".to_string()),
        "webm" | "video/webm" => Some("webm".to_string()),
        "audio" | "m4a" | "audio/mp4" => Some("m4a".to_string()),
        "mp3" | "audio/mpeg" => Some("mp3".to_string()),
        _ => None,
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
#[allow(clippy::large_enum_variant)]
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
        task_id: String,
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
    pub fn download_added(task_id: impl ToString) -> Self {
        Self::DownloadAdded {
            ok: true,
            task_id: task_id.to_string(),
        }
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
