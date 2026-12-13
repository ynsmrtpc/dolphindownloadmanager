//! Integration tests for `ddm_core::queue`, `ddm_core::grabber`, and `ddm_core::post_action`.

use async_trait::async_trait;
use chrono::{Local, NaiveTime, TimeZone, Utc};
use ddm_core::grabber::{grabbed_files_to_requests, GrabberConfig, SiteGrabber};
use ddm_core::models::{
    DownloadEvent, DownloadQueue, DownloadStatus, DownloadTask, PostAction, Protocol,
    QueueSchedule,
};
use ddm_core::post_action::{
    execute_post_action, execute_power_action, expand_placeholders, AntivirusConfig,
    AntivirusScanner, PowerAction, ScanStatus,
};
use ddm_core::queue::{
    expand_wildcard_url, expand_wildcard_url_with_limit, export_database_backup_json, export_ef2,
    export_entries_json, export_txt_urls, import_database_backup_json, import_entries_json,
    is_schedule_active_at, parse_ef2, parse_txt_urls, preview_wildcard_count, BatchEntry,
    QueueExecutor, QueueManager, QueueSchedulePolicy, QueueScheduler,
};
use ddm_core::{Database, DdmResult};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

// =============================================================================
// Batch Wildcard Expansion & Import/Export Tests
// =============================================================================

#[test]
fn wildcard_numeric_zero_padding_and_step() {
    let urls = expand_wildcard_url("https://example.com/img_[001-050].jpg").expect("expand 001-050");
    assert_eq!(urls.len(), 50);
    assert_eq!(urls[0], "https://example.com/img_001.jpg");
    assert_eq!(urls[8], "https://example.com/img_009.jpg");
    assert_eq!(urls[49], "https://example.com/img_050.jpg");

    let stepped = expand_wildcard_url("https://example.com/p_[1-10:2].png").expect("stepped");
    assert_eq!(
        stepped,
        vec![
            "https://example.com/p_1.png",
            "https://example.com/p_3.png",
            "https://example.com/p_5.png",
            "https://example.com/p_7.png",
            "https://example.com/p_9.png",
        ]
    );

    let padded_step =
        expand_wildcard_url("https://example.com/f_[001-010:3].bin").expect("padded step");
    assert_eq!(
        padded_step,
        vec![
            "https://example.com/f_001.bin",
            "https://example.com/f_004.bin",
            "https://example.com/f_007.bin",
            "https://example.com/f_010.bin",
        ]
    );
}

#[test]
fn wildcard_alphabetic_and_multi_cartesian() {
    let lower = expand_wildcard_url("https://cdn.example.com/vol_[a-e].tar.gz").expect("a-e");
    assert_eq!(
        lower,
        vec![
            "https://cdn.example.com/vol_a.tar.gz",
            "https://cdn.example.com/vol_b.tar.gz",
            "https://cdn.example.com/vol_c.tar.gz",
            "https://cdn.example.com/vol_d.tar.gz",
            "https://cdn.example.com/vol_e.tar.gz",
        ]
    );

    let upper_step = expand_wildcard_url("https://cdn.example.com/part_[A-F:2].iso").expect("A-F:2");
    assert_eq!(
        upper_step,
        vec![
            "https://cdn.example.com/part_A.iso",
            "https://cdn.example.com/part_C.iso",
            "https://cdn.example.com/part_E.iso",
        ]
    );

    let cartesian =
        expand_wildcard_url("https://example.com/[a-b]/img_[01-03].jpg").expect("cartesian");
    assert_eq!(
        cartesian,
        vec![
            "https://example.com/a/img_01.jpg",
            "https://example.com/a/img_02.jpg",
            "https://example.com/a/img_03.jpg",
            "https://example.com/b/img_01.jpg",
            "https://example.com/b/img_02.jpg",
            "https://example.com/b/img_03.jpg",
        ]
    );

    let ipv6 = expand_wildcard_url("http://[::1]:8080/chunk_[1-2].ts").expect("ipv6 host");
    assert_eq!(
        ipv6,
        vec![
            "http://[::1]:8080/chunk_1.ts",
            "http://[::1]:8080/chunk_2.ts",
        ]
    );
}

