//! Media remuxing, track muxing, audio extraction, and FFmpeg discovery utilities.

use crate::error::{DdmError, DdmResult};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// Target audio codec/container preset for [`extract_audio`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioFormat {
    Copy,
    Mp3,
    Aac,
    Flac,
    Opus,
    Wav,
}

impl AudioFormat {
    /// Infers an [`AudioFormat`] from a file extension or format string.
    pub fn from_name(name: &str) -> Self {
        match name.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
            "mp3" => Self::Mp3,
            "aac" | "m4a" => Self::Aac,
            "flac" => Self::Flac,
            "opus" | "ogg" => Self::Opus,
            "wav" => Self::Wav,
            _ => Self::Copy,
        }
    }
}

/// Searches for an `ffmpeg` executable in `custom_path`, `PATH`, and common platform directories.
pub fn find_ffmpeg(custom_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(custom) = custom_path {
        if custom.is_file() {
            return Some(custom.to_path_buf());
        }
        return None;
    }

    let bin_name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };

    if let Some(path_env) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let candidate = dir.join(bin_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let fallback_paths: &[&str] = if cfg!(target_os = "macos") {
        &[
            "/opt/homebrew/bin/ffmpeg",
            "/usr/local/bin/ffmpeg",
            "/opt/local/bin/ffmpeg",
            "/usr/bin/ffmpeg",
        ]
    } else if cfg!(target_os = "windows") {
        &[
            r"C:\ffmpeg\bin\ffmpeg.exe",
            r"C:\Program Files\ffmpeg\bin\ffmpeg.exe",
        ]
    } else {
        &[
            "/usr/bin/ffmpeg",
            "/usr/local/bin/ffmpeg",
            "/snap/bin/ffmpeg",
        ]
    };

    fallback_paths
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

/// Resolves an `ffmpeg` binary or returns a graceful [`DdmError::MediaError`] if not installed.
pub fn detect_ffmpeg(custom_path: Option<&Path>) -> DdmResult<PathBuf> {
    if let Some(custom) = custom_path {
        if custom.is_file() {
            return Ok(custom.to_path_buf());
        }
        return Err(DdmError::MediaError(format!(
            "configured ffmpeg binary not found at '{}'",
            custom.display()
        )));
    }

    find_ffmpeg(None).ok_or_else(|| {
        DdmError::MediaError(
            "ffmpeg binary not found in PATH or standard locations; install ffmpeg or set ffmpeg_path in settings"
                .to_string(),
        )
    })
}

/// Executes `ffmpeg -version` and returns the banner line.
pub async fn ffmpeg_version(ffmpeg_path: &Path) -> DdmResult<String> {
    let output = Command::new(ffmpeg_path)
        .arg("-version")
        .output()
        .await
        .map_err(|e| DdmError::MediaError(format!("failed to execute ffmpeg: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(DdmError::MediaError(format!(
            "ffmpeg -version failed: {}",
            stderr.trim()
        )));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(stdout.lines().next().unwrap_or("ffmpeg").trim().to_string())
}

/// Losslessly concatenates ordered HLS MPEG-TS segments into `output_path` using FFmpeg's concat demuxer.
pub async fn concat_hls_segments(
    ffmpeg_path: Option<&Path>,
    segment_paths: &[PathBuf],
    output_path: &Path,
) -> DdmResult<PathBuf> {
    if segment_paths.is_empty() {
        return Err(DdmError::InvalidInput(
            "cannot concatenate empty HLS segment list".to_string(),
        ));
    }

    let ffmpeg = detect_ffmpeg(ffmpeg_path)?;
    ensure_parent_dir(output_path).await?;

    let list_path = temp_sibling_path(output_path, "concat.txt");
    let mut list_content = String::new();
    for seg in segment_paths {
        let abs = canonical_or_abs(seg)?;
        let escaped = escape_concat_path(&abs);
        list_content.push_str(&format!("file '{escaped}'\n"));
    }

    tokio::fs::write(&list_path, list_content.as_bytes()).await?;

    let mut args = vec![
        "-y".to_string(),
        "-f".to_string(),
        "concat".to_string(),
        "-safe".to_string(),
        "0".to_string(),
        "-i".to_string(),
        list_path.to_string_lossy().into_owned(),
        "-c".to_string(),
        "copy".to_string(),
    ];
    if supports_faststart(output_path) {
        args.push("-movflags".to_string());
        args.push("+faststart".to_string());
    }
    args.push(output_path.to_string_lossy().into_owned());

    let res = run_ffmpeg(&ffmpeg, &args).await;
    let _ = tokio::fs::remove_file(&list_path).await;
    res?;

    Ok(output_path.to_path_buf())
}

/// Assembles fMP4 HLS segments (`#EXT-X-MAP` init + fragments) and remuxes losslessly to `output_path`.
pub async fn concat_hls_fmp4(
    ffmpeg_path: Option<&Path>,
    init_path: &Path,
    segment_paths: &[PathBuf],
    output_path: &Path,
) -> DdmResult<PathBuf> {
    if segment_paths.is_empty() {
        return Err(DdmError::InvalidInput(
            "cannot concatenate empty fMP4 segment list".to_string(),
        ));
    }

    let ffmpeg = detect_ffmpeg(ffmpeg_path)?;
    ensure_parent_dir(output_path).await?;

    let raw_fmp4 = temp_sibling_path(output_path, "raw.mp4");
    {
        let mut out = tokio::fs::File::create(&raw_fmp4).await?;
        let mut init_file = tokio::fs::File::open(init_path).await?;
        tokio::io::copy(&mut init_file, &mut out).await?;
        for seg in segment_paths {
            let mut seg_file = tokio::fs::File::open(seg).await?;
            tokio::io::copy(&mut seg_file, &mut out).await?;
        }
        out.flush().await?;
    }

    let res = remux_file(Some(&ffmpeg), &raw_fmp4, output_path).await;
    let _ = tokio::fs::remove_file(&raw_fmp4).await;
    res
}

/// Losslessly muxes separate video and audio track files into `output_path` (`-c copy`).
pub async fn mux_video_audio(
    ffmpeg_path: Option<&Path>,
    video_path: &Path,
    audio_path: &Path,
    output_path: &Path,
) -> DdmResult<PathBuf> {
    let ffmpeg = detect_ffmpeg(ffmpeg_path)?;
    ensure_parent_dir(output_path).await?;

    let mut args = vec![
        "-y".to_string(),
        "-i".to_string(),
        video_path.to_string_lossy().into_owned(),
        "-i".to_string(),
        audio_path.to_string_lossy().into_owned(),
        "-c".to_string(),
        "copy".to_string(),
    ];
    if supports_faststart(output_path) {
        args.push("-movflags".to_string());
        args.push("+faststart".to_string());
    }
    args.push(output_path.to_string_lossy().into_owned());

    run_ffmpeg(&ffmpeg, &args).await?;
    Ok(output_path.to_path_buf())
}

/// Extracts or transcodes the audio stream from `input_path` into `output_path`.
pub async fn extract_audio(
    ffmpeg_path: Option<&Path>,
    input_path: &Path,
    output_path: &Path,
    format: AudioFormat,
) -> DdmResult<PathBuf> {
    let ffmpeg = detect_ffmpeg(ffmpeg_path)?;
    ensure_parent_dir(output_path).await?;

    let mut args = vec![
        "-y".to_string(),
        "-i".to_string(),
        input_path.to_string_lossy().into_owned(),
        "-vn".to_string(),
    ];

    match format {
        AudioFormat::Copy => {
            args.extend(["-acodec".to_string(), "copy".to_string()]);
        }
        AudioFormat::Mp3 => {
            args.extend([
                "-c:a".to_string(),
                "libmp3lame".to_string(),
                "-q:a".to_string(),
                "2".to_string(),
            ]);
        }
        AudioFormat::Aac => {
            args.extend([
                "-c:a".to_string(),
                "aac".to_string(),
                "-b:a".to_string(),
                "192k".to_string(),
            ]);
        }
        AudioFormat::Flac => {
            args.extend(["-c:a".to_string(), "flac".to_string()]);
        }
        AudioFormat::Opus => {
            args.extend([
                "-c:a".to_string(),
                "libopus".to_string(),
                "-b:a".to_string(),
                "128k".to_string(),
            ]);
        }
        AudioFormat::Wav => {
            args.extend(["-c:a".to_string(), "pcm_s16le".to_string()]);
        }
    }

    args.push(output_path.to_string_lossy().into_owned());
    run_ffmpeg(&ffmpeg, &args).await?;
    Ok(output_path.to_path_buf())
}

/// Losslessly remuxes a media file into a target container (`-c copy`, adding `+faststart` for MP4/MOV).
pub async fn remux_file(
    ffmpeg_path: Option<&Path>,
    input_path: &Path,
    output_path: &Path,
) -> DdmResult<PathBuf> {
    let ffmpeg = detect_ffmpeg(ffmpeg_path)?;
    ensure_parent_dir(output_path).await?;

    let mut args = vec![
        "-y".to_string(),
        "-i".to_string(),
        input_path.to_string_lossy().into_owned(),
        "-c".to_string(),
        "copy".to_string(),
    ];
    if supports_faststart(output_path) {
        args.push("-movflags".to_string());
        args.push("+faststart".to_string());
    }
    args.push(output_path.to_string_lossy().into_owned());

    run_ffmpeg(&ffmpeg, &args).await?;
    Ok(output_path.to_path_buf())
}

/// Prepared local subtitle file ready for FFmpeg soft-embedding into an MP4 container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleFile {
    pub path: PathBuf,
    pub language: Option<String>,
    pub title: Option<String>,
}

