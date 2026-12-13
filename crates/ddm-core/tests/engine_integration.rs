use ddm_core::engine::DownloadEngine;
use ddm_core::media::find_ffmpeg;
use ddm_core::models::{
    ChecksumAlgo, DownloadEvent, DownloadStatus, DuplicatePolicy, NewDownloadRequest, Protocol,
};
use ddm_core::storage::Database;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use uuid::Uuid;

struct MockServerConfig {
    payload: Arc<Vec<u8>>,
    etag: String,
    supports_range: bool,
    reject_head: bool,
    content_disposition: Option<String>,
    /// Optional delay per 32 KiB chunk when requested range starts at <= threshold.
    slow_if_start_at_most: Option<(u64, Duration)>,
    /// Global chunk throttle delay for every response.
    chunk_delay: Option<Duration>,
    /// If set, returns this HTTP status for all requests.
    forced_status: Option<u16>,
    /// If true, rejects requests unless `required_header` matches.
    required_header: Option<(String, String)>,
    /// If set, drops connection after sending N bytes on GET.
    drop_after_bytes: Option<usize>,
    /// Dynamic toggle to expire link mid-flight.
    expired: AtomicBool,
    /// Counters
    get_requests: AtomicUsize,
    range_requests: AtomicUsize,
}

impl MockServerConfig {
    fn new(payload: Arc<Vec<u8>>, etag: &str) -> Self {
        Self {
            payload,
            etag: etag.to_string(),
            supports_range: true,
            reject_head: false,
            content_disposition: None,
            slow_if_start_at_most: None,
            chunk_delay: None,
            forced_status: None,
            required_header: None,
            drop_after_bytes: None,
            expired: AtomicBool::new(false),
            get_requests: AtomicUsize::new(0),
            range_requests: AtomicUsize::new(0),
        }
    }
}

async fn spawn_mock_server(cfg: Arc<MockServerConfig>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());

    let handle = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let cfg = Arc::clone(&cfg);
            tokio::spawn(async move {
                let (reader, mut writer) = stream.into_split();
                let mut buf_reader = BufReader::new(reader);

                let mut request_line = String::new();
                if buf_reader.read_line(&mut request_line).await.unwrap_or(0) == 0 {
                    return;
                }
                let mut parts = request_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let _path = parts.next().unwrap_or("/");

                let mut headers = HashMap::new();
                loop {
                    let mut line = String::new();
                    if buf_reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        break;
                    }
                    let trimmed = line.trim_end_matches(['\r', '\n']);
                    if trimmed.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = trimmed.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }

                if cfg.expired.load(Ordering::SeqCst) {
                    let _ = writer
                        .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                    return;
                }

                if let Some(status) = cfg.forced_status {
                    let msg = format!(
                        "HTTP/1.1 {status} Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = writer.write_all(msg.as_bytes()).await;
                    return;
                }

                if let Some((ref rk, ref rv)) = cfg.required_header {
                    let actual = headers.get(&rk.to_ascii_lowercase());
                    if actual.map(|s| s.as_str()) != Some(rv.as_str()) {
                        let _ = writer
                            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                        return;
                    }
                }

                if method.eq_ignore_ascii_case("HEAD") {
                    if cfg.reject_head {
                        let _ = writer
                            .write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                        return;
                    }
                    let mut resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: {}\r\nAccept-Ranges: {}\r\nConnection: close\r\n",
                        cfg.payload.len(),
                        cfg.etag,
                        if cfg.supports_range { "bytes" } else { "none" }
                    );
                    if let Some(ref cd) = cfg.content_disposition {
                        resp.push_str(&format!("Content-Disposition: {cd}\r\n"));
                    }
                    resp.push_str("\r\n");
                    let _ = writer.write_all(resp.as_bytes()).await;
                    return;
                }

                cfg.get_requests.fetch_add(1, Ordering::SeqCst);

                let total = cfg.payload.len() as u64;
                let parsed_range = if cfg.supports_range {
                    headers
                        .get("range")
                        .and_then(|r| parse_range_header(r, total))
                } else {
                    None
                };

                let (status_line, start, end) = if let Some((s, e)) = parsed_range {
                    cfg.range_requests.fetch_add(1, Ordering::SeqCst);
                    (
                        format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {s}-{e}/{total}\r\n"
                        ),
                        s as usize,
                        e as usize,
                    )
                } else {
                    (
                        "HTTP/1.1 200 OK\r\n".to_string(),
                        0usize,
                        cfg.payload.len().saturating_sub(1),
                    )
                };

                let slice: &[u8] = if cfg.payload.is_empty() {
                    &[]
                } else {
                    &cfg.payload[start..=end]
                };

                let mut resp = format!(
                    "{status_line}Content-Length: {}\r\nETag: {}\r\nAccept-Ranges: {}\r\nConnection: close\r\n",
                    slice.len(),
                    cfg.etag,
                    if cfg.supports_range { "bytes" } else { "none" }
                );
                if let Some(ref cd) = cfg.content_disposition {
                    resp.push_str(&format!("Content-Disposition: {cd}\r\n"));
                }
                resp.push_str("\r\n");

                if writer.write_all(resp.as_bytes()).await.is_err() {
                    return;
                }

                let mut delay = cfg.chunk_delay;
                if let Some((threshold, slow_d)) = cfg.slow_if_start_at_most {
                    if (start as u64) <= threshold {
                        delay = Some(slow_d);
                    }
                }

                let mut sent = 0usize;
                for chunk in slice.chunks(32 * 1024) {
                    if let Some(d) = delay {
                        tokio::time::sleep(d).await;
                    }
                    if cfg.expired.load(Ordering::SeqCst) {
                        return;
                    }
                    if let Some(limit) = cfg.drop_after_bytes {
                        if sent >= limit {
                            return; // Simulate abrupt TCP drop
                        }
                    }
                    if writer.write_all(chunk).await.is_err() {
                        return;
                    }
                    sent += chunk.len();
                }
                let _ = writer.shutdown().await;
            });
        }
    });

    (base_url, handle)
}

fn parse_range_header(val: &str, total: u64) -> Option<(u64, u64)> {
    let spec = val.trim().strip_prefix("bytes=")?;
    let (s, e) = spec.split_once('-')?;
    let start = s.trim().parse::<u64>().ok()?;
    let end = if e.trim().is_empty() {
        total.saturating_sub(1)
    } else {
        e.trim().parse::<u64>().ok()?.min(total.saturating_sub(1))
    };
    if start <= end && start < total {
        Some((start, end))
    } else {
        None
    }
}

fn deterministic_payload(size: usize) -> (Arc<Vec<u8>>, String) {
    let mut data = Vec::with_capacity(size);
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    for _ in 0..size {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        data.push((state >> 56) as u8);
    }
    let mut hasher = Sha256::new();
    hasher.update(&data);
    let sha = hex::encode(hasher.finalize());
    (Arc::new(data), sha)
}

fn temp_test_dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("ddm_eng_test_{name}_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn fast_retry_db(dest_dir: &Path) -> Arc<Database> {
    let db = Arc::new(Database::in_memory().unwrap());
    let mut settings = db.get_settings().unwrap();
    settings.default_download_dir = dest_dir.to_path_buf();
    settings.retry_delay_secs = 0; // 50ms exponential base for fast deterministic tests
    settings.max_retries = 4;
    db.save_settings(&settings).unwrap();
    db
}

async fn wait_for_terminal_event(
    rx: &mut broadcast::Receiver<DownloadEvent>,
    task_id: Uuid,
    timeout_secs: u64,
) -> DownloadEvent {
    let deadline = tokio::time::sleep(Duration::from_secs(timeout_secs));
    tokio::pin!(deadline);

    loop {
        tokio::select! {
            _ = &mut deadline => panic!("timed out waiting for terminal event for {task_id}"),
            msg = rx.recv() => {
                match msg {
                    Ok(ev @ DownloadEvent::TaskCompleted { task_id: id, .. }) if id == task_id => return ev,
                    Ok(ev @ DownloadEvent::TaskFailed { task_id: id, .. }) if id == task_id => return ev,
                    Ok(DownloadEvent::StatusChanged { task_id: id, new_status: DownloadStatus::Cancelled, .. }) if id == task_id => {
                        return DownloadEvent::StatusChanged {
                            task_id: id,
                            old_status: DownloadStatus::Downloading,
                            new_status: DownloadStatus::Cancelled,
                        };
                    }
                    Ok(_) => continue,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(e) => panic!("event channel closed unexpectedly: {e}"),
                }
            }
        }
    }
}

