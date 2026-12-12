//! Execution handlers for all `ddm` CLI subcommands.

use crate::cli::{CliArgs, CliCommand};
use crate::progress::{
    format_bytes, format_hls_progress_line, format_progress_line, format_speed, ProgressPrinter,
};
use anyhow::{bail, Context, Result};
use ddm_core::engine::DownloadEngine;
use ddm_core::grabber::{GrabbedFile, GrabberConfig, SiteGrabber};
use ddm_core::media::{concat_hls_fmp4, concat_hls_segments};
use ddm_core::protocols::detect_protocol;
use ddm_core::protocols::hls::{
    download_hls_url, inspect_hls, HlsDownloadConfig, HlsRequestConfig,
};
use ddm_core::queue::{
    expand_wildcard_entries, parse_ef2, parse_txt_urls, BatchEntry,
};
use ddm_core::{ChecksumAlgo, Database, DownloadEvent, DownloadStatus, NewDownloadRequest, Protocol};
use ddm_ipc::{IpcClient, IpcRequest, IpcResponse};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use url::Url;
use uuid::Uuid;

/// Returns the default SQLite database path for CLI invocations.
pub fn default_db_path() -> PathBuf {
    dirs::data_local_dir()
        .or_else(dirs::data_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("ddm")
        .join("ddm.db")
}

fn open_db(db_path: Option<&Path>) -> Result<Arc<Database>> {
    let path = db_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_db_path);
    Ok(Arc::new(Database::open(path)?))
}

