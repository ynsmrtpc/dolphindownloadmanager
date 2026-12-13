use async_trait::async_trait;
use ddm_core::engine::DownloadEngine;
use ddm_core::Database;
use ddm_ipc::{
    read_frame, read_frame_sync, write_frame, write_frame_sync, BrowserBatchPayload,
    BrowserDownloadPayload, EngineIpcHandler, IpcClient, IpcError, IpcHandler, IpcRequest,
    IpcResponse, IpcResult, IpcServer, IpcServerConfig, LocalHttpBridge, StatusSummary, APP_NAME,
    APP_VERSION,
};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

struct MockHandler {
    downloads: Mutex<Vec<BrowserDownloadPayload>>,
    active_downloads: usize,
    total_speed_bps: u64,
}

impl MockHandler {
    fn new(active_downloads: usize, total_speed_bps: u64) -> Self {
        Self {
            downloads: Mutex::new(Vec::new()),
            active_downloads,
            total_speed_bps,
        }
    }
}

#[async_trait]
impl IpcHandler for MockHandler {
    async fn handle_add_download(&self, payload: BrowserDownloadPayload) -> IpcResult<Uuid> {
        self.downloads.lock().unwrap().push(payload);
        Ok(Uuid::new_v4())
    }

    async fn handle_add_batch(&self, payload: BrowserBatchPayload) -> IpcResult<Vec<Uuid>> {
        let mut guard = self.downloads.lock().unwrap();
        let mut ids = Vec::with_capacity(payload.items.len());
        for item in payload.items {
            guard.push(item);
            ids.push(Uuid::new_v4());
        }
        Ok(ids)
    }

    async fn handle_status(&self) -> IpcResult<StatusSummary> {
        Ok(StatusSummary {
            active_downloads: self.active_downloads,
            total_speed_bps: self.total_speed_bps,
        })
    }
}

fn temp_socket_path(label: &str) -> std::path::PathBuf {
    let short_id = &Uuid::new_v4().simple().to_string()[..8];
    let short_label = &label[..label.len().min(8)];
    std::path::PathBuf::from("/tmp").join(format!("ddm-{short_label}-{short_id}.sock"))
}

