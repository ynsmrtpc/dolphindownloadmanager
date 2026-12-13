//! HLS (`.m3u8`) master/media playlist parser and concurrent multi-segment downloader.

use crate::error::{DdmError, DdmResult};
use crate::models::Protocol;
use crate::protocols::{MediaStreamInfo, MediaTrackKind, MediaVariant};
use futures::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;
use url::Url;

/// Parsed HLS playlist (either Master or Media).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HlsPlaylist {
    Master(HlsMasterPlaylist),
    Media(HlsMediaPlaylist),
}

/// HLS Master Playlist (`#EXT-X-STREAM-INF` variants and `#EXT-X-MEDIA` renditions).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HlsMasterPlaylist {
    pub base_url: String,
    pub version: Option<u32>,
    pub variants: Vec<HlsVariant>,
    pub media_renditions: Vec<HlsMediaRendition>,
}

/// Variant stream entry from `#EXT-X-STREAM-INF`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HlsVariant {
    pub bandwidth: u64,
    pub average_bandwidth: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frame_rate: Option<String>,
    pub codecs: Option<String>,
    pub audio_group: Option<String>,
    pub subtitles_group: Option<String>,
    pub name: Option<String>,
    pub uri: String,
}

/// Alternate rendition entry from `#EXT-X-MEDIA`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HlsMediaRendition {
    pub media_type: String,
    pub group_id: String,
    pub name: String,
    pub language: Option<String>,
    pub is_default: bool,
    pub autoselect: bool,
    pub uri: Option<String>,
}

/// Byte range (`length@offset`) for partial segment requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HlsByteRange {
    pub length: u64,
    pub offset: u64,
}

/// Initialization segment (`#EXT-X-MAP`) for fragmented MP4 HLS streams.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HlsInitSegment {
    pub uri: String,
    pub byte_range: Option<HlsByteRangeHashable>,
}

/// Hashable byte range for `#EXT-X-MAP`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HlsByteRangeHashable {
    pub length: u64,
    pub offset: u64,
}

impl From<HlsByteRange> for HlsByteRangeHashable {
    fn from(r: HlsByteRange) -> Self {
        Self {
            length: r.length,
            offset: r.offset,
        }
    }
}

/// Encryption metadata detected from `#EXT-X-KEY`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HlsKeyInfo {
    pub method: String,
    pub uri: Option<String>,
    pub iv: Option<String>,
    pub key_format: Option<String>,
}

/// Individual media segment inside an [`HlsMediaPlaylist`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HlsSegment {
    pub index: usize,
    pub sequence: u64,
    pub duration_secs: f64,
    pub title: Option<String>,
    pub uri: String,
    pub byte_range: Option<HlsByteRange>,
    pub init_segment: Option<HlsInitSegment>,
    pub key: Option<HlsKeyInfo>,
    pub discontinuity: bool,
}

/// Parsed HLS Media Playlist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HlsMediaPlaylist {
    pub base_url: String,
    pub version: Option<u32>,
    pub target_duration: Option<f64>,
    pub media_sequence: u64,
    pub playlist_type: Option<String>,
    pub is_live: bool,
    pub segments: Vec<HlsSegment>,
    pub total_duration_secs: f64,
    pub encryption: Option<HlsKeyInfo>,
}

/// HTTP request options shared by HLS manifest fetching and segment downloads.
#[derive(Debug, Clone)]
pub struct HlsRequestConfig {
    pub headers: HashMap<String, String>,
    pub user_agent: Option<String>,
    pub cookies: Option<String>,
    pub referer: Option<String>,
    pub timeout: Duration,
}

impl Default for HlsRequestConfig {
    fn default() -> Self {
        Self {
            headers: HashMap::new(),
            user_agent: None,
            cookies: None,
            referer: None,
            timeout: Duration::from_secs(30),
        }
    }
}

/// Progress snapshot emitted during concurrent HLS segment download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HlsProgress {
    pub completed_segments: usize,
    pub total_segments: usize,
    pub downloaded_bytes: u64,
    pub speed_bps: u64,
}

pub type HlsProgressCallback = Arc<dyn Fn(HlsProgress) + Send + Sync>;

/// Configuration for concurrent HLS segment downloading.
#[derive(Clone)]
pub struct HlsDownloadConfig {
    pub temp_dir: PathBuf,
    pub concurrency: usize,
    pub max_retries: u32,
    pub retry_base_delay: Duration,
    pub request: HlsRequestConfig,
    pub progress_callback: Option<HlsProgressCallback>,
    pub cached_playlist_text: Option<String>,
    pub cached_audio_playlist_text: Option<String>,
}

impl HlsDownloadConfig {
    pub fn new(temp_dir: impl Into<PathBuf>) -> Self {
        Self {
            temp_dir: temp_dir.into(),
            concurrency: 6,
            max_retries: 3,
            retry_base_delay: Duration::from_millis(400),
            request: HlsRequestConfig::default(),
            progress_callback: None,
            cached_playlist_text: None,
            cached_audio_playlist_text: None,
        }
    }
}

/// Result returned after downloading all segments of an HLS media playlist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HlsDownloadResult {
    pub init_segment_paths: Vec<PathBuf>,
    pub segment_paths: Vec<PathBuf>,
    pub total_bytes: u64,
    pub skipped_cached_segments: usize,
    pub is_live: bool,
    pub encryption: Option<HlsKeyInfo>,
}

/// Result returned after downloading video and optional companion audio HLS streams.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HlsDualDownloadResult {
    pub video: HlsDownloadResult,
    pub audio: Option<HlsDownloadResult>,
}