#[tokio::test]
async fn a_multi_segment_work_stealing_and_sha256_match() {
    let dir = temp_test_dir("work_steal");
    let db = fast_retry_db(&dir);
    let engine = DownloadEngine::new(Arc::clone(&db));

    // 2 MiB payload; segment 0 is throttled slowly so workers 1..3 finish and steal from segment 0.
    let (payload, expected_sha) = deterministic_payload(2 * 1024 * 1024);
    let mut cfg = MockServerConfig::new(Arc::clone(&payload), "\"ws-v1\"");
    cfg.reject_head = true; // Also exercises HEAD -> GET Range: bytes=0-0 fallback
    cfg.slow_if_start_at_most = Some((0, Duration::from_millis(60)));
    cfg.content_disposition =
        Some("attachment; filename=\"fallback.bin\"; filename*=UTF-8''stolen%20release.bin".to_string());
    let cfg = Arc::new(cfg);
    let (base_url, server_handle) = spawn_mock_server(Arc::clone(&cfg)).await;

    let mut rx = engine.subscribe();
    let mut req = NewDownloadRequest::new(format!("{base_url}/ignored-name.bin"));
    req.destination_dir = Some(dir.clone());
    req.max_segments = Some(4);
    req.expected_checksum = Some(expected_sha.clone());
    req.checksum_algo = Some(ChecksumAlgo::Sha256);

    let task = engine.add_download(req).await.unwrap();
    let event = wait_for_terminal_event(&mut rx, task.id, 15).await;

    let output_path = match event {
        DownloadEvent::TaskCompleted {
            output_path,
            total_bytes,
            ..
        } => {
            assert_eq!(total_bytes, payload.len() as u64);
            output_path
        }
        other => panic!("expected TaskCompleted, got {other:?}"),
    };

    assert_eq!(
        output_path.file_name().unwrap().to_str().unwrap(),
        "stolen release.bin"
    );

    let actual_bytes = std::fs::read(&output_path).unwrap();
    assert_eq!(actual_bytes, *payload);

    // Work stealing must have created more than the 4 initial segments!
    let persisted_segs = db.get_segments_for_task(task.id).unwrap();
    assert!(
        persisted_segs.len() > 4,
        "expected work-stealing to split slow segment (>4 segments), got {}",
        persisted_segs.len()
    );
    assert!(cfg.range_requests.load(Ordering::SeqCst) > 4);

    engine.shutdown().await;
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn b_pause_mid_download_and_resume_to_completion() {
    let dir = temp_test_dir("pause_resume");
    let db = fast_retry_db(&dir);
    let engine = DownloadEngine::new(Arc::clone(&db));

    let (payload, expected_sha) = deterministic_payload(1024 * 1024); // 1 MiB
    let mut cfg = MockServerConfig::new(Arc::clone(&payload), "\"pr-v1\"");
    cfg.chunk_delay = Some(Duration::from_millis(35));
    let cfg = Arc::new(cfg);
    let (base_url, server_handle) = spawn_mock_server(Arc::clone(&cfg)).await;

    let mut rx = engine.subscribe();
    let mut req = NewDownloadRequest::new(format!("{base_url}/archive.bin"));
    req.destination_dir = Some(dir.clone());
    req.filename = Some("archive.bin".to_string());
    req.max_segments = Some(4);
    req.expected_checksum = Some(expected_sha);
    req.checksum_algo = Some(ChecksumAlgo::Sha256);

    let task = engine.add_download(req).await.unwrap();

    // Wait until some progress has been made, then pause.
    loop {
        match rx.recv().await.unwrap() {
            DownloadEvent::Progress(snap) if snap.task_id == task.id && snap.downloaded_bytes >= 64 * 1024 => {
                break;
            }
            _ => continue,
        }
    }

    engine.pause_download(task.id).await.unwrap();
    assert!(!engine.is_task_active(task.id).await);

    let paused_task = db.get_download(task.id).unwrap().unwrap();
    assert_eq!(paused_task.status, DownloadStatus::Paused);
    assert!(paused_task.downloaded_bytes > 0);
    assert!(paused_task.downloaded_bytes < payload.len() as u64);
    assert!(dir.join("archive.bin.ddmpart").exists());

    // Speed up remaining delivery and resume.
    engine.resume_download(task.id).await.unwrap();
    let ev = wait_for_terminal_event(&mut rx, task.id, 15).await;
    assert!(matches!(ev, DownloadEvent::TaskCompleted { .. }));

    let final_bytes = std::fs::read(dir.join("archive.bin")).unwrap();
    assert_eq!(final_bytes, *payload);
    assert!(!dir.join("archive.bin.ddmpart").exists());

    engine.shutdown().await;
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn c_speed_limiting_accuracy() {
    let dir = temp_test_dir("speed_limit");
    let db = fast_retry_db(&dir);
    let engine = DownloadEngine::new(Arc::clone(&db));

    // 320 KiB at 160 KiB/s -> theoretical ~2.0s
    let (payload, expected_sha) = deterministic_payload(320 * 1024);
    let cfg = Arc::new(MockServerConfig::new(Arc::clone(&payload), "\"sl-v1\""));
    let (base_url, server_handle) = spawn_mock_server(cfg).await;

    let mut rx = engine.subscribe();
    let mut req = NewDownloadRequest::new(format!("{base_url}/throttled.bin"));
    req.destination_dir = Some(dir.clone());
    req.filename = Some("throttled.bin".to_string());
    req.max_segments = Some(2);
    req.speed_limit_bps = Some(160 * 1024);
    req.expected_checksum = Some(expected_sha);
    req.checksum_algo = Some(ChecksumAlgo::Sha256);

    let started = Instant::now();
    let task = engine.add_download(req).await.unwrap();
    let ev = wait_for_terminal_event(&mut rx, task.id, 15).await;
    let elapsed = started.elapsed();

    assert!(matches!(ev, DownloadEvent::TaskCompleted { .. }));
    assert!(
        elapsed >= Duration::from_millis(1400) && elapsed <= Duration::from_millis(3800),
        "expected throttled 320KiB @ 160KiB/s to take ~2.0s, took {elapsed:?}"
    );
    assert_eq!(std::fs::read(dir.join("throttled.bin")).unwrap(), *payload);

    engine.shutdown().await;
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn d_non_range_single_stream_fallback() {
    let dir = temp_test_dir("non_range");
    let db = fast_retry_db(&dir);
    let engine = DownloadEngine::new(Arc::clone(&db));

    let (payload, expected_sha) = deterministic_payload(600 * 1024);
    let mut cfg = MockServerConfig::new(Arc::clone(&payload), "\"nr-v1\"");
    cfg.supports_range = false;
    let cfg = Arc::new(cfg);
    let (base_url, server_handle) = spawn_mock_server(Arc::clone(&cfg)).await;

    let mut rx = engine.subscribe();
    let mut req = NewDownloadRequest::new(format!("{base_url}/stream.bin"));
    req.destination_dir = Some(dir.clone());
    req.filename = Some("stream.bin".to_string());
    req.max_segments = Some(8);
    req.expected_checksum = Some(expected_sha);
    req.checksum_algo = Some(ChecksumAlgo::Sha256);

    let task = engine.add_download(req).await.unwrap();
    let ev = wait_for_terminal_event(&mut rx, task.id, 15).await;
    assert!(matches!(ev, DownloadEvent::TaskCompleted { .. }));

    let saved = db.get_download(task.id).unwrap().unwrap();
    assert!(!saved.resumable);
    assert_eq!(db.get_segments_for_task(task.id).unwrap().len(), 1);
    assert_eq!(std::fs::read(dir.join("stream.bin")).unwrap(), *payload);

    engine.shutdown().await;
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn e_mirror_failover_and_retry() {
    let dir = temp_test_dir("mirror_failover");
    let db = fast_retry_db(&dir);
    let engine = DownloadEngine::new(Arc::clone(&db));

    let (payload, expected_sha) = deterministic_payload(640 * 1024);

    // Primary returns 500 Internal Server Error.
    let mut bad_cfg = MockServerConfig::new(Arc::clone(&payload), "\"mf-v1\"");
    bad_cfg.forced_status = Some(500);
    let (bad_url, bad_handle) = spawn_mock_server(Arc::new(bad_cfg)).await;

    // Mirror works cleanly.
    let good_cfg = Arc::new(MockServerConfig::new(Arc::clone(&payload), "\"mf-v1\""));
    let (good_url, good_handle) = spawn_mock_server(Arc::clone(&good_cfg)).await;

    let mut rx = engine.subscribe();
    let mut req = NewDownloadRequest::new(format!("{bad_url}/pkg.tar.gz"));
    req.destination_dir = Some(dir.clone());
    req.filename = Some("pkg.tar.gz".to_string());
    req.max_segments = Some(4);
    req.expected_checksum = Some(expected_sha);
    req.checksum_algo = Some(ChecksumAlgo::Sha256);

    let task = engine
        .add_download_with_mirrors(req, vec![format!("{good_url}/pkg.tar.gz")])
        .await
        .unwrap();

    let ev = wait_for_terminal_event(&mut rx, task.id, 15).await;
    assert!(matches!(ev, DownloadEvent::TaskCompleted { .. }));
    assert_eq!(std::fs::read(dir.join("pkg.tar.gz")).unwrap(), *payload);

    engine.shutdown().await;
    bad_handle.abort();
    good_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn f_refresh_download_url_on_expired_link() {
    let dir = temp_test_dir("refresh_url");
    let db = fast_retry_db(&dir);
    let engine = DownloadEngine::new(Arc::clone(&db));

    let (payload, expected_sha) = deterministic_payload(1536 * 1024);
    let mut cfg = MockServerConfig::new(Arc::clone(&payload), "\"exp-v1\"");
    cfg.chunk_delay = Some(Duration::from_millis(45));
    let cfg = Arc::new(cfg);
    let (url1, handle1) = spawn_mock_server(Arc::clone(&cfg)).await;

    // Fresh server requiring a new auth header token.
    let mut fresh_cfg = MockServerConfig::new(Arc::clone(&payload), "\"exp-v1\"");
    fresh_cfg.required_header = Some(("x-auth-token".to_string(), "fresh-token-123".to_string()));
    let fresh_cfg = Arc::new(fresh_cfg);
    let (url2, handle2) = spawn_mock_server(Arc::clone(&fresh_cfg)).await;

    let mut rx = engine.subscribe();
    let mut req = NewDownloadRequest::new(format!("{url1}/signed.bin"));
    req.destination_dir = Some(dir.clone());
    req.filename = Some("signed.bin".to_string());
    req.max_segments = Some(4);
    req.expected_checksum = Some(expected_sha);
    req.checksum_algo = Some(ChecksumAlgo::Sha256);

    let task = engine.add_download(req).await.unwrap();

    // Let some bytes download, then expire the link so active workers fail with 403.
    loop {
        match rx.recv().await.unwrap() {
            DownloadEvent::Progress(snap) if snap.task_id == task.id && snap.downloaded_bytes >= 64 * 1024 => {
                break;
            }
            _ => continue,
        }
    }
    cfg.expired.store(true, Ordering::SeqCst);

    let failed_ev = wait_for_terminal_event(&mut rx, task.id, 15).await;
    match failed_ev {
        DownloadEvent::TaskFailed { retryable, .. } => assert!(retryable),
        other => panic!("expected TaskFailed on expired 403 link, got {other:?}"),
    }

    let failed_task = db.get_download(task.id).unwrap().unwrap();
    assert_eq!(failed_task.status, DownloadStatus::Failed);
    let saved_bytes = failed_task.downloaded_bytes;
    assert!(saved_bytes > 0);

    // Refresh URL with new auth header and resume from saved progress.
    let mut new_headers = HashMap::new();
    new_headers.insert("X-Auth-Token".to_string(), "fresh-token-123".to_string());
    let updated = engine
        .refresh_download_url(task.id, format!("{url2}/signed-new.bin"), new_headers)
        .await
        .unwrap();
    assert_eq!(updated.status, DownloadStatus::Paused);

    engine.resume_download(task.id).await.unwrap();
    let done_ev = wait_for_terminal_event(&mut rx, task.id, 15).await;
    assert!(matches!(done_ev, DownloadEvent::TaskCompleted { .. }));
    assert_eq!(std::fs::read(dir.join("signed.bin")).unwrap(), *payload);

    engine.shutdown().await;
    handle1.abort();
    handle2.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn g_duplicate_filename_policies() {
    let dir = temp_test_dir("dup_policy");
    let db = fast_retry_db(&dir);
    let engine = DownloadEngine::new(Arc::clone(&db));

    let (payload, _) = deterministic_payload(128 * 1024);
    let cfg = Arc::new(MockServerConfig::new(Arc::clone(&payload), "\"dup-v1\""));
    let (base_url, server_handle) = spawn_mock_server(cfg).await;

    // Seed pre-existing file.
    let original_path = dir.join("item.bin");
    std::fs::write(&original_path, b"ORIGINAL_CONTENT").unwrap();

    let mut rx = engine.subscribe();

    // 1. AutoRename -> item (1).bin
    let mut req_rename = NewDownloadRequest::new(format!("{base_url}/item.bin"));
    req_rename.destination_dir = Some(dir.clone());
    req_rename.filename = Some("item.bin".to_string());
    req_rename.duplicate_policy = Some(DuplicatePolicy::AutoRename);
    let t1 = engine.add_download(req_rename).await.unwrap();
    match wait_for_terminal_event(&mut rx, t1.id, 10).await {
        DownloadEvent::TaskCompleted { output_path, .. } => {
            assert_eq!(output_path, dir.join("item (1).bin"));
            assert_eq!(std::fs::read(&output_path).unwrap(), *payload);
        }
        other => panic!("expected TaskCompleted, got {other:?}"),
    }
    assert_eq!(std::fs::read(&original_path).unwrap(), b"ORIGINAL_CONTENT");

    // 2. Skip -> preserves original content
    let mut req_skip = NewDownloadRequest::new(format!("{base_url}/item.bin"));
    req_skip.destination_dir = Some(dir.clone());
    req_skip.filename = Some("item.bin".to_string());
    req_skip.duplicate_policy = Some(DuplicatePolicy::Skip);
    let t2 = engine.add_download(req_skip).await.unwrap();
    let _ = wait_for_terminal_event(&mut rx, t2.id, 10).await;
    assert_eq!(std::fs::read(&original_path).unwrap(), b"ORIGINAL_CONTENT");

    // 3. Prompt -> fails with AlreadyExists
    let mut req_prompt = NewDownloadRequest::new(format!("{base_url}/item.bin"));
    req_prompt.destination_dir = Some(dir.clone());
    req_prompt.filename = Some("item.bin".to_string());
    req_prompt.duplicate_policy = Some(DuplicatePolicy::Prompt);
    let t3 = engine.add_download(req_prompt).await.unwrap();
    match wait_for_terminal_event(&mut rx, t3.id, 10).await {
        DownloadEvent::TaskFailed { retryable, .. } => assert!(!retryable),
        other => panic!("expected TaskFailed for Prompt, got {other:?}"),
    }
    assert_eq!(std::fs::read(&original_path).unwrap(), b"ORIGINAL_CONTENT");

    // 4. Overwrite -> replaces original content
    let mut req_over = NewDownloadRequest::new(format!("{base_url}/item.bin"));
    req_over.destination_dir = Some(dir.clone());
    req_over.filename = Some("item.bin".to_string());
    req_over.duplicate_policy = Some(DuplicatePolicy::Overwrite);
    let t4 = engine.add_download(req_over).await.unwrap();
    match wait_for_terminal_event(&mut rx, t4.id, 10).await {
        DownloadEvent::TaskCompleted { output_path, .. } => {
            assert_eq!(output_path, original_path);
            assert_eq!(std::fs::read(&original_path).unwrap(), *payload);
        }
        other => panic!("expected TaskCompleted for Overwrite, got {other:?}"),
    }

    engine.shutdown().await;
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

async fn spawn_route_http_server(
    routes: HashMap<String, (String, Vec<u8>)>,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let routes = Arc::new(routes);

    let handle = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let routes = Arc::clone(&routes);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = match stream.read(&mut buf).await {
                    Ok(n) if n > 0 => n,
                    _ => return,
                };
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let first_line = req_str.lines().next().unwrap_or("");
                let path = first_line.split_whitespace().nth(1).unwrap_or("/");

                if let Some((ct, body)) = routes.get(path) {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes()).await;
                    let _ = stream.write_all(body).await;
                } else {
                    let _ = stream
                        .write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                }
            });
        }
    });

    (base_url, handle)
}

async fn spawn_engine_mock_ftp_server(
    payload: Vec<u8>,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let handle = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let payload = payload.clone();
            tokio::spawn(async move {
                let (r, mut w) = stream.into_split();
                let mut reader = BufReader::new(r);
                let _ = w.write_all(b"220 DDM Mock FTP\r\n").await;
                let mut rest_offset: usize = 0;
                let mut pending_data_listener: Option<TcpListener> = None;

                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        break;
                    }
                    let cmd_line = line.trim_end_matches(['\r', '\n']);
                    let (cmd, arg) = cmd_line
                        .split_once(' ')
                        .map(|(c, a)| (c.to_ascii_uppercase(), a.trim()))
                        .unwrap_or_else(|| (cmd_line.to_ascii_uppercase(), ""));

                    match cmd.as_str() {
                        "USER" => {
                            let _ = w.write_all(b"331 Password required\r\n").await;
                        }
                        "PASS" => {
                            let _ = w.write_all(b"230 Login successful\r\n").await;
                        }
                        "TYPE" => {
                            let _ = w.write_all(b"200 Binary mode\r\n").await;
                        }
                        "SIZE" => {
                            let resp = format!("213 {}\r\n", payload.len());
                            let _ = w.write_all(resp.as_bytes()).await;
                        }
                        "MDTM" => {
                            let _ = w.write_all(b"213 20260115123045\r\n").await;
                        }
                        "REST" => {
                            rest_offset = arg.parse::<usize>().unwrap_or(0);
                            let resp = format!("350 Restarting at {rest_offset}\r\n");
                            let _ = w.write_all(resp.as_bytes()).await;
                        }
                        "EPSV" => {
                            let dl = TcpListener::bind("127.0.0.1:0").await.unwrap();
                            let port = dl.local_addr().unwrap().port();
                            pending_data_listener = Some(dl);
                            let resp =
                                format!("229 Entering Extended Passive Mode (|||{port}|)\r\n");
                            let _ = w.write_all(resp.as_bytes()).await;
                        }
                        "RETR" => {
                            let Some(dl) = pending_data_listener.take() else {
                                let _ = w.write_all(b"425 Use PASV first\r\n").await;
                                continue;
                            };
                            let _ = w.write_all(b"150 Opening BINARY connection\r\n").await;
                            if let Ok((mut data_sock, _)) = dl.accept().await {
                                let slice = if rest_offset <= payload.len() {
                                    &payload[rest_offset..]
                                } else {
                                    &[]
                                };
                                let _ = data_sock.write_all(slice).await;
                                let _ = data_sock.shutdown().await;
                            }
                            rest_offset = 0;
                            let _ = w.write_all(b"226 Transfer complete\r\n").await;
                        }
                        "QUIT" => {
                            let _ = w.write_all(b"221 Goodbye\r\n").await;
                            break;
                        }
                        _ => {
                            let _ = w.write_all(b"500 Unknown command\r\n").await;
                        }
                    }
                }
            });
        }
    });

    (addr, handle)
}