#[test]
fn wildcard_safety_cap_and_invalid_patterns() {
    assert_eq!(
        preview_wildcard_count("https://example.com/[001-100]_[001-100].bin").unwrap(),
        10_000
    );
    assert!(expand_wildcard_url("https://example.com/[001-101]_[001-100].bin").is_err());
    assert!(expand_wildcard_url_with_limit("https://example.com/[1-10].bin", 5).is_err());

    let invalid_patterns = [
        "",
        "   ",
        "https://example.com/img_[1-10.jpg",
        "https://example.com/img_1-10].jpg",
        "https://example.com/img_[].jpg",
        "https://example.com/img_[1-10:0].jpg",
        "https://example.com/img_[1-10:-2].jpg",
        "https://example.com/img_[10-1].jpg",
        "https://example.com/img_[z-a].jpg",
        "https://example.com/img_[a-Z].jpg",
        "https://example.com/img_[abc-123].jpg",
        "https://example.com/img_[1-2-3].jpg",
    ];
    for pat in invalid_patterns {
        assert!(
            expand_wildcard_url(pat).is_err(),
            "expected invalid pattern error for `{pat}`"
        );
    }
}

#[test]
fn txt_and_ef2_and_json_roundtrip() {
    let txt_input = "\
# Comment line
https://example.com/a.zip

  https://example.com/b.tar.gz  
";
    let parsed_txt = parse_txt_urls(txt_input).expect("parse txt");
    assert_eq!(parsed_txt.len(), 2);
    assert_eq!(parsed_txt[0].url, "https://example.com/a.zip");
    assert_eq!(parsed_txt[1].url, "https://example.com/b.tar.gz");

    let exported_txt = export_txt_urls(&parsed_txt);
    let reparsed_txt = parse_txt_urls(&exported_txt).expect("reparse txt");
    assert_eq!(parsed_txt, reparsed_txt);

    let ef2_input = "<\r\nhttps://example.com/private/archive.zip\r\ncookie: session=xyz123\r\nreferer: https://example.com/downloads\r\nuser-agent: DDM/1.0\r\nX-Custom: val1\r\n>\r\n<\nhttps://example.com/public.iso\n>\n";
    let parsed_ef2 = parse_ef2(ef2_input).expect("parse ef2");
    assert_eq!(parsed_ef2.len(), 2);
    assert_eq!(
        parsed_ef2[0].url,
        "https://example.com/private/archive.zip"
    );
    assert_eq!(parsed_ef2[0].cookie.as_deref(), Some("session=xyz123"));
    assert_eq!(
        parsed_ef2[0].referer.as_deref(),
        Some("https://example.com/downloads")
    );
    assert_eq!(parsed_ef2[0].user_agent.as_deref(), Some("DDM/1.0"));
    assert_eq!(
        parsed_ef2[0].headers.get("X-Custom").map(String::as_str),
        Some("val1")
    );

    let exported_ef2 = export_ef2(&parsed_ef2);
    assert!(exported_ef2.contains("\r\n"));
    let reparsed_ef2 = parse_ef2(&exported_ef2).expect("reparse ef2");
    assert_eq!(parsed_ef2, reparsed_ef2);

    assert!(parse_ef2("<\r\nhttps://example.com/unclosed.zip\r\n").is_err());

    let json_entries = export_entries_json(&parsed_ef2).expect("export entries json");
    let imported_entries = import_entries_json(&json_entries).expect("import entries json");
    assert_eq!(parsed_ef2, imported_entries);

    // Full SQLite JSON backup round-trip
    let req = BatchEntry::new("https://example.com/entry.zip").into_request(false);
    assert!(!req.start_immediately);
    assert_eq!(req.url, "https://example.com/entry.zip");

    let db1 = Database::in_memory().expect("db1");
    let task = make_task("https://example.com/backup.zip", "backup.zip", "main", DownloadStatus::Queued);
    db1.insert_download(&task).expect("insert task");
    let backup_json = export_database_backup_json(&db1).expect("export backup");

    let db2 = Database::in_memory().expect("db2");
    let restored = import_database_backup_json(&db2, &backup_json).expect("import backup");
    assert_eq!(restored.tasks.len(), 1);
    assert_eq!(db2.get_download(task.id).unwrap().unwrap().filename, "backup.zip");
}