impl HlsMasterPlaylist {
    /// Converts the master playlist into a unified [`MediaStreamInfo`] for UI selection.
    pub fn to_stream_info(&self, manifest_url: &str) -> MediaStreamInfo {
        let mut variants: Vec<MediaVariant> = self
            .variants
            .iter()
            .enumerate()
            .map(|(idx, v)| MediaVariant {
                id: format!("hls-v-{idx}"),
                label: MediaVariant::build_label(
                    MediaTrackKind::Muxed,
                    v.width,
                    v.height,
                    Some(v.bandwidth),
                    v.name.as_deref(),
                    None,
                ),
                kind: MediaTrackKind::Muxed,
                bandwidth: Some(v.bandwidth),
                width: v.width,
                height: v.height,
                frame_rate: v.frame_rate.clone(),
                codecs: v.codecs.clone(),
                mime_type: None,
                language: None,
                audio_group_id: v.audio_group.clone(),
                uri: v.uri.clone(),
                is_default: idx == 0,
            })
            .collect();

        variants.sort_by(|a, b| {
            b.height
                .unwrap_or(0)
                .cmp(&a.height.unwrap_or(0))
                .then_with(|| b.bandwidth.unwrap_or(0).cmp(&a.bandwidth.unwrap_or(0)))
        });

        let mut audio_tracks = Vec::new();
        let mut subtitle_tracks = Vec::new();

        for (idx, r) in self.media_renditions.iter().enumerate() {
            let Some(uri) = &r.uri else { continue };
            match r.media_type.to_ascii_uppercase().as_str() {
                "AUDIO" => audio_tracks.push(MediaVariant {
                    id: format!("hls-a-{idx}"),
                    label: MediaVariant::build_label(
                        MediaTrackKind::Audio,
                        None,
                        None,
                        None,
                        Some(&r.name),
                        r.language.as_deref(),
                    ),
                    kind: MediaTrackKind::Audio,
                    bandwidth: None,
                    width: None,
                    height: None,
                    frame_rate: None,
                    codecs: None,
                    mime_type: None,
                    language: r.language.clone(),
                    audio_group_id: Some(r.group_id.clone()),
                    uri: uri.clone(),
                    is_default: r.is_default,
                }),
                "SUBTITLES" => subtitle_tracks.push(MediaVariant {
                    id: format!("hls-s-{idx}"),
                    label: MediaVariant::build_label(
                        MediaTrackKind::Subtitles,
                        None,
                        None,
                        None,
                        Some(&r.name),
                        r.language.as_deref(),
                    ),
                    kind: MediaTrackKind::Subtitles,
                    bandwidth: None,
                    width: None,
                    height: None,
                    frame_rate: None,
                    codecs: None,
                    mime_type: None,
                    language: r.language.clone(),
                    audio_group_id: Some(r.group_id.clone()),
                    uri: uri.clone(),
                    is_default: r.is_default,
                }),
                _ => {}
            }
        }

        MediaStreamInfo {
            protocol: Protocol::Hls,
            manifest_url: manifest_url.to_string(),
            is_live: false,
            duration_secs: None,
            variants,
            audio_tracks,
            subtitle_tracks,
        }
    }
}

impl HlsMediaPlaylist {
    /// Converts a standalone media playlist into a single-variant [`MediaStreamInfo`].
    pub fn to_stream_info(&self, manifest_url: &str) -> MediaStreamInfo {
        MediaStreamInfo {
            protocol: Protocol::Hls,
            manifest_url: manifest_url.to_string(),
            is_live: self.is_live,
            duration_secs: Some(self.total_duration_secs.round() as u64),
            variants: vec![MediaVariant {
                id: "hls-default".to_string(),
                label: "Default Stream".to_string(),
                kind: MediaTrackKind::Muxed,
                bandwidth: None,
                width: None,
                height: None,
                frame_rate: None,
                codecs: None,
                mime_type: None,
                language: None,
                audio_group_id: None,
                uri: manifest_url.to_string(),
                is_default: true,
            }],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
        }
    }
}

/// Parses an HLS `.m3u8` master or media playlist and resolves segment/variant URLs against `base_url`.
pub fn parse_m3u8(content: &str, base_url: &str) -> DdmResult<HlsPlaylist> {
    let base = Url::parse(base_url.trim())?;
    let lines: Vec<&str> = content
        .lines()
        .map(|l| l.trim_start_matches('\u{feff}').trim())
        .filter(|l| !l.is_empty())
        .collect();

    if lines.first().copied() != Some("#EXTM3U") {
        return Err(DdmError::MediaError(
            "invalid M3U8 playlist: missing #EXTM3U header".to_string(),
        ));
    }

    let is_master = lines.iter().any(|l| {
        l.starts_with("#EXT-X-STREAM-INF:") || l.starts_with("#EXT-X-MEDIA:")
    }) && !lines.iter().any(|l| l.starts_with("#EXTINF:"));

    if is_master {
        parse_master_playlist(&lines, &base)
    } else {
        parse_media_playlist(&lines, &base)
    }
}

fn parse_master_playlist(lines: &[&str], base: &Url) -> DdmResult<HlsPlaylist> {
    let mut version = None;
    let mut variants = Vec::new();
    let mut media_renditions = Vec::new();
    let mut pending_stream_inf: Option<HashMap<String, String>> = None;

    for &line in lines {
        if let Some(rest) = line.strip_prefix("#EXT-X-VERSION:") {
            version = rest.trim().parse::<u32>().ok();
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA:") {
            let attrs = parse_attribute_list(rest);
            let media_type = attrs.get("TYPE").cloned().unwrap_or_default();
            let group_id = attrs.get("GROUP-ID").cloned().unwrap_or_default();
            let name = attrs.get("NAME").cloned().unwrap_or_default();
            let language = attrs.get("LANGUAGE").cloned();
            let is_default = attrs
                .get("DEFAULT")
                .is_some_and(|v| v.eq_ignore_ascii_case("YES"));
            let autoselect = attrs
                .get("AUTOSELECT")
                .is_some_and(|v| v.eq_ignore_ascii_case("YES"));
            let uri = attrs
                .get("URI")
                .map(|u| resolve_url(base, u))
                .transpose()?;

            media_renditions.push(HlsMediaRendition {
                media_type,
                group_id,
                name,
                language,
                is_default,
                autoselect,
                uri,
            });
        } else if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            pending_stream_inf = Some(parse_attribute_list(rest));
        } else if line.starts_with('#') {
            continue;
        } else if let Some(attrs) = pending_stream_inf.take() {
            let bandwidth = attrs
                .get("BANDWIDTH")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            let average_bandwidth = attrs
                .get("AVERAGE-BANDWIDTH")
                .and_then(|v| v.parse::<u64>().ok());
            let (width, height) = attrs
                .get("RESOLUTION")
                .and_then(|r| parse_resolution(r))
                .map(|(w, h)| (Some(w), Some(h)))
                .unwrap_or((None, None));

            variants.push(HlsVariant {
                bandwidth,
                average_bandwidth,
                width,
                height,
                frame_rate: attrs.get("FRAME-RATE").cloned(),
                codecs: attrs.get("CODECS").cloned(),
                audio_group: attrs.get("AUDIO").cloned(),
                subtitles_group: attrs.get("SUBTITLES").cloned(),
                name: attrs.get("NAME").cloned(),
                uri: resolve_url(base, line)?,
            });
        }
    }

    Ok(HlsPlaylist::Master(HlsMasterPlaylist {
        base_url: base.to_string(),
        version,
        variants,
        media_renditions,
    }))
}

