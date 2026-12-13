//! Tauri IPC commands bridging the React frontend to `ddm-core` and OS utilities.

use crate::background::{
    open_path, open_progress_window, reveal_in_folder, EVENT_DDM_EVENT, EVENT_GRABBER_DONE,
    EVENT_GRABBER_ITEM,
};
use crate::state::AppState;
use ddm_ipc::{BrowserDownloadPayload, NATIVE_HOST_ID};
use ddm_core::grabber::{GrabbedFile, GrabberConfig, SiteGrabber};
use ddm_core::io::{verify_checksum, PositionalFileWriter};
use ddm_core::protocols::detect_protocol;
use ddm_core::queue::{
    expand_wildcard_url, export_ef2, export_entries_json, export_txt_urls, import_entries_json,
    parse_ef2, parse_txt_urls, preview_wildcard_count, BatchEntry, QueueManager,
    DEFAULT_MAX_BATCH_URLS,
};
use ddm_core::{
    AppSettings, Category, ChecksumAlgo, DdmError, DownloadEvent, DownloadQueue, DownloadTask,
    NewDownloadRequest, Protocol,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};
use uuid::Uuid;

const BATCH_PREVIEW_SAMPLE_LIMIT: usize = 10;

/// Metadata returned by [`probe_url`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeInfoDto {
    pub url: String,
    pub final_url: String,
    pub filename: String,
    pub total_size: Option<u64>,
    pub supports_range: bool,
    pub content_type: Option<String>,
    pub protocol: Protocol,
    pub etag: Option<String>,
}

/// Preview count and sample URLs returned by [`preview_batch_wildcard`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchPreviewDto {
    pub total_count: usize,
    pub sample_urls: Vec<String>,
}

/// Runtime bridge and system capabilities returned by [`get_app_info`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfoDto {
    pub version: String,
    pub ipc_socket_path: String,
    pub http_bridge_addr: String,
    pub bridge_running: bool,
    pub ffmpeg_available: bool,
    pub os: String,
}

/// Browser native-messaging and extension folder status returned by [`get_browser_integration_status`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserIntegrationStatusDto {
    pub bridge_running: bool,
    pub http_bridge_addr: String,
    pub native_host_binary: Option<String>,
    pub installed_browsers: Vec<String>,
    pub extension_chrome_dir: Option<String>,
    pub extension_firefox_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GrabberItemPayload {
    pub job_id: String,
    pub file: GrabbedFile,
}

#[derive(Debug, Clone, Serialize)]
pub struct GrabberDonePayload {
    pub job_id: String,
    pub total_found: usize,
    pub error: Option<String>,
}

fn parse_uuid(id: &str) -> Result<Uuid, String> {
    Uuid::parse_str(id.trim()).map_err(|e| format!("invalid task id '{id}': {e}"))
}

// =============================================================================
// Downloads
// =============================================================================

#[tauri::command]
pub async fn list_downloads(state: State<'_, AppState>) -> Result<Vec<DownloadTask>, String> {
    list_downloads_impl(&state)
}

#[tauri::command]
pub async fn get_download(
    state: State<'_, AppState>,
    id: String,
) -> Result<DownloadTask, String> {
    get_download_impl(&state, &id)
}

#[tauri::command]
pub async fn probe_url(
    state: State<'_, AppState>,
    url: String,
    headers: Option<HashMap<String, String>>,
    cookies: Option<String>,
    referer: Option<String>,
) -> Result<ProbeInfoDto, String> {
    let hdrs = headers.unwrap_or_default();
    let probe = state
        .engine
        .probe_url_with_config(
            url.trim(),
            &hdrs,
            cookies.as_deref(),
            referer.as_deref(),
            None,
            None,
            None,
        )
        .await
        .map_err(|e| e.to_string())?;

    let protocol = detect_protocol(&probe.final_url, probe.mime_type.as_deref());
    Ok(ProbeInfoDto {
        url: probe.url,
        final_url: probe.final_url,
        filename: probe.filename,
        total_size: probe.total_size,
        supports_range: probe.supports_range,
        content_type: probe.mime_type,
        protocol,
        etag: probe.etag,
    })
}

