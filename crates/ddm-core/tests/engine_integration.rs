use ddm_core::engine::DownloadEngine;
use ddm_core::models::{
    ChecksumAlgo, DownloadEvent, DownloadStatus, DuplicatePolicy, NewDownloadRequest,
};
use ddm_core::storage::Database;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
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