fn parse_media_playlist(lines: &[&str], base: &Url) -> DdmResult<HlsPlaylist> {
    let mut version = None;
    let mut target_duration = None;
    let mut media_sequence = 0u64;
    let mut playlist_type = None;
    let mut has_endlist = false;

    let mut current_init: Option<HlsInitSegment> = None;
    let mut current_key: Option<HlsKeyInfo> = None;
    let mut first_encryption: Option<HlsKeyInfo> = None;
    let mut pending_extinf: Option<(f64, Option<String>)> = None;
    let mut pending_byterange: Option<HlsByteRange> = None;
    let mut prev_byterange_end: Option<u64> = None;
    let mut pending_discontinuity = false;

    let mut segments = Vec::new();
    let mut total_duration_secs = 0.0_f64;

    for &line in lines {
        if let Some(rest) = line.strip_prefix("#EXT-X-VERSION:") {
            version = rest.trim().parse::<u32>().ok();
        } else if let Some(rest) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            target_duration = rest.trim().parse::<f64>().ok();
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            media_sequence = rest.trim().parse::<u64>().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("#EXT-X-PLAYLIST-TYPE:") {
            playlist_type = Some(rest.trim().to_string());
        } else if line == "#EXT-X-ENDLIST" {
            has_endlist = true;
        } else if line == "#EXT-X-DISCONTINUITY" {
            pending_discontinuity = true;
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            let attrs = parse_attribute_list(rest);
            if let Some(raw_uri) = attrs.get("URI") {
                let uri = resolve_url(base, raw_uri)?;
                let byte_range = attrs
                    .get("BYTERANGE")
                    .and_then(|br| parse_byte_range(br, None))
                    .map(Into::into);
                current_init = Some(HlsInitSegment { uri, byte_range });
            }
        } else if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            let attrs = parse_attribute_list(rest);
            let method = attrs
                .get("METHOD")
                .cloned()
                .unwrap_or_else(|| "NONE".to_string());
            if method.eq_ignore_ascii_case("NONE") {
                current_key = None;
            } else {
                let uri = attrs
                    .get("URI")
                    .map(|u| resolve_url(base, u))
                    .transpose()?;
                let key_info = HlsKeyInfo {
                    method,
                    uri,
                    iv: attrs.get("IV").cloned(),
                    key_format: attrs.get("KEYFORMAT").cloned(),
                };
                if first_encryption.is_none() {
                    first_encryption = Some(key_info.clone());
                }
                current_key = Some(key_info);
            }
        } else if let Some(rest) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            pending_byterange = parse_byte_range(rest.trim(), prev_byterange_end);
            if let Some(br) = pending_byterange {
                prev_byterange_end = Some(br.offset + br.length);
            }
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let (dur_str, title) = match rest.split_once(',') {
                Some((d, t)) => {
                    let trimmed = t.trim();
                    (
                        d.trim(),
                        if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed.to_string())
                        },
                    )
                }
                None => (rest.trim(), None),
            };
            let duration = dur_str.parse::<f64>().map_err(|_| {
                DdmError::MediaError(format!("invalid #EXTINF duration: {rest}"))
            })?;
            pending_extinf = Some((duration, title));
        } else if line.starts_with('#') {
            continue;
        } else if let Some((duration_secs, title)) = pending_extinf.take() {
            let index = segments.len();
            let sequence = media_sequence + index as u64;
            let uri = resolve_url(base, line)?;
            total_duration_secs += duration_secs;

            segments.push(HlsSegment {
                index,
                sequence,
                duration_secs,
                title,
                uri,
                byte_range: pending_byterange.take(),
                init_segment: current_init.clone(),
                key: current_key.clone(),
                discontinuity: std::mem::take(&mut pending_discontinuity),
            });
        }
    }

    let is_live = !has_endlist
        && !playlist_type
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("VOD"));

    Ok(HlsPlaylist::Media(HlsMediaPlaylist {
        base_url: base.to_string(),
        version,
        target_duration,
        media_sequence,
        playlist_type,
        is_live,
        segments,
        total_duration_secs,
        encryption: first_encryption,
    }))
}

async fn fetch_playlist_once(
    client: &reqwest::Client,
    url: &str,
    config: &HlsRequestConfig,
) -> DdmResult<HlsPlaylist> {
    let req = apply_request_headers(client.get(url), config);
    let resp = tokio::time::timeout(config.timeout, req.send())
        .await
        .map_err(|_| DdmError::Timeout(format!("HLS manifest fetch timed out: {url}")))??;

    let status = resp.status();
    if !status.is_success() {
        return Err(DdmError::HttpStatus {
            status: status.as_u16(),
            message: format!("failed to fetch HLS playlist {url}"),
        });
    }

    let final_url = resp.url().to_string();
    let body = tokio::time::timeout(config.timeout, resp.text())
        .await
        .map_err(|_| DdmError::Timeout("HLS manifest body read timed out".to_string()))??;

    parse_m3u8(&body, &final_url)
}

