//! Background services: IPC/HTTP bridge, queue scheduler, engine event forwarding,
//! clipboard monitoring, and cross-platform file/folder openers.

use crate::state::AppState;
use ddm_core::DownloadEvent;
use ddm_ipc::{
    BrowserDownloadPayload, EngineIpcHandler, IpcHandler, IpcServer, IpcServerConfig,
    LocalHttpBridge, DEFAULT_HTTP_BRIDGE_ADDR,
};
use serde::Serialize;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use tauri::window::Color;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tokio::sync::broadcast;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};
use url::Url;
use uuid::Uuid;

pub const EVENT_DDM_EVENT: &str = "ddm://event";
pub const EVENT_GRABBER_ITEM: &str = "ddm://grabber-item";
pub const EVENT_GRABBER_DONE: &str = "ddm://grabber-done";
pub const EVENT_CLIPBOARD_URL: &str = "ddm://clipboard-url";
pub const EVENT_INCOMING_DOWNLOAD: &str = "ddm://incoming-download";

#[derive(Debug, Clone, Serialize)]
pub struct ClipboardUrlPayload {
    pub url: String,
}

/// Spawns all background services bound to `state.shutdown_token`.
pub fn start_background_services(app: &AppHandle, state: &AppState) {
    spawn_event_forwarder(
        app.clone(),
        state.engine.subscribe(),
        state.shutdown_token.child_token(),
        "engine",
    );
    spawn_event_forwarder(
        app.clone(),
        state.scheduler.subscribe(),
        state.shutdown_token.child_token(),
        "scheduler",
    );

    tauri::async_runtime::spawn(
        Arc::clone(&state.scheduler).run(state.shutdown_token.child_token()),
    );

    let (dialog_tx, dialog_rx) = mpsc::unbounded_channel::<BrowserDownloadPayload>();
    spawn_dialog_listener(app.clone(), state.clone(), dialog_rx);
    spawn_ipc_and_http_bridge(state.clone(), dialog_tx);
    spawn_clipboard_monitor(app.clone(), state.clone());
}

fn spawn_event_forwarder(
    app: AppHandle,
    mut rx: broadcast::Receiver<DownloadEvent>,
    cancel: CancellationToken,
    source: &'static str,
) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    debug!(source, "event forwarder shutting down");
                    break;
                }
                msg = rx.recv() => {
                    match msg {
                        Ok(event) => {
                            if let Err(err) = app.emit(EVENT_DDM_EVENT, &event) {
                                warn!(source, "failed to emit {EVENT_DDM_EVENT}: {err}");
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(skipped)) => {
                            warn!(source, skipped, "download event subscriber lagged");
                        }
                        Err(broadcast::error::RecvError::Closed) => {
                            debug!(source, "event broadcast channel closed");
                            break;
                        }
                    }
                }
            }
        }
    });
}

fn spawn_dialog_listener(
    app: AppHandle,
    state: AppState,
    mut rx: UnboundedReceiver<BrowserDownloadPayload>,
) {
    let cancel = state.shutdown_token.child_token();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    debug!("browser dialog listener shutting down");
                    break;
                }
                maybe_payload = rx.recv() => {
                    let Some(payload) = maybe_payload else {
                        debug!("browser dialog notifier channel closed");
                        break;
                    };

                    let token = Uuid::new_v4().simple().to_string()[..12].to_string();
                    state
                        .pending_browser_downloads
                        .write()
                        .await
                        .insert(token.clone(), payload.clone());

                    if let Some(main_win) = app.get_webview_window("main") {
                        if let Err(err) = main_win.emit(EVENT_INCOMING_DOWNLOAD, &payload) {
                            warn!("failed to emit {EVENT_INCOMING_DOWNLOAD} to main: {err}");
                        }
                    }

                    open_file_info_window(&app, &token);
                }
            }
        }
    });
}

/// Opens a native standalone IDM-style "Download File Info" popup window for `token`.
pub fn open_file_info_window(app_handle: &AppHandle, token: &str) {
    let label = format!("ddm-file-info-{token}");
    if let Some(existing) = app_handle.get_webview_window(&label) {
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        return;
    }

    let url = WebviewUrl::App(format!("index.html?window=file-info&token={token}").into());
    match WebviewWindowBuilder::new(app_handle, &label, url)
        .title("İndirme Dosya Bilgisi — Dolphin Download Manager")
        .inner_size(520.0, 360.0)
        .min_inner_size(480.0, 330.0)
        .center()
        .focused(true)
        .resizable(true)
        .background_color(Color(0x11, 0x13, 0x16, 0xff))
        .build()
    {
        Ok(win) => {
            let _ = win.show();
            let _ = win.set_focus();
        }
        Err(err) => {
            warn!(label, "failed to open file-info popup window: {err}");
        }
    }
}

