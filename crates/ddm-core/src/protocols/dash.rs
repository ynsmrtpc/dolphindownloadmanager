//! MPEG-DASH (`.mpd`) pure-Rust XML parser and concurrent multi-track segment downloader.

use crate::error::{DdmError, DdmResult};
use crate::models::Protocol;
use crate::protocols::hls::{
    apply_request_headers, build_http_client, HlsRequestConfig,
};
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

/// Parsed MPEG-DASH `.mpd` manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashManifest {
    pub base_url: String,
    pub is_live: bool,
    pub duration_secs: Option<f64>,
    pub min_buffer_time_secs: Option<f64>,
    pub periods: Vec<DashPeriod>,
}

/// `<Period>` inside a DASH manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashPeriod {
    pub id: Option<String>,
    pub start_secs: Option<f64>,
    pub duration_secs: Option<f64>,
    pub adaptation_sets: Vec<DashAdaptationSet>,
}

/// `<AdaptationSet>` grouping equivalent representations (video, audio, or subtitles).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashAdaptationSet {
    pub id: Option<String>,
    pub kind: MediaTrackKind,
    pub mime_type: Option<String>,
    pub codecs: Option<String>,
    pub language: Option<String>,
    pub representations: Vec<DashRepresentation>,
}

/// `<Representation>` representing one selectable bitrate/resolution/track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashRepresentation {
    pub id: String,
    pub kind: MediaTrackKind,
    pub bandwidth: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frame_rate: Option<String>,
    pub codecs: Option<String>,
    pub mime_type: Option<String>,
    pub language: Option<String>,
    pub init_url: Option<String>,
    pub segments: Vec<DashSegment>,
}

/// Concrete media segment URL resolved from `SegmentTemplate`, `SegmentList`, or `BaseURL`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashSegment {
    pub index: usize,
    pub number: u64,
    pub time: u64,
    pub duration: Option<u64>,
    pub uri: String,
    pub byte_range: Option<(u64, u64)>,
}

/// Progress update emitted during concurrent DASH track download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashProgress {
    pub completed_segments: usize,
    pub total_segments: usize,
    pub downloaded_bytes: u64,
    pub speed_bps: u64,
}

pub type DashProgressCallback = Arc<dyn Fn(DashProgress) + Send + Sync>;

/// Configuration for downloading DASH representation segments.
#[derive(Clone)]
pub struct DashDownloadConfig {
    pub temp_dir: PathBuf,
    pub concurrency: usize,
    pub max_retries: u32,
    pub retry_base_delay: Duration,
    pub request: HlsRequestConfig,
    pub assemble_track: bool,
    pub progress_callback: Option<DashProgressCallback>,
}

impl DashDownloadConfig {
    pub fn new(temp_dir: impl Into<PathBuf>) -> Self {
        Self {
            temp_dir: temp_dir.into(),
            concurrency: 6,
            max_retries: 3,
            retry_base_delay: Duration::from_millis(400),
            request: HlsRequestConfig::default(),
            assemble_track: true,
            progress_callback: None,
        }
    }
}

/// Output of downloading a single DASH representation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashTrackDownloadResult {
    pub representation_id: String,
    pub init_segment_path: Option<PathBuf>,
    pub segment_paths: Vec<PathBuf>,
    pub assembled_track_path: Option<PathBuf>,
    pub total_bytes: u64,
    pub skipped_cached_segments: usize,
}

/// Output of downloading selected video + optional audio DASH tracks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashDualTrackResult {
    pub video: DashTrackDownloadResult,
    pub audio: Option<DashTrackDownloadResult>,
}

impl DashManifest {
    /// Converts the manifest into a unified [`MediaStreamInfo`] for UI quality/audio pickers.
    pub fn to_stream_info(&self, manifest_url: &str) -> MediaStreamInfo {
        let mut variants = Vec::new();
        let mut audio_tracks = Vec::new();
        let mut subtitle_tracks = Vec::new();

        if let Some(period) = self.periods.first() {
            for aset in &period.adaptation_sets {
                for rep in &aset.representations {
                    let uri = rep
                        .init_url
                        .clone()
                        .or_else(|| rep.segments.first().map(|s| s.uri.clone()))
                        .unwrap_or_else(|| manifest_url.to_string());

                    let variant = MediaVariant {
                        id: rep.id.clone(),
                        label: MediaVariant::build_label(
                            rep.kind,
                            rep.width,
                            rep.height,
                            Some(rep.bandwidth),
                            None,
                            rep.language.as_deref(),
                        ),
                        kind: rep.kind,
                        bandwidth: Some(rep.bandwidth),
                        width: rep.width,
                        height: rep.height,
                        frame_rate: rep.frame_rate.clone(),
                        codecs: rep.codecs.clone(),
                        mime_type: rep.mime_type.clone(),
                        language: rep.language.clone(),
                        audio_group_id: None,
                        uri,
                        is_default: false,
                    };

                    match rep.kind {
                        MediaTrackKind::Video | MediaTrackKind::Muxed => variants.push(variant),
                        MediaTrackKind::Audio => audio_tracks.push(variant),
                        MediaTrackKind::Subtitles => subtitle_tracks.push(variant),
                    }
                }
            }
        }

        variants.sort_by(|a, b| {
            b.height
                .unwrap_or(0)
                .cmp(&a.height.unwrap_or(0))
                .then_with(|| b.bandwidth.unwrap_or(0).cmp(&a.bandwidth.unwrap_or(0)))
        });
        if let Some(first) = variants.first_mut() {
            first.is_default = true;
        }

        audio_tracks.sort_by(|a, b| b.bandwidth.unwrap_or(0).cmp(&a.bandwidth.unwrap_or(0)));
        if let Some(first) = audio_tracks.first_mut() {
            first.is_default = true;
        }

        MediaStreamInfo {
            protocol: Protocol::Dash,
            manifest_url: manifest_url.to_string(),
            is_live: self.is_live,
            duration_secs: self.duration_secs.map(|d| d.round() as u64),
            variants,
            audio_tracks,
            subtitle_tracks,
        }
    }