/// Maps common ISO-639-1 codes, BCP-47 tags (e.g. `tr-TR`, `en_US`), or language names to ISO-639-2 codes.
pub fn iso639_2_language_code(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let primary = trimmed
        .split(['-', '_'])
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_ascii_lowercase();

    let mapped = match primary.as_str() {
        "tr" | "tur" | "turkish" | "türkçe" | "turkce" => Some("tur"),
        "en" | "eng" | "english" | "ingilizce" => Some("eng"),
        "de" | "deu" | "ger" | "german" | "deutsch" => Some("deu"),
        "fr" | "fra" | "fre" | "french" | "français" | "francais" => Some("fra"),
        "es" | "spa" | "spanish" | "español" | "espanol" => Some("spa"),
        "it" | "ita" | "italian" | "italiano" => Some("ita"),
        "pt" | "por" | "portuguese" | "português" | "portugues" => Some("por"),
        "ru" | "rus" | "russian" => Some("rus"),
        "ar" | "ara" | "arabic" => Some("ara"),
        "ja" | "jpn" | "japanese" => Some("jpn"),
        "ko" | "kor" | "korean" => Some("kor"),
        "zh" | "zho" | "chi" | "chinese" => Some("zho"),
        "nl" | "nld" | "dut" | "dutch" => Some("nld"),
        "pl" | "pol" | "polish" => Some("pol"),
        "uk" | "ukr" | "ukrainian" => Some("ukr"),
        "sv" | "swe" | "swedish" => Some("swe"),
        "no" | "nor" | "nb" | "nn" | "norwegian" => Some("nor"),
        "da" | "dan" | "danish" => Some("dan"),
        "fi" | "fin" | "finnish" => Some("fin"),
        "el" | "ell" | "gre" | "greek" => Some("ell"),
        "he" | "heb" | "iw" | "hebrew" => Some("heb"),
        "hi" | "hin" | "hindi" => Some("hin"),
        "id" | "ind" | "indonesian" => Some("ind"),
        "ms" | "msa" | "may" | "malay" => Some("msa"),
        "th" | "tha" | "thai" => Some("tha"),
        "vi" | "vie" | "vietnamese" => Some("vie"),
        "cs" | "ces" | "cze" | "czech" => Some("ces"),
        "ro" | "ron" | "rum" | "romanian" => Some("ron"),
        "hu" | "hun" | "hungarian" => Some("hun"),
        "bg" | "bul" | "bulgarian" => Some("bul"),
        "hr" | "hrv" | "croatian" => Some("hrv"),
        "sr" | "srp" | "serbian" => Some("srp"),
        "sk" | "slk" | "slo" | "slovak" => Some("slk"),
        "sl" | "slv" | "slovenian" => Some("slv"),
        "az" | "aze" | "azerbaijani" => Some("aze"),
        "fa" | "fas" | "per" | "persian" => Some("fas"),
        "ka" | "kat" | "geo" | "georgian" => Some("kat"),
        _ => None,
    };
    if let Some(code) = mapped {
        return Some(code.to_string());
    }
    if primary.len() == 3 && primary.chars().all(|c| c.is_ascii_alphabetic()) {
        return Some(primary);
    }
    None
}