#[tauri::command]
pub async fn add_download(
    app: AppHandle,
    state: State<'_, AppState>,
    mut request: NewDownloadRequest,
    start_immediately: bool,
) -> Result<DownloadTask, String> {
    request.start_immediately = start_immediately;
    let task = state
        .engine
        .add_download(request)
        .await
        .map_err(|e| e.to_string())?;
    if start_immediately {
        open_progress_window(&app, &task.id.to_string(), &task.filename);
    }
    Ok(task)
}

#[tauri::command]
pub async fn start_download(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    let uuid = parse_uuid(&id)?;
    state
        .engine
        .start_download(uuid)
        .await
        .map_err(|e| e.to_string())?;
    let filename = state
        .db
        .get_download(uuid)
        .ok()
        .flatten()
        .map(|t| t.filename)
        .unwrap_or_else(|| "İndirme".to_string());
    open_progress_window(&app, &uuid.to_string(), &filename);
    Ok(())
}

#[tauri::command]
pub async fn pause_download(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let uuid = parse_uuid(&id)?;
    state
        .engine
        .pause_download(uuid)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn resume_download(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    let uuid = parse_uuid(&id)?;
    state
        .engine
        .resume_download(uuid)
        .await
        .map_err(|e| e.to_string())?;
    let filename = state
        .db
        .get_download(uuid)
        .ok()
        .flatten()
        .map(|t| t.filename)
        .unwrap_or_else(|| "İndirme".to_string());
    open_progress_window(&app, &uuid.to_string(), &filename);
    Ok(())
}

#[tauri::command]
pub async fn pause_all(state: State<'_, AppState>) -> Result<usize, String> {
    state.pause_all_tasks().await
}

#[tauri::command]
pub async fn resume_all(state: State<'_, AppState>) -> Result<usize, String> {
    state.resume_all_tasks().await
}

#[tauri::command]
pub async fn cancel_download(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    delete_file: bool,
) -> Result<(), String> {
    let uuid = cancel_download_impl(&state, &id, delete_file).await?;
    let _ = app.emit(
        EVENT_DDM_EVENT,
        &DownloadEvent::TaskRemoved { task_id: uuid },
    );
    Ok(())
}

#[tauri::command]
pub async fn refresh_download_url(
    state: State<'_, AppState>,
    id: String,
    new_url: String,
    headers: Option<HashMap<String, String>>,
) -> Result<DownloadTask, String> {
    let uuid = parse_uuid(&id)?;
    state
        .engine
        .refresh_download_url(uuid, new_url, headers.unwrap_or_default())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn verify_download_checksum(
    state: State<'_, AppState>,
    id: String,
    algo: ChecksumAlgo,
    expected_hex: String,
) -> Result<bool, String> {
    verify_download_checksum_impl(&state, &id, algo, &expected_hex).await
}

#[tauri::command]
pub async fn set_global_speed_limit(
    state: State<'_, AppState>,
    limit_bps: Option<u64>,
) -> Result<(), String> {
    state
        .engine
        .set_global_speed_limit(limit_bps)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_task_speed_limit(
    state: State<'_, AppState>,
    id: String,
    limit_bps: Option<u64>,
) -> Result<(), String> {
    let uuid = parse_uuid(&id)?;
    state
        .engine
        .set_task_speed_limit(uuid, limit_bps)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn open_file(path: String) -> Result<(), String> {
    open_path(Path::new(&path))
}

#[tauri::command]
pub async fn open_folder(path: String) -> Result<(), String> {
    reveal_in_folder(Path::new(&path))
}

// =============================================================================
// Categories & Settings
// =============================================================================

#[tauri::command]
pub async fn list_categories(state: State<'_, AppState>) -> Result<Vec<Category>, String> {
    state.db.list_categories().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn save_category(
    state: State<'_, AppState>,
    category: Category,
) -> Result<Category, String> {
    save_category_impl(&state, category)
}

#[tauri::command]
pub async fn delete_category(state: State<'_, AppState>, id: String) -> Result<(), String> {
    delete_category_impl(&state, &id)
}

#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    state.db.get_settings().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn save_settings(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    save_settings_impl(&state, settings).await
}

// =============================================================================
// Queues & Scheduler
// =============================================================================

#[tauri::command]
pub async fn list_queues(state: State<'_, AppState>) -> Result<Vec<DownloadQueue>, String> {
    state.db.list_queues().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn save_queue(
    state: State<'_, AppState>,
    queue: DownloadQueue,
) -> Result<DownloadQueue, String> {
    save_queue_impl(&state, queue)
}

#[tauri::command]
pub async fn delete_queue(state: State<'_, AppState>, id: String) -> Result<(), String> {
    delete_queue_impl(&state, &id)
}

#[tauri::command]
pub async fn start_queue(state: State<'_, AppState>, queue_id: String) -> Result<(), String> {
    state
        .scheduler
        .start_queue(&queue_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn stop_queue(state: State<'_, AppState>, queue_id: String) -> Result<(), String> {
    state
        .scheduler
        .stop_queue(&queue_id)
        .await
        .map_err(|e| e.to_string())
}

// =============================================================================
// Batch & Import/Export
// =============================================================================

#[tauri::command]
pub async fn preview_batch_wildcard(pattern: String) -> Result<BatchPreviewDto, String> {
    preview_batch_wildcard_impl(&pattern)
}

#[tauri::command]
pub async fn add_batch_downloads(
    state: State<'_, AppState>,
    urls: Vec<String>,
    save_dir: Option<String>,
    category_id: Option<String>,
    queue_id: Option<String>,
    start_immediately: bool,
) -> Result<Vec<DownloadTask>, String> {
    add_batch_downloads_impl(
        &state,
        urls,
        save_dir,
        category_id,
        queue_id,
        start_immediately,
    )
    .await
}

#[tauri::command]
pub async fn import_url_list(content: String, format: String) -> Result<Vec<String>, String> {
    import_url_list_impl(&content, &format)
}

#[tauri::command]
pub async fn export_url_list(
    state: State<'_, AppState>,
    format: String,
) -> Result<String, String> {
    export_url_list_impl(&state, &format)
}

// =============================================================================
// Site Grabber
// =============================================================================

#[tauri::command]
pub async fn start_site_grab(
    app: AppHandle,
    state: State<'_, AppState>,
    config: GrabberConfig,
) -> Result<String, String> {
    config.validate().map_err(|e| e.to_string())?;

    let job_id = Uuid::new_v4().to_string();
    let cancel = state.shutdown_token.child_token();
    state
        .grabber_jobs
        .write()
        .await
        .insert(job_id.clone(), cancel.clone());

    let (tx, mut rx) = tokio::sync::mpsc::channel::<GrabbedFile>(128);
    let grabber = SiteGrabber::new(config);
    let jobs_map = Arc::clone(&state.grabber_jobs);
    let job_id_clone = job_id.clone();

    tauri::async_runtime::spawn(async move {
        let crawl_handle =
            tauri::async_runtime::spawn(async move { grabber.crawl(tx, cancel).await });

        let mut total_found = 0usize;
        while let Some(file) = rx.recv().await {
            total_found += 1;
            let payload = GrabberItemPayload {
                job_id: job_id_clone.clone(),
                file,
            };
            let _ = app.emit(EVENT_GRABBER_ITEM, &payload);
        }

        let error = match crawl_handle.await {
            Ok(Ok(_stats)) => None,
            Ok(Err(err)) => Some(err.to_string()),
            Err(join_err) => Some(format!("site grabber task panicked: {join_err}")),
        };

        jobs_map.write().await.remove(&job_id_clone);

        let done_payload = GrabberDonePayload {
            job_id: job_id_clone,
            total_found,
            error,
        };
        let _ = app.emit(EVENT_GRABBER_DONE, &done_payload);
    });

    Ok(job_id)
}

#[tauri::command]
pub async fn cancel_site_grab(state: State<'_, AppState>, job_id: String) -> Result<(), String> {
    if let Some(token) = state.grabber_jobs.write().await.remove(&job_id) {
        token.cancel();
    }
    Ok(())
}

// =============================================================================
// System / Bridge Info
// =============================================================================

#[tauri::command]
pub async fn get_app_info(state: State<'_, AppState>) -> Result<AppInfoDto, String> {
    Ok(get_app_info_impl(&state))
}

#[tauri::command]
pub async fn take_pending_browser_download(
    state: State<'_, AppState>,
    token: String,
) -> Result<Option<BrowserDownloadPayload>, String> {
    Ok(take_pending_browser_download_impl(&state, &token).await)
}

#[tauri::command]
pub async fn open_download_window(
    app: AppHandle,
    state: State<'_, AppState>,
    task_id: String,
) -> Result<(), String> {
    let uuid = parse_uuid(&task_id)?;
    let filename = state
        .db
        .get_download(uuid)
        .map_err(|e| e.to_string())?
        .map(|t| t.filename)
        .unwrap_or_else(|| "İndirme".to_string());
    open_progress_window(&app, &uuid.to_string(), &filename);
    Ok(())
}

// =============================================================================
// Browser Integration
// =============================================================================

#[tauri::command]
pub async fn get_browser_integration_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<BrowserIntegrationStatusDto, String> {
    let resource_dir = app.path().resource_dir().ok();
    Ok(get_browser_integration_status_impl(
        &state,
        resource_dir.as_deref(),
    ))
}

#[tauri::command]
pub async fn install_native_host(
    app: AppHandle,
    chrome_extension_ids: Vec<String>,
) -> Result<Vec<String>, String> {
    let resource_dir = app.path().resource_dir().ok();
    install_native_host_impl(resource_dir.as_deref(), &chrome_extension_ids)
}

#[tauri::command]
pub async fn open_extension_folder(app: AppHandle, browser: String) -> Result<String, String> {
    let resource_dir = app.path().resource_dir().ok();
    open_extension_folder_impl(resource_dir.as_deref(), &browser)
}

// =============================================================================
// Testable implementation helpers
// =============================================================================

pub(crate) async fn take_pending_browser_download_impl(
    state: &AppState,
    token: &str,
) -> Option<BrowserDownloadPayload> {
    state
        .pending_browser_downloads
        .write()
        .await
        .remove(token.trim())
}

pub(crate) fn list_downloads_impl(state: &AppState) -> Result<Vec<DownloadTask>, String> {
    state
        .db
        .list_downloads(None, None, None)
        .map_err(|e| e.to_string())
}

pub(crate) fn get_download_impl(state: &AppState, id: &str) -> Result<DownloadTask, String> {
    let uuid = parse_uuid(id)?;
    state
        .db
        .get_download(uuid)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("download '{id}' not found"))
}

pub(crate) async fn cancel_download_impl(
    state: &AppState,
    id: &str,
    delete_file: bool,
) -> Result<Uuid, String> {
    let uuid = parse_uuid(id)?;
    state
        .engine
        .cancel_download(uuid, delete_file)
        .await
        .map_err(|e| e.to_string())?;
    state.db.delete_download(uuid).map_err(|e| e.to_string())?;
    Ok(uuid)
}

pub(crate) async fn verify_download_checksum_impl(
    state: &AppState,
    id: &str,
    algo: ChecksumAlgo,
    expected_hex: &str,
) -> Result<bool, String> {
    let trimmed_expected = expected_hex.trim();
    if trimmed_expected.is_empty() {
        return Err("expected checksum must not be empty".to_string());
    }

    let task = get_download_impl(state, id)?;
    let final_path = task.destination_dir.join(&task.filename);
    let target_path = if final_path.exists() {
        final_path
    } else {
        let part_path = PositionalFileWriter::part_path_for(&task.destination_dir, &task.filename);
        if part_path.exists() {
            part_path
        } else {
            return Err(format!(
                "downloaded file not found at '{}'",
                final_path.display()
            ));
        }
    };

    match verify_checksum(&target_path, algo, trimmed_expected).await {
        Ok(_) => Ok(true),
        Err(DdmError::ChecksumMismatch { .. }) => Ok(false),
        Err(err) => Err(err.to_string()),
    }
}

pub(crate) fn save_category_impl(
    state: &AppState,
    category: Category,
) -> Result<Category, String> {
    if category.id.trim().is_empty() || category.name.trim().is_empty() {
        return Err("category id and name must not be empty".to_string());
    }
    state
        .db
        .upsert_category(&category)
        .map_err(|e| e.to_string())?;
    Ok(category)
}

pub(crate) fn delete_category_impl(state: &AppState, id: &str) -> Result<(), String> {
    if let Some(cat) = state.db.get_category(id).map_err(|e| e.to_string())? {
        if cat.is_default {
            return Err(format!("cannot delete default category '{id}'"));
        }
    } else {
        return Err(format!("category '{id}' not found"));
    }
    state
        .db
        .delete_category(id)
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) async fn save_settings_impl(
    state: &AppState,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    state
        .db
        .save_settings(&settings)
        .map_err(|e| e.to_string())?;
    state
        .engine
        .set_global_speed_limit(settings.global_speed_limit_bps)
        .await
        .map_err(|e| e.to_string())?;
    Ok(settings)
}

pub(crate) fn save_queue_impl(
    state: &AppState,
    mut queue: DownloadQueue,
) -> Result<DownloadQueue, String> {
    if queue.id.trim().is_empty() || queue.name.trim().is_empty() {
        return Err("queue id and name must not be empty".to_string());
    }
    queue.max_concurrent = queue.max_concurrent.max(1);
    state.db.upsert_queue(&queue).map_err(|e| e.to_string())?;
    Ok(queue)
}

pub(crate) fn delete_queue_impl(state: &AppState, id: &str) -> Result<(), String> {
    let deleted = QueueManager::new((*state.db).clone())
        .delete_queue(id)
        .map_err(|e| e.to_string())?;
    if !deleted {
        return Err(format!("queue '{id}' not found"));
    }
    Ok(())
}

pub(crate) fn preview_batch_wildcard_impl(pattern: &str) -> Result<BatchPreviewDto, String> {
    let total_count = preview_wildcard_count(pattern).map_err(|e| e.to_string())?;
    let sample_urls = if total_count <= DEFAULT_MAX_BATCH_URLS {
        expand_wildcard_url(pattern)
            .map_err(|e| e.to_string())?
            .into_iter()
            .take(BATCH_PREVIEW_SAMPLE_LIMIT)
            .collect()
    } else {
        Vec::new()
    };
    Ok(BatchPreviewDto {
        total_count,
        sample_urls,
    })
}

pub(crate) async fn add_batch_downloads_impl(
    state: &AppState,
    urls: Vec<String>,
    save_dir: Option<String>,
    category_id: Option<String>,
    queue_id: Option<String>,
    start_immediately: bool,
) -> Result<Vec<DownloadTask>, String> {
    let dest_dir = save_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let cat_id = category_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let q_id = queue_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let mut concrete_urls = Vec::with_capacity(urls.len());
    for raw in urls {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Allow callers to pass either pre-expanded URLs or wildcard patterns.
        if let Ok(expanded) = expand_wildcard_url(trimmed) {
            if expanded.len() > 1 {
                concrete_urls.extend(expanded);
                continue;
            }
        }
        concrete_urls.push(trimmed.to_string());
    }

    if concrete_urls.is_empty() {
        return Err("at least one valid URL is required".to_string());
    }

    let mut created = Vec::with_capacity(concrete_urls.len());
    for url in concrete_urls {
        let mut req = NewDownloadRequest::new(url);
        req.destination_dir = dest_dir.clone();
        req.category_id = cat_id.clone();
        req.queue_id = q_id.clone();
        req.start_immediately = start_immediately;

        let task = state
            .engine
            .add_download(req)
            .await
            .map_err(|e| e.to_string())?;
        created.push(task);
    }

    Ok(created)
}

pub(crate) fn import_url_list_impl(content: &str, format: &str) -> Result<Vec<String>, String> {
    let entries = match format.trim().to_ascii_lowercase().as_str() {
        "txt" => parse_txt_urls(content).map_err(|e| e.to_string())?,
        "ef2" => parse_ef2(content).map_err(|e| e.to_string())?,
        "json" => import_entries_json(content).map_err(|e| e.to_string())?,
        other => return Err(format!("unsupported import format '{other}'")),
    };
    Ok(entries.into_iter().map(|entry| entry.url).collect())
}

pub(crate) fn export_url_list_impl(state: &AppState, format: &str) -> Result<String, String> {
    let tasks = state
        .db
        .list_downloads(None, None, None)
        .map_err(|e| e.to_string())?;
    let entries: Vec<BatchEntry> = tasks.iter().map(BatchEntry::from_task).collect();
    match format.trim().to_ascii_lowercase().as_str() {
        "txt" => Ok(export_txt_urls(&entries)),
        "ef2" => Ok(export_ef2(&entries)),
        "json" => export_entries_json(&entries).map_err(|e| e.to_string()),
        other => Err(format!("unsupported export format '{other}'")),
    }
}

pub(crate) fn get_app_info_impl(state: &AppState) -> AppInfoDto {
    AppInfoDto {
        version: env!("CARGO_PKG_VERSION").to_string(),
        ipc_socket_path: state.ipc_socket_path.clone(),
        http_bridge_addr: state.current_http_bridge_addr(),
        bridge_running: state.is_bridge_running(),
        ffmpeg_available: state.check_ffmpeg_available(),
        os: std::env::consts::OS.to_string(),
    }
}

const SUPPORTED_BROWSERS: [&str; 5] = ["chrome", "chromium", "brave", "edge", "firefox"];

pub(crate) fn native_host_manifest_path(
    browser: &str,
    home_dir: &Path,
    local_app_data: Option<&Path>,
) -> Option<PathBuf> {
    let filename = format!("{NATIVE_HOST_ID}.json");

    #[cfg(target_os = "macos")]
    {
        let _ = local_app_data;
        let app_support = home_dir.join("Library").join("Application Support");
        let browser_dir = match browser {
            "chrome" => app_support.join("Google").join("Chrome"),
            "chromium" => app_support.join("Chromium"),
            "brave" => app_support.join("BraveSoftware").join("Brave-Browser"),
            "edge" => app_support.join("Microsoft Edge"),
            "firefox" => app_support.join("Mozilla"),
            _ => return None,
        };
        Some(browser_dir.join("NativeMessagingHosts").join(filename))
    }

    #[cfg(target_os = "linux")]
    {
        let _ = local_app_data;
        let path = match browser {
            "chrome" => home_dir
                .join(".config")
                .join("google-chrome")
                .join("NativeMessagingHosts")
                .join(filename),
            "chromium" => home_dir
                .join(".config")
                .join("chromium")
                .join("NativeMessagingHosts")
                .join(filename),
            "brave" => home_dir
                .join(".config")
                .join("BraveSoftware")
                .join("Brave-Browser")
                .join("NativeMessagingHosts")
                .join(filename),
            "edge" => home_dir
                .join(".config")
                .join("microsoft-edge")
                .join("NativeMessagingHosts")
                .join(filename),
            "firefox" => home_dir
                .join(".mozilla")
                .join("native-messaging-hosts")
                .join(filename),
            _ => return None,
        };
        Some(path)
    }

    #[cfg(target_os = "windows")]
    {
        let base = local_app_data
            .map(Path::to_path_buf)
            .unwrap_or_else(|| home_dir.join("AppData").join("Local"));
        if !SUPPORTED_BROWSERS.contains(&browser) {
            return None;
        }
        Some(
            base.join("DolphinDownloadManager")
                .join("NativeMessagingHosts")
                .join(format!("{NATIVE_HOST_ID}.{browser}.json")),
        )
    }
}

pub(crate) fn detect_installed_browsers() -> Vec<String> {
    let Some(home_dir) = dirs::home_dir() else {
        return Vec::new();
    };
    let local_app_data = dirs::data_local_dir();
    SUPPORTED_BROWSERS
        .iter()
        .filter_map(|&browser| {
            let path = native_host_manifest_path(browser, &home_dir, local_app_data.as_deref())?;
            if path.is_file() {
                Some(browser.to_string())
            } else {
                None
            }
        })
        .collect()
}

fn workspace_root_from_manifest() -> Option<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()?
        .parent()?
        .parent()
        .map(Path::to_path_buf)
}

pub(crate) fn locate_native_host_binary(resource_dir: Option<&Path>) -> Option<PathBuf> {
    let bin_name = if cfg!(target_os = "windows") {
        "ddm-native-host.exe"
    } else {
        "ddm-native-host"
    };

    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            candidates.push(exe_dir.join(bin_name));
            if let Some(contents_dir) = exe_dir.parent() {
                candidates.push(contents_dir.join("Resources").join(bin_name));
                candidates.push(contents_dir.join("Resources").join("bin").join(bin_name));
            }
        }
        for ancestor in exe.ancestors().skip(1).take(5) {
            candidates.push(ancestor.join("target").join("release").join(bin_name));
            candidates.push(ancestor.join("target").join("debug").join(bin_name));
        }
    }

    if let Some(res_dir) = resource_dir {
        candidates.push(res_dir.join(bin_name));
        candidates.push(res_dir.join("bin").join(bin_name));
    }

    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors().take(4) {
            candidates.push(ancestor.join("target").join("release").join(bin_name));
            candidates.push(ancestor.join("target").join("debug").join(bin_name));
        }
    }

    if let Some(root) = workspace_root_from_manifest() {
        candidates.push(root.join("target").join("release").join(bin_name));
        candidates.push(root.join("target").join("debug").join(bin_name));
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            candidates.push(dir.join(bin_name));
        }
    }

    candidates
        .into_iter()
        .find(|p| p.is_file())
        .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
}

pub(crate) fn locate_extension_dir(resource_dir: Option<&Path>, target: &str) -> Option<PathBuf> {
    let normalized = match target.trim().to_ascii_lowercase().as_str() {
        "chrome" | "chromium" | "brave" | "edge" => "chrome",
        "firefox" | "mozilla" => "firefox",
        _ => return None,
    };

    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Some(res_dir) = resource_dir {
        candidates.push(res_dir.join("browser-extension").join(normalized));
        candidates.push(res_dir.join("extensions").join(normalized));
    }

    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().skip(1).take(6) {
            candidates.push(
                ancestor
                    .join("extensions")
                    .join("browser-extension")
                    .join("dist")
                    .join(normalized),
            );
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors().take(5) {
            candidates.push(
                ancestor
                    .join("extensions")
                    .join("browser-extension")
                    .join("dist")
                    .join(normalized),
            );
        }
    }

    if let Some(root) = workspace_root_from_manifest() {
        candidates.push(
            root.join("extensions")
                .join("browser-extension")
                .join("dist")
                .join(normalized),
        );
    }

    candidates
        .into_iter()
        .find(|p| p.is_dir())
        .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
}

pub(crate) fn get_browser_integration_status_impl(
    state: &AppState,
    resource_dir: Option<&Path>,
) -> BrowserIntegrationStatusDto {
    BrowserIntegrationStatusDto {
        bridge_running: state.is_bridge_running(),
        http_bridge_addr: state.current_http_bridge_addr(),
        native_host_binary: locate_native_host_binary(resource_dir)
            .map(|p| p.to_string_lossy().into_owned()),
        installed_browsers: detect_installed_browsers(),
        extension_chrome_dir: locate_extension_dir(resource_dir, "chrome")
            .map(|p| p.to_string_lossy().into_owned()),
        extension_firefox_dir: locate_extension_dir(resource_dir, "firefox")
            .map(|p| p.to_string_lossy().into_owned()),
    }
}

pub(crate) fn install_native_host_impl(
    resource_dir: Option<&Path>,
    chrome_extension_ids: &[String],
) -> Result<Vec<String>, String> {
    let bin_path = locate_native_host_binary(resource_dir).ok_or_else(|| {
        "ddm-native-host binary could not be located. Build it with 'cargo build --release -p ddm-native-host'.".to_string()
    })?;

    let mut cmd = Command::new(&bin_path);
    cmd.arg("--install");
    for raw_id in chrome_extension_ids {
        let trimmed = raw_id.trim();
        if !trimmed.is_empty() {
            cmd.arg("--chrome-id").arg(trimmed);
        }
    }

    let output = cmd
        .output()
        .map_err(|e| format!("failed to run '{}': {e}", bin_path.display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else {
            stdout.trim().to_string()
        };
        return Err(format!(
            "ddm-native-host --install failed (exit {}): {detail}",
            output.status
        ));
    }

    let installed = detect_installed_browsers();
    if installed.is_empty() {
        Ok(SUPPORTED_BROWSERS.iter().map(|b| (*b).to_string()).collect())
    } else {
        Ok(installed)
    }
}

pub(crate) fn open_extension_folder_impl(
    resource_dir: Option<&Path>,
    browser: &str,
) -> Result<String, String> {
    let target = match browser.trim().to_ascii_lowercase().as_str() {
        "chrome" | "chromium" | "brave" | "edge" => "chrome",
        "firefox" | "mozilla" => "firefox",
        other => {
            return Err(format!(
                "unsupported browser '{other}' (expected 'chrome' or 'firefox')"
            ))
        }
    };

    let dir = locate_extension_dir(resource_dir, target).ok_or_else(|| {
        format!(
            "built extension folder for '{target}' not found (expected extensions/browser-extension/dist/{target})"
        )
    })?;

    open_path(&dir)?;
    Ok(dir.to_string_lossy().into_owned())
}
