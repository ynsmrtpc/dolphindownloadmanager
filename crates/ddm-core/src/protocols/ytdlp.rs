//! `yt-dlp` process adapter for YouTube, Vimeo, TikTok, Twitch VODs, and similar sites.

use crate::engine::http_client::{
    is_internal_header, sanitize_header_value, sanitize_referer_value,
};
use crate::error::{DdmError, DdmResult};
use crate::media::find_ffmpeg;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use url::Url;

const PROGRESS_PREFIX: &str = "DDM_PROG ";
const PROGRESS_TEMPLATE: &str = "download:DDM_PROG %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s %(progress.speed)s %(progress.eta)s";

/// Live progress parsed from `yt-dlp`'s `--progress-template` stdout lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct YtdlpProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub speed_bps: u64,
    pub eta_seconds: Option<u64>,
}

pub type YtdlpProgressCallback = Arc<dyn Fn(YtdlpProgress) + Send + Sync>;

/// Searches `PATH` and standard Homebrew/system directories for the `yt-dlp` binary.
pub fn find_ytdlp() -> Option<PathBuf> {
    let bin_name = if cfg!(windows) {
        "yt-dlp.exe"
    } else {
        "yt-dlp"
    };

    if let Some(path_env) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let candidate = dir.join(bin_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let mut fallback_paths: Vec<PathBuf> = if cfg!(target_os = "macos") {
        vec![
            PathBuf::from("/opt/homebrew/bin/yt-dlp"),
            PathBuf::from("/usr/local/bin/yt-dlp"),
            PathBuf::from("/usr/bin/yt-dlp"),
        ]
    } else if cfg!(target_os = "windows") {
        vec![
            PathBuf::from(r"C:\yt-dlp\yt-dlp.exe"),
            PathBuf::from(r"C:\Program Files\yt-dlp\yt-dlp.exe"),
        ]
    } else {
        vec![
            PathBuf::from("/usr/bin/yt-dlp"),
            PathBuf::from("/usr/local/bin/yt-dlp"),
            PathBuf::from("/snap/bin/yt-dlp"),
        ]
    };

    if let Some(home) = dirs::home_dir() {
        fallback_paths.push(home.join(".local").join("bin").join(bin_name));
    }

    fallback_paths.into_iter().find(|p| p.is_file())
}

/// Returns `true` for URLs handled by `yt-dlp` (YouTube, Shorts, youtu.be, YouTube Music, Vimeo, TikTok, Twitch VODs).
pub fn is_ytdlp_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }

    let Some(host) = parsed.host_str().map(|h| h.to_ascii_lowercase()) else {
        return false;
    };
    let clean_host = host
        .strip_prefix("www.")
        .or_else(|| host.strip_prefix("m."))
        .unwrap_or(&host);
    let path = parsed.path().to_ascii_lowercase();

    match clean_host {
        "youtube.com" => {
            path == "/watch"
                || path.starts_with("/watch/")
                || path.starts_with("/shorts/")
                || path == "/shorts"
                || path.starts_with("/live/")
        }
        "music.youtube.com" => path == "/watch" || path.starts_with("/watch/"),
        "youtu.be" => path.trim_matches('/').len() > 1,
        "vimeo.com" | "player.vimeo.com" => {
            let trimmed = path.trim_matches('/');
            !trimmed.is_empty() && !trimmed.contains('.')
        }
        "tiktok.com" => path.trim_matches('/').len() > 1,
        "twitch.tv" => path.starts_with("/videos/") && path.len() > "/videos/".len(),
        _ => false,
    }
}

/// Returns `true` for YouTube / YouTube Music / youtu.be URLs.
pub fn is_youtube_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = parsed.host_str().map(|h| h.to_ascii_lowercase()) else {
        return false;
    };
    let clean_host = host
        .strip_prefix("www.")
        .or_else(|| host.strip_prefix("m."))
        .unwrap_or(&host);
    matches!(clean_host, "youtube.com" | "youtu.be" | "music.youtube.com")
}

/// Builds `yt-dlp` subtitle flags for non-audio YouTube downloads.
pub fn build_ytdlp_subtitle_args(
    url: &str,
    quality: Option<&str>,
    has_ffmpeg: bool,
) -> Vec<String> {
    let is_audio = quality.is_some_and(|q| q.trim().eq_ignore_ascii_case("audio"));
    if is_audio || !is_youtube_url(url) {
        return Vec::new();
    }
    let mut args = vec![
        "--write-subs".to_string(),
        "--write-auto-subs".to_string(),
        "--sub-langs".to_string(),
        "tr,en".to_string(),
    ];
    if has_ffmpeg {
        args.push("--embed-subs".to_string());
    }
    args
}