async fn fetch_playlist_with_fallback(
    client: &reqwest::Client,
    url: &str,
    config: &HlsRequestConfig,
) -> DdmResult<(HlsPlaylist, HlsRequestConfig)> {
    match fetch_playlist_once(client, url, config).await {
        Ok(pl) => Ok((pl, config.clone())),
        Err(DdmError::HttpStatus { status: 403 | 404, .. }) => {
            let effective_referer = config
                .referer
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    config
                        .headers
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("referer"))
                        .map(|(_, v)| v.as_str())
                });
            if let Some(origin_ref) = effective_referer.and_then(origin_only_referer) {
                let mut retry_cfg = config.clone();
                retry_cfg
                    .headers
                    .retain(|k, _| !k.eq_ignore_ascii_case("referer"));
                retry_cfg.referer = Some(origin_ref);
                let pl = fetch_playlist_once(client, url, &retry_cfg).await?;
                return Ok((pl, retry_cfg));
            }
            fetch_playlist_once(client, url, config)
                .await
                .map(|pl| (pl, config.clone()))
        }
        Err(err) => Err(err),
    }
}

/// Fetches and parses an HLS `.m3u8` URL.
///
/// If the initial request returns HTTP 403 or 404 and `referer` contains a path or query,
/// retries once with an origin-only `Referer: <scheme>://<host>[:port]/`.
pub async fn fetch_playlist(
    client: &reqwest::Client,
    url: &str,
    config: &HlsRequestConfig,
) -> DdmResult<HlsPlaylist> {
    let (playlist, _) = fetch_playlist_with_fallback(client, url, config).await?;
    Ok(playlist)
}

/// Inspects an HLS URL and returns unified [`MediaStreamInfo`] for quality selection.
pub async fn inspect_hls(
    url: &str,
    config: &HlsRequestConfig,
) -> DdmResult<MediaStreamInfo> {
    let client = build_http_client(config)?;
    match fetch_playlist(&client, url, config).await? {
        HlsPlaylist::Master(master) => Ok(master.to_stream_info(url)),
        HlsPlaylist::Media(media) => Ok(media.to_stream_info(url)),
    }
}

/// Downloads all segments (and any `#EXT-X-MAP` init segments) of an [`HlsMediaPlaylist`] concurrently.
///
/// Supports resuming by skipping already-downloaded `.seg` files in `config.temp_dir`.
pub async fn download_hls_playlist(
    playlist: &HlsMediaPlaylist,
    config: &HlsDownloadConfig,
    cancel_token: CancellationToken,
) -> DdmResult<HlsDownloadResult> {
    if cancel_token.is_cancelled() {
        return Err(DdmError::Cancelled);
    }

    if playlist.segments.is_empty() {
        return Err(DdmError::MediaError(
            "HLS media playlist contains zero segments".to_string(),
        ));
    }

    tokio::fs::create_dir_all(&config.temp_dir).await?;
    let client = build_http_client(&config.request)?;

    // Deduplicate and download any #EXT-X-MAP init segments first.
    let mut unique_inits: Vec<HlsInitSegment> = Vec::new();
    for seg in &playlist.segments {
        if let Some(init) = &seg.init_segment {
            if !unique_inits.contains(init) {
                unique_inits.push(init.clone());
            }
        }
    }

    let mut init_segment_paths = Vec::with_capacity(unique_inits.len());
    let total_bytes = Arc::new(AtomicU64::new(0));
    let skipped_cached = Arc::new(AtomicUsize::new(0));

    for (idx, init) in unique_inits.iter().enumerate() {
        let init_path = config.temp_dir.join(format!("init_{idx:03}.m4s"));
        let br = init.byte_range.map(|r| HlsByteRange {
            length: r.length,
            offset: r.offset,
        });
        let (bytes, was_cached) = download_single_resource(
            &client,
            &init.uri,
            br,
            &init_path,
            config,
            &cancel_token,
        )
        .await?;
        total_bytes.fetch_add(bytes, Ordering::Relaxed);
        if was_cached {
            skipped_cached.fetch_add(1, Ordering::Relaxed);
        }
        init_segment_paths.push(init_path);
    }

    let total_segments = playlist.segments.len();
    let completed_segments = Arc::new(AtomicUsize::new(0));
    let started = Instant::now();
    let concurrency = config.concurrency.max(1);

    let results: Vec<DdmResult<(usize, PathBuf)>> = stream::iter(playlist.segments.iter().cloned())
        .map(|seg| {
            let client = client.clone();
            let config = config.clone();
            let cancel_token = cancel_token.clone();
            let completed_segments = Arc::clone(&completed_segments);
            let total_bytes = Arc::clone(&total_bytes);
            let skipped_cached = Arc::clone(&skipped_cached);

            async move {
                let seg_ext = if seg.init_segment.is_some() { "m4s" } else { "ts" };
                let seg_path = config
                    .temp_dir
                    .join(format!("seg_{:06}.{seg_ext}", seg.index));
                let (bytes, was_cached) = download_single_resource(
                    &client,
                    &seg.uri,
                    seg.byte_range,
                    &seg_path,
                    &config,
                    &cancel_token,
                )
                .await?;

                let done = completed_segments.fetch_add(1, Ordering::Relaxed) + 1;
                let total_dl = total_bytes.fetch_add(bytes, Ordering::Relaxed) + bytes;
                if was_cached {
                    skipped_cached.fetch_add(1, Ordering::Relaxed);
                }

                if let Some(cb) = &config.progress_callback {
                    let elapsed = started.elapsed().as_secs_f64().max(0.001);
                    cb(HlsProgress {
                        completed_segments: done,
                        total_segments,
                        downloaded_bytes: total_dl,
                        speed_bps: (total_dl as f64 / elapsed) as u64,
                    });
                }

                Ok((seg.index, seg_path))
            }
        })
        .buffer_unordered(concurrency)
        .collect()
        .await;

    let mut indexed_paths = Vec::with_capacity(total_segments);
    for res in results {
        indexed_paths.push(res?);
    }
    indexed_paths.sort_by_key(|(idx, _)| *idx);
    let segment_paths = indexed_paths.into_iter().map(|(_, p)| p).collect();

    Ok(HlsDownloadResult {
        init_segment_paths,
        segment_paths,
        total_bytes: total_bytes.load(Ordering::Relaxed),
        skipped_cached_segments: skipped_cached.load(Ordering::Relaxed),
        is_live: playlist.is_live,
        encryption: playlist.encryption.clone(),
    })
}