// =============================================================================
// QueueScheduler Concurrency & Time-Window Tests
// =============================================================================

struct MockExecutor {
    db: Database,
    active: Mutex<HashSet<Uuid>>,
    start_history: Mutex<Vec<Uuid>>,
    pause_history: Mutex<Vec<Uuid>>,
}

impl MockExecutor {
    fn new(db: Database) -> Self {
        Self {
            db,
            active: Mutex::new(HashSet::new()),
            start_history: Mutex::new(Vec::new()),
            pause_history: Mutex::new(Vec::new()),
        }
    }

    async fn complete_task(&self, task_id: Uuid) {
        self.active.lock().await.remove(&task_id);
        self.db
            .update_download_status(task_id, DownloadStatus::Completed, None)
            .expect("mark completed");
    }

    async fn active_ids(&self) -> HashSet<Uuid> {
        self.active.lock().await.clone()
    }

    async fn started(&self) -> Vec<Uuid> {
        self.start_history.lock().await.clone()
    }

    async fn paused(&self) -> Vec<Uuid> {
        self.pause_history.lock().await.clone()
    }
}

#[async_trait]
impl QueueExecutor for MockExecutor {
    async fn start_task(&self, task_id: Uuid) -> DdmResult<()> {
        self.active.lock().await.insert(task_id);
        self.start_history.lock().await.push(task_id);
        self.db
            .update_download_status(task_id, DownloadStatus::Downloading, None)?;
        Ok(())
    }

    async fn pause_task(&self, task_id: Uuid) -> DdmResult<()> {
        self.active.lock().await.remove(&task_id);
        self.pause_history.lock().await.push(task_id);
        self.db
            .update_download_status(task_id, DownloadStatus::Paused, None)?;
        Ok(())
    }

    async fn is_task_active(&self, task_id: Uuid) -> bool {
        self.active.lock().await.contains(&task_id)
    }
}

fn make_task(url: &str, filename: &str, queue_id: &str, status: DownloadStatus) -> DownloadTask {
    let now = Utc::now();
    DownloadTask {
        id: Uuid::new_v4(),
        url: url.to_string(),
        audio_url: None,
        final_url: None,
        filename: filename.to_string(),
        destination_dir: PathBuf::from("/tmp/ddm_test"),
        protocol: Protocol::Https,
        status,
        total_bytes: Some(1024),
        downloaded_bytes: 0,
        resumable: true,
        max_segments: 4,
        etag: None,
        last_modified: None,
        mime_type: None,
        category_id: Some("general".to_string()),
        queue_id: Some(queue_id.to_string()),
        speed_limit_bps: None,
        headers: HashMap::new(),
        cookies: None,
        referer: None,
        user_agent: None,
        auth: None,
        proxy: None,
        expected_checksum: None,
        checksum_algo: None,
        post_action: PostAction::None,
        error_message: None,
        retry_count: 0,
        created_at: now,
        updated_at: now,
        completed_at: None,
    }
}