/// Opens (or focuses if already open) a native standalone IDM-style live download progress window.
pub fn open_progress_window(app_handle: &AppHandle, task_id: &str, filename: &str) {
    let label = format!("ddm-progress-{task_id}");
    if let Some(existing) = app_handle.get_webview_window(&label) {
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        return;
    }

    let display_name = if filename.trim().is_empty() {
        "İndirme"
    } else {
        filename.trim()
    };
    let url = WebviewUrl::App(format!("index.html?window=progress&taskId={task_id}").into());
    match WebviewWindowBuilder::new(app_handle, &label, url)
        .title(format!("{display_name} — Dolphin Download Manager"))
        .inner_size(500.0, 268.0)
        .min_inner_size(440.0, 248.0)
        .center()
        .focused(true)
        .resizable(true)
        .background_color(Color(0x11, 0x13, 0x16, 0xff))
        .build()
    {
        Ok(win) => {
            let _ = win.show();
            let _ = win.set_focus();
        }
        Err(err) => {
            warn!(label, "failed to open progress popup window: {err}");
        }
    }
}

fn spawn_ipc_and_http_bridge(state: AppState, dialog_tx: UnboundedSender<BrowserDownloadPayload>) {
    let cancel = state.shutdown_token.child_token();
    tauri::async_runtime::spawn(async move {
        let handler: Arc<dyn IpcHandler> = Arc::new(
            EngineIpcHandler::new((*state.engine).clone()).with_dialog_notifier(dialog_tx),
        );
        let http_addr: Option<SocketAddr> = DEFAULT_HTTP_BRIDGE_ADDR.parse().ok();
        let socket_path = PathBuf::from(&state.ipc_socket_path);

        let full_config = IpcServerConfig {
            socket_path: socket_path.clone(),
            http_addr,
        };

        match IpcServer::bind(full_config, Arc::clone(&handler)).await {
            Ok(server) => {
                if let Some(bound_addr) = server.http_local_addr() {
                    state.set_http_bridge_addr(bound_addr.to_string());
                }
                state.set_bridge_running(true);
                info!(
                    socket = %server.socket_path().display(),
                    http = %state.current_http_bridge_addr(),
                    "IPC server and HTTP bridge listening"
                );
                if let Err(err) = server.serve(cancel).await {
                    warn!("IPC server exited with error: {err}");
                }
                state.set_bridge_running(false);
                return;
            }
            Err(err) => {
                warn!("failed to bind full IPC + HTTP server ({err}); attempting fallback");
            }
        }

        // Fallback 1: Try Unix/Named Pipe IPC without HTTP bridge in case port 17420 is occupied.
        let socket_only = IpcServerConfig {
            socket_path,
            http_addr: None,
        };
        if let Ok(server) = IpcServer::bind(socket_only, Arc::clone(&handler)).await {
            state.set_bridge_running(true);
            info!(
                socket = %server.socket_path().display(),
                "IPC socket listening (HTTP bridge port unavailable)"
            );
            if let Err(err) = server.serve(cancel).await {
                warn!("socket-only IPC server exited with error: {err}");
            }
            state.set_bridge_running(false);
            return;
        }

        // Fallback 2: Try HTTP bridge alone in case socket bind failed.
        if let Some(addr) = http_addr {
            match LocalHttpBridge::bind(addr, handler).await {
                Ok(bridge) => {
                    state.set_http_bridge_addr(bridge.local_addr().to_string());
                    state.set_bridge_running(true);
                    info!(
                        http = %state.current_http_bridge_addr(),
                        "HTTP bridge listening (local socket unavailable)"
                    );
                    if let Err(err) = bridge.serve(cancel).await {
                        warn!("HTTP bridge exited with error: {err}");
                    }
                    state.set_bridge_running(false);
                    return;
                }
                Err(err) => {
                    warn!("HTTP bridge fallback bind failed: {err}");
                }
            }
        }

        state.set_bridge_running(false);
    });
}

fn spawn_clipboard_monitor(app: AppHandle, state: AppState) {
    let cancel = state.shutdown_token.child_token();
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(1500));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_seen: Option<String> = None;

        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = interval.tick() => {}
            }

            let enabled = state
                .db
                .get_settings()
                .map(|s| s.clipboard_monitoring)
                .unwrap_or(false);
            if !enabled {
                last_seen = None;
                continue;
            }

            let Some(text) = read_clipboard_text().await else {
                continue;
            };
            let trimmed = text.trim();
            if last_seen.as_deref() == Some(trimmed) {
                continue;
            }
            last_seen = Some(trimmed.to_string());

            if is_clipboard_download_url(trimmed) {
                let payload = ClipboardUrlPayload {
                    url: trimmed.to_string(),
                };
                if let Err(err) = app.emit(EVENT_CLIPBOARD_URL, &payload) {
                    warn!("failed to emit {EVENT_CLIPBOARD_URL}: {err}");
                }
            }
        }
    });
}

