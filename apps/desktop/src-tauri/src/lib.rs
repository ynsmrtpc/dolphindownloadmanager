//! Tauri v2 backend entry point for Dolphin Download Manager.

pub mod background;
pub mod commands;
pub mod state;
pub mod tray;

use crate::state::AppState;
use tauri::{Manager, WindowEvent};
use tracing_subscriber::EnvFilter;

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,ddm_core=info,ddm_ipc=info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .try_init();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();

    tauri::Builder::default()
        .setup(|app| {
            tauri::async_runtime::block_on(async {
                let state = AppState::open_default().map_err(std::io::Error::other)?;
                app.manage(state.clone());
                background::start_background_services(app.handle(), &state);
                Ok::<_, std::io::Error>(())
            })?;
            tray::setup_tray(app.handle())?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    let minimize_to_tray = window
                        .try_state::<AppState>()
                        .and_then(|s| s.db.get_settings().ok())
                        .map(|settings| settings.minimize_to_tray)
                        .unwrap_or(false);

                    if minimize_to_tray {
                        let _ = window.hide();
                        api.prevent_close();
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_downloads,
            commands::get_download,
            commands::probe_url,
            commands::add_download,
            commands::start_download,
            commands::pause_download,
            commands::resume_download,
            commands::pause_all,
            commands::resume_all,
            commands::cancel_download,
            commands::refresh_download_url,
            commands::verify_download_checksum,
            commands::set_global_speed_limit,
            commands::set_task_speed_limit,
            commands::open_file,
            commands::open_folder,
            commands::list_categories,
            commands::save_category,
            commands::delete_category,
            commands::get_settings,
            commands::save_settings,
            commands::list_queues,
            commands::save_queue,
            commands::delete_queue,
            commands::start_queue,
            commands::stop_queue,
            commands::preview_batch_wildcard,
            commands::add_batch_downloads,
            commands::import_url_list,
            commands::export_url_list,
            commands::start_site_grab,
            commands::cancel_site_grab,
            commands::get_app_info,
            commands::take_pending_browser_download,
            commands::open_download_window,
            commands::get_browser_integration_status,
            commands::install_native_host,
            commands::open_extension_folder,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            if let tauri::RunEvent::ExitRequested { .. } = event {
                if let Some(state) = app_handle.try_state::<AppState>() {
                    let state_clone = state.inner().clone();
                    tauri::async_runtime::block_on(async move {
                        state_clone.shutdown().await;
                    });
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use crate::background::{
        is_clipboard_download_url, resolve_existing_folder, ClipboardUrlPayload,
    };
    use crate::commands::{
        add_batch_downloads_impl, cancel_download_impl, delete_category_impl, delete_queue_impl,
        export_url_list_impl, get_app_info_impl, get_browser_integration_status_impl,
        get_download_impl, import_url_list_impl, list_downloads_impl, locate_extension_dir,
        locate_native_host_binary, native_host_manifest_path, open_extension_folder_impl,
        preview_batch_wildcard_impl, save_category_impl, save_queue_impl, save_settings_impl,
        take_pending_browser_download_impl, verify_download_checksum_impl, AppInfoDto,
        BatchPreviewDto, BrowserIntegrationStatusDto, GrabberDonePayload, GrabberItemPayload,
        ProbeInfoDto,
    };
    use crate::state::{AppState, EngineQueueExecutor};
    use chrono::Utc;
    use ddm_core::grabber::GrabbedFile;
    use ddm_core::io::compute_checksum;
    use ddm_core::queue::QueueExecutor;
    use ddm_core::{
        Category, ChecksumAlgo, DownloadQueue, DownloadStatus, DownloadTask, NewDownloadRequest,
        PostAction, Protocol, QueueSchedule,
    };
    use std::path::PathBuf;
    use std::sync::Arc;
    use uuid::Uuid;

    #[test]
    fn dto_and_event_payloads_match_contract_json() {
        let probe = ProbeInfoDto {
            url: "https://example.com/a.zip".into(),
            final_url: "https://cdn.example.com/a.zip".into(),
            filename: "a.zip".into(),
            total_size: Some(2048),
            supports_range: true,
            content_type: Some("application/zip".into()),
            protocol: Protocol::Https,
            etag: Some("\"abc\"".into()),
        };
        let probe_val = serde_json::to_value(&probe).unwrap();
        assert_eq!(probe_val["final_url"], "https://cdn.example.com/a.zip");
        assert_eq!(probe_val["supports_range"], true);
        assert_eq!(probe_val["protocol"], "https");

        let preview = BatchPreviewDto {
            total_count: 3,
            sample_urls: vec!["https://example.com/1.bin".into()],
        };
        let preview_val = serde_json::to_value(&preview).unwrap();
        assert_eq!(preview_val["total_count"], 3);
        assert_eq!(preview_val["sample_urls"][0], "https://example.com/1.bin");

        let app_info = AppInfoDto {
            version: "0.1.0".into(),
            ipc_socket_path: "/tmp/ddm.sock".into(),
            http_bridge_addr: "127.0.0.1:17420".into(),
            bridge_running: true,
            ffmpeg_available: false,
            os: "macos".into(),
        };
        let info_val = serde_json::to_value(&app_info).unwrap();
        assert_eq!(info_val["bridge_running"], true);
        assert_eq!(info_val["ffmpeg_available"], false);

        let grab_item = GrabberItemPayload {
            job_id: "job-1".into(),
            file: GrabbedFile {
                url: "https://example.com/img.png".into(),
                filename: "img.png".into(),
                relative_path: PathBuf::from("assets/img.png"),
                extension: Some("png".into()),
                depth: 1,
                source_tag: "img".into(),
                content_type: None,
                size_bytes: Some(1234),
                referer: Some("https://example.com".into()),
            },
        };
        let grab_item_val = serde_json::to_value(&grab_item).unwrap();
        assert_eq!(grab_item_val["job_id"], "job-1");
        assert_eq!(grab_item_val["file"]["filename"], "img.png");

        let grab_done = GrabberDonePayload {
            job_id: "job-1".into(),
            total_found: 5,
            error: None,
        };
        let grab_done_val = serde_json::to_value(&grab_done).unwrap();
        assert_eq!(grab_done_val["total_found"], 5);
        assert!(grab_done_val["error"].is_null());

        let clip = ClipboardUrlPayload {
            url: "https://example.com/file.tar.gz".into(),
        };
        assert_eq!(
            serde_json::to_value(&clip).unwrap()["url"],
            "https://example.com/file.tar.gz"
        );
    }

    #[test]
    fn batch_preview_and_import_export_helpers_work() {
        let preview =
            preview_batch_wildcard_impl("https://cdn.example.com/part-[001-015].zip").unwrap();
        assert_eq!(preview.total_count, 15);
        assert_eq!(preview.sample_urls.len(), 10);
        assert_eq!(
            preview.sample_urls[0],
            "https://cdn.example.com/part-001.zip"
        );

        let txt = "https://example.com/a.zip\n# comment\nhttps://example.com/b.iso\n";
        let imported_txt = import_url_list_impl(txt, "txt").unwrap();
        assert_eq!(
            imported_txt,
            vec![
                "https://example.com/a.zip",
                "https://example.com/b.iso"
            ]
        );

        let ef2 = "<\r\nhttps://example.com/c.bin\r\ncookie: sid=1\r\n>\r\n";
        let imported_ef2 = import_url_list_impl(ef2, "ef2").unwrap();
        assert_eq!(imported_ef2, vec!["https://example.com/c.bin"]);

        assert!(import_url_list_impl(txt, "yaml").is_err());
    }

    #[tokio::test]
    async fn state_commands_crud_batch_and_checksum_work() {
        let state = AppState::new_in_memory().unwrap();

        // Categories CRUD + default guard
        let custom_cat = Category {
            id: "isos".into(),
            name: "Linux ISOs".into(),
            extensions: vec!["iso".into()],
            save_dir: std::env::temp_dir(),
            icon: Some("disc".into()),
            is_default: false,
        };
        save_category_impl(&state, custom_cat.clone()).unwrap();
        assert!(state
            .db
            .list_categories()
            .unwrap()
            .iter()
            .any(|c| c.id == "isos"));
        delete_category_impl(&state, "isos").unwrap();
        assert!(delete_category_impl(&state, "general").is_err());

        // Queues CRUD + default guard
        let custom_queue = DownloadQueue {
            id: "nightly".into(),
            name: "Nightly Queue".into(),
            max_concurrent: 2,
            speed_limit_bps: Some(500_000),
            schedule: QueueSchedule::default(),
            post_action: PostAction::None,
            is_default: false,
            created_at: Utc::now(),
        };
        save_queue_impl(&state, custom_queue).unwrap();
        delete_queue_impl(&state, "nightly").unwrap();
        assert!(delete_queue_impl(&state, "main").is_err());

        // Settings save & app info
        let mut settings = state.db.get_settings().unwrap();
        settings.global_speed_limit_bps = Some(1_048_576);
        let saved = save_settings_impl(&state, settings).await.unwrap();
        assert_eq!(saved.global_speed_limit_bps, Some(1_048_576));

        let info = get_app_info_impl(&state);
        assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
        assert!(!info.bridge_running);

        // Batch downloads (queued without starting network requests)
        let batch = add_batch_downloads_impl(
            &state,
            vec!["https://example.com/file-[1-3].zip".into()],
            None,
            None,
            Some("main".into()),
            false,
        )
        .await
        .unwrap();
        assert_eq!(batch.len(), 3);
        assert_eq!(list_downloads_impl(&state).unwrap().len(), 3);

        let exported_txt = export_url_list_impl(&state, "txt").unwrap();
        assert!(exported_txt.contains("https://example.com/file-1.zip"));
        let exported_ef2 = export_url_list_impl(&state, "ef2").unwrap();
        assert!(exported_ef2.contains("https://example.com/file-2.zip"));
        let exported_json = export_url_list_impl(&state, "json").unwrap();
        assert!(exported_json.contains("https://example.com/file-3.zip"));

        // Verify checksum helper on a real temp file
        let temp_dir = std::env::temp_dir().join(format!("ddm_tauri_test_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let file_path = temp_dir.join("payload.bin");
        std::fs::write(&file_path, b"hello dolphin").unwrap();
        let sha = compute_checksum(&file_path, ChecksumAlgo::Sha256)
            .await
            .unwrap();

        let mut req = NewDownloadRequest::new("https://example.com/payload.bin");
        req.filename = Some("payload.bin".into());
        req.destination_dir = Some(temp_dir.clone());
        req.start_immediately = false;
        let task = state.engine.add_download(req).await.unwrap();
        let task_id_str = task.id.to_string();

        assert!(
            verify_download_checksum_impl(&state, &task_id_str, ChecksumAlgo::Sha256, &sha)
                .await
                .unwrap()
        );
        assert!(
            !verify_download_checksum_impl(&state, &task_id_str, ChecksumAlgo::Sha256, "deadbeef")
                .await
                .unwrap()
        );

        // Cancel & delete file
        cancel_download_impl(&state, &task_id_str, true)
            .await
            .unwrap();
        assert!(!file_path.exists());
        assert!(get_download_impl(&state, &task_id_str).is_err());

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn queue_executor_and_background_helpers_work() {
        let state = AppState::new_in_memory().unwrap();
        let executor = EngineQueueExecutor::new(Arc::clone(&state.engine));

        let mut req = NewDownloadRequest::new("https://example.com/paused.bin");
        req.start_immediately = false;
        let task: DownloadTask = state.engine.add_download(req).await.unwrap();
        assert!(!executor.is_task_active(task.id).await);
        assert_eq!(task.status, DownloadStatus::Pending);

        assert!(is_clipboard_download_url("https://example.com/archive.zip"));
        assert!(!is_clipboard_download_url("not a url"));
        assert!(!is_clipboard_download_url("mailto:user@example.com"));

        let temp_dir = std::env::temp_dir().join(format!("ddm_folder_test_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let nested_file = temp_dir.join("missing.bin");
        assert_eq!(resolve_existing_folder(&temp_dir), Some(temp_dir.clone()));
        assert_eq!(
            resolve_existing_folder(&nested_file),
            Some(temp_dir.clone())
        );
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn pending_browser_download_take_is_one_shot() {
        let state = AppState::new_in_memory().unwrap();
        let mut payload = ddm_ipc::BrowserDownloadPayload::new("https://cdn.example.com/video.mp4");
        payload.filename = Some("sample-video.mp4".into());
        payload.media_type = Some("mp4".into());
        payload.quality = Some("1080p".into());

        state
            .pending_browser_downloads
            .write()
            .await
            .insert("tok123".into(), payload.clone());

        let first = take_pending_browser_download_impl(&state, "tok123").await;
        assert_eq!(first, Some(payload));

        let second = take_pending_browser_download_impl(&state, "tok123").await;
        assert!(second.is_none());
    }

    #[tokio::test]
    async fn browser_integration_status_and_paths_work() {
        let state = AppState::new_in_memory().unwrap();
        let status = get_browser_integration_status_impl(&state, None);
        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json["bridge_running"], false);
        assert_eq!(json["http_bridge_addr"], status.http_bridge_addr);
        assert!(json["installed_browsers"].is_array());

        let dto = BrowserIntegrationStatusDto {
            bridge_running: true,
            http_bridge_addr: "127.0.0.1:17420".into(),
            native_host_binary: Some("/usr/local/bin/ddm-native-host".into()),
            installed_browsers: vec!["chrome".into(), "firefox".into()],
            extension_chrome_dir: Some("/tmp/chrome".into()),
            extension_firefox_dir: Some("/tmp/firefox".into()),
        };
        let dto_json = serde_json::to_value(&dto).unwrap();
        assert_eq!(dto_json["installed_browsers"][0], "chrome");
        assert_eq!(dto_json["extension_firefox_dir"], "/tmp/firefox");

        let home = PathBuf::from("/tmp/ddm_home_test");
        assert!(native_host_manifest_path("chrome", &home, None)
            .unwrap()
            .to_string_lossy()
            .contains("com.dolphin.downloadmanager"));
        assert!(native_host_manifest_path("unknown", &home, None).is_none());

        // Extension and native-host resource_dir fallback lookup
        let temp_res = std::env::temp_dir().join(format!("ddm_res_test_{}", Uuid::new_v4()));
        let chrome_res = temp_res.join("browser-extension").join("chrome");
        std::fs::create_dir_all(&chrome_res).unwrap();
        assert_eq!(
            locate_extension_dir(Some(&temp_res), "chrome").unwrap(),
            std::fs::canonicalize(&chrome_res).unwrap()
        );
        assert!(locate_extension_dir(Some(&temp_res), "invalid").is_none());
        assert!(open_extension_folder_impl(Some(&temp_res), "invalid").is_err());

        let bin_name = if cfg!(target_os = "windows") {
            "ddm-native-host.exe"
        } else {
            "ddm-native-host"
        };
        let temp_bin = temp_res.join(bin_name);
        std::fs::write(&temp_bin, b"stub").unwrap();
        assert!(locate_native_host_binary(Some(&temp_res)).is_some());

        let _ = std::fs::remove_dir_all(&temp_res);
    }
}