#[test]
fn schedule_time_window_matching() {
    // 2026-12-14 is Monday (ISO weekday 1).
    let monday_10am = Local
        .with_ymd_and_hms(2026, 12, 14, 10, 0, 0)
        .unwrap();
    let monday_2330 = Local
        .with_ymd_and_hms(2026, 12, 14, 23, 30, 0)
        .unwrap();
    let tuesday_0200 = Local
        .with_ymd_and_hms(2026, 12, 15, 2, 0, 0)
        .unwrap();
    let sunday_0200 = Local
        .with_ymd_and_hms(2026, 12, 13, 2, 0, 0)
        .unwrap();

    let disabled = QueueSchedule::default();
    assert!(!is_schedule_active_at(&disabled, monday_10am));

    // Same-day window 09:00..17:00 on weekdays (Mon..Fri).
    let daytime = QueueSchedule {
        enabled: true,
        start_time: NaiveTime::from_hms_opt(9, 0, 0),
        stop_time: NaiveTime::from_hms_opt(17, 0, 0),
        days_of_week: vec![1, 2, 3, 4, 5],
        start_on_launch: false,
    };
    assert!(is_schedule_active_at(&daytime, monday_10am));
    assert!(!is_schedule_active_at(&daytime, monday_2330));

    // Overnight window 23:00..06:00 for Mon..Fri nights.
    let overnight = QueueSchedule {
        enabled: true,
        start_time: NaiveTime::from_hms_opt(23, 0, 0),
        stop_time: NaiveTime::from_hms_opt(6, 0, 0),
        days_of_week: vec![1, 2, 3, 4, 5],
        start_on_launch: false,
    };
    assert!(is_schedule_active_at(&overnight, monday_2330));
    // Tuesday 02:00 is continuation of Monday night -> active!
    assert!(is_schedule_active_at(&overnight, tuesday_0200));
    // Sunday 02:00 is continuation of Saturday night (day 6 not in Mon..Fri) -> inactive!
    assert!(!is_schedule_active_at(&overnight, sunday_0200));
}

#[tokio::test]
async fn scheduler_enforces_concurrency_window_and_post_action() {
    let db = Database::in_memory().expect("in-memory db");
    let qm = QueueManager::new(db.clone());

    let custom_queue = qm
        .create_queue(
            "batch-q",
            "Batch Queue",
            2,
            None,
            QueueSchedule {
                enabled: true,
                start_time: NaiveTime::from_hms_opt(1, 0, 0),
                stop_time: NaiveTime::from_hms_opt(5, 0, 0),
                days_of_week: vec![1, 2, 3, 4, 5, 6, 7],
                start_on_launch: false,
            },
            PostAction::SleepSystem,
        )
        .expect("create queue");
    assert_eq!(custom_queue.max_concurrent, 2);

    // Insert 4 queued tasks with slightly ascending timestamps for deterministic FIFO order.
    let mut task_ids = Vec::new();
    for i in 0..4 {
        let mut t = make_task(
            &format!("https://example.com/file_{i}.zip"),
            &format!("file_{i}.zip"),
            "batch-q",
            DownloadStatus::Queued,
        );
        t.created_at = Utc::now() + chrono::Duration::milliseconds(i as i64 * 10);
        task_ids.push(t.id);
        db.insert_download(&t).expect("insert task");
    }

    let executor = Arc::new(MockExecutor::new(db.clone()));
    let scheduler = QueueScheduler::new(db.clone(), executor.clone())
        .with_post_action_dry_run(true);
    let mut events = scheduler.subscribe();

    let inside_window = Local.with_ymd_and_hms(2026, 12, 14, 2, 30, 0).unwrap();
    let outside_window = Local.with_ymd_and_hms(2026, 12, 14, 12, 0, 0).unwrap();

    // Outside window -> nothing starts.
    scheduler.tick_at(outside_window).await.expect("tick outside");
    assert!(executor.started().await.is_empty());

    // Inside window -> max_concurrent (2) starts in FIFO order.
    scheduler.tick_at(inside_window).await.expect("tick inside 1");
    assert_eq!(executor.started().await, vec![task_ids[0], task_ids[1]]);
    assert_eq!(executor.active_ids().await.len(), 2);

    // Event emitted for QueueStateChanged(active = true).
    let ev = events.try_recv().expect("QueueStateChanged active=true");
    assert_eq!(
        ev,
        DownloadEvent::QueueStateChanged {
            queue_id: "batch-q".to_string(),
            active: true,
        }
    );

    // Next tick while 2 active -> does not exceed max_concurrent.
    scheduler.tick_at(inside_window).await.expect("tick inside 2");
    assert_eq!(executor.started().await.len(), 2);

    // Window closes -> active tasks are paused by scheduler.
    scheduler.tick_at(outside_window).await.expect("tick outside pause");
    assert_eq!(executor.paused().await.len(), 2);
    assert!(executor.active_ids().await.is_empty());

    // Window reopens -> previously scheduler-paused tasks resume up to max_concurrent.
    scheduler.tick_at(inside_window).await.expect("tick inside resume");
    assert_eq!(executor.active_ids().await.len(), 2);

    // Complete all tasks one by one across ticks.
    executor.complete_task(task_ids[0]).await;
    executor.complete_task(task_ids[1]).await;
    scheduler.tick_at(inside_window).await.expect("tick start remaining 2");
    assert_eq!(executor.active_ids().await, HashSet::from([task_ids[2], task_ids[3]]));

    executor.complete_task(task_ids[2]).await;
    executor.complete_task(task_ids[3]).await;
    scheduler.tick_at(inside_window).await.expect("tick completion");

    // Queue PostAction should have been triggered once in dry-run mode.
    let actions = scheduler.recorded_post_actions().await;
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].0, "batch-q");
    assert_eq!(actions[0].1.action_name, "sleep");
    assert!(actions[0].1.dry_run);
}