pub async fn execute(args: CliArgs) -> Result<()> {
    match args.command {
        CliCommand::Help => {
            crate::cli::print_help();
            Ok(())
        }
        CliCommand::Version => {
            println!("ddm {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        CliCommand::Download {
            url,
            output_dir,
            filename,
            connections,
            limit_kbps,
            referer,
            cookie,
            user_agent,
            headers,
            checksum,
        } => {
            run_download(
                args.db_path.as_deref(),
                url,
                output_dir,
                filename,
                connections,
                limit_kbps,
                referer,
                cookie,
                user_agent,
                headers,
                checksum,
            )
            .await
        }
        CliCommand::Probe {
            url,
            referer,
            cookie,
            user_agent,
            headers,
        } => run_probe(args.db_path.as_deref(), url, referer, cookie, user_agent, headers).await,
        CliCommand::Batch {
            source,
            output_dir,
            connections,
            limit_kbps,
        } => {
            run_batch(
                args.db_path.as_deref(),
                source,
                output_dir,
                connections,
                limit_kbps,
            )
            .await
        }
        CliCommand::Grab {
            url,
            depth,
            extensions,
            output_dir,
            download,
            same_domain,
            max_files,
        } => {
            run_grab(
                args.db_path.as_deref(),
                url,
                depth,
                extensions,
                output_dir,
                download,
                same_domain,
                max_files,
            )
            .await
        }
        CliCommand::Hls {
            url,
            output_file,
            concurrency,
            quality,
            list_only,
            referer,
            cookie,
            user_agent,
            headers,
        } => {
            run_hls(
                args.db_path.as_deref(),
                url,
                output_file,
                concurrency,
                quality,
                list_only,
                referer,
                cookie,
                user_agent,
                headers,
            )
            .await
        }
        CliCommand::List { status, limit } => run_list(args.db_path.as_deref(), status, limit),
        CliCommand::Status => run_status(args.db_path.as_deref()).await,
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_download(
    db_path: Option<&Path>,
    url: String,
    output_dir: Option<PathBuf>,
    filename: Option<String>,
    connections: Option<u16>,
    limit_kbps: Option<u64>,
    referer: Option<String>,
    cookie: Option<String>,
    user_agent: Option<String>,
    headers: HashMap<String, String>,
    checksum: Option<(ChecksumAlgo, String)>,
) -> Result<()> {
    let db = open_db(db_path)?;
    let engine = DownloadEngine::new(db);
    let mut rx = engine.subscribe();

    let mut req = NewDownloadRequest::new(url);
    req.destination_dir = output_dir;
    req.filename = filename;
    req.max_segments = connections;
    req.speed_limit_bps = limit_kbps.map(|k| k.saturating_mul(1024));
    req.referer = referer;
    req.cookies = cookie;
    req.user_agent = user_agent;
    req.headers = headers;
    if let Some((algo, hex)) = checksum {
        req.checksum_algo = Some(algo);
        req.expected_checksum = Some(hex);
    }

    let task = engine.add_download(req).await?;
    println!(
        "Started [{}] -> {}",
        task.id,
        task.destination_dir.join(&task.filename).display()
    );

    let result = wait_for_tasks(&engine, &mut rx, HashMap::from([(task.id, task.filename)])).await;
    engine.shutdown().await;
    result
}

async fn run_probe(
    db_path: Option<&Path>,
    url: String,
    referer: Option<String>,
    cookie: Option<String>,
    user_agent: Option<String>,
    headers: HashMap<String, String>,
) -> Result<()> {
    let protocol = detect_protocol(&url, None);
    if protocol == Protocol::Hls {
        let mut req_cfg = HlsRequestConfig::default();
        req_cfg.referer = referer;
        req_cfg.cookies = cookie;
        req_cfg.user_agent = user_agent;
        req_cfg.headers = headers;
        let info = inspect_hls(&url, &req_cfg).await?;
        println!("Protocol     : HLS");
        println!("Manifest URL : {}", info.manifest_url);
        println!("Live Stream  : {}", if info.is_live { "yes" } else { "no" });
        if let Some(dur) = info.duration_secs {
            println!("Duration     : {dur}s");
        }
        println!("Variants ({}):", info.variants.len());
        for v in &info.variants {
            println!("  - {} -> {}", v.label, v.uri);
        }
        return Ok(());
    }

    let db = open_db(db_path)?;
    let engine = DownloadEngine::new(db);
    let probe = engine
        .probe_url_with_config(
            &url,
            &headers,
            cookie.as_deref(),
            referer.as_deref(),
            user_agent.as_deref(),
            None,
            None,
        )
        .await?;
    engine.shutdown().await;

    println!("URL          : {}", probe.url);
    println!("Final URL    : {}", probe.final_url);
    println!("Filename     : {}", probe.filename);
    println!(
        "Size         : {}",
        probe
            .total_size
            .map(|s| format!("{} ({s} bytes)", format_bytes(s)))
            .unwrap_or_else(|| "unknown".to_string())
    );
    println!(
        "Resumable    : {}",
        if probe.supports_range { "yes (Accept-Ranges)" } else { "no" }
    );
    println!(
        "MIME Type    : {}",
        probe.mime_type.as_deref().unwrap_or("unknown")
    );
    if let Some(etag) = &probe.etag {
        println!("ETag         : {etag}");
    }
    if let Some(lm) = &probe.last_modified {
        println!("Last-Modified: {lm}");
    }

    Ok(())
}

async fn run_batch(
    db_path: Option<&Path>,
    source: String,
    output_dir: Option<PathBuf>,
    connections: Option<u16>,
    limit_kbps: Option<u64>,
) -> Result<()> {
    let entries = load_batch_entries(&source)?;
    if entries.is_empty() {
        println!("No download URLs found in '{source}'.");
        return Ok(());
    }

    println!("Loaded {} batch URL(s) from '{source}'.", entries.len());

    let db = open_db(db_path)?;
    let engine = DownloadEngine::new(db);
    let mut rx = engine.subscribe();

    let mut tracked = HashMap::with_capacity(entries.len());
    for entry in entries {
        let mut req = entry.into_request(true);
        if let Some(dir) = &output_dir {
            req.destination_dir = Some(dir.clone());
        }
        if let Some(n) = connections {
            req.max_segments = Some(n);
        }
        if let Some(kbps) = limit_kbps {
            req.speed_limit_bps = Some(kbps.saturating_mul(1024));
        }

        let task = engine.add_download(req).await?;
        println!("  + [{}] {}", task.id, task.filename);
        tracked.insert(task.id, task.filename);
    }

    let result = wait_for_tasks(&engine, &mut rx, tracked).await;
    engine.shutdown().await;
    result
}

fn load_batch_entries(source: &str) -> Result<Vec<BatchEntry>> {
    let path = Path::new(source);
    if path.is_file() {
        let content = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read batch file {}", path.display()))?;
        let is_ef2 = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("ef2"));
        return Ok(if is_ef2 {
            parse_ef2(&content)?
        } else {
            parse_txt_urls(&content)?
        });
    }

    Ok(expand_wildcard_entries(source)?)
}

#[allow(clippy::too_many_arguments)]
async fn run_grab(
    db_path: Option<&Path>,
    url: String,
    depth: u8,
    extensions: Vec<String>,
    output_dir: Option<PathBuf>,
    download: bool,
    same_domain: bool,
    max_files: usize,
) -> Result<()> {
    let mut config = GrabberConfig::new(url);
    config.max_depth = depth;
    config.allowed_extensions = extensions;
    config.same_domain_only = same_domain;
    config.max_files = max_files;

    let grabber = SiteGrabber::new(config.clone());
    let (tx, mut rx) = mpsc::channel::<GrabbedFile>(128);
    let cancel = CancellationToken::new();

    let crawl_cancel = cancel.clone();
    let crawl_handle = tokio::spawn(async move { grabber.crawl(tx, crawl_cancel).await });

    let mut discovered = Vec::new();
    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);

    loop {
        tokio::select! {
            _ = &mut ctrl_c => {
                cancel.cancel();
                break;
            }
            maybe_file = rx.recv() => {
                match maybe_file {
                    Some(file) => {
                        let size = file
                            .size_bytes
                            .map(format_bytes)
                            .unwrap_or_else(|| "?".to_string());
                        println!("[d{}] {} ({})", file.depth, file.url, size);
                        discovered.push(file);
                    }
                    None => break,
                }
            }
        }
    }

    let stats = crawl_handle
        .await
        .context("site grabber task panicked")??;
    println!(
        "Crawl finished: pages={}, files={}, seen={}, errors={}, cancelled={}",
        stats.pages_crawled, stats.files_emitted, stats.urls_seen, stats.errors, stats.cancelled
    );

    if download && !discovered.is_empty() {
        let db = open_db(db_path)?;
        let engine = DownloadEngine::new(db);
        let mut ev_rx = engine.subscribe();
        let mut tracked = HashMap::new();

        for file in &discovered {
            let req = file.to_download_request(&config, output_dir.as_deref(), None);
            let task = engine.add_download(req).await?;
            tracked.insert(task.id, task.filename);
        }

        let res = wait_for_tasks(&engine, &mut ev_rx, tracked).await;
        engine.shutdown().await;
        res?;
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_hls(
    db_path: Option<&Path>,
    url: String,
    output_file: Option<PathBuf>,
    concurrency: usize,
    quality: Option<String>,
    list_only: bool,
    referer: Option<String>,
    cookie: Option<String>,
    user_agent: Option<String>,
    headers: HashMap<String, String>,
) -> Result<()> {
    let settings = open_db(db_path).and_then(|db| Ok(db.get_settings()?))?;
    let req_cfg = HlsRequestConfig {
        headers,
        user_agent: user_agent.or_else(|| Some(settings.user_agent.clone())),
        cookies: cookie,
        referer,
        timeout: std::time::Duration::from_secs(settings.connect_timeout_secs.max(10)),
    };

    let info = inspect_hls(&url, &req_cfg).await?;
    if list_only {
        println!("HLS Stream: {} (live={})", info.manifest_url, info.is_live);
        for (idx, v) in info.variants.iter().enumerate() {
            println!("  [{idx}] {} -> {}", v.label, v.uri);
        }
        for a in &info.audio_tracks {
            println!("  [audio] {} -> {}", a.label, a.uri);
        }
        return Ok(());
    }

    let selected_variant = select_hls_variant(&info.variants, quality.as_deref());
    let variant_uri = selected_variant.map(|v| v.uri.as_str());
    let label = selected_variant
        .map(|v| v.label.clone())
        .unwrap_or_else(|| "HLS stream".to_string());

    let out_path = output_file.unwrap_or_else(|| default_hls_output_path(&url, &settings.default_download_dir));
    let temp_dir = settings
        .temp_dir
        .join(format!("hls-{}", Uuid::new_v4().simple()));

    println!("Downloading HLS ({label}) -> {}", out_path.display());

    let printer = Arc::new(Mutex::new(ProgressPrinter::new()));
    let printer_cb = Arc::clone(&printer);
    let label_cb = label.clone();

    let mut dl_cfg = HlsDownloadConfig::new(&temp_dir);
    dl_cfg.concurrency = concurrency;
    dl_cfg.request = req_cfg;
    dl_cfg.progress_callback = Some(Arc::new(move |prog| {
        let line = format_hls_progress_line(&prog, &label_cb);
        printer_cb.lock().expect("printer mutex poisoned").update(&line);
    }));

    let cancel = CancellationToken::new();
    let cancel_sig = cancel.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            cancel_sig.cancel();
        }
    });

    let dl_res = download_hls_url(&url, variant_uri, &dl_cfg, cancel).await;
    printer.lock().expect("printer mutex poisoned").finish();
    let dl_res = dl_res?;

    println!(
        "Downloaded {} segment(s) ({}), muxing with FFmpeg...",
        dl_res.segment_paths.len(),
        format_bytes(dl_res.total_bytes)
    );

    let ffmpeg = settings.ffmpeg_path.as_deref();
    if let Some(init_path) = dl_res.init_segment_paths.first() {
        concat_hls_fmp4(ffmpeg, init_path, &dl_res.segment_paths, &out_path).await?;
    } else {
        concat_hls_segments(ffmpeg, &dl_res.segment_paths, &out_path).await?;
    }

    let _ = tokio::fs::remove_dir_all(&temp_dir).await;
    println!("Saved HLS output to {}", out_path.display());
    Ok(())
}