/// Builds `yt-dlp` format selection and container merge CLI arguments for `quality`.
pub fn build_ytdlp_format_args(quality: Option<&str>) -> Vec<String> {
    let normalized = quality.map(|q| q.trim().to_ascii_lowercase());
    match normalized.as_deref() {
        Some("audio") => vec![
            "-f".to_string(),
            "bestaudio[ext=m4a]/bestaudio/best".to_string(),
            "-x".to_string(),
            "--audio-format".to_string(),
            "m4a".to_string(),
        ],
        Some(q) if q != "best" && parse_height_cap(q).is_some() => {
            let height = parse_height_cap(q).unwrap();
            vec![
                "-f".to_string(),
                format!(
                    "bestvideo[height<={height}][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<={height}]+bestaudio/best[height<={height}]/best"
                ),
                "--merge-output-format".to_string(),
                "mp4".to_string(),
            ]
        }
        _ => vec![
            "-f".to_string(),
            "bestvideo[ext=mp4]+bestaudio[ext=m4a]/bestvideo+bestaudio/best".to_string(),
            "--merge-output-format".to_string(),
            "mp4".to_string(),
        ],
    }
}

fn parse_height_cap(q: &str) -> Option<u32> {
    let digits = q.strip_suffix('p').unwrap_or(q);
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok().filter(|&h| h > 0)
}

/// Parses a `DDM_PROG <downloaded> <total> <estimate> <speed> <eta>` stdout line from `yt-dlp`.
pub fn parse_ytdlp_progress_line(line: &str) -> Option<YtdlpProgress> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix(PROGRESS_PREFIX)?;
    let parts: Vec<&str> = rest.split_whitespace().collect();
    if parts.len() < 5 {
        return None;
    }

    let downloaded_bytes = parse_opt_u64(parts[0]).unwrap_or(0);
    let total_bytes = parse_opt_u64(parts[1]).or_else(|| parse_opt_u64(parts[2]));
    let speed_bps = parse_opt_u64(parts[3]).unwrap_or(0);
    let eta_seconds = parse_opt_u64(parts[4]);

    Some(YtdlpProgress {
        downloaded_bytes,
        total_bytes,
        speed_bps,
        eta_seconds,
    })
}

fn parse_opt_u64(raw: &str) -> Option<u64> {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("na") || t.eq_ignore_ascii_case("none") {
        return None;
    }
    if let Ok(v) = t.parse::<u64>() {
        return Some(v);
    }
    t.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|v| v.round() as u64)
}

/// Downloads a video or audio track via `yt-dlp`, streaming live progress and verifying output > 0 bytes.
pub async fn download_ytdlp(
    url: &str,
    output_path: &Path,
    quality: Option<&str>,
    cancel: CancellationToken,
    on_progress: Option<YtdlpProgressCallback>,
) -> DdmResult<u64> {
    download_ytdlp_with_options(
        url,
        output_path,
        quality,
        None,
        &HashMap::new(),
        None,
        None,
        None,
        cancel,
        on_progress,
    )
    .await
}