/// Fetches a playlist URL (resolving Master -> highest quality or chosen `variant_uri`) and downloads its segments.
pub async fn download_hls_url(
    url: &str,
    variant_uri: Option<&str>,
    config: &HlsDownloadConfig,
    cancel_token: CancellationToken,
) -> DdmResult<HlsDownloadResult> {
    let client = build_http_client(&config.request)?;
    let mut effective_cfg = config.clone();

    let target_url = match variant_uri {
        Some(v) => v.to_string(),
        None => match fetch_playlist_with_fallback(&client, url, &effective_cfg.request).await {
            Ok((HlsPlaylist::Master(master), req_cfg)) => {
                effective_cfg.request = req_cfg;
                master
                    .variants
                    .iter()
                    .max_by_key(|v| (v.height.unwrap_or(0), v.bandwidth))
                    .map(|v| v.uri.clone())
                    .ok_or_else(|| {
                        DdmError::MediaError("HLS master playlist contains no variants".to_string())
                    })?
            }
            Ok((HlsPlaylist::Media(media), req_cfg)) => {
                effective_cfg.request = req_cfg;
                return download_hls_playlist(&media, &effective_cfg, cancel_token).await;
            }
            Err(err @ DdmError::HttpStatus { status: 403 | 404, .. }) => {
                if let Some(media) =
                    try_parse_cached_media_playlist(config.cached_playlist_text.as_deref(), url)
                {
                    tracing::warn!(
                        url = %url,
                        error = %err,
                        "live HLS playlist fetch rejected; falling back to browser-cached #EXTM3U"
                    );
                    return download_hls_playlist(&media, &effective_cfg, cancel_token).await;
                }
                return Err(err);
            }
            Err(err) => return Err(err),
        },
    };

    match fetch_playlist_with_fallback(&client, &target_url, &effective_cfg.request).await {
        Ok((HlsPlaylist::Media(media), req_cfg)) => {
            effective_cfg.request = req_cfg;
            download_hls_playlist(&media, &effective_cfg, cancel_token).await
        }
        Ok((HlsPlaylist::Master(_), _)) => Err(DdmError::MediaError(format!(
            "selected HLS variant {target_url} resolved to another master playlist"
        ))),
        Err(err @ DdmError::HttpStatus { status: 403 | 404, .. }) => {
            if let Some(media) =
                try_parse_cached_media_playlist(config.cached_playlist_text.as_deref(), &target_url)
            {
                tracing::warn!(
                    url = %target_url,
                    error = %err,
                    "live HLS variant playlist fetch rejected; falling back to browser-cached #EXTM3U"
                );
                return download_hls_playlist(&media, &effective_cfg, cancel_token).await;
            }
            Err(err)
        }
        Err(err) => Err(err),
    }
}