#[tokio::test]
async fn scheduler_periodic_sync_policy() {
    let db = Database::in_memory().expect("db");
    let mut sync_q: DownloadQueue = db.get_queue("sync").unwrap().unwrap();
    sync_q.post_action = PostAction::None;
    db.upsert_queue(&sync_q).unwrap();

    let t = make_task(
        "https://example.com/mirror.xml",
        "mirror.xml",
        "sync",
        DownloadStatus::Queued,
    );
    db.insert_download(&t).unwrap();

    let executor = Arc::new(MockExecutor::new(db.clone()));
    let scheduler = QueueScheduler::new(db.clone(), executor.clone());
    scheduler
        .set_queue_policy(
            "sync",
            QueueSchedulePolicy {
                recurring: true,
                periodic_sync_mins: Some(30),
                auto_pause_outside_window: true,
            },
        )
        .await;

    let t0 = Local.with_ymd_and_hms(2026, 12, 14, 10, 0, 0).unwrap();
    scheduler.tick_at(t0).await.unwrap();
    assert_eq!(executor.started().await, vec![t.id]);
}

#[tokio::test]
async fn scheduler_does_not_pause_manual_downloads_in_unscheduled_or_closed_queues() {
    let db = Database::in_memory().expect("db");
    let qm = QueueManager::new(db.clone());
    qm.create_queue(
        "scheduled-q",
        "Scheduled Queue",
        2,
        None,
        QueueSchedule {
            enabled: true,
            start_time: NaiveTime::from_hms_opt(2, 0, 0),
            stop_time: NaiveTime::from_hms_opt(4, 0, 0),
            days_of_week: vec![1, 2, 3, 4, 5, 6, 7],
            start_on_launch: false,
        },
        PostAction::None,
    )
    .expect("create scheduled-q");

    // 1. Manually active task in unscheduled default "main" queue must NEVER be paused on ticks.
    let main_task = make_task(
        "https://www.youtube.com/watch?v=GeBhF12-IOM",
        "video.mp4",
        "main",
        DownloadStatus::Downloading,
    );
    db.insert_download(&main_task).unwrap();

    // 2. Manually started task in a scheduled queue outside its window (when queue wasn't running)
    // must NOT be paused immediately either.
    let sched_manual_task = make_task(
        "https://example.com/manual.zip",
        "manual.zip",
        "scheduled-q",
        DownloadStatus::Downloading,
    );
    db.insert_download(&sched_manual_task).unwrap();

    let executor = Arc::new(MockExecutor::new(db.clone()));
    executor.start_task(main_task.id).await.unwrap();
    executor.start_task(sched_manual_task.id).await.unwrap();

    let scheduler = QueueScheduler::new(db.clone(), executor.clone());
    let outside_window = Local.with_ymd_and_hms(2026, 12, 14, 15, 0, 0).unwrap();

    for _ in 0..3 {
        let reports = scheduler.tick_at(outside_window).await.unwrap();
        assert!(
            reports.iter().all(|r| r.paused_tasks.is_empty()),
            "scheduler must not pause manually active tasks: {reports:?}"
        );
    }
    assert!(executor.paused().await.is_empty());

    // 3. Explicit stop_queue("main") pauses active tasks once, and subsequent manual resume stays running.
    scheduler.stop_queue("main").await.unwrap();
    assert_eq!(executor.paused().await, vec![main_task.id]);

    executor.start_task(main_task.id).await.unwrap();
    let reports_after = scheduler.tick_at(outside_window).await.unwrap();
    assert!(reports_after
        .iter()
        .find(|r| r.queue_id == "main")
        .unwrap()
        .paused_tasks
        .is_empty());
}

