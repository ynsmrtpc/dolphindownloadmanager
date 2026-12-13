//! Domain models, configuration structs, and event payloads for Dolphin Download Manager.

use chrono::{DateTime, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use uuid::Uuid;

/// Supported transport and streaming protocols.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Http,
    Https,
    Ftp,
    Ftps,
    Sftp,
    Hls,
    Dash,
}

impl Protocol {
    /// Returns a canonical lowercase string identifier.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
            Self::Ftp => "ftp",
            Self::Ftps => "ftps",
            Self::Sftp => "sftp",
            Self::Hls => "hls",
            Self::Dash => "dash",
        }
    }

    /// Parses a protocol from a canonical string or URL scheme.
    pub fn from_str_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "http" => Some(Self::Http),
            "https" => Some(Self::Https),
            "ftp" => Some(Self::Ftp),
            "ftps" => Some(Self::Ftps),
            "sftp" => Some(Self::Sftp),
            "hls" => Some(Self::Hls),
            "dash" => Some(Self::Dash),
            _ => None,
        }
    }
}

/// Lifecycle state of a download task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatus {
    Pending,
    Queued,
    Connecting,
    Downloading,
    Paused,
    Merging,
    Verifying,
    Completed,
    Failed,
    Cancelled,
}

impl DownloadStatus {
    /// Returns a canonical lowercase string representation.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Queued => "queued",
            Self::Connecting => "connecting",
            Self::Downloading => "downloading",
            Self::Paused => "paused",
            Self::Merging => "merging",
            Self::Verifying => "verifying",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// Parses a status from its canonical string representation.
    pub fn from_str_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pending" => Some(Self::Pending),
            "queued" => Some(Self::Queued),
            "connecting" => Some(Self::Connecting),
            "downloading" => Some(Self::Downloading),
            "paused" => Some(Self::Paused),
            "merging" => Some(Self::Merging),
            "verifying" => Some(Self::Verifying),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

/// Lifecycle state of an individual byte-range segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentStatus {
    Pending,
    Active,
    Paused,
    Completed,
    Failed,
}

impl SegmentStatus {
    /// Returns a canonical lowercase string representation.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }

    /// Parses a segment status from its canonical string representation.
    pub fn from_str_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pending" => Some(Self::Pending),
            "active" => Some(Self::Active),
            "paused" => Some(Self::Paused),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// Authentication configuration for protected endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AuthConfig {
    Basic {
        username: String,
        password: String,
    },
    Digest {
        username: String,
        password: String,
    },
}

/// Proxy routing configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProxyConfig {
    #[default]
    None,
    System,
    Http {
        host: String,
        port: u16,
        username: Option<String>,
        password: Option<String>,
    },
    Https {
        host: String,
        port: u16,
        username: Option<String>,
        password: Option<String>,
    },
    Socks5 {
        host: String,
        port: u16,
        username: Option<String>,
        password: Option<String>,
    },
}

/// Supported file verification digest algorithms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChecksumAlgo {
    Md5,
    Sha1,
    Sha256,
}

/// Action to execute after a download or queue completes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PostAction {
    #[default]
    None,
    OpenFile,
    OpenFolder,
    RunCommand {
        command: String,
        args: Vec<String>,
    },
    ShutdownSystem,
    SleepSystem,
    ExitApp,
}

/// Policy when a download target filename already exists on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DuplicatePolicy {
    #[default]
    AutoRename,
    Overwrite,
    Skip,
    Prompt,
}

/// Persistent download task entity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadTask {
    pub id: Uuid,
    pub url: String,
    #[serde(default)]
    pub audio_url: Option<String>,
    pub final_url: Option<String>,
    pub filename: String,
    pub destination_dir: PathBuf,
    pub protocol: Protocol,
    pub status: DownloadStatus,
    pub total_bytes: Option<u64>,
    pub downloaded_bytes: u64,
    pub resumable: bool,
    pub max_segments: u16,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub mime_type: Option<String>,
    pub category_id: Option<String>,
    pub queue_id: Option<String>,
    pub speed_limit_bps: Option<u64>,
    pub headers: HashMap<String, String>,
    pub cookies: Option<String>,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    pub auth: Option<AuthConfig>,
    pub proxy: Option<ProxyConfig>,
    pub expected_checksum: Option<String>,
    pub checksum_algo: Option<ChecksumAlgo>,
    pub post_action: PostAction,
    pub error_message: Option<String>,
    pub retry_count: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