/// Extended `yt-dlp` downloader accepting custom `ffmpeg_path` and optional HTTP metadata.
#[allow(clippy::too_many_arguments)]
pub async fn download_ytdlp_with_options(
    url: &str,
    output_path: &Path,
    quality: Option<&str>,
    ffmpeg_path: Option<&Path>,
    headers: &HashMap<String, String>,
    user_agent: Option<&str>,
    referer: Option<&str>,
    cookies: Option<&str>,
    cancel: CancellationToken,
    on_progress: Option<YtdlpProgressCallback>,
) -> DdmResult<u64> {
    if cancel.is_cancelled() {
        return Err(DdmError::Cancelled);
    }

    let ytdlp_bin = find_ytdlp().ok_or_else(|| {
        DdmError::MediaError(
            "yt-dlp binary not found in PATH or /opt/homebrew/bin; install yt-dlp (`brew install yt-dlp`)"
                .to_string(),
        )
    })?;

    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }
    }

    let mut cmd = Command::new(&ytdlp_bin);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let ffmpeg_bin = find_ffmpeg(ffmpeg_path);
    if let Some(ref bin) = ffmpeg_bin {
        let loc = bin.parent().unwrap_or(bin);
        cmd.arg("--ffmpeg-location").arg(loc);
    }

    cmd.arg("--no-playlist")
        .arg("--newline")
        .arg("--no-warnings")
        .arg("--progress-template")
        .arg(PROGRESS_TEMPLATE);

    for arg in build_ytdlp_format_args(quality) {
        cmd.arg(arg);
    }
    for arg in build_ytdlp_subtitle_args(url, quality, ffmpeg_bin.is_some()) {
        cmd.arg(arg);
    }

    if let Some(ua) = user_agent
        .map(sanitize_header_value)
        .filter(|s| !s.is_empty())
    {
        cmd.arg("--user-agent").arg(ua);
    }
    if let Some(ref_val) = referer
        .and_then(sanitize_referer_value)
        .and_then(|v| v.to_str().ok().map(ToString::to_string))
    {
        cmd.arg("--add-header").arg(format!("Referer:{ref_val}"));
    }
    if let Some(cookie_val) = cookies
        .map(sanitize_header_value)
        .filter(|s| !s.is_empty())
    {
        cmd.arg("--add-header").arg(format!("Cookie:{cookie_val}"));
    }
    for (k, v) in headers {
        let trimmed_k = k.trim();
        let lower = trimmed_k.to_ascii_lowercase();
        if is_internal_header(trimmed_k) || lower == "host" || lower == "content-length" {
            continue;
        }
        if lower == "referer" {
            if let Some(ref_val) = sanitize_referer_value(v)
                .and_then(|hv| hv.to_str().ok().map(ToString::to_string))
            {
                cmd.arg("--add-header").arg(format!("Referer:{ref_val}"));
            }
            continue;
        }
        let clean_v = sanitize_header_value(v);
        if clean_v.is_empty() && !v.trim().is_empty() {
            continue;
        }
        cmd.arg("--add-header").arg(format!("{trimmed_k}:{clean_v}"));
    }

    // Escape `%` in output_path so yt-dlp does not interpret literal `%` characters as template tokens.
    let escaped_output = output_path.to_string_lossy().replace('%', "%%");
    cmd.arg("-o").arg(escaped_output).arg(url.trim());

    let mut child = cmd
        .spawn()
        .map_err(|e| DdmError::MediaError(format!("failed to spawn yt-dlp: {e}")))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| DdmError::MediaError("failed to capture yt-dlp stdout".to_string()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| DdmError::MediaError("failed to capture yt-dlp stderr".to_string()))?;

    let stderr_task = tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        let mut collected = Vec::new();
        while let Ok(Some(line)) = lines.next_line().await {
            let trimmed = line.trim().to_string();
            if !trimmed.is_empty() {
                collected.push(trimmed);
                if collected.len() > 20 {
                    collected.remove(0);
                }
            }
        }
        collected
    });

    let mut stdout_lines = BufReader::new(stdout).lines();
    let mut base_offset_bytes = 0u64;
    let mut prev_stream_bytes = 0u64;

    loop {
        let next = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                stderr_task.abort();
                cleanup_partial_ytdlp_files(output_path).await;
                return Err(DdmError::Cancelled);
            }
            line = stdout_lines.next_line() => line,
        };

        match next {
            Ok(Some(line)) => {
                if let Some(mut prog) = parse_ytdlp_progress_line(&line) {
                    // Roll completed stream bytes into base_offset when yt-dlp moves from video -> audio stream.
                    if prog.downloaded_bytes < prev_stream_bytes && prev_stream_bytes > 0 {
                        base_offset_bytes = base_offset_bytes.saturating_add(prev_stream_bytes);
                    }
                    prev_stream_bytes = prog.downloaded_bytes;
                    prog.downloaded_bytes = base_offset_bytes.saturating_add(prog.downloaded_bytes);
                    prog.total_bytes = prog
                        .total_bytes
                        .map(|t| base_offset_bytes.saturating_add(t));

                    if let Some(cb) = &on_progress {
                        cb(prog);
                    }
                }
            }
            Ok(None) => break,
            Err(e) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                stderr_task.abort();
                return Err(DdmError::MediaError(format!(
                    "error reading yt-dlp stdout: {e}"
                )));
            }
        }
    }

    let status = tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            stderr_task.abort();
            cleanup_partial_ytdlp_files(output_path).await;
            return Err(DdmError::Cancelled);
        }
        res = child.wait() => res.map_err(|e| DdmError::MediaError(format!("failed waiting for yt-dlp: {e}")))?,
    };

    let stderr_lines = stderr_task.await.unwrap_or_default();

    if !status.success() {
        cleanup_partial_ytdlp_files(output_path).await;
        let detail = stderr_lines
            .into_iter()
            .rev()
            .find(|l| !l.is_empty())
            .unwrap_or_else(|| format!("yt-dlp exited with status {status}"));
        return Err(DdmError::MediaError(detail));
    }

    let meta = tokio::fs::metadata(output_path).await.map_err(|_| {
        DdmError::MediaError(format!(
            "yt-dlp completed but output file was not found at '{}'",
            output_path.display()
        ))
    })?;

    if meta.len() == 0 {
        let _ = tokio::fs::remove_file(output_path).await;
        return Err(DdmError::MediaError(
            "yt-dlp produced an empty output file (0 bytes)".to_string(),
        ));
    }

    Ok(meta.len())
}