/// Fetches video (and optional companion `audio_url` or master `#EXT-X-MEDIA:TYPE=AUDIO` rendition)
/// HLS streams and downloads them concurrently with combined progress reporting.
pub async fn download_hls_tracks(
    video_url: &str,
    audio_url: Option<&str>,
    variant_uri: Option<&str>,
    base_config: &HlsDownloadConfig,
    cancel_token: CancellationToken,
) -> DdmResult<HlsDualDownloadResult> {
    if cancel_token.is_cancelled() {
        return Err(DdmError::Cancelled);
    }

    let client = build_http_client(&base_config.request)?;
    let mut effective_req = base_config.request.clone();

    let (video_playlist, master_audio_url) = if let Some(v_uri) = variant_uri {
        match fetch_media_playlist_strict_with_cfg(&client, v_uri, &effective_req).await {
            Ok((media, req_cfg)) => {
                effective_req = req_cfg;
                (media, None)
            }
            Err(err @ DdmError::HttpStatus { status: 403 | 404, .. }) => {
                if let Some(media) = try_parse_cached_media_playlist(
                    base_config.cached_playlist_text.as_deref(),
                    v_uri,
                ) {
                    tracing::warn!(
                        url = %v_uri,
                        error = %err,
                        "live HLS variant playlist fetch rejected; falling back to browser-cached #EXTM3U"
                    );
                    (media, None)
                } else {
                    return Err(err);
                }
            }
            Err(err) => return Err(err),
        }
    } else {
        match fetch_playlist_with_fallback(&client, video_url, &effective_req).await {
            Ok((HlsPlaylist::Master(master), req_cfg)) => {
                effective_req = req_cfg;
                let selected = master
                    .variants
                    .iter()
                    .max_by_key(|v| (v.height.unwrap_or(0), v.bandwidth))
                    .ok_or_else(|| {
                        DdmError::MediaError("HLS master playlist contains no variants".to_string())
                    })?;

                let auto_audio = if audio_url.is_none() {
                    select_master_audio_uri(&master, selected)
                } else {
                    None
                };

                let media = match fetch_media_playlist_strict_with_cfg(
                    &client,
                    &selected.uri,
                    &effective_req,
                )
                .await
                {
                    Ok((media, child_req_cfg)) => {
                        effective_req = child_req_cfg;
                        media
                    }
                    Err(err @ DdmError::HttpStatus { status: 403 | 404, .. }) => {
                        if let Some(media) = try_parse_cached_media_playlist(
                            base_config.cached_playlist_text.as_deref(),
                            &selected.uri,
                        ) {
                            tracing::warn!(
                                url = %selected.uri,
                                error = %err,
                                "live HLS child playlist fetch rejected; falling back to browser-cached #EXTM3U"
                            );
                            media
                        } else {
                            return Err(err);
                        }
                    }
                    Err(err) => return Err(err),
                };
                (media, auto_audio)
            }
            Ok((HlsPlaylist::Media(media), req_cfg)) => {
                effective_req = req_cfg;
                (media, None)
            }
            Err(err @ DdmError::HttpStatus { status: 403 | 404, .. }) => {
                if let Some(media) = try_parse_cached_media_playlist(
                    base_config.cached_playlist_text.as_deref(),
                    video_url,
                ) {
                    tracing::warn!(
                        url = %video_url,
                        error = %err,
                        "live HLS playlist fetch rejected; falling back to browser-cached #EXTM3U"
                    );
                    (media, None)
                } else {
                    return Err(err);
                }
            }
            Err(err) => return Err(err),
        }
    };

    let effective_audio_url = audio_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or(master_audio_url)
        .filter(|u| u != &video_playlist.base_url);

    let audio_playlist = match effective_audio_url {
        Some(ref aud_url) => {
            match fetch_audio_media_playlist_with_cfg(&client, aud_url, &effective_req).await {
                Ok((media, aud_req_cfg)) => {
                    effective_req = aud_req_cfg;
                    Some(media)
                }
                Err(err @ DdmError::HttpStatus { status: 403 | 404, .. }) => {
                    if let Some(media) = try_parse_cached_media_playlist(
                        base_config.cached_audio_playlist_text.as_deref(),
                        aud_url,
                    ) {
                        tracing::warn!(
                            url = %aud_url,
                            error = %err,
                            "live HLS audio playlist fetch rejected; falling back to browser-cached #EXTM3U"
                        );
                        Some(media)
                    } else {
                        return Err(err);
                    }
                }
                Err(err) => return Err(err),
            }
        }
        None => None,
    };

    let mut video_cfg = base_config.clone();
    video_cfg.request = effective_req.clone();
    video_cfg.temp_dir = base_config.temp_dir.join("video");

    if let Some(audio_pl) = audio_playlist {
        let mut audio_cfg = base_config.clone();
        audio_cfg.request = effective_req;
        audio_cfg.temp_dir = base_config.temp_dir.join("audio");

        if let Some(cb) = base_config.progress_callback.clone() {
            let total_segments = video_playlist.segments.len() + audio_pl.segments.len();
            let started = Instant::now();
            let state = Arc::new(std::sync::Mutex::new(((0usize, 0u64), (0usize, 0u64))));

            let state_v = Arc::clone(&state);
            let cb_v = Arc::clone(&cb);
            video_cfg.progress_callback = Some(Arc::new(move |vp: HlsProgress| {
                let (done, dl) = {
                    let mut guard = state_v.lock().expect("hls progress mutex poisoned");
                    guard.0 = (vp.completed_segments, vp.downloaded_bytes);
                    (guard.0 .0 + guard.1 .0, guard.0 .1 + guard.1 .1)
                };
                let elapsed = started.elapsed().as_secs_f64().max(0.001);
                cb_v(HlsProgress {
                    completed_segments: done,
                    total_segments,
                    downloaded_bytes: dl,
                    speed_bps: (dl as f64 / elapsed) as u64,
                });
            }));

            let state_a = Arc::clone(&state);
            let cb_a = cb;
            audio_cfg.progress_callback = Some(Arc::new(move |ap: HlsProgress| {
                let (done, dl) = {
                    let mut guard = state_a.lock().expect("hls progress mutex poisoned");
                    guard.1 = (ap.completed_segments, ap.downloaded_bytes);
                    (guard.0 .0 + guard.1 .0, guard.0 .1 + guard.1 .1)
                };
                let elapsed = started.elapsed().as_secs_f64().max(0.001);
                cb_a(HlsProgress {
                    completed_segments: done,
                    total_segments,
                    downloaded_bytes: dl,
                    speed_bps: (dl as f64 / elapsed) as u64,
                });
            }));
        }

        let (video_res, audio_res) = tokio::try_join!(
            download_hls_playlist(&video_playlist, &video_cfg, cancel_token.clone()),
            download_hls_playlist(&audio_pl, &audio_cfg, cancel_token),
        )?;

        Ok(HlsDualDownloadResult {
            video: video_res,
            audio: Some(audio_res),
        })
    } else {
        let video_res =
            download_hls_playlist(&video_playlist, &video_cfg, cancel_token).await?;
        Ok(HlsDualDownloadResult {
            video: video_res,
            audio: None,
        })
    }
}

fn select_master_audio_uri(master: &HlsMasterPlaylist, variant: &HlsVariant) -> Option<String> {
    let group_id = variant.audio_group.as_deref()?;
    let matching: Vec<&HlsMediaRendition> = master
        .media_renditions
        .iter()
        .filter(|r| {
            r.media_type.eq_ignore_ascii_case("AUDIO")
                && r.group_id == group_id
                && r.uri.is_some()
        })
        .collect();

    matching
        .iter()
        .find(|r| r.is_default)
        .or_else(|| matching.iter().find(|r| r.autoselect))
        .or_else(|| matching.first())
        .and_then(|r| r.uri.clone())
        .filter(|uri| uri != &variant.uri)
}

fn try_parse_cached_media_playlist(
    cached_text: Option<&str>,
    playlist_url: &str,
) -> Option<HlsMediaPlaylist> {
    let raw = cached_text?.trim();
    if raw.is_empty() {
        return None;
    }
    match parse_m3u8(raw, playlist_url) {
        Ok(HlsPlaylist::Media(media)) if !media.segments.is_empty() => Some(media),
        Ok(_) => {
            tracing::warn!(
                url = %playlist_url,
                "cached HLS playlist was not a non-empty media playlist"
            );
            None
        }
        Err(err) => {
            tracing::warn!(
                url = %playlist_url,
                error = %err,
                "failed to parse cached HLS playlist fallback"
            );
            None
        }
    }
}

async fn fetch_media_playlist_strict_with_cfg(
    client: &reqwest::Client,
    url: &str,
    config: &HlsRequestConfig,
) -> DdmResult<(HlsMediaPlaylist, HlsRequestConfig)> {
    match fetch_playlist_with_fallback(client, url, config).await? {
        (HlsPlaylist::Media(media), req_cfg) => Ok((media, req_cfg)),
        (HlsPlaylist::Master(_), _) => Err(DdmError::MediaError(format!(
            "selected HLS variant {url} resolved to another master playlist"
        ))),
    }
}