#[test]
fn payload_conversion_and_ipc_json_contract() {
    let json = r#"{
        "type": "add_download",
        "payload": {
            "url": "https://example.com/archive.zip",
            "filename": "archive.zip",
            "referer": "https://example.com/",
            "user_agent": "TestAgent/1.0",
            "cookies": "sid=abc",
            "headers": null,
            "media_type": "archive",
            "quality": "1080p"
        }
    }"#;

    let req: IpcRequest = serde_json::from_str(json).expect("deserialize AddDownload");
    match &req {
        IpcRequest::AddDownload { payload } => {
            assert_eq!(payload.url, "https://example.com/archive.zip");
            assert!(payload.headers.is_empty());
            assert_eq!(payload.media_type.as_deref(), Some("archive"));
            assert_eq!(payload.quality.as_deref(), Some("1080p"));

            let core_req = payload.to_new_download_request();
            assert_eq!(core_req.url, "https://example.com/archive.zip");
            assert_eq!(core_req.filename.as_deref(), Some("archive.zip"));
            assert_eq!(core_req.referer.as_deref(), Some("https://example.com/"));
            assert_eq!(core_req.user_agent.as_deref(), Some("TestAgent/1.0"));
            assert_eq!(core_req.cookies.as_deref(), Some("sid=abc"));
            assert_eq!(
                core_req.headers.get("X-DDM-Quality").map(String::as_str),
                Some("1080p")
            );
            assert_eq!(
                core_req.headers.get("X-DDM-Media-Type").map(String::as_str),
                Some("archive")
            );
            assert!(core_req.start_immediately);
        }
        other => panic!("unexpected variant: {other:?}"),
    }

    let ping_req: IpcRequest = serde_json::from_str(r#"{"type":"ping"}"#).unwrap();
    assert_eq!(ping_req, IpcRequest::Ping);

    let status_req: IpcRequest = serde_json::from_str(r#"{"type":"get_status"}"#).unwrap();
    assert_eq!(status_req, IpcRequest::GetStatus);

    let pong = IpcResponse::pong();
    let pong_val: serde_json::Value = serde_json::to_value(&pong).unwrap();
    assert_eq!(pong_val["ok"], true);
    assert_eq!(pong_val["version"], APP_VERSION);
    assert_eq!(pong_val["app"], APP_NAME);

    let err_resp = IpcResponse::error("boom");
    let err_roundtrip: IpcResponse =
        serde_json::from_str(&serde_json::to_string(&err_resp).unwrap()).unwrap();
    assert!(!err_roundtrip.is_ok());
    assert_eq!(err_roundtrip, err_resp);

    // Disguised .txt HLS + dual audio_url payload mapping
    let hls_json = r#"{
        "type": "add_download",
        "payload": {
            "url": "https://cdn.example.com/sublist_2.txt",
            "audio_url": "https://cdn.example.com/sublist_aud1.txt",
            "filename": "sublist_2.txt",
            "media_type": "hls",
            "page_title": "Sample Film 1080p"
        }
    }"#;
    let hls_req: IpcRequest = serde_json::from_str(hls_json).expect("deserialize HLS AddDownload");
    match hls_req {
        IpcRequest::AddDownload { payload } => {
            let core_req = payload.to_new_download_request();
            assert_eq!(core_req.protocol, Some(ddm_core::Protocol::Hls));
            assert_eq!(
                core_req.audio_url.as_deref(),
                Some("https://cdn.example.com/sublist_aud1.txt")
            );
            assert_eq!(core_req.filename.as_deref(), Some("sublist_2.mp4"));

            let mut title_only = payload.clone();
            title_only.filename = None;
            let title_req = title_only.to_new_download_request();
            assert_eq!(title_req.filename.as_deref(), Some("Sample Film 1080p.mp4"));
        }
        other => panic!("unexpected variant: {other:?}"),
    }
}