#[tokio::test]
async fn h_hls_m3u8_end_to_end_download_and_remux() {
    let dir = temp_test_dir("hls_e2e");
    let seg_temp = dir.join("temp_segments");
    let db = fast_retry_db(&dir);
    let mut settings = db.get_settings().unwrap();
    settings.temp_dir = seg_temp.clone();
    db.save_settings(&settings).unwrap();

    let mut routes = HashMap::new();
    let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1500000,RESOLUTION=160x120\n720p.m3u8\n";
    let media = "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:0.5,\nseg0.ts\n#EXTINF:0.5,\nseg1.ts\n#EXT-X-ENDLIST\n";
    routes.insert(
        "/master.m3u8".into(),
        ("application/vnd.apple.mpegurl".into(), master.as_bytes().to_vec()),
    );
    routes.insert(
        "/720p.m3u8".into(),
        ("application/vnd.apple.mpegurl".into(), media.as_bytes().to_vec()),
    );

    let has_ffmpeg = if let Some(ffmpeg) = find_ffmpeg(None) {
        for (idx, route) in ["/seg0.ts", "/seg1.ts"].iter().enumerate() {
            let ts_path = dir.join(format!("src_{idx}.ts"));
            let out = tokio::process::Command::new(&ffmpeg)
                .args([
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    "color=c=blue:s=160x120:d=0.5",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:duration=0.5",
                    "-c:v",
                    "mpeg2video",
                    "-c:a",
                    "aac",
                    ts_path.to_str().unwrap(),
                ])
                .output()
                .await
                .unwrap();
            assert!(out.status.success());
            let bytes = std::fs::read(&ts_path).unwrap();
            let _ = std::fs::remove_file(&ts_path);
            routes.insert((*route).into(), ("video/mp2t".into(), bytes));
        }
        true
    } else {
        routes.insert("/seg0.ts".into(), ("video/mp2t".into(), b"TS_SEG_0|".to_vec()));
        routes.insert("/seg1.ts".into(), ("video/mp2t".into(), b"TS_SEG_1".to_vec()));
        false
    };

    let (base_url, server_handle) = spawn_route_http_server(routes).await;
    let engine = DownloadEngine::new(Arc::clone(&db));
    let mut rx = engine.subscribe();

    let mut req = NewDownloadRequest::new(format!("{base_url}/master.m3u8"));
    req.destination_dir = Some(dir.clone());
    req.start_immediately = false;

    let task = engine.add_download(req).await.unwrap();
    assert_eq!(task.protocol, Protocol::Hls);

    engine.start_download(task.id).await.unwrap();

    let mut saw_merging = false;
    let mut saw_progress = false;
    let deadline = tokio::time::sleep(Duration::from_secs(15));
    tokio::pin!(deadline);

    let (output_path, total_bytes) = loop {
        tokio::select! {
            _ = &mut deadline => panic!("timed out waiting for HLS TaskCompleted"),
            msg = rx.recv() => match msg {
                Ok(DownloadEvent::StatusChanged { task_id, new_status: DownloadStatus::Merging, .. }) if task_id == task.id => {
                    saw_merging = true;
                }
                Ok(DownloadEvent::Progress(snap)) if snap.task_id == task.id => {
                    saw_progress = true;
                }
                Ok(DownloadEvent::TaskCompleted { task_id, output_path, total_bytes }) if task_id == task.id => {
                    break (output_path, total_bytes);
                }
                Ok(DownloadEvent::TaskFailed { task_id, error, .. }) if task_id == task.id => {
                    panic!("HLS download failed: {error}");
                }
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(e) => panic!("event channel closed: {e}"),
            }
        }
    };

    assert!(saw_merging, "expected DownloadStatus::Merging event");
    assert!(saw_progress, "expected DownloadEvent::Progress event");
    assert_eq!(
        output_path.extension().and_then(|e| e.to_str()),
        Some("mp4"),
        "expected .m3u8 filename to be remuxed to .mp4: {}",
        output_path.display()
    );
    assert!(output_path.exists());
    assert!(total_bytes > 0);

    let final_bytes = std::fs::read(&output_path).unwrap();
    assert_eq!(final_bytes.len() as u64, total_bytes);
    if has_ffmpeg {
        assert!(final_bytes.len() > 1000);
        assert!(
            final_bytes.windows(4).any(|w| w == b"ftyp"),
            "expected valid MP4 ftyp box in remuxed output"
        );
    } else {
        assert_eq!(final_bytes, b"TS_SEG_0|TS_SEG_1");
    }

    assert!(
        !seg_temp.join(format!("hls_{}", task.id)).exists(),
        "expected temp HLS segment dir to be cleaned up"
    );

    let saved = db.get_download(task.id).unwrap().unwrap();
    assert_eq!(saved.status, DownloadStatus::Completed);
    assert_eq!(saved.filename, "master.mp4");

    engine.shutdown().await;
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn i_hls_fallback_raw_concat_and_dash_and_ftp_through_engine() {
    // 1. HLS fallback when ffmpeg is unavailable
    {
        let dir = temp_test_dir("hls_fallback");
        let seg_temp = dir.join("temp_segments");
        let db = fast_retry_db(&dir);
        let mut settings = db.get_settings().unwrap();
        settings.temp_dir = seg_temp.clone();
        settings.ffmpeg_path = Some(PathBuf::from("/nonexistent/ddm/missing_ffmpeg"));
        db.save_settings(&settings).unwrap();

        let mut routes = HashMap::new();
        let media = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:2.0,\ns0.m4s\n#EXTINF:2.0,\ns1.m4s\n#EXT-X-ENDLIST\n";
        routes.insert(
            "/stream.m3u8".into(),
            ("application/vnd.apple.mpegurl".into(), media.as_bytes().to_vec()),
        );
        routes.insert("/init.mp4".into(), ("video/mp4".into(), b"INIT|".to_vec()));
        routes.insert("/s0.m4s".into(), ("video/mp4".into(), b"PART0|".to_vec()));
        routes.insert("/s1.m4s".into(), ("video/mp4".into(), b"PART1".to_vec()));

        let (base_url, server_handle) = spawn_route_http_server(routes).await;
        let engine = DownloadEngine::new(Arc::clone(&db));
        let mut rx = engine.subscribe();

        let mut req = NewDownloadRequest::new(format!("{base_url}/stream.m3u8"));
        req.destination_dir = Some(dir.clone());
        req.filename = Some("clip.m3u8".to_string());
        let task = engine.add_download(req).await.unwrap();
        assert_eq!(task.protocol, Protocol::Hls);

        match wait_for_terminal_event(&mut rx, task.id, 10).await {
            DownloadEvent::TaskCompleted { output_path, .. } => {
                assert_eq!(output_path, dir.join("clip.mp4"));
                assert_eq!(std::fs::read(&output_path).unwrap(), b"INIT|PART0|PART1");
            }
            other => panic!("expected TaskCompleted for HLS fallback, got {other:?}"),
        }

        engine.shutdown().await;
        server_handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 2. DASH (.mpd) end-to-end through DownloadEngine
    {
        let dir = temp_test_dir("dash_e2e");
        let seg_temp = dir.join("temp_segments");
        let db = fast_retry_db(&dir);
        let mut settings = db.get_settings().unwrap();
        settings.temp_dir = seg_temp;
        settings.ffmpeg_path = Some(PathBuf::from("/nonexistent/ddm/missing_ffmpeg"));
        db.save_settings(&settings).unwrap();

        let mpd = r#"<MPD type="static" mediaPresentationDuration="PT4S">
  <Period>
    <AdaptationSet contentType="video" mimeType="video/mp4">
      <SegmentTemplate timescale="1000" initialization="v/init.mp4" media="v/$Number$.m4s">
        <SegmentTimeline><S t="0" d="2000" r="1"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="v720" bandwidth="2000000" width="1280" height="720"/>
    </AdaptationSet>
    <AdaptationSet contentType="audio" mimeType="audio/mp4">
      <SegmentTemplate timescale="1000" duration="4000" initialization="a/init.mp4" media="a/$Number$.m4s"/>
      <Representation id="a128" bandwidth="128000"/>
    </AdaptationSet>
  </Period>
</MPD>"#;

        let mut routes = HashMap::new();
        routes.insert(
            "/manifest.mpd".into(),
            ("application/dash+xml".into(), mpd.as_bytes().to_vec()),
        );
        routes.insert("/v/init.mp4".into(), ("video/mp4".into(), b"V0|".to_vec()));
        routes.insert("/v/1.m4s".into(), ("video/mp4".into(), b"V1|".to_vec()));
        routes.insert("/v/2.m4s".into(), ("video/mp4".into(), b"V2".to_vec()));
        routes.insert("/a/init.mp4".into(), ("audio/mp4".into(), b"A0|".to_vec()));
        routes.insert("/a/1.m4s".into(), ("audio/mp4".into(), b"A1".to_vec()));

        let (base_url, server_handle) = spawn_route_http_server(routes).await;
        let engine = DownloadEngine::new(Arc::clone(&db));
        let mut rx = engine.subscribe();

        let mut req = NewDownloadRequest::new(format!("{base_url}/manifest.mpd"));
        req.destination_dir = Some(dir.clone());
        let task = engine.add_download(req).await.unwrap();
        assert_eq!(task.protocol, Protocol::Dash);

        match wait_for_terminal_event(&mut rx, task.id, 10).await {
            DownloadEvent::TaskCompleted { output_path, .. } => {
                assert_eq!(output_path, dir.join("manifest.mp4"));
                assert_eq!(std::fs::read(&output_path).unwrap(), b"V0|V1|V2");
            }
            other => panic!("expected TaskCompleted for DASH, got {other:?}"),
        }

        engine.shutdown().await;
        server_handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 3. FTP end-to-end (including probe + download) through DownloadEngine
    {
        let dir = temp_test_dir("ftp_e2e");
        let db = fast_retry_db(&dir);
        let payload: Vec<u8> = (0..32_768).map(|i| (i % 251) as u8).collect();
        let (addr, ftp_handle) = spawn_engine_mock_ftp_server(payload.clone()).await;
        let url = format!("ftp://{addr}/pub/release.bin");

        let engine = DownloadEngine::new(Arc::clone(&db));
        let probe = engine.probe_url(&url).await.unwrap();
        assert_eq!(probe.total_size, Some(payload.len() as u64));
        assert!(probe.supports_range);

        let mut rx = engine.subscribe();
        let mut req = NewDownloadRequest::new(url);
        req.destination_dir = Some(dir.clone());
        let task = engine.add_download(req).await.unwrap();
        assert_eq!(task.protocol, Protocol::Ftp);

        match wait_for_terminal_event(&mut rx, task.id, 10).await {
            DownloadEvent::TaskCompleted {
                output_path,
                total_bytes,
                ..
            } => {
                assert_eq!(output_path, dir.join("release.bin"));
                assert_eq!(total_bytes, payload.len() as u64);
                assert_eq!(std::fs::read(&output_path).unwrap(), payload);
            }
            other => panic!("expected TaskCompleted for FTP, got {other:?}"),
        }

        engine.shutdown().await;
        ftp_handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[tokio::test]
async fn j_disguised_txt_hls_dual_audio_and_extm3u_sniffing() {
    // 1. Disguised .txt HLS video + .txt HLS audio (`audio_url`) + disguised .jpg/.txt segments
    {
        let dir = temp_test_dir("hls_dual_txt");
        let seg_temp = dir.join("temp_segments");
        let db = fast_retry_db(&dir);
        let mut settings = db.get_settings().unwrap();
        settings.temp_dir = seg_temp.clone();
        db.save_settings(&settings).unwrap();

        let mut routes = HashMap::new();
        let video_pl = "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:0.5,\nv0.jpg\n#EXTINF:0.5,\nv1.png\n#EXT-X-ENDLIST\n";
        let audio_pl = "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:0.5,\na0.txt\n#EXTINF:0.5,\na1.html\n#EXT-X-ENDLIST\n";

        routes.insert(
            "/sublist_2.txt".into(),
            ("text/plain".into(), video_pl.as_bytes().to_vec()),
        );
        routes.insert(
            "/sublist_aud1.txt".into(),
            ("text/plain".into(), audio_pl.as_bytes().to_vec()),
        );

        let has_ffmpeg = if let Some(ffmpeg) = find_ffmpeg(None) {
            for (idx, route) in ["/v0.jpg", "/v1.png"].iter().enumerate() {
                let ts_path = dir.join(format!("vid_{idx}.ts"));
                let out = tokio::process::Command::new(&ffmpeg)
                    .args([
                        "-y",
                        "-f",
                        "lavfi",
                        "-i",
                        "color=c=red:s=160x120:d=0.5",
                        "-c:v",
                        "mpeg2video",
                        ts_path.to_str().unwrap(),
                    ])
                    .output()
                    .await
                    .unwrap();
                assert!(out.status.success());
                routes.insert((*route).into(), ("image/jpeg".into(), std::fs::read(&ts_path).unwrap()));
                let _ = std::fs::remove_file(&ts_path);
            }
            for (idx, route) in ["/a0.txt", "/a1.html"].iter().enumerate() {
                let ts_path = dir.join(format!("aud_{idx}.ts"));
                let out = tokio::process::Command::new(&ffmpeg)
                    .args([
                        "-y",
                        "-f",
                        "lavfi",
                        "-i",
                        "sine=frequency=520:duration=0.5",
                        "-c:a",
                        "aac",
                        ts_path.to_str().unwrap(),
                    ])
                    .output()
                    .await
                    .unwrap();
                assert!(out.status.success());
                routes.insert((*route).into(), ("text/plain".into(), std::fs::read(&ts_path).unwrap()));
                let _ = std::fs::remove_file(&ts_path);
            }
            true
        } else {
            routes.insert("/v0.jpg".into(), ("image/jpeg".into(), b"VID0|".to_vec()));
            routes.insert("/v1.png".into(), ("image/png".into(), b"VID1".to_vec()));
            routes.insert("/a0.txt".into(), ("text/plain".into(), b"AUD0|".to_vec()));
            routes.insert("/a1.html".into(), ("text/html".into(), b"AUD1".to_vec()));
            false
        };

        let (base_url, server_handle) = spawn_route_http_server(routes).await;
        let engine = DownloadEngine::new(Arc::clone(&db));
        let mut rx = engine.subscribe();

        let mut req = NewDownloadRequest::new(format!("{base_url}/sublist_2.txt"));
        req.protocol = Some(Protocol::Hls);
        req.audio_url = Some(format!("{base_url}/sublist_aud1.txt"));
        req.filename = Some("sublist_2.txt".to_string());
        req.destination_dir = Some(dir.clone());

        let task = engine.add_download(req).await.unwrap();
        assert_eq!(task.protocol, Protocol::Hls);
        assert_eq!(task.filename, "sublist_2.mp4");
        assert_eq!(
            task.audio_url.as_deref(),
            Some(format!("{base_url}/sublist_aud1.txt").as_str())
        );

        let (output_path, total_bytes) = match wait_for_terminal_event(&mut rx, task.id, 15).await {
            DownloadEvent::TaskCompleted {
                output_path,
                total_bytes,
                ..
            } => (output_path, total_bytes),
            other => panic!("expected TaskCompleted for dual HLS, got {other:?}"),
        };

        assert_eq!(output_path, dir.join("sublist_2.mp4"));
        assert!(output_path.exists());
        assert!(total_bytes > 0);

        if has_ffmpeg {
            let final_bytes = std::fs::read(&output_path).unwrap();
            assert!(final_bytes.windows(4).any(|w| w == b"ftyp"));

            // Verify both video and audio streams are present in the final muxed MP4
            let ffmpeg = find_ffmpeg(None).unwrap();
            let ffprobe = ffmpeg.with_file_name(if cfg!(windows) {
                "ffprobe.exe"
            } else {
                "ffprobe"
            });
            if ffprobe.is_file() {
                let probe_out = tokio::process::Command::new(&ffprobe)
                    .args([
                        "-v",
                        "error",
                        "-show_entries",
                        "stream=codec_type",
                        "-of",
                        "csv=p=0",
                        output_path.to_str().unwrap(),
                    ])
                    .output()
                    .await
                    .unwrap();
                let streams = String::from_utf8_lossy(&probe_out.stdout);
                assert!(
                    streams.contains("video") && streams.contains("audio"),
                    "expected both video and audio streams in muxed MP4, got: {streams}"
                );
            }
        }

        engine.shutdown().await;
        server_handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 2. HTTP -> HLS auto-upgrade via #EXTM3U sniffing on a .txt URL without explicit protocol
    {
        let dir = temp_test_dir("hls_sniff_txt");
        let seg_temp = dir.join("temp_segments");
        let db = fast_retry_db(&dir);
        let mut settings = db.get_settings().unwrap();
        settings.temp_dir = seg_temp;
        settings.ffmpeg_path = Some(PathBuf::from("/nonexistent/ddm/missing_ffmpeg"));
        db.save_settings(&settings).unwrap();

        let mut routes = HashMap::new();
        let media = "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1.0,\nchunk.jpg\n#EXT-X-ENDLIST\n";
        routes.insert(
            "/playlist.txt".into(),
            ("text/plain".into(), media.as_bytes().to_vec()),
        );
        routes.insert("/chunk.jpg".into(), ("image/jpeg".into(), b"RAW_TS_PAYLOAD".to_vec()));

        let (base_url, server_handle) = spawn_route_http_server(routes).await;
        let engine = DownloadEngine::new(Arc::clone(&db));
        let mut rx = engine.subscribe();

        let mut req = NewDownloadRequest::new(format!("{base_url}/playlist.txt"));
        req.destination_dir = Some(dir.clone());
        let task = engine.add_download(req).await.unwrap();
        assert_eq!(task.protocol, Protocol::Http);

        match wait_for_terminal_event(&mut rx, task.id, 10).await {
            DownloadEvent::TaskCompleted { output_path, .. } => {
                assert_eq!(output_path, dir.join("playlist.mp4"));
                assert_eq!(std::fs::read(&output_path).unwrap(), b"RAW_TS_PAYLOAD");
            }
            other => panic!("expected TaskCompleted after #EXTM3U sniff, got {other:?}"),
        }

        let upgraded = db.get_download(task.id).unwrap().unwrap();
        assert_eq!(upgraded.protocol, Protocol::Hls);

        engine.shutdown().await;
        server_handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 3. Master HLS playlist with #EXT-X-MEDIA:TYPE=AUDIO matching variant's AUDIO group (Case B)
    {
        let dir = temp_test_dir("hls_master_audio_group");
        let seg_temp = dir.join("temp_segments");
        let db = fast_retry_db(&dir);
        let mut settings = db.get_settings().unwrap();
        settings.temp_dir = seg_temp;
        db.save_settings(&settings).unwrap();

        let mut routes = HashMap::new();
        let master = "#EXTM3U\n\
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"Turkish\",LANGUAGE=\"tr\",DEFAULT=YES,AUTOSELECT=YES,URI=\"aud_tr.txt\"\n\
            #EXT-X-STREAM-INF:BANDWIDTH=2000000,RESOLUTION=160x120,AUDIO=\"aud\"\n\
            vid_720.txt\n";
        let vid_pl = "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:0.5,\nv.ts\n#EXT-X-ENDLIST\n";
        let aud_pl = "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:0.5,\na.ts\n#EXT-X-ENDLIST\n";
        routes.insert(
            "/master.m3u8".into(),
            ("application/vnd.apple.mpegurl".into(), master.as_bytes().to_vec()),
        );
        routes.insert("/vid_720.txt".into(), ("text/plain".into(), vid_pl.as_bytes().to_vec()));
        routes.insert("/aud_tr.txt".into(), ("text/plain".into(), aud_pl.as_bytes().to_vec()));

        let has_ffmpeg = if let Some(ffmpeg) = find_ffmpeg(None) {
            let v_ts = dir.join("v_src.ts");
            let a_ts = dir.join("a_src.ts");
            let v_out = tokio::process::Command::new(&ffmpeg)
                .args(["-y", "-f", "lavfi", "-i", "color=c=green:s=160x120:d=0.5", "-c:v", "mpeg2video", v_ts.to_str().unwrap()])
                .output()
                .await
                .unwrap();
            assert!(v_out.status.success());
            let a_out = tokio::process::Command::new(&ffmpeg)
                .args(["-y", "-f", "lavfi", "-i", "sine=frequency=330:duration=0.5", "-c:a", "aac", a_ts.to_str().unwrap()])
                .output()
                .await
                .unwrap();
            assert!(a_out.status.success());
            routes.insert("/v.ts".into(), ("video/mp2t".into(), std::fs::read(&v_ts).unwrap()));
            routes.insert("/a.ts".into(), ("video/mp2t".into(), std::fs::read(&a_ts).unwrap()));
            let _ = std::fs::remove_file(&v_ts);
            let _ = std::fs::remove_file(&a_ts);
            true
        } else {
            routes.insert("/v.ts".into(), ("video/mp2t".into(), b"VIDEO_ONLY".to_vec()));
            routes.insert("/a.ts".into(), ("video/mp2t".into(), b"AUDIO_ONLY".to_vec()));
            false
        };

        let (base_url, server_handle) = spawn_route_http_server(routes).await;
        let engine = DownloadEngine::new(Arc::clone(&db));
        let mut rx = engine.subscribe();

        let mut req = NewDownloadRequest::new(format!("{base_url}/master.m3u8"));
        req.destination_dir = Some(dir.clone());
        let task = engine.add_download(req).await.unwrap();

        match wait_for_terminal_event(&mut rx, task.id, 15).await {
            DownloadEvent::TaskCompleted { output_path, .. } => {
                assert_eq!(output_path, dir.join("master.mp4"));
                if has_ffmpeg {
                    let ffmpeg = find_ffmpeg(None).unwrap();
                    let ffprobe = ffmpeg.with_file_name(if cfg!(windows) {
                        "ffprobe.exe"
                    } else {
                        "ffprobe"
                    });
                    if ffprobe.is_file() {
                        let probe_out = tokio::process::Command::new(&ffprobe)
                            .args([
                                "-v",
                                "error",
                                "-show_entries",
                                "stream=codec_type",
                                "-of",
                                "csv=p=0",
                                output_path.to_str().unwrap(),
                            ])
                            .output()
                            .await
                            .unwrap();
                        let streams = String::from_utf8_lossy(&probe_out.stdout);
                        assert!(
                            streams.contains("video") && streams.contains("audio"),
                            "expected both video and audio streams from master audio_group, got: {streams}"
                        );
                    }
                }
            }
            other => panic!("expected TaskCompleted for master audio_group, got {other:?}"),
        }

        engine.shutdown().await;
        server_handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[tokio::test]
async fn k_http_non_2xx_fails_without_saving_error_body() {
    let dir = temp_test_dir("http_non_2xx");
    let db = fast_retry_db(&dir);
    let engine = DownloadEngine::new(Arc::clone(&db));
    let mut rx = engine.subscribe();

    let (payload, _) = deterministic_payload(1024);

    // 403 Forbidden
    let mut cfg_403 = MockServerConfig::new(Arc::clone(&payload), "\"403-v1\"");
    cfg_403.forced_status = Some(403);
    let (url_403, h403) = spawn_mock_server(Arc::new(cfg_403)).await;

    let mut req_403 = NewDownloadRequest::new(format!("{url_403}/forbidden.mp4"));
    req_403.destination_dir = Some(dir.clone());
    let t403 = engine.add_download(req_403).await.unwrap();
    match wait_for_terminal_event(&mut rx, t403.id, 10).await {
        DownloadEvent::TaskFailed { .. } => {}
        other => panic!("expected TaskFailed on 403, got {other:?}"),
    }
    assert!(!dir.join("forbidden.mp4").exists());

    // 404 Not Found with reject_head=true (forces GET Range fallback)
    let mut cfg_404 = MockServerConfig::new(Arc::clone(&payload), "\"404-v1\"");
    cfg_404.reject_head = true;
    cfg_404.forced_status = Some(404);
    let (url_404, h404) = spawn_mock_server(Arc::new(cfg_404)).await;

    let mut req_404 = NewDownloadRequest::new(format!("{url_404}/missing.mp4"));
    req_404.destination_dir = Some(dir.clone());
    let t404 = engine.add_download(req_404).await.unwrap();
    match wait_for_terminal_event(&mut rx, t404.id, 10).await {
        DownloadEvent::TaskFailed { .. } => {}
        other => panic!("expected TaskFailed on 404, got {other:?}"),
    }
    assert!(!dir.join("missing.mp4").exists());

    engine.shutdown().await;
    h403.abort();
    h404.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn l_sanitizes_dirty_headers_and_filters_x_ddm_on_http_and_hls() {
    type RecordedHeaders = Vec<Vec<(String, String)>>;
    let captured_headers: Arc<std::sync::Mutex<RecordedHeaders>> =
        Arc::new(std::sync::Mutex::new(Vec::new()));

    let mut routes: HashMap<String, (String, Vec<u8>)> = HashMap::new();
    let playlist = "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1.0,\nseg0.ts\n#EXT-X-ENDLIST\n";
    routes.insert(
        "/video.m3u8".into(),
        ("application/vnd.apple.mpegurl".into(), playlist.as_bytes().to_vec()),
    );
    routes.insert("/seg0.ts".into(), ("video/mp2t".into(), b"HLS_TS_OK".to_vec()));
    routes.insert(
        "/direct.bin".into(),
        ("application/octet-stream".into(), b"HTTP_DIRECT_OK".to_vec()),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let routes = Arc::new(routes);
    let captured_ref = Arc::clone(&captured_headers);

    let server_handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let routes = Arc::clone(&routes);
            let captured = Arc::clone(&captured_ref);
            tokio::spawn(async move {
                let mut reader = BufReader::new(&mut socket);
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).await.unwrap_or(0) == 0 {
                    return;
                }
                let mut parts = req_line.split_whitespace();
                let method = parts.next().unwrap_or("GET").to_string();
                let path = parts.next().unwrap_or("/").to_string();

                let mut req_headers = Vec::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        break;
                    }
                    let trimmed = line.trim_end_matches(['\r', '\n']);
                    if trimmed.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = trimmed.split_once(':') {
                        req_headers.push((k.trim().to_string(), v.trim().to_string()));
                    }
                }
                captured.lock().unwrap().push(req_headers);

                let Some((ctype, body)) = routes.get(&path) else {
                    let _ = reader
                        .into_inner()
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                        .await;
                    return;
                };

                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nAccept-Ranges: none\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let sock = reader.into_inner();
                let _ = sock.write_all(head.as_bytes()).await;
                if method != "HEAD" {
                    let _ = sock.write_all(body).await;
                }
            });
        }
    });

    let dir = temp_test_dir("dirty_headers_http_hls");
    let seg_temp = dir.join("temp_segments");
    let db = fast_retry_db(&dir);
    let mut settings = db.get_settings().unwrap();
    settings.temp_dir = seg_temp;
    settings.ffmpeg_path = Some(PathBuf::from("/nonexistent/ddm/missing_ffmpeg"));
    db.save_settings(&settings).unwrap();

    let engine = DownloadEngine::new(Arc::clone(&db));
    let mut rx = engine.subscribe();

    // 1. HLS download with X-DDM-Quality containing '·' and non-ASCII Referer/cookies/UA/custom headers
    let mut hls_req = NewDownloadRequest::new(format!("{base_url}/video.m3u8"));
    hls_req.protocol = Some(Protocol::Hls);
    hls_req.filename = Some("turkish_stream.mp4".to_string());
    hls_req.destination_dir = Some(dir.clone());
    hls_req
        .headers
        .insert("X-DDM-Quality".into(), "1080p MP4 · Turkish".into());
    hls_req
        .headers
        .insert("X-DDM-Media-Type".into(), "hls".into());
    hls_req
        .headers
        .insert("X-Dirty-Header".into(), "ok-\r\nval·türkçe".into());
    hls_req
        .headers
        .insert("Bad Header Name".into(), "should-skip".into());
    hls_req.referer = Some("https://example.com/izle/1080p-türkçe · bölüm".into());
    hls_req.cookies = Some("sid=abc123; lang=tr·TR\r\n".into());
    hls_req.user_agent = Some("DDM-Browser/1.0 · Türkçe\n".into());

    let hls_task = engine.add_download(hls_req).await.unwrap();
    match wait_for_terminal_event(&mut rx, hls_task.id, 10).await {
        DownloadEvent::TaskCompleted { output_path, .. } => {
            assert_eq!(std::fs::read(&output_path).unwrap(), b"HLS_TS_OK");
        }
        other => panic!("expected HLS TaskCompleted despite dirty headers, got {other:?}"),
    }

    // 2. Direct HTTP download with the same dirty headers
    let mut http_req = NewDownloadRequest::new(format!("{base_url}/direct.bin"));
    http_req.destination_dir = Some(dir.clone());
    http_req
        .headers
        .insert("X-DDM-Quality".into(), "1080p MP4 · Turkish".into());
    http_req
        .headers
        .insert("x-ddm-media-type".into(), "mp4".into());
    http_req
        .headers
        .insert("X-Dirty-Header".into(), "ok-\r\nval·türkçe".into());
    http_req.referer = Some("https://example.com/izle/1080p-türkçe".into());
    http_req.cookies = Some("sid=abc123; lang=tr·TR\r\n".into());
    http_req.user_agent = Some("DDM-Browser/1.0 · Türkçe\n".into());

    let http_task = engine.add_download(http_req).await.unwrap();
    match wait_for_terminal_event(&mut rx, http_task.id, 10).await {
        DownloadEvent::TaskCompleted { output_path, .. } => {
            assert_eq!(std::fs::read(&output_path).unwrap(), b"HTTP_DIRECT_OK");
        }
        other => panic!("expected HTTP TaskCompleted despite dirty headers, got {other:?}"),
    }

    let recorded = captured_headers.lock().unwrap().clone();
    assert!(recorded.len() >= 3, "expected manifest, segment, and http requests");
    for req_hdrs in recorded.iter() {
        for (k, _) in req_hdrs {
            assert!(
                !k.to_ascii_lowercase().starts_with("x-ddm-"),
                "internal header '{k}' must NEVER be sent over the wire"
            );
        }
        assert!(
            req_hdrs
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("x-dirty-header") && v == "ok-valtrke"),
            "expected sanitized x-dirty-header in {req_hdrs:?}"
        );
        assert!(
            req_hdrs.iter().any(|(k, v)| {
                k.eq_ignore_ascii_case("referer")
                    && v.starts_with("https://example.com/izle/1080p-t%C3%BCrk%C3%A7e")
            }),
            "expected percent-encoded referer in {req_hdrs:?}"
        );
        assert!(
            req_hdrs
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("cookie") && v == "sid=abc123; lang=trTR"),
            "expected sanitized cookie in {req_hdrs:?}"
        );
        assert!(
            req_hdrs
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("user-agent") && v == "DDM-Browser/1.0  Trke"),
            "expected sanitized user-agent in {req_hdrs:?}"
        );
    }

    engine.shutdown().await;
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn m_background_queue_scheduler_does_not_pause_active_main_queue_download() {
    struct EngineAdapter(Arc<DownloadEngine>);

    #[async_trait::async_trait]
    impl ddm_core::queue::QueueExecutor for EngineAdapter {
        async fn start_task(&self, task_id: Uuid) -> ddm_core::DdmResult<()> {
            self.0.start_download(task_id).await
        }
        async fn pause_task(&self, task_id: Uuid) -> ddm_core::DdmResult<()> {
            self.0.pause_download(task_id).await
        }
        async fn is_task_active(&self, task_id: Uuid) -> bool {
            self.0.is_task_active(task_id).await
        }
    }

    let dir = temp_test_dir("scheduler_no_autopause_main");
    let db = fast_retry_db(&dir);
    let engine = Arc::new(DownloadEngine::new(Arc::clone(&db)));
    let scheduler = Arc::new(
        ddm_core::queue::QueueScheduler::new(
            (*db).clone(),
            Arc::new(EngineAdapter(Arc::clone(&engine))),
        )
        .with_tick_interval(Duration::from_millis(50)),
    );
    let sched_cancel = tokio_util::sync::CancellationToken::new();
    let sched_handle = scheduler.clone().spawn(sched_cancel.clone());

    let (payload, expected_hash) = deterministic_payload(64 * 1024);
    let payload_expected = Arc::clone(&payload);
    let mut cfg = MockServerConfig::new(payload, "\"slow-main\"");
    cfg.chunk_delay = Some(Duration::from_millis(80));
    let (base_url, server_handle) = spawn_mock_server(Arc::new(cfg)).await;

    let mut rx = engine.subscribe();
    let mut req = NewDownloadRequest::new(format!("{base_url}/slow.bin"));
    req.destination_dir = Some(dir.clone());
    req.queue_id = Some("main".to_string());
    req.max_segments = Some(1);
    req.expected_checksum = Some(expected_hash);
    req.checksum_algo = Some(ChecksumAlgo::Sha256);
    let task = engine.add_download(req).await.unwrap();

    // Wait for completion; during ~300ms download the scheduler ticks ~6 times and must NOT pause it.
    match wait_for_terminal_event(&mut rx, task.id, 10).await {
        DownloadEvent::TaskCompleted { output_path, .. } => {
            assert_eq!(std::fs::read(&output_path).unwrap(), *payload_expected);
        }
        other => panic!("expected TaskCompleted without scheduler pause, got {other:?}"),
    }

    sched_cancel.cancel();
    let _ = sched_handle.await;
    engine.shutdown().await;
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn n_hls_cached_extm3u_fallback_when_playlist_returns_404_remuxes_to_mp4() {
    let dir = temp_test_dir("hls_cached_404_engine");
    let seg_temp = dir.join("temp_segments");
    let db = fast_retry_db(&dir);
    let mut settings = db.get_settings().unwrap();
    settings.temp_dir = seg_temp;
    settings.max_retries = 0;
    db.save_settings(&settings).unwrap();

    let video_pl = "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:0.5,\nv0.jpg\n#EXTINF:0.5,\nv1.png\n#EXT-X-ENDLIST\n";
    let audio_pl = "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:0.5,\na0.txt\n#EXTINF:0.5,\na1.html\n#EXT-X-ENDLIST\n";

    let mut segment_routes: HashMap<String, (String, Vec<u8>)> = HashMap::new();
    let has_ffmpeg = if let Some(ffmpeg) = find_ffmpeg(None) {
        for (idx, route) in ["/hls/v0.jpg", "/hls/v1.png"].iter().enumerate() {
            let ts_path = dir.join(format!("vid_{idx}.ts"));
            let out = tokio::process::Command::new(&ffmpeg)
                .args([
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    "color=c=green:s=160x120:d=0.5",
                    "-c:v",
                    "mpeg2video",
                    ts_path.to_str().unwrap(),
                ])
                .output()
                .await
                .unwrap();
            assert!(out.status.success());
            segment_routes.insert((*route).into(), ("image/jpeg".into(), std::fs::read(&ts_path).unwrap()));
            let _ = std::fs::remove_file(&ts_path);
        }
        for (idx, route) in ["/hls/a0.txt", "/hls/a1.html"].iter().enumerate() {
            let ts_path = dir.join(format!("aud_{idx}.ts"));
            let out = tokio::process::Command::new(&ffmpeg)
                .args([
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=660:duration=0.5",
                    "-c:a",
                    "aac",
                    ts_path.to_str().unwrap(),
                ])
                .output()
                .await
                .unwrap();
            assert!(out.status.success());
            segment_routes.insert((*route).into(), ("text/plain".into(), std::fs::read(&ts_path).unwrap()));
            let _ = std::fs::remove_file(&ts_path);
        }
        true
    } else {
        segment_routes.insert("/hls/v0.jpg".into(), ("image/jpeg".into(), b"VID0|".to_vec()));
        segment_routes.insert("/hls/v1.png".into(), ("image/png".into(), b"VID1".to_vec()));
        segment_routes.insert("/hls/a0.txt".into(), ("text/plain".into(), b"AUD0|".to_vec()));
        segment_routes.insert("/hls/a1.html".into(), ("text/html".into(), b"AUD1".to_vec()));
        false
    };

    // Custom HTTP server: playlist URLs return 404, segments require Origin == https://rapidrame.com
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let routes_arc = Arc::new(segment_routes);
    let server_handle = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        while let Ok((mut stream, _)) = listener.accept().await {
            let routes = Arc::clone(&routes_arc);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = match stream.read(&mut buf).await {
                    Ok(n) if n > 0 => n,
                    _ => return,
                };
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let raw_path = req_str
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/");
                let path = raw_path.split('?').next().unwrap_or(raw_path);
                let origin = req_str
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("origin:"))
                    .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().to_string()))
                    .unwrap_or_default();
                let referer = req_str
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("referer:"))
                    .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().to_string()))
                    .unwrap_or_default();

                if origin != "https://rapidrame.com" || referer != "https://rapidrame.com/embed/42" {
                    let _ = stream
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                    return;
                }

                if let Some((ct, body)) = routes.get(path) {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes()).await;
                    let _ = stream.write_all(body).await;
                } else {
                    // Playlists (/hls/sublist_2.txt, /hls/sublist_aud1.txt) return HTTP 404!
                    let _ = stream
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
            });
        }
    });

    let base_url = format!("http://{addr}");
    let engine = DownloadEngine::new(Arc::clone(&db));
    let mut rx = engine.subscribe();

    let mut req = NewDownloadRequest::new(format!("{base_url}/hls/sublist_2.txt?s=abc"));
    req.protocol = Some(Protocol::Hls);
    req.audio_url = Some(format!("{base_url}/hls/sublist_aud1.txt?s=abc"));
    req.filename = Some("The Odyssey (1080p - Original Audio).mp4".to_string());
    req.destination_dir = Some(dir.clone());
    req.referer = Some("https://rapidrame.com/embed/42".to_string());
    req.playlist_text = Some(video_pl.to_string());
    req.audio_playlist_text = Some(audio_pl.to_string());

    let task = engine.add_download(req).await.unwrap();
    let (output_path, total_bytes) = match wait_for_terminal_event(&mut rx, task.id, 15).await {
        DownloadEvent::TaskCompleted {
            output_path,
            total_bytes,
            ..
        } => (output_path, total_bytes),
        other => panic!("expected TaskCompleted via cached #EXTM3U fallback, got {other:?}"),
    };

    assert_eq!(output_path, dir.join("The Odyssey (1080p - Original Audio).mp4"));
    assert!(output_path.exists());
    assert!(total_bytes > 0);
    if has_ffmpeg {
        let final_bytes = std::fs::read(&output_path).unwrap();
        assert!(final_bytes.windows(4).any(|w| w == b"ftyp"));
    }

    engine.shutdown().await;
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn process_task_subtitles_saves_sidecars_merges_hls_vtt_and_embeds_into_mp4() {
    use chrono::Utc;
    use ddm_core::engine::{merge_webvtt_segments, process_task_subtitles};
    use ddm_core::media::find_ffmpeg;
    use ddm_core::models::{DownloadTask, PostAction, SubtitleTrack};
    use tokio_util::sync::CancellationToken;

    let dir = temp_test_dir("subtitles_proc");
    let video_path = dir.join("Movie (1080p).mp4");

    let has_ffmpeg = find_ffmpeg(None).is_some();
    if let Some(ffmpeg) = find_ffmpeg(None) {
        let out = tokio::process::Command::new(&ffmpeg)
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=160x120:d=1",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=44100:cl=mono",
                "-t",
                "1",
                "-c:v",
                "mpeg4",
                "-c:a",
                "aac",
                video_path.to_str().unwrap(),
            ])
            .output()
            .await
            .expect("generate synthetic mp4");
        assert!(out.status.success());
    } else {
        std::fs::write(&video_path, b"FAKE_MP4_BYTES").unwrap();
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server_handle = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = match stream.read(&mut buf).await {
                    Ok(n) if n > 0 => n,
                    _ => return,
                };
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let raw_path = req_str
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/");
                let origin = req_str
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("origin:"))
                    .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().to_string()))
                    .unwrap_or_default();
                let referer = req_str
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("referer:"))
                    .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().to_string()))
                    .unwrap_or_default();
                let cookie = req_str
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("cookie:"))
                    .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().to_string()))
                    .unwrap_or_default();

                if origin != "https://player.example"
                    || referer != "https://player.example/embed/7"
                    || cookie != "sid=sub123"
                {
                    let _ = stream
                        .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                    return;
                }

                let (ct, body): (&str, &[u8]) = match raw_path {
                    "/subs/en.srt" => (
                        "application/x-subrip",
                        b"1\n00:00:00,000 --> 00:00:00,800\nHello from SRT\n",
                    ),
                    "/subs/de.m3u8" => (
                        "application/vnd.apple.mpegurl",
                        b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\nseg0.vtt\n#EXTINF:4.0,\nseg1.vtt\n#EXT-X-ENDLIST\n",
                    ),
                    "/subs/seg0.vtt" => (
                        "text/vtt",
                        b"WEBVTT\nX-TIMESTAMP-MAP=MPEGTS:900000,LOCAL:00:00:00.000\n\n00:00:00.000 --> 00:00:00.400\nHallo eins\n",
                    ),
                    "/subs/seg1.vtt" => (
                        "text/vtt",
                        b"WEBVTT\nX-TIMESTAMP-MAP=MPEGTS:900000,LOCAL:00:00:00.000\n\n00:00:00.450 --> 00:00:00.900\nHallo zwei\n",
                    ),
                    _ => {
                        let _ = stream
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                        return;
                    }
                };
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(hdr.as_bytes()).await;
                let _ = stream.write_all(body).await;
            });
        }
    });

    let base_url = format!("http://{addr}");
    let mut task = DownloadTask {
        id: Uuid::new_v4(),
        url: format!("{base_url}/video.mp4"),
        audio_url: None,
        final_url: None,
        filename: "Movie (1080p).mp4".to_string(),
        destination_dir: dir.clone(),
        protocol: Protocol::Http,
        status: DownloadStatus::Downloading,
        total_bytes: None,
        downloaded_bytes: 0,
        resumable: false,
        max_segments: 1,
        etag: None,
        last_modified: None,
        mime_type: None,
        category_id: None,
        queue_id: None,
        speed_limit_bps: None,
        headers: HashMap::new(),
        cookies: Some("sid=sub123".to_string()),
        referer: Some("https://player.example/embed/7".to_string()),
        user_agent: Some("DDMTestAgent/1.0".to_string()),
        auth: None,
        proxy: None,
        expected_checksum: None,
        checksum_algo: None,
        post_action: PostAction::None,
        error_message: None,
        retry_count: 0,
        created_at: Utc::now(),
        updated_at: Utc::now(),
        completed_at: None,
    };
    task.headers
        .insert("X-DDM-Quality".to_string(), "1080p".to_string());

    let subtitles = vec![
        SubtitleTrack {
            url: format!("{base_url}/subs/tr-cached.vtt"),
            label: Some("Türkçe".to_string()),
            language: Some("tr".to_string()),
            format: Some("vtt".to_string()),
            content: Some("WEBVTT\n\n00:00:00.000 --> 00:00:00.800\nMerhaba\n".to_string()),
        },
        SubtitleTrack {
            url: format!("{base_url}/subs/en.srt"),
            label: Some("English".to_string()),
            language: Some("en".to_string()),
            format: Some("srt".to_string()),
            content: None,
        },
        SubtitleTrack {
            url: format!("{base_url}/subs/de.m3u8"),
            label: Some("Deutsch".to_string()),
            language: Some("de".to_string()),
            format: Some("hls".to_string()),
            content: None,
        },
        SubtitleTrack {
            url: format!("{base_url}/subs/missing-404.vtt"),
            label: Some("Broken".to_string()),
            language: Some("fr".to_string()),
            format: Some("vtt".to_string()),
            content: None,
        },
    ];

    process_task_subtitles(&task, &video_path, &subtitles, &CancellationToken::new()).await;

    let tr_sidecar = dir.join("Movie (1080p).tr.vtt");
    let en_sidecar = dir.join("Movie (1080p).en.srt");
    let de_sidecar = dir.join("Movie (1080p).de.vtt");
    assert!(tr_sidecar.exists(), "cached VTT sidecar should exist");
    assert!(en_sidecar.exists(), "fetched SRT sidecar should exist");
    assert!(de_sidecar.exists(), "merged HLS VTT sidecar should exist");
    assert!(!dir.join("Movie (1080p).fr.vtt").exists());

    let de_text = std::fs::read_to_string(&de_sidecar).unwrap();
    assert!(de_text.starts_with("WEBVTT\n\n"));
    assert_eq!(de_text.matches("WEBVTT").count(), 1);
    assert!(de_text.contains("Hallo eins"));
    assert!(de_text.contains("Hallo zwei"));
    assert!(!de_text.contains("X-TIMESTAMP-MAP"));

    let merged = merge_webvtt_segments(&[
        "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nSame\n".to_string(),
        "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nSame\n".to_string(),
    ]);
    assert_eq!(merged.matches("Same").count(), 1);

    if has_ffmpeg {
        let ffmpeg = find_ffmpeg(None).unwrap();
        let inspect = tokio::process::Command::new(&ffmpeg)
            .args(["-i", video_path.to_str().unwrap()])
            .output()
            .await
            .unwrap();
        let stderr = String::from_utf8_lossy(&inspect.stderr);
        assert!(
            stderr.contains("Subtitle: mov_text"),
            "expected mov_text embedded into MP4, got:\n{stderr}"
        );
        assert!(stderr.contains("(tur)"));
        assert!(stderr.contains("(eng)"));
        assert!(stderr.contains("(deu)"));
    }

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn engine_http_download_processes_attached_subtitles_without_failing_on_bad_url() {
    use ddm_core::models::SubtitleTrack;

    let db = Arc::new(Database::in_memory().unwrap());
    let dir = temp_test_dir("engine_http_subs");
    let body = b"MP4_MOCK_DATA_FOR_HTTP_SUBTITLE_TEST";

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server_handle = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = match stream.read(&mut buf).await {
                    Ok(n) if n > 0 => n,
                    _ => return,
                };
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let method = req_str
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .next()
                    .unwrap_or("GET");
                let path = req_str
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/");
                if path == "/movie.mp4" {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nAccept-Ranges: none\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes()).await;
                    if method != "HEAD" {
                        let _ = stream.write_all(body).await;
                    }
                } else {
                    let _ = stream
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
            });
        }
    });

    let base_url = format!("http://{addr}");
    let engine = DownloadEngine::new(Arc::clone(&db));
    let mut rx = engine.subscribe();

    let mut req = NewDownloadRequest::new(format!("{base_url}/movie.mp4"));
    req.filename = Some("Clip.mp4".to_string());
    req.destination_dir = Some(dir.clone());
    req.subtitles = vec![
        SubtitleTrack {
            url: format!("{base_url}/sub.vtt"),
            label: Some("Turkish".to_string()),
            language: Some("tr".to_string()),
            format: Some("vtt".to_string()),
            content: Some("WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nTest\n".to_string()),
        },
        SubtitleTrack {
            url: format!("{base_url}/nonexistent.vtt"),
            label: None,
            language: Some("en".to_string()),
            format: Some("vtt".to_string()),
            content: None,
        },
    ];

    let task = engine.add_download(req).await.unwrap();
    let output_path = match wait_for_terminal_event(&mut rx, task.id, 10).await {
        DownloadEvent::TaskCompleted { output_path, .. } => output_path,
        other => panic!("expected TaskCompleted, got {other:?}"),
    };

    assert_eq!(output_path, dir.join("Clip.mp4"));
    assert!(output_path.exists());
    assert!(dir.join("Clip.tr.vtt").exists());
    assert!(!dir.join("Clip.en.vtt").exists());

    engine.shutdown().await;
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}