// =============================================================================
// SiteGrabber Mock HTTP Server Integration Tests
// =============================================================================

async fn spawn_mock_html_server() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock server");
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());

    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/");

                let (status, content_type, body) = match path {
                    "/" | "/index.html" => (
                        "200 OK",
                        "text/html; charset=utf-8",
                        r#"<!doctype html>
<html>
<head><link rel="stylesheet" href="/assets/style.css"></head>
<body>
  <a href="/page2.html">Page 2</a>
  <a href="/page2.html#section">Page 2 Duplicate With Fragment</a>
  <a href="/index.html">Home Self Link</a>
  <a href="/docs/manual.pdf">Manual PDF</a>
  <a href="/admin/secret.pdf">Excluded Admin PDF</a>
  <a href="https://external.example.org/offsite.jpg">External Image</a>
  <img src="/images/hero.jpg" srcset="/images/hero.jpg 1x, /images/hero_2x.png 2x">
  <video src="/media/intro.mp4"></video>
  <audio src="/media/theme.mp3"></audio>
</body>
</html>"#,
                    ),
                    "/page2.html" => (
                        "200 OK",
                        "text/html; charset=utf-8",
                        r#"<!doctype html>
<html>
<body>
  <img src="/images/hero.jpg">
  <img src="/images/sub/gallery1.png">
  <source src="/media/clip.webm">
  <a href="/page3.html">Page 3 (depth 2)</a>
</body>
</html>"#,
                    ),
                    "/page3.html" => (
                        "200 OK",
                        "text/html; charset=utf-8",
                        r#"<!doctype html>
<html>
<body>
  <img src="/images/too_deep.jpg">
</body>
</html>"#,
                    ),
                    _ => ("404 Not Found", "text/plain", "not found"),
                };

                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });

    (base_url, handle)
}