#[tokio::test]
async fn length_prefixed_framing_roundtrip_async_and_sync() {
    let payload = br#"{"type":"ping"}"#;
    let mut sync_buf = Vec::new();
    write_frame_sync(&mut sync_buf, payload).unwrap();
    assert_eq!(&sync_buf[..4], &(payload.len() as u32).to_le_bytes());

    let mut cursor = std::io::Cursor::new(&sync_buf);
    assert_eq!(read_frame_sync(&mut cursor).unwrap().as_deref(), Some(payload.as_slice()));
    assert_eq!(read_frame_sync(&mut cursor).unwrap(), None);

    let mut async_buf = Vec::new();
    write_frame(&mut async_buf, payload).await.unwrap();
    let mut async_cursor = std::io::Cursor::new(&async_buf);
    assert_eq!(
        read_frame(&mut async_cursor).await.unwrap().as_deref(),
        Some(payload.as_slice())
    );
    assert_eq!(read_frame(&mut async_cursor).await.unwrap(), None);

    let mut truncated = std::io::Cursor::new(&sync_buf[..6]);
    assert!(matches!(
        read_frame(&mut truncated).await,
        Err(IpcError::UnexpectedEof)
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn unix_socket_ipc_server_and_client_roundtrip() {
    let sock_path = temp_socket_path("unix-roundtrip");
    let handler = Arc::new(MockHandler::new(3, 1_500_000));
    let cancel = CancellationToken::new();

    let server = IpcServer::bind(
        IpcServerConfig {
            socket_path: sock_path.clone(),
            http_addr: None,
        },
        handler.clone(),
    )
    .await
    .expect("bind unix IPC server");

    let server_handle = server.spawn(cancel.clone());
    let client = IpcClient::with_socket(&sock_path).with_http_addr(None);

    let pong = client.send(&IpcRequest::Ping).await.expect("ping");
    assert_eq!(pong, IpcResponse::pong());

    let dl_resp = client
        .send(&IpcRequest::AddDownload {
            payload: BrowserDownloadPayload::new("https://example.com/video.mp4"),
        })
        .await
        .expect("add_download");
    assert!(matches!(dl_resp, IpcResponse::DownloadAdded { ok: true, .. }));

    let batch_resp = client
        .send(&IpcRequest::AddBatch {
            payload: BrowserBatchPayload {
                items: vec![
                    BrowserDownloadPayload::new("https://example.com/1.zip"),
                    BrowserDownloadPayload::new("https://example.com/2.zip"),
                ],
            },
        })
        .await
        .expect("add_batch");
    match batch_resp {
        IpcResponse::BatchAdded { ok, task_ids } => {
            assert!(ok);
            assert_eq!(task_ids.len(), 2);
        }
        other => panic!("unexpected response: {other:?}"),
    }

    let status = client.send(&IpcRequest::GetStatus).await.expect("status");
    assert_eq!(
        status,
        IpcResponse::Status {
            ok: true,
            active_downloads: 3,
            total_speed_bps: 1_500_000,
        }
    );

    assert_eq!(handler.downloads.lock().unwrap().len(), 3);

    cancel.cancel();
    server_handle.await.unwrap().unwrap();
    assert!(!sock_path.exists());
}

async fn raw_http_call(addr: SocketAddr, request: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    let mut out = Vec::new();
    stream.read_to_end(&mut out).await.unwrap();
    String::from_utf8(out).unwrap()
}

#[tokio::test]
async fn http_bridge_endpoints_cors_and_fallback() {
    let handler = Arc::new(MockHandler::new(2, 42_000));
    let cancel = CancellationToken::new();
    let bridge = LocalHttpBridge::bind("127.0.0.1:0".parse().unwrap(), handler.clone())
        .await
        .expect("bind http bridge");
    let addr = bridge.local_addr();
    let bridge_handle = bridge.spawn(cancel.clone());

    // 1. OPTIONS CORS preflight
    let preflight = raw_http_call(
        addr,
        "OPTIONS /api/v1/download HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: chrome-extension://abc\r\n\r\n",
    )
    .await;
    assert!(preflight.starts_with("HTTP/1.1 204 No Content"));
    assert!(preflight.contains("Access-Control-Allow-Origin: *"));

    // 2. GET /api/v1/ping
    let ping_raw = raw_http_call(addr, "GET /api/v1/ping HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").await;
    assert!(ping_raw.starts_with("HTTP/1.1 200 OK"));
    let (_, ping_body) = ping_raw.split_once("\r\n\r\n").unwrap();
    let ping_json: serde_json::Value = serde_json::from_str(ping_body).unwrap();
    assert_eq!(ping_json["ok"], true);
    assert_eq!(ping_json["app"], APP_NAME);

    // 3. POST /api/v1/download
    let dl_payload = r#"{"url":"https://example.com/file.iso","filename":"file.iso"}"#;
    let dl_req = format!(
        "POST /api/v1/download HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        dl_payload.len(),
        dl_payload
    );
    let dl_raw = raw_http_call(addr, &dl_req).await;
    assert!(dl_raw.starts_with("HTTP/1.1 200 OK"));
    let (_, dl_body) = dl_raw.split_once("\r\n\r\n").unwrap();
    let dl_json: serde_json::Value = serde_json::from_str(dl_body).unwrap();
    assert_eq!(dl_json["ok"], true);
    assert!(Uuid::parse_str(dl_json["task_id"].as_str().unwrap()).is_ok());

    // 4. POST /api/v1/batch
    let batch_payload = r#"{"items":[{"url":"https://example.com/a.zip"},{"url":"https://example.com/b.zip"}]}"#;
    let batch_req = format!(
        "POST /api/v1/batch HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        batch_payload.len(),
        batch_payload
    );
    let batch_raw = raw_http_call(addr, &batch_req).await;
    assert!(batch_raw.starts_with("HTTP/1.1 200 OK"));
    let (_, batch_body) = batch_raw.split_once("\r\n\r\n").unwrap();
    let batch_json: serde_json::Value = serde_json::from_str(batch_body).unwrap();
    assert_eq!(batch_json["ok"], true);
    assert_eq!(batch_json["task_ids"].as_array().unwrap().len(), 2);

    // 5. GET /api/v1/status
    let status_raw =
        raw_http_call(addr, "GET /api/v1/status HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").await;
    let (_, status_body) = status_raw.split_once("\r\n\r\n").unwrap();
    let status_json: serde_json::Value = serde_json::from_str(status_body).unwrap();
    assert_eq!(status_json["ok"], true);
    assert_eq!(status_json["active_downloads"], 2);
    assert_eq!(status_json["total_speed_bps"], 42_000);

    // 6. Invalid payload -> 400 with CORS header
    let bad_payload = r#"{"url":"   "}"#;
    let bad_req = format!(
        "POST /api/v1/download HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n{}",
        bad_payload.len(),
        bad_payload
    );
    let bad_raw = raw_http_call(addr, &bad_req).await;
    assert!(bad_raw.starts_with("HTTP/1.1 400 Bad Request"));
    assert!(bad_raw.contains("Access-Control-Allow-Origin: *"));

    // 7. IpcClient::send_with_fallback falls back to HTTP when socket does not exist
    let missing_sock = temp_socket_path("nonexistent");
    let client = IpcClient::with_socket(missing_sock).with_http_addr(Some(addr));
    let fallback_ping = client.send_with_fallback(&IpcRequest::Ping).await.unwrap();
    assert_eq!(fallback_ping, IpcResponse::pong());

    let fallback_dl = client
        .send_with_fallback(&IpcRequest::AddDownload {
            payload: BrowserDownloadPayload {
                url: "https://example.com/fallback.tar.gz".into(),
                filename: None,
                referer: None,
                user_agent: None,
                cookies: None,
                headers: HashMap::new(),
                media_type: None,
                audio_url: None,
                quality: None,
                show_dialog: None,
                page_title: None,
                playlist_text: None,
                audio_playlist_text: None,
                subtitles: Vec::new(),
            },
        })
        .await
        .unwrap();
    assert!(matches!(
        fallback_dl,
        IpcResponse::DownloadAdded { ok: true, .. }
    ));

    cancel.cancel();
    bridge_handle.await.unwrap().unwrap();
}

#[tokio::test]
async fn engine_ipc_handler_reports_status() {
    let db = Arc::new(Database::in_memory().unwrap());
    let engine = DownloadEngine::new(db);
    let handler = EngineIpcHandler::new(engine.clone());

    let status = handler.handle_status().await.unwrap();
    assert_eq!(status.active_downloads, 0);
    assert_eq!(status.total_speed_bps, 0);

    engine.shutdown().await;
}

#[test]
fn page_title_derives_sanitized_filename_when_filename_missing() {
    let mut payload = BrowserDownloadPayload::new("https://cdn.example.com/hls/master.m3u8?token=1");
    payload.page_title = Some("  My: Cool / Video? *Title* <1080p>  ".to_string());
    payload.media_type = Some("hls".to_string());

    let req = payload.to_new_download_request();
    assert_eq!(
        req.filename.as_deref(),
        Some("My Cool Video Title 1080p.mp4")
    );

    // Explicit filename takes precedence over page_title
    payload.filename = Some("explicit_name.mkv".to_string());
    let req2 = payload.to_new_download_request();
    assert_eq!(req2.filename.as_deref(), Some("explicit_name.mkv"));

    // Path traversal / pure punctuation page_title yields None
    let mut bad = BrowserDownloadPayload::new("https://example.com/file.zip");
    bad.page_title = Some("///..\\\\:".to_string());
    assert_eq!(bad.to_new_download_request().filename, None);
}

#[test]
fn browser_payload_propagates_cached_hls_playlist_texts() {
    let mut payload =
        BrowserDownloadPayload::new("https://cdn.example.com/hls/sublist_2.txt?s=1");
    payload.media_type = Some("hls".to_string());
    payload.audio_url = Some("https://cdn.example.com/hls/sublist_aud1.txt?s=1".to_string());
    payload.referer = Some("https://rapidrame.example/embed/42".to_string());
    payload.playlist_text =
        Some("#EXTM3U\n#EXTINF:4.0,\nseg0.jpg\n#EXT-X-ENDLIST\n".to_string());
    payload.audio_playlist_text =
        Some("#EXTM3U\n#EXTINF:4.0,\naud0.txt\n#EXT-X-ENDLIST\n".to_string());
    payload.subtitles = vec![ddm_core::SubtitleTrack {
        url: "https://cdn.example.com/subs/tr.vtt".to_string(),
        label: Some("Türkçe".to_string()),
        language: Some("tr".to_string()),
        format: Some("vtt".to_string()),
        content: Some("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nSelam\n".to_string()),
    }];

    let json = serde_json::to_string(&payload).unwrap();
    let parsed: BrowserDownloadPayload = serde_json::from_str(&json).unwrap();
    let req = parsed.to_new_download_request();

    assert_eq!(req.protocol, Some(ddm_core::Protocol::Hls));
    assert_eq!(req.playlist_text, payload.playlist_text);
    assert_eq!(req.audio_playlist_text, payload.audio_playlist_text);
    assert_eq!(req.subtitles, payload.subtitles);
}

#[tokio::test]
async fn engine_ipc_handler_dialog_notifier_flow() {
    let db = Arc::new(Database::in_memory().unwrap());
    let engine = DownloadEngine::new(db.clone());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let handler = Arc::new(EngineIpcHandler::new(engine.clone()).with_dialog_notifier(tx));

    let cancel = CancellationToken::new();
    let bridge = LocalHttpBridge::bind("127.0.0.1:0".parse().unwrap(), handler.clone())
        .await
        .unwrap();
    let addr = bridge.local_addr();
    let bridge_handle = bridge.spawn(cancel.clone());

    // 1. Default show_dialog (None / true) forwards to UI notifier and returns "dialog-pending"
    let mut payload = BrowserDownloadPayload::new("https://example.com/movie.mp4");
    payload.page_title = Some("Example Movie".to_string());

    let client = IpcClient::with_socket(temp_socket_path("dialog")).with_http_addr(Some(addr));
    let resp = client
        .send_http(&IpcRequest::AddDownload {
            payload: payload.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        resp,
        IpcResponse::DownloadAdded {
            ok: true,
            task_id: "dialog-pending".to_string(),
        }
    );

    let received = rx.try_recv().expect("dialog notifier should receive payload");
    assert_eq!(received.url, "https://example.com/movie.mp4");
    assert_eq!(received.page_title.as_deref(), Some("Example Movie"));
    assert!(
        db.list_downloads(None, None, None).unwrap().is_empty(),
        "download must NOT be auto-started while waiting for dialog"
    );

    // 2. Explicit show_dialog: Some(false) bypasses dialog and adds download immediately
    let mut immediate = BrowserDownloadPayload::new("http://127.0.0.1:1/nonexistent.bin");
    immediate.show_dialog = Some(false);
    let resp2 = client
        .send_http(&IpcRequest::AddDownload { payload: immediate })
        .await
        .unwrap();
    match resp2 {
        IpcResponse::DownloadAdded { ok, task_id } => {
            assert!(ok);
            assert_ne!(task_id, "dialog-pending");
            assert!(Uuid::parse_str(&task_id).is_ok());
        }
        other => panic!("expected DownloadAdded with UUID, got {other:?}"),
    }
    assert!(rx.try_recv().is_err(), "show_dialog=false must not notify dialog");
    assert_eq!(db.list_downloads(None, None, None).unwrap().len(), 1);

    cancel.cancel();
    bridge_handle.await.unwrap().unwrap();
    engine.shutdown().await;
}