fn select_hls_variant<'a>(
    variants: &'a [ddm_core::protocols::MediaVariant],
    quality: Option<&str>,
) -> Option<&'a ddm_core::protocols::MediaVariant> {
    let q = quality?.trim().to_ascii_lowercase();
    if q.is_empty() || q == "best" {
        return variants.first();
    }
    let digits: String = q.chars().take_while(|c| c.is_ascii_digit()).collect();
    if let Ok(target_h) = digits.parse::<u32>() {
        if let Some(exact) = variants.iter().find(|v| v.height == Some(target_h)) {
            return Some(exact);
        }
    }
    variants
        .iter()
        .find(|v| v.label.to_ascii_lowercase().contains(&q))
        .or_else(|| variants.first())
}

fn default_hls_output_path(url: &str, download_dir: &Path) -> PathBuf {
    let stem = Url::parse(url)
        .ok()
        .and_then(|u| {
            u.path_segments()
                .and_then(|mut s| s.next_back().map(ToString::to_string))
        })
        .map(|s| s.trim_end_matches(".m3u8").trim_end_matches(".m3u").to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "hls_video".to_string());
    download_dir.join(format!("{stem}.mp4"))
}

fn run_list(
    db_path: Option<&Path>,
    status: Option<DownloadStatus>,
    limit: usize,
) -> Result<()> {
    let db = open_db(db_path)?;
    let tasks = db.list_downloads(status, None, None)?;
    if tasks.is_empty() {
        println!("No downloads found.");
        return Ok(());
    }

    println!(
        "{:<36}  {:<11}  {:>10}  {:>10}  {}",
        "ID", "STATUS", "DONE", "TOTAL", "FILENAME"
    );
    for task in tasks.into_iter().take(limit) {
        let total = task
            .total_bytes
            .map(format_bytes)
            .unwrap_or_else(|| "?".to_string());
        println!(
            "{:<36}  {:<11}  {:>10}  {:>10}  {}",
            task.id,
            task.status.as_str(),
            format_bytes(task.downloaded_bytes),
            total,
            task.filename
        );
    }
    Ok(())
}