    /// Looks up a parsed [`DashRepresentation`] by its `id` across all periods.
    pub fn find_representation(&self, id: &str) -> Option<&DashRepresentation> {
        for period in &self.periods {
            for aset in &period.adaptation_sets {
                for rep in &aset.representations {
                    if rep.id == id {
                        return Some(rep);
                    }
                }
            }
        }
        None
    }

    /// Selects the highest quality video (or muxed) representation.
    pub fn best_video_representation(&self) -> Option<&DashRepresentation> {
        self.periods
            .first()
            .into_iter()
            .flat_map(|p| p.adaptation_sets.iter())
            .filter(|a| matches!(a.kind, MediaTrackKind::Video | MediaTrackKind::Muxed))
            .flat_map(|a| a.representations.iter())
            .max_by_key(|r| (r.height.unwrap_or(0), r.bandwidth))
    }

    /// Selects the highest bitrate audio representation, if present.
    pub fn best_audio_representation(&self) -> Option<&DashRepresentation> {
        self.periods
            .first()
            .into_iter()
            .flat_map(|p| p.adaptation_sets.iter())
            .filter(|a| a.kind == MediaTrackKind::Audio)
            .flat_map(|a| a.representations.iter())
            .max_by_key(|r| r.bandwidth)
    }
}

/// Parses an MPEG-DASH `.mpd` XML document using `base_url` for relative URL resolution.
pub fn parse_mpd(xml: &str, base_url: &str) -> DdmResult<DashManifest> {
    let root = parse_xml(xml)?;
    if root.local_name() != "MPD" {
        return Err(DdmError::MediaError(format!(
            "expected <MPD> root element, got <{}>",
            root.name
        )));
    }

    let doc_base = Url::parse(base_url.trim())?;
    let mpd_base = resolve_node_base_url(&root, &doc_base)?;

    let is_live = root
        .attr("type")
        .is_some_and(|t| t.eq_ignore_ascii_case("dynamic"));
    let duration_secs = root
        .attr("mediaPresentationDuration")
        .and_then(parse_iso8601_duration);
    let min_buffer_time_secs = root.attr("minBufferTime").and_then(parse_iso8601_duration);

    let mut periods = Vec::new();
    for period_node in root.children_named("Period") {
        let period_base = resolve_node_base_url(period_node, &mpd_base)?;
        let period_id = period_node.attr("id").map(ToString::to_string);
        let start_secs = period_node.attr("start").and_then(parse_iso8601_duration);
        let period_duration = period_node
            .attr("duration")
            .and_then(parse_iso8601_duration)
            .or(duration_secs);
        let period_tmpl = period_node.child_named("SegmentTemplate").map(RawSegmentTemplate::from_node);

        let mut adaptation_sets = Vec::new();
        for aset_node in period_node.children_named("AdaptationSet") {
            let aset_base = resolve_node_base_url(aset_node, &period_base)?;
            let aset_id = aset_node.attr("id").map(ToString::to_string);
            let aset_mime = aset_node.attr("mimeType").map(ToString::to_string);
            let aset_codecs = aset_node.attr("codecs").map(ToString::to_string);
            let aset_lang = aset_node.attr("lang").map(ToString::to_string);
            let aset_content_type = aset_node.attr("contentType").map(ToString::to_string);
            let aset_width = aset_node.attr("width").and_then(|v| v.parse().ok());
            let aset_height = aset_node.attr("height").and_then(|v| v.parse().ok());
            let aset_fps = aset_node.attr("frameRate").map(ToString::to_string);

            let aset_tmpl = merge_templates(
                period_tmpl.as_ref(),
                aset_node
                    .child_named("SegmentTemplate")
                    .map(RawSegmentTemplate::from_node)
                    .as_ref(),
            );
            let aset_list = aset_node.child_named("SegmentList");

            let mut representations = Vec::new();
            for (rep_idx, rep_node) in aset_node
                .children_named("Representation")
                .into_iter()
                .enumerate()
            {
                let rep_base = resolve_node_base_url(rep_node, &aset_base)?;
                let rep_id = rep_node
                    .attr("id")
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("rep-{rep_idx}"));
                let bandwidth = rep_node
                    .attr("bandwidth")
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0);
                let width = rep_node
                    .attr("width")
                    .and_then(|v| v.parse::<u32>().ok())
                    .or(aset_width);
                let height = rep_node
                    .attr("height")
                    .and_then(|v| v.parse::<u32>().ok())
                    .or(aset_height);
                let frame_rate = rep_node
                    .attr("frameRate")
                    .map(ToString::to_string)
                    .or_else(|| aset_fps.clone());
                let mime_type = rep_node
                    .attr("mimeType")
                    .map(ToString::to_string)
                    .or_else(|| aset_mime.clone());
                let codecs = rep_node
                    .attr("codecs")
                    .map(ToString::to_string)
                    .or_else(|| aset_codecs.clone());

                let kind = infer_track_kind(
                    aset_content_type.as_deref(),
                    mime_type.as_deref(),
                    codecs.as_deref(),
                    width,
                    height,
                );

                let rep_tmpl = merge_templates(
                    aset_tmpl.as_ref(),
                    rep_node
                        .child_named("SegmentTemplate")
                        .map(RawSegmentTemplate::from_node)
                        .as_ref(),
                );
                let rep_list = rep_node.child_named("SegmentList").or(aset_list);

                let (init_url, segments) = if let Some(tmpl) = rep_tmpl {
                    resolve_segment_template(
                        &tmpl,
                        &rep_base,
                        &rep_id,
                        bandwidth,
                        period_duration,
                    )?
                } else if let Some(list_node) = rep_list {
                    resolve_segment_list(list_node, &rep_base)?
                } else {
                    resolve_base_url_single(&rep_base, rep_node)?
                };

                representations.push(DashRepresentation {
                    id: rep_id,
                    kind,
                    bandwidth,
                    width,
                    height,
                    frame_rate,
                    codecs,
                    mime_type,
                    language: aset_lang.clone(),
                    init_url,
                    segments,
                });
            }

            let kind = representations
                .first()
                .map(|r| r.kind)
                .unwrap_or_else(|| {
                    infer_track_kind(
                        aset_content_type.as_deref(),
                        aset_mime.as_deref(),
                        aset_codecs.as_deref(),
                        aset_width,
                        aset_height,
                    )
                });

            adaptation_sets.push(DashAdaptationSet {
                id: aset_id,
                kind,
                mime_type: aset_mime,
                codecs: aset_codecs,
                language: aset_lang,
                representations,
            });
        }

        periods.push(DashPeriod {
            id: period_id,
            start_secs,
            duration_secs: period_duration,
            adaptation_sets,
        });
    }

    Ok(DashManifest {
        base_url: mpd_base.to_string(),
        is_live,
        duration_secs,
        min_buffer_time_secs,
        periods,
    })
}