async fn fetch_audio_media_playlist_with_cfg(
    client: &reqwest::Client,
    url: &str,
    config: &HlsRequestConfig,
) -> DdmResult<(HlsMediaPlaylist, HlsRequestConfig)> {
    match fetch_playlist_with_fallback(client, url, config).await? {
        (HlsPlaylist::Media(media), req_cfg) => Ok((media, req_cfg)),
        (HlsPlaylist::Master(master), req_cfg) => {
            let target = master
                .media_renditions
                .iter()
                .filter(|r| r.media_type.eq_ignore_ascii_case("AUDIO") && r.uri.is_some())
                .find(|r| r.is_default)
                .or_else(|| {
                    master
                        .media_renditions
                        .iter()
                        .find(|r| r.media_type.eq_ignore_ascii_case("AUDIO") && r.uri.is_some())
                })
                .and_then(|r| r.uri.clone())
                .or_else(|| master.variants.first().map(|v| v.uri.clone()))
                .ok_or_else(|| {
                    DdmError::MediaError(format!(
                        "audio HLS master playlist {url} contains no audio streams"
                    ))
                })?;
            fetch_media_playlist_strict_with_cfg(client, &target, &req_cfg).await
        }
    }
}

async fn download_single_resource(
    client: &reqwest::Client,
    uri: &str,
    byte_range: Option<HlsByteRange>,
    dest_path: &Path,
    config: &HlsDownloadConfig,
    cancel_token: &CancellationToken,
) -> DdmResult<(u64, bool)> {
    // Resume check: reuse already completed segment file if size is valid.
    if let Ok(meta) = tokio::fs::metadata(dest_path).await {
        let valid = match byte_range {
            Some(br) => meta.len() == br.length,
            None => meta.len() > 0,
        };
        if valid {
            return Ok((meta.len(), true));
        }
    }

    let part_path = PathBuf::from(format!("{}.part", dest_path.display()));
    let mut last_err: Option<DdmError> = None;

    for attempt in 0..=config.max_retries {
        if cancel_token.is_cancelled() {
            return Err(DdmError::Cancelled);
        }

        match attempt_download_resource(
            client,
            uri,
            byte_range,
            &part_path,
            dest_path,
            &config.request,
            cancel_token,
        )
        .await
        {
            Ok(bytes) => return Ok((bytes, false)),
            Err(DdmError::Cancelled) => return Err(DdmError::Cancelled),
            Err(err) => {
                last_err = Some(err);
                if attempt < config.max_retries {
                    let shift = attempt.min(6);
                    let delay = config.retry_base_delay * (1u32 << shift);
                    tokio::select! {
                        _ = cancel_token.cancelled() => return Err(DdmError::Cancelled),
                        _ = tokio::time::sleep(delay) => {}
                    }
                }
            }
        }
    }

    Err(last_err.unwrap_or_else(|| {
        DdmError::MediaError(format!("failed to download HLS segment {uri}"))
    }))
}

async fn attempt_download_resource(
    client: &reqwest::Client,
    uri: &str,
    byte_range: Option<HlsByteRange>,
    part_path: &Path,
    dest_path: &Path,
    req_cfg: &HlsRequestConfig,
    cancel_token: &CancellationToken,
) -> DdmResult<u64> {
    let mut req = apply_request_headers(client.get(uri), req_cfg);
    if let Some(br) = byte_range {
        let end = br.offset + br.length.saturating_sub(1);
        req = req.header(reqwest::header::RANGE, format!("bytes={}-{end}", br.offset));
    }

    let mut resp = tokio::select! {
        _ = cancel_token.cancelled() => return Err(DdmError::Cancelled),
        res = tokio::time::timeout(req_cfg.timeout, req.send()) => {
            res.map_err(|_| DdmError::Timeout(format!("HLS segment request timed out: {uri}")))??
        }
    };

    let status = resp.status();
    if !status.is_success() {
        return Err(DdmError::HttpStatus {
            status: status.as_u16(),
            message: format!("HLS segment request failed for {uri}"),
        });
    }

    let mut file = tokio::fs::File::create(part_path).await?;
    let mut written = 0u64;

    loop {
        let chunk = tokio::select! {
            _ = cancel_token.cancelled() => {
                drop(file);
                let _ = tokio::fs::remove_file(part_path).await;
                return Err(DdmError::Cancelled);
            }
            res = tokio::time::timeout(req_cfg.timeout, resp.chunk()) => {
                res.map_err(|_| DdmError::Timeout(format!("HLS segment read timed out: {uri}")))??
            }
        };

        match chunk {
            Some(bytes) => {
                file.write_all(&bytes).await?;
                written += bytes.len() as u64;
            }
            None => break,
        }
    }

    file.flush().await?;
    drop(file);
    tokio::fs::rename(part_path, dest_path).await?;
    Ok(written)
}

pub(crate) fn build_http_client(config: &HlsRequestConfig) -> DdmResult<reqwest::Client> {
    let mut builder = reqwest::Client::builder().connect_timeout(config.timeout);
    if let Some(ua) = config.user_agent.as_deref().filter(|s| !s.trim().is_empty()) {
        builder = builder.user_agent(crate::engine::http_client::sanitize_user_agent(
            Some(ua),
            concat!("DolphinDownloadManager/", env!("CARGO_PKG_VERSION")),
        ));
    }
    Ok(builder.build()?)
}