async fn run_status(db_path: Option<&Path>) -> Result<()> {
    let client = IpcClient::new().with_timeout(std::time::Duration::from_millis(600));
    match client.send_with_fallback(&IpcRequest::GetStatus).await {
        Ok(IpcResponse::Status {
            active_downloads,
            total_speed_bps,
            ..
        }) => {
            println!("Daemon/Desktop : online");
            println!("Live Active    : {active_downloads}");
            println!("Live Speed     : {}", format_speed(total_speed_bps));
        }
        _ => {
            println!("Daemon/Desktop : offline");
        }
    }

    let db = open_db(db_path)?;
    let tasks = db.list_downloads(None, None, None)?;
    let mut completed = 0usize;
    let mut active = 0usize;
    let mut paused = 0usize;
    let mut failed = 0usize;
    let mut other = 0usize;
    let mut total_downloaded = 0u64;

    for t in &tasks {
        total_downloaded = total_downloaded.saturating_add(t.downloaded_bytes);
        match t.status {
            DownloadStatus::Completed => completed += 1,
            DownloadStatus::Downloading | DownloadStatus::Connecting => active += 1,
            DownloadStatus::Paused => paused += 1,
            DownloadStatus::Failed => failed += 1,
            _ => other += 1,
        }
    }

    println!("Database Tasks : {}", tasks.len());
    println!("  Completed    : {completed}");
    println!("  Active       : {active}");
    println!("  Paused       : {paused}");
    println!("  Failed       : {failed}");
    println!("  Queued/Other : {other}");
    println!("Total Bytes    : {}", format_bytes(total_downloaded));
    Ok(())
}

