//! System tray icon and menu integration for Dolphin Download Manager.

use crate::state::AppState;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};
use tracing::warn;

const TRAY_ID: &str = "ddm-tray";
const MENU_HEADER: &str = "header";
const MENU_SHOW: &str = "show";
const MENU_NEW_DOWNLOAD: &str = "new_download";
const MENU_PAUSE_ALL: &str = "pause_all";
const MENU_RESUME_ALL: &str = "resume_all";
const MENU_QUIT: &str = "quit";
pub const EVENT_OPEN_ADD_MODAL: &str = "ddm://open-add-modal";

/// Initializes the Tauri v2 system tray icon and menu.
pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let header_item =
        MenuItem::with_id(app, MENU_HEADER, "Dolphin Download Manager", false, None::<&str>)?;
    let sep_header = PredefinedMenuItem::separator(app)?;
    let show_item =
        MenuItem::with_id(app, MENU_SHOW, "Ana Pencereyi Aç", true, None::<&str>)?;
    let new_download_item = MenuItem::with_id(
        app,
        MENU_NEW_DOWNLOAD,
        "Yeni İndirme Ekle...",
        true,
        None::<&str>,
    )?;
    let sep_top = PredefinedMenuItem::separator(app)?;
    let pause_all_item =
        MenuItem::with_id(app, MENU_PAUSE_ALL, "Tümünü Duraklat", true, None::<&str>)?;
    let resume_all_item = MenuItem::with_id(
        app,
        MENU_RESUME_ALL,
        "Tümünü Devam Ettir",
        true,
        None::<&str>,
    )?;
    let sep_bottom = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, MENU_QUIT, "Çıkış", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &header_item,
            &sep_header,
            &show_item,
            &new_download_item,
            &sep_top,
            &pause_all_item,
            &resume_all_item,
            &sep_bottom,
            &quit_item,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Dolphin Download Manager")
        .menu(&menu)
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| match event.id.as_ref() {
            MENU_SHOW => show_main_window(app),
            MENU_NEW_DOWNLOAD => {
                show_main_window(app);
                if let Err(err) = app.emit(EVENT_OPEN_ADD_MODAL, ()) {
                    warn!("failed to emit {EVENT_OPEN_ADD_MODAL}: {err}");
                }
            }
            MENU_PAUSE_ALL => {
                let state = app.state::<AppState>().inner().clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(err) = state.pause_all_tasks().await {
                        warn!("tray pause_all failed: {err}");
                    }
                });
            }
            MENU_RESUME_ALL => {
                let state = app.state::<AppState>().inner().clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(err) = state.resume_all_tasks().await {
                        warn!("tray resume_all failed: {err}");
                    }
                });
            }
            MENU_QUIT => {
                let app_handle = app.clone();
                let state = app.state::<AppState>().inner().clone();
                tauri::async_runtime::spawn(async move {
                    state.shutdown().await;
                    app_handle.exit(0);
                });
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if !cfg!(target_os = "macos") {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    show_main_window(tray.app_handle());
                }
            }
        });

    #[cfg(target_os = "macos")]
    {
        match tauri::image::Image::from_bytes(include_bytes!("../icons/tray-icon.png")) {
            Ok(tray_icon) => {
                builder = builder.icon_templated(tray_icon);
            }
            Err(err) => {
                warn!("failed to load macOS tray-icon.png: {err}");
                if let Some(icon) = app.default_window_icon() {
                    builder = builder.icon(icon.clone());
                }
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder.build(app)?;
    Ok(())
}

/// Restores, shows, and focuses the main desktop window.
pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}