/// Fetches and parses a DASH `.mpd` manifest URL.
pub async fn fetch_mpd(
    url: &str,
    config: &HlsRequestConfig,
) -> DdmResult<DashManifest> {
    let client = build_http_client(config)?;
    let req = apply_request_headers(client.get(url), config);
    let resp = tokio::time::timeout(config.timeout, req.send())
        .await
        .map_err(|_| DdmError::Timeout(format!("DASH MPD fetch timed out: {url}")))??;

    let status = resp.status();
    if !status.is_success() {
        return Err(DdmError::HttpStatus {
            status: status.as_u16(),
            message: format!("failed to fetch DASH MPD {url}"),
        });
    }

    let final_url = resp.url().to_string();
    let body = tokio::time::timeout(config.timeout, resp.text())
        .await
        .map_err(|_| DdmError::Timeout("DASH MPD body read timed out".to_string()))??;

    parse_mpd(&body, &final_url)
}

/// Inspects a DASH `.mpd` URL and returns unified [`MediaStreamInfo`].
pub async fn inspect_dash(
    url: &str,
    config: &HlsRequestConfig,
) -> DdmResult<MediaStreamInfo> {
    let manifest = fetch_mpd(url, config).await?;
    Ok(manifest.to_stream_info(url))
}

/// Downloads all segments (and optional init segment) of a [`DashRepresentation`] concurrently.
pub async fn download_dash_track(
    rep: &DashRepresentation,
    config: &DashDownloadConfig,
    cancel_token: CancellationToken,
) -> DdmResult<DashTrackDownloadResult> {
    if cancel_token.is_cancelled() {
        return Err(DdmError::Cancelled);
    }

    if rep.segments.is_empty() {
        return Err(DdmError::MediaError(format!(
            "DASH representation '{}' contains zero segments",
            rep.id
        )));
    }

    tokio::fs::create_dir_all(&config.temp_dir).await?;
    let client = build_http_client(&config.request)?;
    let total_bytes = Arc::new(AtomicU64::new(0));
    let skipped_cached = Arc::new(AtomicUsize::new(0));

    let init_segment_path = if let Some(init_url) = &rep.init_url {
        let init_path = config.temp_dir.join("init.seg");
        let (bytes, cached) = download_dash_resource(
            &client,
            init_url,
            None,
            &init_path,
            config,
            &cancel_token,
        )
        .await?;
        total_bytes.fetch_add(bytes, Ordering::Relaxed);
        if cached {
            skipped_cached.fetch_add(1, Ordering::Relaxed);
        }
        Some(init_path)
    } else {
        None
    };

    let total_segments = rep.segments.len();
    let completed = Arc::new(AtomicUsize::new(0));
    let started = Instant::now();
    let concurrency = config.concurrency.max(1);

    let results: Vec<DdmResult<(usize, PathBuf)>> = stream::iter(rep.segments.iter().cloned())
        .map(|seg| {
            let client = client.clone();
            let config = config.clone();
            let cancel_token = cancel_token.clone();
            let completed = Arc::clone(&completed);
            let total_bytes = Arc::clone(&total_bytes);
            let skipped_cached = Arc::clone(&skipped_cached);

            async move {
                let seg_path = config.temp_dir.join(format!("seg_{:06}.seg", seg.index));
                let (bytes, cached) = download_dash_resource(
                    &client,
                    &seg.uri,
                    seg.byte_range,
                    &seg_path,
                    &config,
                    &cancel_token,
                )
                .await?;

                let done = completed.fetch_add(1, Ordering::Relaxed) + 1;
                let total_dl = total_bytes.fetch_add(bytes, Ordering::Relaxed) + bytes;
                if cached {
                    skipped_cached.fetch_add(1, Ordering::Relaxed);
                }

                if let Some(cb) = &config.progress_callback {
                    let elapsed = started.elapsed().as_secs_f64().max(0.001);
                    cb(DashProgress {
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

    let mut indexed = Vec::with_capacity(total_segments);
    for r in results {
        indexed.push(r?);
    }
    indexed.sort_by_key(|(i, _)| *i);
    let segment_paths: Vec<PathBuf> = indexed.into_iter().map(|(_, p)| p).collect();

    let assembled_track_path = if config.assemble_track {
        let ext = match rep.mime_type.as_deref() {
            Some(m) if m.contains("webm") => "webm",
            _ => "mp4",
        };
        let out_path = config.temp_dir.join(format!("track_{}.{ext}", sanitize_id(&rep.id)));
        assemble_track_file(
            init_segment_path.as_deref(),
            &segment_paths,
            &out_path,
        )
        .await?;
        Some(out_path)
    } else {
        None
    };

    Ok(DashTrackDownloadResult {
        representation_id: rep.id.clone(),
        init_segment_path,
        segment_paths,
        assembled_track_path,
        total_bytes: total_bytes.load(Ordering::Relaxed),
        skipped_cached_segments: skipped_cached.load(Ordering::Relaxed),
    })
}

/// Downloads selected video and optional audio DASH representations concurrently into `temp_dir/video` and `temp_dir/audio`.
pub async fn download_dash_tracks(
    video_rep: &DashRepresentation,
    audio_rep: Option<&DashRepresentation>,
    base_config: &DashDownloadConfig,
    cancel_token: CancellationToken,
) -> DdmResult<DashDualTrackResult> {
    let mut video_cfg = base_config.clone();
    video_cfg.temp_dir = base_config.temp_dir.join("video");

    if let Some(audio) = audio_rep {
        let mut audio_cfg = base_config.clone();
        audio_cfg.temp_dir = base_config.temp_dir.join("audio");
        audio_cfg.progress_callback = None;

        let (video_res, audio_res) = tokio::try_join!(
            download_dash_track(video_rep, &video_cfg, cancel_token.clone()),
            download_dash_track(audio, &audio_cfg, cancel_token),
        )?;

        Ok(DashDualTrackResult {
            video: video_res,
            audio: Some(audio_res),
        })
    } else {
        let video_res = download_dash_track(video_rep, &video_cfg, cancel_token).await?;
        Ok(DashDualTrackResult {
            video: video_res,
            audio: None,
        })
    }
}

/// Concatenates an optional DASH init segment and ordered media segments into a single track file.
pub async fn assemble_track_file(
    init_path: Option<&Path>,
    segment_paths: &[PathBuf],
    output_path: &Path,
) -> DdmResult<()> {
    let part = output_path.with_extension("part");
    let mut out = tokio::fs::File::create(&part).await?;

    if let Some(init) = init_path {
        let mut src = tokio::fs::File::open(init).await?;
        tokio::io::copy(&mut src, &mut out).await?;
    }
    for seg in segment_paths {
        let mut src = tokio::fs::File::open(seg).await?;
        tokio::io::copy(&mut src, &mut out).await?;
    }
    out.flush().await?;
    drop(out);
    tokio::fs::rename(&part, output_path).await?;
    Ok(())
}

async fn download_dash_resource(
    client: &reqwest::Client,
    uri: &str,
    byte_range: Option<(u64, u64)>,
    dest_path: &Path,
    config: &DashDownloadConfig,
    cancel_token: &CancellationToken,
) -> DdmResult<(u64, bool)> {
    if let Ok(meta) = tokio::fs::metadata(dest_path).await {
        let valid = match byte_range {
            Some((start, end)) => meta.len() == (end - start + 1),
            None => meta.len() > 0,
        };
        if valid {
            return Ok((meta.len(), true));
        }
    }

    let part_path = dest_path.with_extension("seg.part");
    let mut last_err: Option<DdmError> = None;

    for attempt in 0..=config.max_retries {
        if cancel_token.is_cancelled() {
            return Err(DdmError::Cancelled);
        }

        let mut req = apply_request_headers(client.get(uri), &config.request);
        if let Some((start, end)) = byte_range {
            req = req.header(reqwest::header::RANGE, format!("bytes={start}-{end}"));
        }

        let res: DdmResult<u64> = async {
            let mut resp = tokio::select! {
                _ = cancel_token.cancelled() => return Err(DdmError::Cancelled),
                r = tokio::time::timeout(config.request.timeout, req.send()) => {
                    r.map_err(|_| DdmError::Timeout(format!("DASH segment request timed out: {uri}")))??
                }
            };
            let status = resp.status();
            if !status.is_success() {
                return Err(DdmError::HttpStatus {
                    status: status.as_u16(),
                    message: format!("DASH segment failed for {uri}"),
                });
            }

            let mut file = tokio::fs::File::create(&part_path).await?;
            let mut written = 0u64;
            loop {
                let chunk = tokio::select! {
                    _ = cancel_token.cancelled() => {
                        drop(file);
                        let _ = tokio::fs::remove_file(&part_path).await;
                        return Err(DdmError::Cancelled);
                    }
                    c = tokio::time::timeout(config.request.timeout, resp.chunk()) => {
                        c.map_err(|_| DdmError::Timeout(format!("DASH read timed out: {uri}")))??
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
            tokio::fs::rename(&part_path, dest_path).await?;
            Ok(written)
        }
        .await;

        match res {
            Ok(bytes) => return Ok((bytes, false)),
            Err(DdmError::Cancelled) => return Err(DdmError::Cancelled),
            Err(err) => {
                last_err = Some(err);
                if attempt < config.max_retries {
                    let delay = config.retry_base_delay * (1u32 << attempt.min(6));
                    tokio::select! {
                        _ = cancel_token.cancelled() => return Err(DdmError::Cancelled),
                        _ = tokio::time::sleep(delay) => {}
                    }
                }
            }
        }
    }

    Err(last_err.unwrap_or_else(|| {
        DdmError::MediaError(format!("failed to download DASH segment {uri}"))
    }))
}

#[derive(Debug, Clone)]
struct TimelineEntry {
    t: Option<u64>,
    d: u64,
    r: i64,
}

#[derive(Debug, Clone, Default)]
struct RawSegmentTemplate {
    initialization: Option<String>,
    media: Option<String>,
    timescale: Option<u64>,
    duration: Option<u64>,
    start_number: Option<u64>,
    timeline: Option<Vec<TimelineEntry>>,
}

impl RawSegmentTemplate {
    fn from_node(node: &XmlNode) -> Self {
        let timeline = node.child_named("SegmentTimeline").map(|tl| {
            tl.children_named("S")
                .iter()
                .filter_map(|s| {
                    let d = s.attr("d")?.parse::<u64>().ok()?;
                    let t = s.attr("t").and_then(|v| v.parse::<u64>().ok());
                    let r = s
                        .attr("r")
                        .and_then(|v| v.parse::<i64>().ok())
                        .unwrap_or(0);
                    Some(TimelineEntry { t, d, r })
                })
                .collect()
        });

        Self {
            initialization: node.attr("initialization").map(ToString::to_string),
            media: node.attr("media").map(ToString::to_string),
            timescale: node.attr("timescale").and_then(|v| v.parse().ok()),
            duration: node.attr("duration").and_then(|v| v.parse().ok()),
            start_number: node.attr("startNumber").and_then(|v| v.parse().ok()),
            timeline,
        }
    }
}

fn merge_templates(
    parent: Option<&RawSegmentTemplate>,
    child: Option<&RawSegmentTemplate>,
) -> Option<RawSegmentTemplate> {
    match (parent, child) {
        (None, None) => None,
        (Some(p), None) => Some(p.clone()),
        (None, Some(c)) => Some(c.clone()),
        (Some(p), Some(c)) => Some(RawSegmentTemplate {
            initialization: c.initialization.clone().or_else(|| p.initialization.clone()),
            media: c.media.clone().or_else(|| p.media.clone()),
            timescale: c.timescale.or(p.timescale),
            duration: c.duration.or(p.duration),
            start_number: c.start_number.or(p.start_number),
            timeline: c.timeline.clone().or_else(|| p.timeline.clone()),
        }),
    }
}

fn resolve_segment_template(
    tmpl: &RawSegmentTemplate,
    base: &Url,
    rep_id: &str,
    bandwidth: u64,
    period_duration_secs: Option<f64>,
) -> DdmResult<(Option<String>, Vec<DashSegment>)> {
    let init_url = tmpl
        .initialization
        .as_deref()
        .map(|pattern| {
            let expanded = expand_dash_template(pattern, rep_id, bandwidth, 0, 0);
            resolve_relative_url(base, &expanded)
        })
        .transpose()?;

    let Some(media_pattern) = tmpl.media.as_deref() else {
        return Ok((init_url, Vec::new()));
    };

    let start_number = tmpl.start_number.unwrap_or(1);
    let timescale = tmpl.timescale.unwrap_or(1).max(1);
    let mut segments = Vec::new();

    if let Some(timeline) = &tmpl.timeline {
        let mut current_time = 0u64;
        let mut number = start_number;

        for entry in timeline {
            if let Some(t) = entry.t {
                current_time = t;
            }
            let repeat_count: usize = if entry.r < 0 {
                if let Some(dur_secs) = period_duration_secs {
                    let end_ticks = (dur_secs * timescale as f64).ceil() as u64;
                    let remaining = end_ticks.saturating_sub(current_time);
                    (remaining / entry.d.max(1)).max(1) as usize
                } else {
                    1
                }
            } else {
                (entry.r as usize).saturating_add(1)
            };

            for _ in 0..repeat_count {
                let rel = expand_dash_template(media_pattern, rep_id, bandwidth, number, current_time);
                let uri = resolve_relative_url(base, &rel)?;
                segments.push(DashSegment {
                    index: segments.len(),
                    number,
                    time: current_time,
                    duration: Some(entry.d),
                    uri,
                    byte_range: None,
                });
                current_time = current_time.saturating_add(entry.d);
                number = number.saturating_add(1);
            }
        }
    } else if let Some(dur) = tmpl.duration {
        let count = if let Some(period_secs) = period_duration_secs {
            let total_ticks = period_secs * timescale as f64;
            (total_ticks / dur.max(1) as f64).ceil().max(1.0) as usize
        } else {
            1
        };

        for idx in 0..count {
            let number = start_number + idx as u64;
            let time = (idx as u64).saturating_mul(dur);
            let rel = expand_dash_template(media_pattern, rep_id, bandwidth, number, time);
            let uri = resolve_relative_url(base, &rel)?;
            segments.push(DashSegment {
                index: idx,
                number,
                time,
                duration: Some(dur),
                uri,
                byte_range: None,
            });
        }
    }

    Ok((init_url, segments))
}

fn resolve_segment_list(
    list_node: &XmlNode,
    base: &Url,
) -> DdmResult<(Option<String>, Vec<DashSegment>)> {
    let init_url = list_node
        .child_named("Initialization")
        .and_then(|n| n.attr("sourceURL"))
        .map(|u| resolve_relative_url(base, u))
        .transpose()?;

    let mut segments = Vec::new();
    for (idx, seg_node) in list_node.children_named("SegmentURL").iter().enumerate() {
        let media = seg_node.attr("media").unwrap_or("");
        let uri = if media.is_empty() {
            base.to_string()
        } else {
            resolve_relative_url(base, media)?
        };
        let byte_range = seg_node.attr("mediaRange").and_then(parse_byte_range_pair);
        segments.push(DashSegment {
            index: idx,
            number: (idx + 1) as u64,
            time: 0,
            duration: None,
            uri,
            byte_range,
        });
    }

    Ok((init_url, segments))
}

fn resolve_base_url_single(
    rep_base: &Url,
    rep_node: &XmlNode,
) -> DdmResult<(Option<String>, Vec<DashSegment>)> {
    let byte_range = rep_node
        .child_named("SegmentBase")
        .and_then(|sb| sb.attr("indexRange"))
        .and_then(parse_byte_range_pair);
    let _ = byte_range;

    Ok((
        None,
        vec![DashSegment {
            index: 0,
            number: 1,
            time: 0,
            duration: None,
            uri: rep_base.to_string(),
            byte_range: None,
        }],
    ))
}

fn resolve_node_base_url(node: &XmlNode, parent_base: &Url) -> DdmResult<Url> {
    if let Some(base_node) = node.child_named("BaseURL") {
        let raw = base_node.text.trim();
        if !raw.is_empty() {
            return if let Ok(abs) = Url::parse(raw) {
                Ok(abs)
            } else {
                Ok(parent_base.join(raw)?)
            };
        }
    }
    Ok(parent_base.clone())
}

fn resolve_relative_url(base: &Url, rel: &str) -> DdmResult<String> {
    let trimmed = rel.trim();
    if let Ok(abs) = Url::parse(trimmed) {
        return Ok(abs.to_string());
    }
    Ok(base.join(trimmed)?.to_string())
}

fn expand_dash_template(
    pattern: &str,
    rep_id: &str,
    bandwidth: u64,
    number: u64,
    time: u64,
) -> String {
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut rest = pattern;

    while let Some(dollar_idx) = rest.find('$') {
        out.push_str(&rest[..dollar_idx]);
        let after = &rest[dollar_idx + 1..];
        if let Some(close_idx) = after.find('$') {
            let token = &after[..close_idx];
            if token.is_empty() {
                out.push('$');
            } else if token == "RepresentationID" {
                out.push_str(rep_id);
            } else if let Some(width) = parse_format_tag(token, "Bandwidth") {
                out.push_str(&format_uint(bandwidth, width));
            } else if let Some(width) = parse_format_tag(token, "Number") {
                out.push_str(&format_uint(number, width));
            } else if let Some(width) = parse_format_tag(token, "Time") {
                out.push_str(&format_uint(time, width));
            } else {
                out.push('$');
                out.push_str(token);
                out.push('$');
            }
            rest = &after[close_idx + 1..];
        } else {
            out.push('$');
            out.push_str(after);
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn parse_format_tag(token: &str, name: &str) -> Option<usize> {
    if token == name {
        return Some(0);
    }
    let suffix = token.strip_prefix(name)?;
    let fmt = suffix.strip_prefix('%')?;
    let digits = fmt.strip_suffix('d')?;
    digits.parse::<usize>().ok()
}

fn format_uint(val: u64, width: usize) -> String {
    if width > 0 {
        format!("{val:0width$}")
    } else {
        val.to_string()
    }
}

fn infer_track_kind(
    content_type: Option<&str>,
    mime_type: Option<&str>,
    codecs: Option<&str>,
    width: Option<u32>,
    height: Option<u32>,
) -> MediaTrackKind {
    if let Some(ct) = content_type {
        match ct.trim().to_ascii_lowercase().as_str() {
            "video" => return MediaTrackKind::Video,
            "audio" => return MediaTrackKind::Audio,
            "text" | "subtitles" => return MediaTrackKind::Subtitles,
            _ => {}
        }
    }
    if let Some(mime) = mime_type {
        let lower = mime.to_ascii_lowercase();
        if lower.starts_with("video/") {
            return MediaTrackKind::Video;
        }
        if lower.starts_with("audio/") {
            return MediaTrackKind::Audio;
        }
        if lower.starts_with("text/") || lower.contains("ttml") || lower.contains("vtt") {
            return MediaTrackKind::Subtitles;
        }
    }
    if width.is_some() || height.is_some() {
        return MediaTrackKind::Video;
    }
    if let Some(c) = codecs {
        let lower = c.to_ascii_lowercase();
        if lower.contains("mp4a") || lower.contains("opus") || lower.contains("ac-3") {
            return MediaTrackKind::Audio;
        }
    }
    MediaTrackKind::Video
}

fn parse_byte_range_pair(raw: &str) -> Option<(u64, u64)> {
    let (a, b) = raw.trim().split_once('-')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

fn sanitize_id(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Parses an ISO 8601 duration such as `PT1H2M3.5S` or `P0DT0H4M12.34S` into seconds.
pub fn parse_iso8601_duration(raw: &str) -> Option<f64> {
    let s = raw.trim();
    let rest = s.strip_prefix('P')?;
    let (date_part, time_part) = match rest.split_once('T') {
        Some((d, t)) => (d, Some(t)),
        None => (rest, None),
    };

    let mut total_secs = 0.0_f64;
    if !date_part.is_empty() {
        let mut num = String::new();
        for ch in date_part.chars() {
            if ch.is_ascii_digit() || ch == '.' {
                num.push(ch);
            } else {
                let val: f64 = num.parse().ok()?;
                num.clear();
                match ch {
                    'Y' => total_secs += val * 31_536_000.0,
                    'M' => total_secs += val * 2_592_000.0,
                    'W' => total_secs += val * 604_800.0,
                    'D' => total_secs += val * 86_400.0,
                    _ => return None,
                }
            }
        }
    }

    if let Some(tp) = time_part {
        let mut num = String::new();
        for ch in tp.chars() {
            if ch.is_ascii_digit() || ch == '.' {
                num.push(ch);
            } else {
                let val: f64 = num.parse().ok()?;
                num.clear();
                match ch {
                    'H' => total_secs += val * 3600.0,
                    'M' => total_secs += val * 60.0,
                    'S' => total_secs += val,
                    _ => return None,
                }
            }
        }
    }

    Some(total_secs)
}

// ---------------------------------------------------------------------------
// Lightweight pure-Rust XML DOM parser (for MPEG-DASH .mpd manifests)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct XmlNode {
    name: String,
    attrs: HashMap<String, String>,
    text: String,
    children: Vec<XmlNode>,
}

impl XmlNode {
    fn local_name(&self) -> &str {
        self.name
            .rsplit_once(':')
            .map(|(_, local)| local)
            .unwrap_or(&self.name)
    }

    fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.get(key).map(String::as_str)
    }

    fn child_named(&self, local_name: &str) -> Option<&XmlNode> {
        self.children.iter().find(|c| c.local_name() == local_name)
    }

    fn children_named(&self, local_name: &str) -> Vec<&XmlNode> {
        self.children
            .iter()
            .filter(|c| c.local_name() == local_name)
            .collect()
    }
}

struct XmlCursor<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> XmlCursor<'a> {
    fn new(src: &'a str) -> Self {
        let trimmed = src.strip_prefix('\u{feff}').unwrap_or(src);
        Self {
            src: trimmed,
            pos: 0,
        }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn starts_with(&self, pat: &str) -> bool {
        self.rest().starts_with(pat)
    }

    fn skip_misc(&mut self) -> DdmResult<()> {
        loop {
            self.skip_ws();
            if self.starts_with("<?") {
                let end = self.rest().find("?>").ok_or_else(|| {
                    DdmError::MediaError("unterminated XML processing instruction".to_string())
                })?;
                self.pos += end + 2;
            } else if self.starts_with("<!--") {
                let end = self.rest().find("-->").ok_or_else(|| {
                    DdmError::MediaError("unterminated XML comment".to_string())
                })?;
                self.pos += end + 3;
            } else if self.starts_with("<!DOCTYPE") {
                let end = self.rest().find('>').ok_or_else(|| {
                    DdmError::MediaError("unterminated DOCTYPE".to_string())
                })?;
                self.pos += end + 1;
            } else {
                break;
            }
        }
        Ok(())
    }

    fn read_name(&mut self) -> DdmResult<String> {
        let start = self.pos;
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_alphanumeric() || ch == '_' || ch == '-' || ch == ':' || ch == '.' {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(DdmError::MediaError(
                "expected XML identifier".to_string(),
            ));
        }
        Ok(self.src[start..self.pos].to_string())
    }

    fn parse_element(&mut self) -> DdmResult<XmlNode> {
        if !self.starts_with("<") {
            return Err(DdmError::MediaError("expected '<' starting XML element".to_string()));
        }
        self.pos += 1;
        let name = self.read_name()?;
        let mut attrs = HashMap::new();

        loop {
            self.skip_ws();
            if self.starts_with("/>") {
                self.pos += 2;
                return Ok(XmlNode {
                    name,
                    attrs,
                    text: String::new(),
                    children: Vec::new(),
                });
            }
            if self.starts_with(">") {
                self.pos += 1;
                break;
            }
            let attr_name = self.read_name()?;
            self.skip_ws();
            if !self.starts_with("=") {
                return Err(DdmError::MediaError(format!(
                    "expected '=' after XML attribute '{attr_name}'"
                )));
            }
            self.pos += 1;
            self.skip_ws();
            let quote = self.rest().chars().next().ok_or_else(|| {
                DdmError::MediaError(format!("missing quote for attribute '{attr_name}'"))
            })?;
            if quote != '"' && quote != '\'' {
                return Err(DdmError::MediaError(format!(
                    "expected quoted attribute value for '{attr_name}'"
                )));
            }
            self.pos += 1;
            let val_start = self.pos;
            let end_rel = self.rest().find(quote).ok_or_else(|| {
                DdmError::MediaError(format!("unterminated attribute value for '{attr_name}'"))
            })?;
            let raw_val = &self.src[val_start..val_start + end_rel];
            self.pos += end_rel + 1;
            attrs.insert(attr_name, decode_xml_entities(raw_val));
        }

        let mut text = String::new();
        let mut children = Vec::new();

        loop {
            if self.rest().is_empty() {
                return Err(DdmError::MediaError(format!(
                    "unexpected EOF inside <{name}>"
                )));
            }
            if self.starts_with("<!--") {
                let end = self.rest().find("-->").ok_or_else(|| {
                    DdmError::MediaError("unterminated XML comment".to_string())
                })?;
                self.pos += end + 3;
                continue;
            }
            if self.starts_with("<![CDATA[") {
                let end = self.rest().find("]]>").ok_or_else(|| {
                    DdmError::MediaError("unterminated XML CDATA".to_string())
                })?;
                text.push_str(&self.rest()[9..end]);
                self.pos += end + 3;
                continue;
            }
            if self.starts_with("</") {
                self.pos += 2;
                let close_name = self.read_name()?;
                self.skip_ws();
                if !self.starts_with(">") {
                    return Err(DdmError::MediaError(format!(
                        "expected '>' closing </{close_name}>"
                    )));
                }
                self.pos += 1;
                if close_name != name {
                    return Err(DdmError::MediaError(format!(
                        "mismatched XML closing tag: expected </{name}>, got </{close_name}>"
                    )));
                }
                break;
            }
            if self.starts_with("<") {
                children.push(self.parse_element()?);
            } else {
                let next_lt = self.rest().find('<').unwrap_or(self.rest().len());
                let raw_text = &self.rest()[..next_lt];
                text.push_str(&decode_xml_entities(raw_text));
                self.pos += next_lt;
            }
        }

        Ok(XmlNode {
            name,
            attrs,
            text,
            children,
        })
    }
}

fn parse_xml(xml: &str) -> DdmResult<XmlNode> {
    let mut cursor = XmlCursor::new(xml);
    cursor.skip_misc()?;
    cursor.parse_element()
}

fn decode_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let entity = &after[..semi];
            match entity {
                "amp" => out.push('&'),
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    if let Ok(code) = u32::from_str_radix(&entity[2..], 16) {
                        if let Some(ch) = char::from_u32(code) {
                            out.push(ch);
                        }
                    }
                }
                _ if entity.starts_with('#') => {
                    if let Ok(code) = entity[1..].parse::<u32>() {
                        if let Some(ch) = char::from_u32(code) {
                            out.push(ch);
                        }
                    }
                }
                _ => {
                    out.push('&');
                    out.push_str(entity);
                    out.push(';');
                }
            }
            rest = &after[semi + 1..];
        } else {
            out.push('&');
            out.push_str(after);
            return out;
        }
    }
    out.push_str(rest);
    out
}