/// Losslessly embeds soft subtitles (`mov_text`) into `input_mp4` using `output_mp4` as staging,
/// replacing `input_mp4` atomically only when FFmpeg succeeds and produces a non-empty file.
pub async fn embed_subtitles_into_mp4(
    input_mp4: &Path,
    subtitles: &[SubtitleFile],
    output_mp4: &Path,
) -> DdmResult<()> {
    embed_subtitles_into_mp4_with_ffmpeg(None, input_mp4, subtitles, output_mp4).await
}

/// Variant of [`embed_subtitles_into_mp4`] accepting an optional custom `ffmpeg_path`.
pub async fn embed_subtitles_into_mp4_with_ffmpeg(
    ffmpeg_path: Option<&Path>,
    input_mp4: &Path,
    subtitles: &[SubtitleFile],
    output_mp4: &Path,
) -> DdmResult<()> {
    if subtitles.is_empty() {
        return Ok(());
    }

    let ffmpeg = detect_ffmpeg(ffmpeg_path)?;
    let input_meta = tokio::fs::metadata(input_mp4).await.map_err(|e| {
        DdmError::MediaError(format!(
            "cannot read input mp4 '{}' for subtitle embedding: {e}",
            input_mp4.display()
        ))
    })?;
    if input_meta.len() == 0 {
        return Err(DdmError::MediaError(
            "cannot embed subtitles into an empty mp4 file".to_string(),
        ));
    }

    let staging_output = if output_mp4 == input_mp4 {
        temp_sibling_path(input_mp4, "sub_embed.mp4")
    } else {
        output_mp4.to_path_buf()
    };
    ensure_parent_dir(&staging_output).await?;

    let mut args = vec![
        "-y".to_string(),
        "-i".to_string(),
        input_mp4.to_string_lossy().into_owned(),
    ];
    for sub in subtitles {
        args.push("-i".to_string());
        args.push(sub.path.to_string_lossy().into_owned());
    }

    args.extend([
        "-map".to_string(),
        "0:v?".to_string(),
        "-map".to_string(),
        "0:a?".to_string(),
    ]);
    for idx in 0..subtitles.len() {
        args.push("-map".to_string());
        args.push(format!("{}:0", idx + 1));
    }

    args.extend([
        "-c:v".to_string(),
        "copy".to_string(),
        "-c:a".to_string(),
        "copy".to_string(),
        "-c:s".to_string(),
        "mov_text".to_string(),
    ]);

    for (idx, sub) in subtitles.iter().enumerate() {
        if let Some(lang) = sub.language.as_deref().and_then(iso639_2_language_code) {
            args.push(format!("-metadata:s:s:{idx}"));
            args.push(format!("language={lang}"));
        }
        let title = sub
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                sub.language
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            });
        if let Some(t) = title {
            args.push(format!("-metadata:s:s:{idx}"));
            args.push(format!("title={t}"));
        }
    }

    args.extend([
        "-movflags".to_string(),
        "+faststart".to_string(),
        "-f".to_string(),
        "mp4".to_string(),
        staging_output.to_string_lossy().into_owned(),
    ]);

    if let Err(err) = run_ffmpeg(&ffmpeg, &args).await {
        let _ = tokio::fs::remove_file(&staging_output).await;
        return Err(err);
    }

    let out_len = match tokio::fs::metadata(&staging_output).await {
        Ok(m) => m.len(),
        Err(err) => {
            let _ = tokio::fs::remove_file(&staging_output).await;
            return Err(DdmError::MediaError(format!(
                "ffmpeg subtitle embedding produced no output file: {err}"
            )));
        }
    };
    if out_len == 0 {
        let _ = tokio::fs::remove_file(&staging_output).await;
        return Err(DdmError::MediaError(
            "ffmpeg subtitle embedding produced a 0-byte output file".to_string(),
        ));
    }

    if let Err(err) = replace_file_atomically(&staging_output, input_mp4).await {
        let _ = tokio::fs::remove_file(&staging_output).await;
        return Err(err);
    }

    Ok(())
}