/// Byte-range segment belonging to a [`DownloadTask`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    pub id: Uuid,
    pub task_id: Uuid,
    pub index: u32,
    pub start_byte: u64,
    pub end_byte: Option<u64>,
    pub downloaded_bytes: u64,
    pub status: SegmentStatus,
    pub temp_path: PathBuf,
    pub updated_at: DateTime<Utc>,
}

/// File organization category with extension matching rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub extensions: Vec<String>,
    pub save_dir: PathBuf,
    pub icon: Option<String>,
    pub is_default: bool,
}

/// Time window and recurrence rules for a download queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct QueueSchedule {
    pub enabled: bool,
    pub start_time: Option<NaiveTime>,
    pub stop_time: Option<NaiveTime>,
    /// Days of week as ISO numbers: 1 = Monday .. 7 = Sunday.
    pub days_of_week: Vec<u8>,
    pub start_on_launch: bool,
}

/// Named download queue with concurrency, schedule, and completion action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadQueue {
    pub id: String,
    pub name: String,
    pub max_concurrent: u16,
    pub speed_limit_bps: Option<u64>,
    pub schedule: QueueSchedule,
    pub post_action: PostAction,
    pub is_default: bool,
    pub created_at: DateTime<Utc>,
}

/// Global application settings persisted in SQLite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    pub default_download_dir: PathBuf,
    pub temp_dir: PathBuf,
    pub max_concurrent_downloads: u16,
    pub default_segments_per_download: u16,
    pub global_speed_limit_bps: Option<u64>,
    pub duplicate_policy: DuplicatePolicy,
    pub proxy: ProxyConfig,
    pub user_agent: String,
    pub connect_timeout_secs: u64,
    pub max_retries: u32,
    pub retry_delay_secs: u64,
    pub verify_checksums: bool,
    pub clipboard_monitoring: bool,
    pub minimize_to_tray: bool,
    pub start_on_boot: bool,
    pub ffmpeg_path: Option<PathBuf>,
}

impl Default for AppSettings {
    fn default() -> Self {
        let base_download = dirs::download_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
            .unwrap_or_else(|| PathBuf::from("."));
        let temp_dir = dirs::cache_dir()
            .map(|c| c.join("ddm").join("segments"))
            .unwrap_or_else(|| std::env::temp_dir().join("ddm").join("segments"));

        Self {
            default_download_dir: base_download,
            temp_dir,
            max_concurrent_downloads: 4,
            default_segments_per_download: 8,
            global_speed_limit_bps: None,
            duplicate_policy: DuplicatePolicy::AutoRename,
            proxy: ProxyConfig::System,
            user_agent: format!("DolphinDownloadManager/{}", env!("CARGO_PKG_VERSION")),
            connect_timeout_secs: 30,
            max_retries: 5,
            retry_delay_secs: 3,
            verify_checksums: true,
            clipboard_monitoring: false,
            minimize_to_tray: true,
            start_on_boot: false,
            ffmpeg_path: None,
        }
    }
}

/// Subtitle track metadata captured from a page or playlist and attached to a download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleTrack {
    pub url: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
}

/// Request payload to create and optionally enqueue/start a new download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewDownloadRequest {
    pub url: String,
    #[serde(default)]
    pub protocol: Option<Protocol>,
    #[serde(default)]
    pub audio_url: Option<String>,
    #[serde(default)]
    pub playlist_text: Option<String>,
    #[serde(default)]
    pub audio_playlist_text: Option<String>,
    #[serde(default)]
    pub subtitles: Vec<SubtitleTrack>,
    pub filename: Option<String>,
    pub destination_dir: Option<PathBuf>,
    pub category_id: Option<String>,
    pub queue_id: Option<String>,
    pub max_segments: Option<u16>,
    pub speed_limit_bps: Option<u64>,
    pub headers: HashMap<String, String>,
    pub cookies: Option<String>,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    pub auth: Option<AuthConfig>,
    pub proxy: Option<ProxyConfig>,
    pub expected_checksum: Option<String>,
    pub checksum_algo: Option<ChecksumAlgo>,
    pub post_action: Option<PostAction>,
    pub duplicate_policy: Option<DuplicatePolicy>,
    pub start_immediately: bool,
}