pub(crate) fn derive_origin_from_referer(referer: &str) -> Option<String> {
    let parsed = Url::parse(referer.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?;
    let origin = match parsed.port() {
        Some(port) => format!("{}://{}:{}", parsed.scheme(), host, port),
        None => format!("{}://{}", parsed.scheme(), host),
    };
    Some(origin)
}

fn origin_only_referer(referer: &str) -> Option<String> {
    let origin = derive_origin_from_referer(referer)?;
    let origin_ref = format!("{origin}/");
    let parsed = Url::parse(referer.trim()).ok()?;
    let has_extra =
        parsed.path() != "/" || parsed.query().is_some() || parsed.fragment().is_some();
    if has_extra && referer.trim() != origin_ref {
        Some(origin_ref)
    } else {
        None
    }
}

pub(crate) fn apply_request_headers(
    mut req: reqwest::RequestBuilder,
    config: &HlsRequestConfig,
) -> reqwest::RequestBuilder {
    let mut header_map = crate::engine::http_client::build_sanitized_header_map(
        &config.headers,
        config.cookies.as_deref(),
        config.referer.as_deref(),
    );
    if !header_map.contains_key(reqwest::header::ORIGIN) {
        let ref_str = config
            .referer
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                header_map
                    .get(reqwest::header::REFERER)
                    .and_then(|v| v.to_str().ok())
            });
        if let Some(origin) = ref_str.and_then(derive_origin_from_referer) {
            if let Ok(val) = reqwest::header::HeaderValue::from_str(&origin) {
                header_map.insert(reqwest::header::ORIGIN, val);
            }
        }
    }
    if !header_map.contains_key(reqwest::header::ACCEPT) {
        header_map.insert(
            reqwest::header::ACCEPT,
            reqwest::header::HeaderValue::from_static("*/*"),
        );
    }
    for (name, value) in &header_map {
        req = req.header(name, value);
    }
    req
}

fn resolve_url(base: &Url, reference: &str) -> DdmResult<String> {
    let trimmed = reference.trim();
    if let Ok(abs) = Url::parse(trimmed) {
        return Ok(abs.to_string());
    }
    Ok(base.join(trimmed)?.to_string())
}

fn parse_resolution(raw: &str) -> Option<(u32, u32)> {
    let (w, h) = raw.trim().split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

fn parse_byte_range(raw: &str, prev_end: Option<u64>) -> Option<HlsByteRange> {
    let trimmed = raw.trim();
    if let Some((len_s, off_s)) = trimmed.split_once('@') {
        let length = len_s.trim().parse::<u64>().ok()?;
        let offset = off_s.trim().parse::<u64>().ok()?;
        Some(HlsByteRange { length, offset })
    } else {
        let length = trimmed.parse::<u64>().ok()?;
        let offset = prev_end?;
        Some(HlsByteRange { length, offset })
    }
}

/// Parses an HLS attribute list like `BANDWIDTH=1280000,RESOLUTION=1280x720,CODECS="avc1.4d401f,mp4a.40.2"`.
fn parse_attribute_list(input: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut chars = input.char_indices().peekable();

    while let Some(&(start, _)) = chars.peek() {
        // Skip whitespace and leading commas
        if input[start..].starts_with(|c: char| c == ',' || c.is_whitespace()) {
            chars.next();
            continue;
        }

        // Read key up to '='
        let key_start = start;
        let mut eq_idx = None;
        for (idx, ch) in chars.by_ref() {
            if ch == '=' {
                eq_idx = Some(idx);
                break;
            }
        }
        let Some(eq) = eq_idx else { break };
        let key = input[key_start..eq].trim().to_ascii_uppercase();

        // Read value (quoted or unquoted)
        let val = if let Some(&(_, '"')) = chars.peek() {
            chars.next(); // consume opening quote
            let mut value = String::new();
            let mut escaped = false;
            for (_, ch) in chars.by_ref() {
                if escaped {
                    value.push(ch);
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    break;
                } else {
                    value.push(ch);
                }
            }
            value
        } else {
            let val_start = chars.peek().map(|&(i, _)| i).unwrap_or(input.len());
            let mut val_end = input.len();
            while let Some(&(idx, ch)) = chars.peek() {
                if ch == ',' {
                    val_end = idx;
                    chars.next();
                    break;
                }
                chars.next();
                val_end = idx + ch.len_utf8();
            }
            input[val_start..val_end].trim().to_string()
        };

        if !key.is_empty() {
            map.insert(key, val);
        }
    }

    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_origin_and_origin_only_referer() {
        assert_eq!(
            derive_origin_from_referer("https://rapidrame.com/embed/123?a=1"),
            Some("https://rapidrame.com".to_string())
        );
        assert_eq!(
            derive_origin_from_referer("http://player.local:8080/v/42"),
            Some("http://player.local:8080".to_string())
        );
        assert_eq!(derive_origin_from_referer("not a url"), None);

        assert_eq!(
            origin_only_referer("https://rapidrame.com/embed/123"),
            Some("https://rapidrame.com/".to_string())
        );
        assert_eq!(
            origin_only_referer("https://rapidrame.com/?q=1"),
            Some("https://rapidrame.com/".to_string())
        );
        assert_eq!(origin_only_referer("https://rapidrame.com/"), None);
        assert_eq!(origin_only_referer("https://rapidrame.com"), None);
    }

    #[test]
    fn apply_request_headers_derives_origin_and_accept() {
        let client = reqwest::Client::new();
        let cfg = HlsRequestConfig {
            referer: Some("https://rapidrame.com/embed/abc".to_string()),
            ..Default::default()
        };
        let req = apply_request_headers(client.get("https://cdn.example.com/seg.ts"), &cfg)
            .build()
            .expect("build request");

        assert_eq!(
            req.headers().get(reqwest::header::REFERER).unwrap(),
            "https://rapidrame.com/embed/abc"
        );
        assert_eq!(
            req.headers().get(reqwest::header::ORIGIN).unwrap(),
            "https://rapidrame.com"
        );
        assert_eq!(req.headers().get(reqwest::header::ACCEPT).unwrap(), "*/*");

        // Does not overwrite explicit Origin or Accept
        let mut custom_headers = HashMap::new();
        custom_headers.insert("Origin".to_string(), "https://custom.origin".to_string());
        custom_headers.insert("Accept".to_string(), "application/vnd.apple.mpegurl".to_string());
        let cfg_explicit = HlsRequestConfig {
            headers: custom_headers,
            referer: Some("https://rapidrame.com/embed/abc".to_string()),
            ..Default::default()
        };
        let req2 = apply_request_headers(client.get("https://cdn.example.com/seg.ts"), &cfg_explicit)
            .build()
            .expect("build explicit request");
        assert_eq!(
            req2.headers().get(reqwest::header::ORIGIN).unwrap(),
            "https://custom.origin"
        );
        assert_eq!(
            req2.headers().get(reqwest::header::ACCEPT).unwrap(),
            "application/vnd.apple.mpegurl"
        );
    }
}