async fn replace_file_atomically(source: &Path, target: &Path) -> DdmResult<()> {
    match tokio::fs::rename(source, target).await {
        Ok(()) => Ok(()),
        Err(_) => {
            let sibling_tmp = temp_sibling_path(target, "sub_swap.mp4");
            tokio::fs::copy(source, &sibling_tmp).await?;
            if let Err(err) = tokio::fs::rename(&sibling_tmp, target).await {
                let _ = tokio::fs::remove_file(&sibling_tmp).await;
                return Err(DdmError::Io(err));
            }
            let _ = tokio::fs::remove_file(source).await;
            Ok(())
        }
    }
}

async fn run_ffmpeg(ffmpeg: &Path, args: &[String]) -> DdmResult<()> {
    let output = Command::new(ffmpeg)
        .args(args)
        .output()
        .await
        .map_err(|e| DdmError::MediaError(format!("failed to spawn ffmpeg: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: String = stderr
            .lines()
            .rev()
            .take(8)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        return Err(DdmError::MediaError(format!(
            "ffmpeg exited with status {}: {tail}",
            output.status
        )));
    }

    Ok(())
}

async fn ensure_parent_dir(path: &Path) -> DdmResult<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }
    }
    Ok(())
}

fn supports_faststart(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("mp4" | "m4v" | "mov" | "m4a")
    )
}

fn temp_sibling_path(output_path: &Path, suffix: &str) -> PathBuf {
    let parent = output_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = output_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("ddm_media");
    let id = uuid::Uuid::new_v4();
    parent.join(format!(".{stem}_{id}_{suffix}"))
}

fn canonical_or_abs(path: &Path) -> DdmResult<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

fn escape_concat_path(path: &Path) -> String {
    path.to_string_lossy().replace('\'', "'\\''")
}