impl NewDownloadRequest {
    /// Creates a minimal request targeting `url` that starts immediately.
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            protocol: None,
            audio_url: None,
            playlist_text: None,
            audio_playlist_text: None,
            subtitles: Vec::new(),
            filename: None,
            destination_dir: None,
            category_id: None,
            queue_id: None,
            max_segments: None,
            speed_limit_bps: None,
            headers: HashMap::new(),
            cookies: None,
            referer: None,
            user_agent: None,
            auth: None,
            proxy: None,
            expected_checksum: None,
            checksum_algo: None,
            post_action: None,
            duplicate_policy: None,
            start_immediately: true,
        }
    }
}

/// Live progress snapshot for an individual segment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SegmentProgress {
    pub segment_id: Uuid,
    pub index: u32,
    pub start_byte: u64,
    pub end_byte: Option<u64>,
    pub downloaded_bytes: u64,
    pub speed_bps: u64,
    pub status: SegmentStatus,
}

/// Aggregated live progress snapshot for a download task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskProgressSnapshot {
    pub task_id: Uuid,
    pub status: DownloadStatus,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub speed_bps: u64,
    pub eta_seconds: Option<u64>,
    pub percent: Option<f64>,
    pub active_segments: u16,
    pub segments: Vec<SegmentProgress>,
    pub timestamp: DateTime<Utc>,
}

/// Real-time domain events emitted by the engine for UI, IPC, and CLI subscribers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum DownloadEvent {
    TaskAdded {
        task: DownloadTask,
    },
    StatusChanged {
        task_id: Uuid,
        old_status: DownloadStatus,
        new_status: DownloadStatus,
    },
    Progress(TaskProgressSnapshot),
    TaskCompleted {
        task_id: Uuid,
        output_path: PathBuf,
        total_bytes: u64,
    },
    TaskFailed {
        task_id: Uuid,
        error: String,
        retryable: bool,
    },
    TaskRemoved {
        task_id: Uuid,
    },
    QueueStateChanged {
        queue_id: String,
        active: bool,
    },
}

/// Historical throughput record stored in `speed_history`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeedSample {
    pub id: i64,
    pub task_id: Option<Uuid>,
    pub speed_bps: u64,
    pub recorded_at: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_defaults_and_roundtrip() {
        let settings = AppSettings::default();
        assert!(!settings.default_download_dir.as_os_str().is_empty());
        assert_eq!(settings.max_concurrent_downloads, 4);
        assert_eq!(settings.default_segments_per_download, 8);
        assert_eq!(settings.duplicate_policy, DuplicatePolicy::AutoRename);

        let json = serde_json::to_string(&settings).expect("serialize settings");
        let parsed: AppSettings = serde_json::from_str(&json).expect("deserialize settings");
        assert_eq!(settings, parsed);
    }

    #[test]
    fn event_and_request_serialization() {
        let req = NewDownloadRequest::new("https://example.com/file.iso");
        assert!(req.start_immediately);
        let req_json = serde_json::to_string(&req).expect("serialize request");
        let req_back: NewDownloadRequest =
            serde_json::from_str(&req_json).expect("deserialize request");
        assert_eq!(req, req_back);

        let event = DownloadEvent::Progress(TaskProgressSnapshot {
            task_id: Uuid::new_v4(),
            status: DownloadStatus::Downloading,
            downloaded_bytes: 512,
            total_bytes: Some(1024),
            speed_bps: 1024,
            eta_seconds: Some(1),
            percent: Some(50.0),
            active_segments: 4,
            segments: vec![SegmentProgress {
                segment_id: Uuid::new_v4(),
                index: 0,
                start_byte: 0,
                end_byte: Some(1023),
                downloaded_bytes: 512,
                speed_bps: 1024,
                status: SegmentStatus::Active,
            }],
            timestamp: Utc::now(),
        });

        let ev_json = serde_json::to_string(&event).expect("serialize event");
        let ev_back: DownloadEvent = serde_json::from_str(&ev_json).expect("deserialize event");
        assert_eq!(event, ev_back);
    }
}