/// Validates whether clipboard text is a single supported download URL.
pub fn is_clipboard_download_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
        return false;
    }
    let Ok(parsed) = Url::parse(trimmed) else {
        return false;
    };
    matches!(
        parsed.scheme(),
        "http" | "https" | "ftp" | "ftps" | "sftp"
    ) && parsed.host_str().is_some()
}

async fn read_clipboard_text() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let output = tokio::process::Command::new("pbpaste")
            .output()
            .await
            .ok()?;
        if output.status.success() {
            return String::from_utf8(output.stdout).ok();
        }
        None
    }

    #[cfg(target_os = "windows")]
    {
        let output = tokio::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", "Get-Clipboard -Raw"])
            .output()
            .await
            .ok()?;
        if output.status.success() {
            return String::from_utf8(output.stdout).ok();
        }
        None
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        for (cmd, args) in [
            ("wl-paste", &["--no-newline"][..]),
            ("xclip", &["-o", "-selection", "clipboard"][..]),
            ("xsel", &["--clipboard", "--output"][..]),
        ] {
            if let Ok(output) = tokio::process::Command::new(cmd).args(args).output().await {
                if output.status.success() {
                    if let Ok(text) = String::from_utf8(output.stdout) {
                        return Some(text);
                    }
                }
            }
        }
        None
    }
}

/// Opens a file or directory using the host operating system's default handler.
pub fn open_path(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("path does not exist: {}", path.display()));
    }
    let target = path.to_string_lossy().into_owned();

    #[cfg(target_os = "macos")]
    let status = Command::new("open")
        .arg(&target)
        .status()
        .map_err(|e| format!("failed to launch 'open': {e}"))?;

    #[cfg(target_os = "windows")]
    let status = Command::new("cmd")
        .args(["/C", "start", "", &target])
        .status()
        .map_err(|e| format!("failed to launch 'cmd /C start': {e}"))?;

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let status = Command::new("xdg-open")
        .arg(&target)
        .status()
        .map_err(|e| format!("failed to launch 'xdg-open': {e}"))?;

    if !status.success() {
        return Err(format!(
            "OS file opener exited with status {status} for {}",
            path.display()
        ));
    }
    Ok(())
}

/// Reveals a file in its parent folder (selecting it on macOS/Windows) or opens the folder directly.
pub fn reveal_in_folder(path: &Path) -> Result<(), String> {
    if path.exists() && path.is_file() {
        let target = path.to_string_lossy().into_owned();

        #[cfg(target_os = "macos")]
        {
            let status = Command::new("open")
                .args(["-R", &target])
                .status()
                .map_err(|e| format!("failed to launch 'open -R': {e}"))?;
            if !status.success() {
                return Err(format!("'open -R' exited with status {status}"));
            }
            return Ok(());
        }

        #[cfg(target_os = "windows")]
        {
            let status = Command::new("explorer")
                .arg(format!("/select,{target}"))
                .status()
                .map_err(|e| format!("failed to launch 'explorer /select': {e}"))?;
            if !status.success() {
                return Err(format!("'explorer /select' exited with status {status}"));
            }
            return Ok(());
        }
    }

    let folder = resolve_existing_folder(path).ok_or_else(|| {
        format!("folder does not exist for path: {}", path.display())
    })?;
    let target = folder.to_string_lossy().into_owned();

    #[cfg(target_os = "macos")]
    let status = Command::new("open")
        .arg(&target)
        .status()
        .map_err(|e| format!("failed to launch 'open': {e}"))?;

    #[cfg(target_os = "windows")]
    let status = Command::new("explorer")
        .arg(&target)
        .status()
        .map_err(|e| format!("failed to launch 'explorer': {e}"))?;

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let status = Command::new("xdg-open")
        .arg(&target)
        .status()
        .map_err(|e| format!("failed to launch 'xdg-open': {e}"))?;

    if !status.success() {
        return Err(format!(
            "OS folder opener exited with status {status} for {}",
            folder.display()
        ));
    }
    Ok(())
}

/// Resolves an existing directory from either a directory path or a file path within it.
pub fn resolve_existing_folder(path: &Path) -> Option<PathBuf> {
    if path.is_dir() {
        return Some(path.to_path_buf());
    }
    let parent = path.parent()?;
    if parent.as_os_str().is_empty() {
        return None;
    }
    if parent.is_dir() {
        Some(parent.to_path_buf())
    } else {
        None
    }
}