async fn cleanup_partial_ytdlp_files(output_path: &Path) {
    let part = PathBuf::from(format!("{}.part", output_path.display()));
    if part.exists() {
        let _ = tokio::fs::remove_file(&part).await;
    }
    let ytdl = PathBuf::from(format!("{}.ytdl", output_path.display()));
    if ytdl.exists() {
        let _ = tokio::fs::remove_file(&ytdl).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_supported_ytdlp_urls() {
        assert!(is_ytdlp_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ"));
        assert!(is_ytdlp_url("https://youtube.com/shorts/abc123XYZ"));
        assert!(is_ytdlp_url("https://youtu.be/dQw4w9WgXcQ"));
        assert!(is_ytdlp_url("https://music.youtube.com/watch?v=dQw4w9WgXcQ"));
        assert!(is_ytdlp_url("https://vimeo.com/123456789"));
        assert!(is_ytdlp_url("https://www.tiktok.com/@user/video/1234567890"));
        assert!(is_ytdlp_url("https://www.twitch.tv/videos/987654321"));

        assert!(!is_ytdlp_url("https://example.com/movie.mp4"));
        assert!(!is_ytdlp_url("https://cdn.example.com/sublist_2.txt"));
        assert!(!is_ytdlp_url("https://www.youtube.com/"));
        assert!(!is_ytdlp_url("https://www.twitch.tv/somechannel"));
        assert!(!is_ytdlp_url("ftp://example.com/file.zip"));
    }

    #[test]
    fn builds_format_args_for_all_qualities() {
        let audio = build_ytdlp_format_args(Some("audio"));
        assert!(audio.contains(&"-x".to_string()));
        assert!(audio.contains(&"m4a".to_string()));

        let hd = build_ytdlp_format_args(Some("720p"));
        assert!(hd.iter().any(|a| a.contains("height<=720")));
        assert!(hd.contains(&"mp4".to_string()));

        let fhd = build_ytdlp_format_args(Some("1080p"));
        assert!(fhd.iter().any(|a| a.contains("height<=1080")));

        let sd = build_ytdlp_format_args(Some("480p"));
        assert!(sd.iter().any(|a| a.contains("height<=480")));

        let best = build_ytdlp_format_args(Some("best"));
        assert!(best
            .iter()
            .any(|a| a == "bestvideo[ext=mp4]+bestaudio[ext=m4a]/bestvideo+bestaudio/best"));

        let default_args = build_ytdlp_format_args(None);
        assert_eq!(best, default_args);
    }

    #[test]
    fn parses_ddm_prog_lines() {
        let line1 = "DDM_PROG 1048576 10485760 NA 524288.5 18.2";
        let p1 = parse_ytdlp_progress_line(line1).expect("parse complete progress");
        assert_eq!(p1.downloaded_bytes, 1_048_576);
        assert_eq!(p1.total_bytes, Some(10_485_760));
        assert_eq!(p1.speed_bps, 524_289);
        assert_eq!(p1.eta_seconds, Some(18));

        let line2 = "  DDM_PROG 2048 NA 8192 None NA  ";
        let p2 = parse_ytdlp_progress_line(line2).expect("parse estimated total");
        assert_eq!(p2.downloaded_bytes, 2048);
        assert_eq!(p2.total_bytes, Some(8192));
        assert_eq!(p2.speed_bps, 0);
        assert_eq!(p2.eta_seconds, None);

        assert!(parse_ytdlp_progress_line("[download] 100% of 5.00MiB").is_none());
    }

    #[test]
    fn find_ytdlp_finds_installed_binary_if_present() {
        let found = find_ytdlp();
        if let Some(path) = found {
            assert!(path.is_file());
        }
    }

    #[test]
    fn builds_subtitle_args_for_non_audio_youtube_only() {
        let yt_args = build_ytdlp_subtitle_args(
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            Some("1080p"),
            true,
        );
        assert_eq!(
            yt_args,
            vec![
                "--write-subs",
                "--write-auto-subs",
                "--sub-langs",
                "tr,en",
                "--embed-subs",
            ]
        );

        let no_ffmpeg_args = build_ytdlp_subtitle_args(
            "https://youtu.be/dQw4w9WgXcQ",
            None,
            false,
        );
        assert_eq!(
            no_ffmpeg_args,
            vec![
                "--write-subs",
                "--write-auto-subs",
                "--sub-langs",
                "tr,en",
            ]
        );

        let audio_args = build_ytdlp_subtitle_args(
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            Some("audio"),
            true,
        );
        assert!(audio_args.is_empty());

        let vimeo_args = build_ytdlp_subtitle_args(
            "https://vimeo.com/123456789",
            Some("1080p"),
            true,
        );
        assert!(vimeo_args.is_empty());
    }
}