#[tokio::test]
async fn site_grabber_crawls_respecting_depth_domain_extensions_and_dedup() {
    let (base_url, server_handle) = spawn_mock_html_server().await;

    let mut config = GrabberConfig::new(format!("{base_url}/index.html"));
    config.max_depth = 1;
    config.same_domain_only = true;
    config.allowed_extensions = vec!["jpg".into(), ".PNG".into(), "pdf".into()];
    config.exclude_patterns = vec![r"/admin/".into()];
    config.preserve_directory_structure = true;
    config.cookies = Some("auth=tok".into());

    let grabber = SiteGrabber::new(config.clone());
    let (files, stats) = grabber
        .crawl_all(CancellationToken::new())
        .await
        .expect("crawl should succeed");

    let urls: Vec<&str> = files.iter().map(|f| f.url.as_str()).collect();

    // Expected at depth 0..=1 matching jpg/png/pdf and excluding /admin/ and external.example.org:
    let expected = [
        format!("{base_url}/docs/manual.pdf"),
        format!("{base_url}/images/hero.jpg"),
        format!("{base_url}/images/hero_2x.png"),
        format!("{base_url}/images/sub/gallery1.png"),
    ];
    for exp in &expected {
        assert!(urls.contains(&exp.as_str()), "missing {exp} in {urls:?}");
    }

    // Deduplication: hero.jpg appears on both index.html and page2.html, must emit once.
    assert_eq!(urls.len(), expected.len(), "unexpected files: {urls:?}");
    assert!(!urls.iter().any(|u| u.contains("too_deep.jpg")));
    assert!(!urls.iter().any(|u| u.contains("secret.pdf")));
    assert!(!urls.iter().any(|u| u.contains("external.example.org")));
    assert!(!urls.iter().any(|u| u.ends_with(".mp4")));
    assert!(stats.pages_crawled >= 2);

    // Convert to NewDownloadRequest preserving directory structure.
    let base_dir = Path::new("/tmp/grab_out");
    let reqs = grabbed_files_to_requests(&files, &config, Some(base_dir), Some("main"));
    assert_eq!(reqs.len(), files.len());
    let gallery_req = reqs
        .iter()
        .find(|r| r.filename.as_deref() == Some("gallery1.png"))
        .unwrap();
    assert_eq!(
        gallery_req.destination_dir.as_deref(),
        Some(Path::new("/tmp/grab_out/images/sub"))
    );
    assert_eq!(gallery_req.cookies.as_deref(), Some("auth=tok"));
    assert_eq!(gallery_req.queue_id.as_deref(), Some("main"));

    // Flat directory conversion when preserve_directory_structure = false
    let mut flat_cfg = config.clone();
    flat_cfg.preserve_directory_structure = false;
    let flat_reqs = grabbed_files_to_requests(&files, &flat_cfg, Some(base_dir), None);
    assert!(flat_reqs
        .iter()
        .all(|r| r.destination_dir.as_deref() == Some(base_dir)));

    // max_files cap & cancellation
    let mut capped_cfg = config;
    capped_cfg.max_files = 2;
    let (capped_files, capped_stats) = SiteGrabber::new(capped_cfg)
        .crawl_all(CancellationToken::new())
        .await
        .expect("capped crawl");
    assert_eq!(capped_files.len(), 2);
    assert_eq!(capped_stats.files_emitted, 2);

    let pre_cancelled = CancellationToken::new();
    pre_cancelled.cancel();
    let (cancelled_files, cancelled_stats) = SiteGrabber::new(flat_cfg)
        .crawl_all(pre_cancelled)
        .await
        .expect("cancelled crawl");
    assert!(cancelled_files.is_empty());
    assert!(cancelled_stats.cancelled);

    server_handle.abort();
}

// =============================================================================
// PostAction & AntivirusScanner Tests
// =============================================================================