async fn wait_for_tasks(
    engine: &DownloadEngine,
    rx: &mut tokio::sync::broadcast::Receiver<DownloadEvent>,
    names: HashMap<Uuid, String>,
) -> Result<()> {
    let mut pending: HashSet<Uuid> = names.keys().copied().collect();
    let mut failures: Vec<String> = Vec::new();
    let mut printer = ProgressPrinter::new();

    reconcile_completed_from_db(engine, &mut pending, &mut failures);

    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);

    while !pending.is_empty() {
        tokio::select! {
            _ = &mut ctrl_c => {
                printer.finish();
                println!("Interrupted — pausing active downloads and saving progress...");
                engine.shutdown().await;
                bail!("cancelled by user");
            }
            ev = rx.recv() => {
                match ev {
                    Ok(DownloadEvent::Progress(snap)) if pending.contains(&snap.task_id) => {
                        let name = names.get(&snap.task_id).map(String::as_str).unwrap_or("download");
                        printer.update(&format_progress_line(&snap, name));
                    }
                    Ok(DownloadEvent::TaskCompleted { task_id, output_path, total_bytes }) if pending.remove(&task_id) => {
                        printer.finish();
                        println!("Completed [{}]: {} ({})", task_id, output_path.display(), format_bytes(total_bytes));
                    }
                    Ok(DownloadEvent::TaskFailed { task_id, error, retryable }) if !retryable && pending.remove(&task_id) => {
                        printer.finish();
                        eprintln!("Failed [{}]: {error}", task_id);
                        failures.push(format!("{task_id}: {error}"));
                    }
                    Ok(DownloadEvent::StatusChanged { task_id, new_status, .. })
                        if pending.contains(&task_id)
                            && matches!(new_status, DownloadStatus::Failed | DownloadStatus::Cancelled) =>
                    {
                        if let Ok(Some(task)) = engine.database().get_download(task_id) {
                            if matches!(task.status, DownloadStatus::Failed | DownloadStatus::Cancelled) {
                                pending.remove(&task_id);
                                printer.finish();
                                let msg = task.error_message.unwrap_or_else(|| task.status.as_str().to_string());
                                eprintln!("Stopped [{}]: {msg}", task_id);
                                failures.push(format!("{task_id}: {msg}"));
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        printer.finish();
                        reconcile_completed_from_db(engine, &mut pending, &mut failures);
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }

    printer.finish();
    if !failures.is_empty() {
        bail!("{} download(s) failed: {}", failures.len(), failures.join("; "));
    }
    Ok(())
}

fn reconcile_completed_from_db(
    engine: &DownloadEngine,
    pending: &mut HashSet<Uuid>,
    failures: &mut Vec<String>,
) {
    let ids: Vec<Uuid> = pending.iter().copied().collect();
    for id in ids {
        if let Ok(Some(task)) = engine.database().get_download(id) {
            match task.status {
                DownloadStatus::Completed => {
                    pending.remove(&id);
                    println!(
                        "Completed [{}]: {} ({})",
                        id,
                        task.destination_dir.join(&task.filename).display(),
                        format_bytes(task.downloaded_bytes)
                    );
                }
                DownloadStatus::Failed | DownloadStatus::Cancelled => {
                    pending.remove(&id);
                    let msg = task
                        .error_message
                        .unwrap_or_else(|| task.status.as_str().to_string());
                    eprintln!("Stopped [{}]: {msg}", id);
                    failures.push(format!("{id}: {msg}"));
                }
                _ => {}
            }
        }
    }
}
