//! Protocol adapters (HTTP/HTTPS, FTP/FTPS, SFTP, HLS, DASH) and unified media stream types.

pub mod dash;
pub mod ftp;
pub mod hls;

use crate::models::Protocol;
use serde::{Deserialize, Serialize};
use url::Url;

/// Kind of track represented by a [`MediaVariant`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaTrackKind {
    Video,
    Audio,
    Muxed,
    Subtitles,
}

/// Selectable stream variant or rendition (for UI quality/language pickers).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaVariant {
    pub id: String,
    pub label: String,
    pub kind: MediaTrackKind,
    pub bandwidth: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frame_rate: Option<String>,
    pub codecs: Option<String>,
    pub mime_type: Option<String>,
    pub language: Option<String>,
    pub audio_group_id: Option<String>,
    pub uri: String,
    pub is_default: bool,
}

impl MediaVariant {
    /// Builds a user-friendly quality/track label (e.g. `"4K (3840x2160)"`, `"1080p"`, `"Audio (128 kbps)"`).
    pub fn build_label(
        kind: MediaTrackKind,
        width: Option<u32>,
        height: Option<u32>,
        bandwidth: Option<u64>,
        name: Option<&str>,
        language: Option<&str>,
    ) -> String {
        match kind {
            MediaTrackKind::Video | MediaTrackKind::Muxed => {
                let tier = match height {
                    Some(h) if h >= 2160 => Some("4K"),
                    Some(h) if h >= 1440 => Some("1440p"),
                    Some(h) if h >= 1080 => Some("1080p"),
                    Some(h) if h >= 720 => Some("720p"),
                    Some(h) if h >= 480 => Some("480p"),
                    Some(h) if h >= 360 => Some("360p"),
                    Some(h) if h >= 240 => Some("240p"),
                    Some(h) => Some(if h > 0 { "SD" } else { "Unknown" }),
                    None => None,
                };
                match (tier, width, height, bandwidth) {
                    (Some(t), Some(w), Some(h), Some(bw)) => {
                        format!("{t} ({w}x{h}, {} kbps)", bw / 1000)
                    }
                    (Some(t), Some(w), Some(h), None) => format!("{t} ({w}x{h})"),
                    (None, _, _, Some(bw)) => format!("{} kbps", bw / 1000),
                    _ => name.unwrap_or("Video").to_string(),
                }
            }
            MediaTrackKind::Audio => {
                let base = name
                    .filter(|s| !s.is_empty())
                    .or(language.filter(|s| !s.is_empty()))
                    .unwrap_or("Audio");
                if let Some(bw) = bandwidth {
                    format!("{base} ({} kbps)", bw / 1000)
                } else {
                    base.to_string()
                }
            }
            MediaTrackKind::Subtitles => name
                .filter(|s| !s.is_empty())
                .or(language.filter(|s| !s.is_empty()))
                .unwrap_or("Subtitles")
                .to_string(),
        }
    }
}

/// Unified parsed manifest summary for HLS and DASH streams.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaStreamInfo {
    pub protocol: Protocol,
    pub manifest_url: String,
    pub is_live: bool,
    pub duration_secs: Option<u64>,
    pub variants: Vec<MediaVariant>,
    pub audio_tracks: Vec<MediaVariant>,
    pub subtitle_tracks: Vec<MediaVariant>,
}

/// Detects the transport or streaming [`Protocol`] from a URL and optional HTTP `Content-Type`.
pub fn detect_protocol(url: &str, content_type: Option<&str>) -> Protocol {
    if let Some(ct) = content_type {
        let mime = ct
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        match mime.as_str() {
            "application/vnd.apple.mpegurl"
            | "application/x-mpegurl"
            | "audio/mpegurl"
            | "audio/x-mpegurl" => return Protocol::Hls,
            "application/dash+xml" => return Protocol::Dash,
            _ => {}
        }
    }

    if let Ok(parsed) = Url::parse(url.trim()) {
        let scheme = parsed.scheme().to_ascii_lowercase();
        match scheme.as_str() {
            "ftp" => return Protocol::Ftp,
            "ftps" => return Protocol::Ftps,
            "sftp" => return Protocol::Sftp,
            "hls" => return Protocol::Hls,
            "dash" => return Protocol::Dash,
            "http" | "https" => {
                let path = parsed.path().to_ascii_lowercase();
                if path.ends_with(".m3u8") || path.ends_with(".m3u") {
                    return Protocol::Hls;
                }
                if path.ends_with(".mpd") {
                    return Protocol::Dash;
                }
                return if scheme == "https" {
                    Protocol::Https
                } else {
                    Protocol::Http
                };
            }
            _ => {}
        }
    }

    let lower = url.trim().to_ascii_lowercase();
    if lower.starts_with("ftp://") {
        Protocol::Ftp
    } else if lower.starts_with("ftps://") {
        Protocol::Ftps
    } else if lower.starts_with("sftp://") {
        Protocol::Sftp
    } else if lower.contains(".m3u8") {
        Protocol::Hls
    } else if lower.contains(".mpd") {
        Protocol::Dash
    } else if lower.starts_with("https://") {
        Protocol::Https
    } else {
        Protocol::Http
    }
}