#[test]
fn post_action_placeholder_substitution_and_dry_run() {
    let sample_file = Path::new("/tmp/downloads/my_{dir}_archive.zip");
    let expanded = expand_placeholders(
        "file={file} dir={dir} name={filename}",
        Some(sample_file),
    )
    .expect("expand placeholders");
    assert_eq!(
        expanded,
        "file=/tmp/downloads/my_{dir}_archive.zip dir=/tmp/downloads name=my_{dir}_archive.zip"
    );

    // Missing file_path when placeholders are present should error cleanly.
    assert!(expand_placeholders("--scan {file}", None).is_err());

    // None action
    let none_res = execute_post_action(&PostAction::None, None, false).expect("none");
    assert!(!none_res.executed);
    assert_eq!(none_res.action_name, "none");

    // RunCommand dry-run
    let cmd_action = PostAction::RunCommand {
        command: "echo".to_string(),
        args: vec!["{filename}".to_string(), "in".to_string(), "{dir}".to_string()],
    };
    let dry_res =
        execute_post_action(&cmd_action, Some(Path::new("/tmp/out/test.bin")), true)
            .expect("dry run command");
    assert!(!dry_res.executed);
    assert!(dry_res.dry_run);
    let planned = dry_res.planned_command.expect("planned command");
    assert_eq!(planned.program, "echo");
    assert_eq!(planned.args, vec!["test.bin", "in", "/tmp/out"]);

    // RunCommand actual execution (safe cross-platform echo or env)
    #[cfg(unix)]
    {
        let real_res =
            execute_post_action(&cmd_action, Some(Path::new("/tmp/out/test.bin")), false)
                .expect("execute echo");
        assert!(real_res.executed);
        assert_eq!(real_res.exit_code, Some(0));
        assert_eq!(real_res.stdout, "test.bin in /tmp/out");
    }

    // Power & Open actions dry-run
    for action in [
        PostAction::OpenFile,
        PostAction::OpenFolder,
        PostAction::ShutdownSystem,
        PostAction::SleepSystem,
        PostAction::ExitApp,
    ] {
        let res = execute_post_action(&action, Some(Path::new("/tmp/out/test.bin")), true)
            .expect("dry run action");
        assert!(res.dry_run);
        assert!(!res.executed);
    }

    let hibernate_res =
        execute_power_action(PowerAction::Hibernate, true).expect("hibernate dry run");
    assert!(hibernate_res.dry_run);
    assert!(hibernate_res.planned_command.is_some());
}

#[test]
fn antivirus_scanner_dry_run_and_command_building() {
    let config = AntivirusConfig::new(
        "/usr/local/bin/clamscan",
        vec!["--no-summary".into(), "{file}".into()],
    );
    let scanner = AntivirusScanner::new(config);
    let target = Path::new("/tmp/downloads/installer.pkg");

    let res = scanner.scan_file(target, true).expect("av dry run");
    assert!(res.dry_run);
    assert!(!res.executed);
    assert_eq!(res.status, ScanStatus::Clean);
    assert_eq!(res.planned_command.program, "/usr/local/bin/clamscan");
    assert_eq!(
        res.planned_command.args,
        vec!["--no-summary", "/tmp/downloads/installer.pkg"]
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let temp_dir = std::env::temp_dir().join(format!("ddm_av_test_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let sample_file = temp_dir.join("payload.bin");
        std::fs::write(&sample_file, b"hello").unwrap();

        let clean_script = temp_dir.join("av_clean.sh");
        std::fs::write(&clean_script, "#!/bin/sh\necho CLEAN:$1\nexit 0\n").unwrap();
        std::fs::set_permissions(&clean_script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let infected_script = temp_dir.join("av_infected.sh");
        std::fs::write(&infected_script, "#!/bin/sh\necho EICAR-Test-Signature\nexit 1\n")
            .unwrap();
        std::fs::set_permissions(&infected_script, std::fs::Permissions::from_mode(0o755))
            .unwrap();

        let clean_scanner =
            AntivirusScanner::new(AntivirusConfig::new(&clean_script, vec!["{file}".into()]));
        let clean_res = clean_scanner.scan_file(&sample_file, false).unwrap();
        assert!(clean_res.executed);
        assert_eq!(clean_res.status, ScanStatus::Clean);
        assert_eq!(clean_res.exit_code, Some(0));

        let infected_scanner =
            AntivirusScanner::new(AntivirusConfig::new(&infected_script, vec![]));
        let infected_res = infected_scanner.scan_file(&sample_file, false).unwrap();
        assert!(infected_res.executed);
        assert_eq!(
            infected_res.status,
            ScanStatus::Infected {
                details: "EICAR-Test-Signature".to_string()
            }
        );

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
