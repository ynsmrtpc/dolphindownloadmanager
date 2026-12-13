//! Download orchestration engine (dynamic multi-segment HTTP/HTTPS, lifecycle, events).

pub mod http_client;
pub mod segmenter;

use crate::error::{DdmError, DdmResult};
use crate::io::{
    resolve_destination_path, verify_checksum, FinalizeOutcome, PositionalFileWriter,
    ResolvedDestination,
};
use crate::media::{
    concat_hls_fmp4, concat_hls_segments, detect_ffmpeg, embed_subtitles_into_mp4_with_ffmpeg,
    mux_video_audio, SubtitleFile,
};
use crate::models::{
    AppSettings, AuthConfig, DownloadEvent, DownloadStatus, DownloadTask, DuplicatePolicy,
    NewDownloadRequest, Protocol, ProxyConfig, SubtitleTrack, TaskProgressSnapshot,
};
use crate::protocols::dash::{
    download_dash_tracks, fetch_mpd, DashDownloadConfig, DashProgress,
};
use crate::protocols::detect_protocol;
use crate::protocols::ftp::{download_ftp, probe_ftp, FtpOptions, FtpProgress};
use crate::protocols::hls::{
    derive_origin_from_referer, download_hls_tracks, parse_m3u8, HlsDownloadConfig,
    HlsDownloadResult, HlsPlaylist, HlsProgress, HlsRequestConfig,
};
use crate::protocols::ytdlp::{
    download_ytdlp_with_options, is_ytdlp_url, YtdlpProgress,
};
use crate::storage::Database;
use crate::throttle::{calculate_eta, RateLimiter, SpeedTracker};
use chrono::Utc;
use http_client::{
    apply_auth, build_http_client, filename_from_url, probe_url as http_probe_url, ProbeResult,
};
use segmenter::{run_segment_worker, SegmentTable, WorkerContext, MAX_CONNECTIONS, MIN_SPLIT_SIZE};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::sync::{broadcast, Mutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use url::Url;
use uuid::Uuid;

const EVENT_CHANNEL_CAPACITY: usize = 512;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const PERSIST_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopReason {
    Pause,
    Cancel { delete_file: bool },
    Shutdown,
}

struct TaskRuntimeState {
    status: DownloadStatus,
    total_bytes: Option<u64>,
    table: Option<SegmentTable>,
    downloaded_counter: Arc<AtomicU64>,
    last_sampled_bytes: u64,
    speed_tracker: SpeedTracker,
}

struct ActiveTask {
    cancel: CancellationToken,
    stop_reason: Arc<StdMutex<Option<StopReason>>>,
    task_limiter: Arc<RateLimiter>,
    runtime: Arc<StdMutex<TaskRuntimeState>>,
    join_handle: Option<JoinHandle<()>>,
}

#[derive(Debug, Clone, Default)]
struct CachedHlsPlaylists {
    video: Option<String>,
    audio: Option<String>,
}

/// Core download orchestrator owning persistence, global rate limiting,
/// event broadcasting, and active segmented download workers.
#[derive(Clone)]
pub struct DownloadEngine {
    db: Arc<Database>,
    global_limiter: Arc<RateLimiter>,
    event_tx: broadcast::Sender<DownloadEvent>,
    active_tasks: Arc<Mutex<HashMap<Uuid, ActiveTask>>>,
    task_policies: Arc<StdMutex<HashMap<Uuid, DuplicatePolicy>>>,
    task_mirrors: Arc<StdMutex<HashMap<Uuid, Vec<String>>>>,
    explicit_filenames: Arc<StdMutex<HashSet<Uuid>>>,
    hls_playlist_cache: Arc<StdMutex<HashMap<Uuid, CachedHlsPlaylists>>>,
    task_subtitles: Arc<StdMutex<HashMap<Uuid, Vec<SubtitleTrack>>>>,
    shutdown_token: CancellationToken,
    emitter_handle: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl DownloadEngine {
    /// Creates a new [`DownloadEngine`] backed by `db` and starts the 100ms
    /// coalesced progress emitter if running inside a Tokio runtime.
    pub fn new(db: Arc<Database>) -> Self {
        let initial_limit = db
            .get_settings()
            .ok()
            .and_then(|s| s.global_speed_limit_bps);
        let global_limiter = Arc::new(RateLimiter::new(initial_limit));
        let (event_tx, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let active_tasks: Arc<Mutex<HashMap<Uuid, ActiveTask>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let shutdown_token = CancellationToken::new();

        let emitter = if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let tasks_ref = Arc::clone(&active_tasks);
            let tx = event_tx.clone();
            let cancel = shutdown_token.clone();
            Some(handle.spawn(async move {
                progress_emitter_loop(tasks_ref, tx, cancel).await;
            }))
        } else {
            None
        };

        Self {
            db,
            global_limiter,
            event_tx,
            active_tasks,
            task_policies: Arc::new(StdMutex::new(HashMap::new())),
            task_mirrors: Arc::new(StdMutex::new(HashMap::new())),
            explicit_filenames: Arc::new(StdMutex::new(HashSet::new())),
            hls_playlist_cache: Arc::new(StdMutex::new(HashMap::new())),
            task_subtitles: Arc::new(StdMutex::new(HashMap::new())),
            shutdown_token,
            emitter_handle: Arc::new(Mutex::new(emitter)),
        }
    }

    /// Subscribes to real-time [`DownloadEvent`] notifications.
    pub fn subscribe(&self) -> broadcast::Receiver<DownloadEvent> {
        self.event_tx.subscribe()
    }

    /// Returns a reference to the underlying database.
    pub fn database(&self) -> &Arc<Database> {
        &self.db
    }

    /// Probes a URL with default settings to inspect size, range support, ETag, and filename.
    pub async fn probe_url(&self, url: &str) -> DdmResult<ProbeResult> {
        self.probe_url_with_config(url, &HashMap::new(), None, None, None, None, None)
            .await
    }

    /// Probes a URL with custom headers, cookies, referer, user-agent, auth, and proxy.
    #[allow(clippy::too_many_arguments)]
    pub async fn probe_url_with_config(
        &self,
        url: &str,
        headers: &HashMap<String, String>,
        cookies: Option<&str>,
        referer: Option<&str>,
        user_agent: Option<&str>,
        auth: Option<&AuthConfig>,
        proxy: Option<&ProxyConfig>,
    ) -> DdmResult<ProbeResult> {
        let settings = self.db.get_settings()?;
        if detect_protocol(url, None) == Protocol::Ftp {
            let timeout = Duration::from_secs(settings.connect_timeout_secs.max(1));
            let ftp_opts = FtpOptions {
                auth: auth.cloned(),
                connect_timeout: timeout,
                io_timeout: timeout,
                offset: 0,
                progress_callback: None,
            };
            let info = probe_ftp(url, &ftp_opts).await?;
            return Ok(ProbeResult {
                url: url.to_string(),
                final_url: url.to_string(),
                total_size: info.size,
                supports_range: info.resumable,
                etag: None,
                last_modified: info.last_modified.map(|dt| dt.to_rfc2822()),
                mime_type: None,
                filename: filename_from_url(url),
            });
        }
        let client = build_http_client(
            proxy.or(Some(&settings.proxy)),
            user_agent.or(Some(&settings.user_agent)),
            settings.connect_timeout_secs,
            headers,
            cookies,
            referer,
        )?;
        http_probe_url(&client, url, auth).await
    }

    /// Registers a new download task and starts it immediately if `req.start_immediately` is true.
    pub async fn add_download(&self, req: NewDownloadRequest) -> DdmResult<DownloadTask> {
        self.add_download_with_mirrors(req, Vec::new()).await
    }

    /// Registers a new download task with optional fallback mirror URLs.
    pub async fn add_download_with_mirrors(
        &self,
        req: NewDownloadRequest,
        mirrors: Vec<String>,
    ) -> DdmResult<DownloadTask> {
        let parsed = Url::parse(&req.url)?;
        if Protocol::from_str_name(parsed.scheme()).is_none() {
            return Err(DdmError::ProtocolUnsupported(parsed.scheme().to_string()));
        }
        let cached_video_playlist = req
            .playlist_text
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string);
        let cached_audio_playlist = req
            .audio_playlist_text
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string);
        let has_cached_extm3u = cached_video_playlist.as_deref().is_some_and(|t| {
            t.trim_start_matches('\u{feff}')
                .trim_start()
                .starts_with("#EXTM3U")
        });
        let protocol = req.protocol.unwrap_or_else(|| {
            if has_cached_extm3u {
                Protocol::Hls
            } else {
                detect_protocol(&req.url, None)
            }
        });
        let audio_url = req
            .audio_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let settings = self.db.get_settings()?;
        let explicit_name = req
            .filename
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let raw_filename = explicit_name
            .clone()
            .unwrap_or_else(|| filename_from_url(&req.url));
        let is_ytdlp = is_ytdlp_url(&req.url)
            || header_value_ci(&req.headers, "X-DDM-Media-Type")
                .is_some_and(|s| s.eq_ignore_ascii_case("ytdlp"));
        let ytdlp_quality = header_value_ci(&req.headers, "X-DDM-Quality");
        let filename = if is_ytdlp {
            normalize_ytdlp_filename(&raw_filename, ytdlp_quality.as_deref())
        } else {
            match protocol {
                Protocol::Hls => ensure_mp4_filename(&raw_filename, &[".m3u8", ".m3u", ".txt"]),
                Protocol::Dash => ensure_mp4_filename(&raw_filename, &[".mpd", ".txt"]),
                _ => raw_filename,
            }
        };

        let matched_cat = self.db.match_category_for_filename(&filename).ok();
        let category_id = req
            .category_id
            .clone()
            .or_else(|| matched_cat.as_ref().map(|c| c.id.clone()));

        let destination_dir = req.destination_dir.clone().unwrap_or_else(|| {
            matched_cat
                .as_ref()
                .map(|c| c.save_dir.clone())
                .unwrap_or_else(|| settings.default_download_dir.clone())
        });

        let now = Utc::now();
        let id = Uuid::new_v4();
        let task = DownloadTask {
            id,
            url: req.url,
            audio_url,
            final_url: None,
            filename,
            destination_dir,
            protocol,
            status: if req.start_immediately {
                DownloadStatus::Queued
            } else {
                DownloadStatus::Pending
            },
            total_bytes: None,
            downloaded_bytes: 0,
            resumable: false,
            max_segments: req
                .max_segments
                .unwrap_or(settings.default_segments_per_download)
                .clamp(1, MAX_CONNECTIONS),
            etag: None,
            last_modified: None,
            mime_type: None,
            category_id,
            queue_id: req.queue_id.or_else(|| Some("main".to_string())),
            speed_limit_bps: req.speed_limit_bps,
            headers: req.headers,
            cookies: req.cookies,
            referer: req.referer,
            user_agent: req.user_agent,
            auth: req.auth,
            proxy: req.proxy,
            expected_checksum: req.expected_checksum,
            checksum_algo: req.checksum_algo,
            post_action: req.post_action.unwrap_or_default(),
            error_message: None,
            retry_count: 0,
            created_at: now,
            updated_at: now,
            completed_at: None,
        };

        self.db.insert_download(&task)?;

        if let Some(policy) = req.duplicate_policy {
            self.task_policies
                .lock()
                .expect("policies mutex poisoned")
                .insert(id, policy);
        }
        if !mirrors.is_empty() {
            self.task_mirrors
                .lock()
                .expect("mirrors mutex poisoned")
                .insert(id, mirrors);
        }
        if explicit_name.is_some() {
            self.explicit_filenames
                .lock()
                .expect("explicit filenames mutex poisoned")
                .insert(id);
        }
        if cached_video_playlist.is_some() || cached_audio_playlist.is_some() {
            self.hls_playlist_cache
                .lock()
                .expect("hls playlist cache mutex poisoned")
                .insert(
                    id,
                    CachedHlsPlaylists {
                        video: cached_video_playlist,
                        audio: cached_audio_playlist,
                    },
                );
        }
        if !req.subtitles.is_empty() {
            self.task_subtitles
                .lock()
                .expect("task subtitles mutex poisoned")
                .insert(id, req.subtitles);
        }

        let _ = self.event_tx.send(DownloadEvent::TaskAdded {
            task: task.clone(),
        });

        if req.start_immediately {
            self.start_download(id).await?;
        }

        Ok(task)
    }

    /// Configures fallback mirror URLs for an existing download task.
    pub fn set_task_mirrors(&self, id: Uuid, mirrors: Vec<String>) {
        self.task_mirrors
            .lock()
            .expect("mirrors mutex poisoned")
            .insert(id, mirrors);
    }

    /// Starts (or restarts) a download task asynchronously.
    pub async fn start_download(&self, id: Uuid) -> DdmResult<()> {
        let task = self.db.get_download(id)?.ok_or_else(|| DdmError::NotFound {
            entity: "download",
            id: id.to_string(),
        })?;

        if !is_supported_execution_protocol(task.protocol) {
            return Err(DdmError::ProtocolUnsupported(
                task.protocol.as_str().to_string(),
            ));
        }

        if self.is_task_active(id).await {
            return Ok(());
        }

        if matches!(
            task.status,
            DownloadStatus::Completed | DownloadStatus::Cancelled
        ) {
            return Err(DdmError::InvalidState {
                expected: "pending/queued/paused/failed".to_string(),
                actual: task.status.as_str().to_string(),
            });
        }

        self.spawn_task_execution(task).await
    }

    /// Pauses an active download, flushing buffered writes and persisting segment offsets to SQLite.
    pub async fn pause_download(&self, id: Uuid) -> DdmResult<()> {
        let maybe_handle = {
            let mut guard = self.active_tasks.lock().await;
            if let Some(mut active) = guard.remove(&id) {
                *active
                    .stop_reason
                    .lock()
                    .expect("stop_reason mutex poisoned") = Some(StopReason::Pause);
                active.cancel.cancel();
                active.join_handle.take()
            } else {
                None
            }
        };

        if let Some(handle) = maybe_handle {
            let _ = handle.await;
            return Ok(());
        }

        // Not currently running; update DB status if pending/queued.
        let task = self.db.get_download(id)?.ok_or_else(|| DdmError::NotFound {
            entity: "download",
            id: id.to_string(),
        })?;
        match task.status {
            DownloadStatus::Paused => Ok(()),
            DownloadStatus::Pending | DownloadStatus::Queued | DownloadStatus::Connecting => {
                self.db
                    .update_download_status(id, DownloadStatus::Paused, None)?;
                self.emit_status_change(id, task.status, DownloadStatus::Paused);
                Ok(())
            }
            other => Err(DdmError::InvalidState {
                expected: "active/pending/queued/paused".to_string(),
                actual: other.as_str().to_string(),
            }),
        }
    }

    /// Resumes a paused or failed download from its persisted `.ddmpart` and segment offsets.
    pub async fn resume_download(&self, id: Uuid) -> DdmResult<()> {
        if self.is_task_active(id).await {
            return Ok(());
        }

        let task = self.db.get_download(id)?.ok_or_else(|| DdmError::NotFound {
            entity: "download",
            id: id.to_string(),
        })?;

        if matches!(
            task.status,
            DownloadStatus::Completed | DownloadStatus::Cancelled
        ) {
            return Err(DdmError::InvalidState {
                expected: "paused/failed/pending/queued".to_string(),
                actual: task.status.as_str().to_string(),
            });
        }

        self.spawn_task_execution(task).await
    }

    /// Cancels a download task and optionally deletes the partial `.ddmpart` / output file.
    pub async fn cancel_download(&self, id: Uuid, delete_file: bool) -> DdmResult<()> {
        let maybe_handle = {
            let mut guard = self.active_tasks.lock().await;
            if let Some(mut active) = guard.remove(&id) {
                *active
                    .stop_reason
                    .lock()
                    .expect("stop_reason mutex poisoned") = Some(StopReason::Cancel { delete_file });
                active.cancel.cancel();
                active.join_handle.take()
            } else {
                None
            }
        };

        if let Some(handle) = maybe_handle {
            let _ = handle.await;
            return Ok(());
        }

        let task = self.db.get_download(id)?.ok_or_else(|| DdmError::NotFound {
            entity: "download",
            id: id.to_string(),
        })?;

        if delete_file {
            let part_path = PositionalFileWriter::part_path_for(&task.destination_dir, &task.filename);
            if part_path.exists() {
                let _ = tokio::fs::remove_file(&part_path).await;
            }
            let out_path = task.destination_dir.join(&task.filename);
            if out_path.exists() {
                let _ = tokio::fs::remove_file(&out_path).await;
            }
            if let Ok(settings) = self.db.get_settings() {
                if let Some(dir) = protocol_temp_dir(&settings, &task) {
                    if dir.exists() {
                        let _ = tokio::fs::remove_dir_all(&dir).await;
                    }
                }
            }
        }
        self.task_subtitles
            .lock()
            .expect("task subtitles mutex poisoned")
            .remove(&id);

        if task.status != DownloadStatus::Cancelled {
            self.db
                .update_download_status(id, DownloadStatus::Cancelled, None)?;
            self.emit_status_change(id, task.status, DownloadStatus::Cancelled);
        }
        Ok(())
    }

    /// Refreshes an expired or broken download URL and updates custom headers while keeping
    /// existing segments and `.ddmpart` progress intact for resuming.
    pub async fn refresh_download_url(
        &self,
        id: Uuid,
        new_url: String,
        headers: HashMap<String, String>,
    ) -> DdmResult<DownloadTask> {
        let parsed = Url::parse(&new_url)?;
        if Protocol::from_str_name(parsed.scheme()).is_none() {
            return Err(DdmError::ProtocolUnsupported(parsed.scheme().to_string()));
        }
        let protocol = detect_protocol(&new_url, None);

        if self.is_task_active(id).await {
            self.pause_download(id).await?;
        }

        let mut task = self.db.get_download(id)?.ok_or_else(|| DdmError::NotFound {
            entity: "download",
            id: id.to_string(),
        })?;

        let old_status = task.status;
        task.url = new_url;
        task.final_url = None;
        task.protocol = protocol;
        for (k, v) in headers {
            task.headers.insert(k, v);
        }
        task.error_message = None;
        if task.status == DownloadStatus::Failed {
            task.status = DownloadStatus::Paused;
        }
        task.updated_at = Utc::now();

        self.db.update_download(&task)?;
        if old_status != task.status {
            self.emit_status_change(id, old_status, task.status);
        }
        Ok(task)
    }

    /// Dynamically updates the global bandwidth limit in bytes/sec (`None` = unlimited).
    pub async fn set_global_speed_limit(&self, limit_bps: Option<u64>) -> DdmResult<()> {
        self.global_limiter.set_limit(limit_bps);
        let mut settings = self.db.get_settings()?;
        settings.global_speed_limit_bps = limit_bps;
        self.db.save_settings(&settings)?;
        Ok(())
    }

    /// Dynamically updates a single task's bandwidth limit in bytes/sec (`None` = unlimited).
    pub async fn set_task_speed_limit(&self, id: Uuid, limit_bps: Option<u64>) -> DdmResult<()> {
        let mut task = self.db.get_download(id)?.ok_or_else(|| DdmError::NotFound {
            entity: "download",
            id: id.to_string(),
        })?;
        task.speed_limit_bps = limit_bps;
        task.updated_at = Utc::now();
        self.db.update_download(&task)?;

        let guard = self.active_tasks.lock().await;
        if let Some(active) = guard.get(&id) {
            active.task_limiter.set_limit(limit_bps);
        }
        Ok(())
    }

    /// Returns `true` if `id` currently has an active running download task.
    pub async fn is_task_active(&self, id: Uuid) -> bool {
        self.active_tasks.lock().await.contains_key(&id)
    }

    /// Gracefully pauses and flushes all active tasks and stops background emitter loops.
    pub async fn shutdown(&self) {
        self.shutdown_token.cancel();

        let handles: Vec<JoinHandle<()>> = {
            let mut guard = self.active_tasks.lock().await;
            guard
                .drain()
                .filter_map(|(_, mut active)| {
                    *active
                        .stop_reason
                        .lock()
                        .expect("stop_reason mutex poisoned") = Some(StopReason::Shutdown);
                    active.cancel.cancel();
                    active.join_handle.take()
                })
                .collect()
        };

        for handle in handles {
            let _ = handle.await;
        }

        if let Some(emitter) = self.emitter_handle.lock().await.take() {
            let _ = emitter.await;
        }
    }

    fn emit_status_change(&self, task_id: Uuid, old_status: DownloadStatus, new_status: DownloadStatus) {
        if old_status != new_status {
            let _ = self.event_tx.send(DownloadEvent::StatusChanged {
                task_id,
                old_status,
                new_status,
            });
        }
    }

    async fn spawn_task_execution(&self, task: DownloadTask) -> DdmResult<()> {
        let task_id = task.id;
        let cancel = self.shutdown_token.child_token();
        let stop_reason = Arc::new(StdMutex::new(None));
        let task_limiter = Arc::new(RateLimiter::new(task.speed_limit_bps));
        let runtime = Arc::new(StdMutex::new(TaskRuntimeState {
            status: task.status,
            total_bytes: task.total_bytes,
            table: None,
            downloaded_counter: Arc::new(AtomicU64::new(task.downloaded_bytes)),
            last_sampled_bytes: task.downloaded_bytes,
            speed_tracker: SpeedTracker::new(),
        }));

        let engine = self.clone();
        let task_cancel = cancel.clone();
        let stop_ref = Arc::clone(&stop_reason);
        let limiter_ref = Arc::clone(&task_limiter);
        let runtime_ref = Arc::clone(&runtime);

        let mut guard = self.active_tasks.lock().await;
        if guard.contains_key(&task_id) {
            return Ok(());
        }

        let join_handle = tokio::spawn(async move {
            engine
                .execute_download_task(task, task_cancel, stop_ref, limiter_ref, runtime_ref)
                .await;
            engine.active_tasks.lock().await.remove(&task_id);
        });

        guard.insert(
            task_id,
            ActiveTask {
                cancel,
                stop_reason,
                task_limiter,
                runtime,
                join_handle: Some(join_handle),
            },
        );

        Ok(())
    }

    async fn execute_download_task(
        &self,
        mut task: DownloadTask,
        cancel: CancellationToken,
        stop_reason: Arc<StdMutex<Option<StopReason>>>,
        task_limiter: Arc<RateLimiter>,
        runtime: Arc<StdMutex<TaskRuntimeState>>,
    ) {
        let settings = match self.db.get_settings() {
            Ok(s) => s,
            Err(e) => {
                self.fail_task(&mut task, e, false);
                return;
            }
        };

        let policy = self
            .task_policies
            .lock()
            .expect("policies mutex poisoned")
            .get(&task.id)
            .copied()
            .unwrap_or(settings.duplicate_policy);

        if is_ytdlp_task(&task) {
            self.execute_ytdlp_task(task, settings, policy, cancel, stop_reason, runtime)
                .await;
            return;
        }

        match task.protocol {
            Protocol::Http | Protocol::Https => {
                self.execute_http_task(
                    task,
                    settings,
                    policy,
                    cancel,
                    stop_reason,
                    task_limiter,
                    runtime,
                )
                .await;
            }
            Protocol::Hls => {
                self.execute_hls_task(task, settings, policy, cancel, stop_reason, runtime)
                    .await;
            }
            Protocol::Dash => {
                self.execute_dash_task(task, settings, policy, cancel, stop_reason, runtime)
                    .await;
            }
            Protocol::Ftp => {
                self.execute_ftp_task(task, settings, policy, cancel, stop_reason, runtime)
                    .await;
            }
            other => {
                self.fail_task(
                    &mut task,
                    DdmError::ProtocolUnsupported(other.as_str().to_string()),
                    false,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_http_task(
        &self,
        mut task: DownloadTask,
        settings: AppSettings,
        policy: DuplicatePolicy,
        cancel: CancellationToken,
        stop_reason: Arc<StdMutex<Option<StopReason>>>,
        task_limiter: Arc<RateLimiter>,
        runtime: Arc<StdMutex<TaskRuntimeState>>,
    ) {
        let mirrors = self
            .task_mirrors
            .lock()
            .expect("mirrors mutex poisoned")
            .get(&task.id)
            .cloned()
            .unwrap_or_default();

        let explicit_filename = self
            .explicit_filenames
            .lock()
            .expect("explicit filenames mutex poisoned")
            .contains(&task.id);

        let client = match build_http_client(
            task.proxy.as_ref().or(Some(&settings.proxy)),
            task.user_agent.as_deref().or(Some(&settings.user_agent)),
            settings.connect_timeout_secs,
            &task.headers,
            task.cookies.as_deref(),
            task.referer.as_deref(),
        ) {
            Ok(c) => c,
            Err(e) => {
                self.fail_task(&mut task, e, false);
                return;
            }
        };

        // Build candidate URL pool: primary URL followed by mirrors.
        let mut url_pool = vec![task.url.clone()];
        for m in mirrors {
            if !url_pool.contains(&m) {
                url_pool.push(m);
            }
        }

        // Transition -> Connecting
        self.transition_status(&mut task, &runtime, DownloadStatus::Connecting);

        // Probe URLs with retry/failover.
        let probe_outcome = probe_with_failover(
            &client,
            &url_pool,
            task.auth.as_ref(),
            &settings,
            &cancel,
        )
        .await;

        let (probe, preferred_url_idx) = match probe_outcome {
            Ok(res) => res,
            Err(DdmError::Cancelled) => {
                self.handle_cancellation(&mut task, &stop_reason, None, None)
                    .await;
                return;
            }
            Err(err) => {
                let retryable = is_error_retryable(&err);
                self.fail_task(&mut task, err, retryable);
                return;
            }
        };

        // Reorder url_pool so healthy probe URL comes first.
        if preferred_url_idx > 0 && preferred_url_idx < url_pool.len() {
            url_pool.rotate_left(preferred_url_idx);
        }

        let saved_segments = self.db.get_segments_for_task(task.id).unwrap_or_default();

        // Upgrade HTTP/HTTPS URLs whose Content-Type, final URL, or #EXTM3U header indicates HLS or DASH.
        let detected = detect_protocol(&probe.final_url, probe.mime_type.as_deref());
        let sniffed_hls = if !matches!(detected, Protocol::Hls | Protocol::Dash)
            && saved_segments.is_empty()
            && task.downloaded_bytes == 0
            && is_potential_hls_probe(&probe, &task.filename)
        {
            match sniff_hls_manifest(&client, &probe.final_url, task.auth.as_ref(), &cancel).await {
                Ok(is_hls) => is_hls,
                Err(DdmError::Cancelled) => {
                    self.handle_cancellation(&mut task, &stop_reason, None, None)
                        .await;
                    return;
                }
                Err(_) => false,
            }
        } else {
            false
        };

        let effective_protocol = if sniffed_hls {
            Protocol::Hls
        } else {
            detected
        };

        if matches!(effective_protocol, Protocol::Hls | Protocol::Dash) {
            task.protocol = effective_protocol;
            task.final_url = Some(probe.final_url.clone());
            task.mime_type = probe.mime_type.clone();
            if !explicit_filename && !probe.filename.is_empty() {
                task.filename = match effective_protocol {
                    Protocol::Hls => {
                        ensure_mp4_filename(&probe.filename, &[".m3u8", ".m3u", ".txt"])
                    }
                    Protocol::Dash => ensure_mp4_filename(&probe.filename, &[".mpd", ".txt"]),
                    _ => probe.filename.clone(),
                };
            } else {
                task.filename = match effective_protocol {
                    Protocol::Hls => {
                        ensure_mp4_filename(&task.filename, &[".m3u8", ".m3u", ".txt"])
                    }
                    Protocol::Dash => ensure_mp4_filename(&task.filename, &[".mpd", ".txt"]),
                    _ => task.filename.clone(),
                };
            }
            task.updated_at = Utc::now();
            let _ = self.db.update_download(&task);
            match effective_protocol {
                Protocol::Hls => {
                    self.execute_hls_task(task, settings, policy, cancel, stop_reason, runtime)
                        .await;
                }
                Protocol::Dash => {
                    self.execute_dash_task(task, settings, policy, cancel, stop_reason, runtime)
                        .await;
                }
                _ => unreachable!(),
            }
            return;
        }

        // Update filename from probe only on initial discovery (never rename mid-resume).
        if !explicit_filename
            && saved_segments.is_empty()
            && task.downloaded_bytes == 0
            && !probe.filename.is_empty()
        {
            task.filename = probe.filename.clone();
        }

        // Check destination duplicate policy early for Prompt / Skip.
        if let Err(err) = std::fs::create_dir_all(&task.destination_dir) {
            self.fail_task(&mut task, DdmError::Io(err), false);
            return;
        }
        match resolve_destination_path(&task.destination_dir, &task.filename, policy) {
            Ok(ResolvedDestination::Skip(existing)) => {
                self.complete_skipped_task(&mut task, &runtime, existing, None);
                return;
            }
            Ok(ResolvedDestination::Write(_)) => {}
            Err(err) => {
                self.fail_task(&mut task, err, false);
                return;
            }
        }

        let part_path = PositionalFileWriter::part_path_for(&task.destination_dir, &task.filename);

        // Validate ETag / Last-Modified / size before reusing persisted segments.
        let can_resume_segments = !saved_segments.is_empty()
            && probe.supports_range
            && part_path.exists()
            && validators_match(&task, &probe);

        let table = if can_resume_segments {
            SegmentTable::from_persisted(task.id, saved_segments, &part_path)
        } else {
            if !saved_segments.is_empty() {
                let _ = self.db.delete_segments_for_task(task.id);
            }
            SegmentTable::plan_new(
                task.id,
                probe.total_size,
                probe.supports_range,
                task.max_segments,
                &part_path,
            )
        };

        // Update persisted task metadata from probe.
        task.final_url = Some(probe.final_url.clone());
        task.total_bytes = probe.total_size;
        task.resumable = probe.supports_range;
        task.etag = probe.etag.clone();
        task.last_modified = probe.last_modified.clone();
        task.mime_type = probe.mime_type.clone();
        task.downloaded_bytes = table.total_committed_bytes();
        task.error_message = None;
        task.updated_at = Utc::now();
        if let Err(e) = self.db.update_download(&task) {
            self.fail_task(&mut task, e, false);
            return;
        }
        let _ = self.db.upsert_segments(&table.to_persisted_segments());

        // Open preallocated .ddmpart writer.
        let writer = match PositionalFileWriter::open(part_path.clone(), probe.total_size).await {
            Ok(w) => w,
            Err(e) => {
                self.fail_task(&mut task, e, false);
                return;
            }
        };

        {
            let mut rt = runtime.lock().expect("runtime mutex poisoned");
            rt.total_bytes = probe.total_size;
            rt.table = Some(table.clone());
            rt.downloaded_counter
                .store(table.total_committed_bytes(), Ordering::Relaxed);
            rt.last_sampled_bytes = table.total_committed_bytes();
            rt.speed_tracker.reset();
        }

        // Transition -> Downloading
        self.transition_status(&mut task, &runtime, DownloadStatus::Downloading);

        let worker_count = if table.incomplete_count() == 0 {
            0
        } else if !probe.supports_range {
            1
        } else if let Some(rem) = table.remaining_bytes() {
            ((rem / MIN_SPLIT_SIZE).max(1) as usize)
                .min(task.max_segments.clamp(1, MAX_CONNECTIONS) as usize)
        } else {
            1
        };

        let shared_urls = Arc::new(url_pool);
        let downloaded_counter = {
            runtime
                .lock()
                .expect("runtime mutex poisoned")
                .downloaded_counter
                .clone()
        };

        let mut worker_handles = Vec::with_capacity(worker_count);
        for _ in 0..worker_count {
            let ctx = WorkerContext {
                client: client.clone(),
                urls: Arc::clone(&shared_urls),
                auth: task.auth.clone(),
                supports_range: probe.supports_range,
                table: table.clone(),
                writer: writer.clone(),
                global_limiter: Arc::clone(&self.global_limiter),
                task_limiter: Arc::clone(&task_limiter),
                total_downloaded_counter: Arc::clone(&downloaded_counter),
                max_retries: settings.max_retries,
                retry_delay_secs: settings.retry_delay_secs,
                cancel: cancel.clone(),
            };
            worker_handles.push(tokio::spawn(run_segment_worker(ctx)));
        }

        // Wait for all workers while periodically checkpointing progress to SQLite.
        let worker_results = self
            .await_workers_with_checkpoint(task.id, probe.total_size, &table, worker_handles)
            .await;

        // Check if paused/cancelled/shut down.
        let reason = *stop_reason.lock().expect("stop_reason mutex poisoned");
        if reason.is_some() || cancel.is_cancelled() {
            let _ = writer.sync_all().await;
            self.handle_cancellation(&mut task, &stop_reason, Some(&table), Some(part_path))
                .await;
            return;
        }

        // Check for worker errors.
        if let Some(err) = worker_results.into_iter().find_map(|r| r.err()) {
            let _ = writer.sync_all().await;
            table.mark_incomplete_paused();
            let _ = self.db.upsert_segments(&table.to_persisted_segments());
            let committed = table.total_committed_bytes();
            task.downloaded_bytes = committed;
            let _ = self
                .db
                .update_download_progress(task.id, committed, probe.total_size);
            let retryable = is_error_retryable(&err);
            self.fail_task(&mut task, err, retryable);
            return;
        }

        // All workers completed cleanly.
        let final_size = table.total_committed_bytes();
        if probe.total_size.is_none() {
            let _ = writer.set_len(final_size).await;
        }
        if let Err(e) = writer.sync_all().await {
            self.fail_task(&mut task, e, false);
            return;
        }

        let _ = self.db.upsert_segments(&table.to_persisted_segments());
        let _ = self
            .db
            .update_download_progress(task.id, final_size, Some(final_size));

        // Optional checksum verification before finalizing.
        if settings.verify_checksums {
            if let (Some(expected), Some(algo)) =
                (task.expected_checksum.clone(), task.checksum_algo)
            {
                self.transition_status(&mut task, &runtime, DownloadStatus::Verifying);
                if let Err(e) = verify_checksum(&part_path, algo, &expected).await {
                    self.fail_task(&mut task, e, false);
                    return;
                }
            }
        }

        // Atomic finalize into destination_dir/filename.
        match writer
            .finalize(&task.destination_dir, &task.filename, policy)
            .await
        {
            Ok(FinalizeOutcome::Finalized(output_path)) => {
                let subs = self.take_task_subtitles(task.id);
                if !subs.is_empty() {
                    process_task_subtitles_with_settings(
                        &task,
                        &output_path,
                        &subs,
                        &settings,
                        &cancel,
                    )
                    .await;
                }
                let actual_size = tokio::fs::metadata(&output_path)
                    .await
                    .map(|m| m.len())
                    .unwrap_or(final_size);
                self.complete_task_with_output(&mut task, &runtime, output_path, actual_size);
            }
            Ok(FinalizeOutcome::Skipped(existing_path)) => {
                self.take_task_subtitles(task.id);
                self.complete_skipped_task(&mut task, &runtime, existing_path, Some(final_size));
            }
            Err(e) => {
                self.fail_task(&mut task, e, false);
            }
        }
    }

    async fn execute_hls_task(
        &self,
        mut task: DownloadTask,
        settings: AppSettings,
        policy: DuplicatePolicy,
        cancel: CancellationToken,
        stop_reason: Arc<StdMutex<Option<StopReason>>>,
        runtime: Arc<StdMutex<TaskRuntimeState>>,
    ) {
        if task.status != DownloadStatus::Connecting {
            self.transition_status(&mut task, &runtime, DownloadStatus::Connecting);
        }

        if let Err(err) = tokio::fs::create_dir_all(&task.destination_dir).await {
            self.fail_task(&mut task, DdmError::Io(err), false);
            return;
        }

        let output_filename = ensure_mp4_filename(&task.filename, &[".m3u8", ".m3u", ".txt"]);
        match resolve_destination_path(&task.destination_dir, &output_filename, policy) {
            Ok(ResolvedDestination::Skip(existing)) => {
                self.complete_skipped_task(&mut task, &runtime, existing, None);
                return;
            }
            Ok(ResolvedDestination::Write(_)) => {}
            Err(err) => {
                self.fail_task(&mut task, err, false);
                return;
            }
        }

        let temp_dir = hls_temp_dir(&settings, task.id);
        let req_cfg = build_hls_request_config(&task, &settings);
        let mut hls_cfg = HlsDownloadConfig::new(&temp_dir);
        hls_cfg.concurrency = (task.max_segments as usize).clamp(1, MAX_CONNECTIONS as usize);
        hls_cfg.max_retries = settings.max_retries;
        hls_cfg.retry_base_delay = retry_base_delay(&settings);
        hls_cfg.request = req_cfg;
        if let Some(cached) = self
            .hls_playlist_cache
            .lock()
            .expect("hls playlist cache mutex poisoned")
            .get(&task.id)
            .cloned()
        {
            hls_cfg.cached_playlist_text = cached.video;
            hls_cfg.cached_audio_playlist_text = cached.audio;
        }

        let runtime_cb = Arc::clone(&runtime);
        let db_cb = Arc::clone(&self.db);
        let tx_cb = self.event_tx.clone();
        let task_id = task.id;
        hls_cfg.progress_callback = Some(Arc::new(move |prog: HlsProgress| {
            let estimated_total = estimate_total_from_segments(
                prog.downloaded_bytes,
                prog.completed_segments,
                prog.total_segments,
            );
            emit_direct_progress(
                &runtime_cb,
                &db_cb,
                &tx_cb,
                task_id,
                prog.downloaded_bytes,
                estimated_total,
                prog.speed_bps,
            );
        }));

        {
            let mut rt = runtime.lock().expect("runtime mutex poisoned");
            rt.downloaded_counter.store(0, Ordering::Relaxed);
            rt.last_sampled_bytes = 0;
            rt.speed_tracker.reset();
        }
        self.transition_status(&mut task, &runtime, DownloadStatus::Downloading);

        let target_url = task.final_url.as_deref().unwrap_or(&task.url).to_string();
        let dual_res = match download_hls_tracks(
            &target_url,
            task.audio_url.as_deref(),
            None,
            &hls_cfg,
            cancel.clone(),
        )
        .await
        {
            Ok(res) => res,
            Err(DdmError::Cancelled) => {
                self.handle_media_cancellation(&mut task, &stop_reason, &runtime, &temp_dir)
                    .await;
                return;
            }
            Err(err) => {
                if cancel.is_cancelled() {
                    self.handle_media_cancellation(&mut task, &stop_reason, &runtime, &temp_dir)
                        .await;
                    return;
                }
                let retryable = is_error_retryable(&err);
                self.fail_task(&mut task, err, retryable);
                return;
            }
        };

        if cancel.is_cancelled() {
            self.handle_media_cancellation(&mut task, &stop_reason, &runtime, &temp_dir)
                .await;
            return;
        }

        let total_dl = dual_res.video.total_bytes
            + dual_res.audio.as_ref().map_or(0, |a| a.total_bytes);
        task.downloaded_bytes = total_dl;
        let _ = self
            .db
            .update_download_progress(task.id, total_dl, Some(total_dl));
        self.transition_status(&mut task, &runtime, DownloadStatus::Merging);

        let target_path =
            match resolve_destination_path(&task.destination_dir, &output_filename, policy) {
                Ok(ResolvedDestination::Skip(existing)) => {
                    let _ = tokio::fs::remove_dir_all(&temp_dir).await;
                    self.complete_skipped_task(&mut task, &runtime, existing, None);
                    return;
                }
                Ok(ResolvedDestination::Write(p)) => p,
                Err(err) => {
                    self.fail_task(&mut task, err, false);
                    return;
                }
            };

        let temp_merged = temp_dir.join("merged.mp4");
        let remux_res = if let Some(audio_res) = &dual_res.audio {
            let video_tmp = temp_dir.join("video.mp4");
            let audio_tmp = temp_dir.join("audio.mp4");

            if let Err(err) = remux_hls_stream(
                settings.ffmpeg_path.as_deref(),
                &dual_res.video,
                &video_tmp,
                task.id,
            )
            .await
            {
                self.fail_task(&mut task, err, false);
                return;
            }

            if detect_ffmpeg(settings.ffmpeg_path.as_deref()).is_ok() {
                match remux_hls_stream(
                    settings.ffmpeg_path.as_deref(),
                    audio_res,
                    &audio_tmp,
                    task.id,
                )
                .await
                {
                    Ok(()) => {
                        match mux_video_audio(
                            settings.ffmpeg_path.as_deref(),
                            &video_tmp,
                            &audio_tmp,
                            &temp_merged,
                        )
                        .await
                        {
                            Ok(_) => Ok(()),
                            Err(err) => {
                                tracing::warn!(
                                    task_id = %task.id,
                                    "ffmpeg HLS video+audio mux failed ({err}); falling back to video track"
                                );
                                move_or_copy_file(&video_tmp, &temp_merged).await
                            }
                        }
                    }
                    Err(err) => {
                        tracing::warn!(
                            task_id = %task.id,
                            "ffmpeg HLS audio remux failed ({err}); falling back to video track"
                        );
                        move_or_copy_file(&video_tmp, &temp_merged).await
                    }
                }
            } else {
                move_or_copy_file(&video_tmp, &temp_merged).await
            }
        } else {
            remux_hls_stream(
                settings.ffmpeg_path.as_deref(),
                &dual_res.video,
                &temp_merged,
                task.id,
            )
            .await
        };

        if let Err(err) = remux_res {
            self.fail_task(&mut task, err, false);
            return;
        }

        if let Err(err) = self
            .verify_optional_checksum(&mut task, &runtime, &settings, &temp_merged)
            .await
        {
            self.fail_task(&mut task, err, false);
            return;
        }

        if let Err(err) = move_or_copy_file(&temp_merged, &target_path).await {
            self.fail_task(&mut task, err, false);
            return;
        }
        let _ = tokio::fs::remove_dir_all(&temp_dir).await;

        self.hls_playlist_cache
            .lock()
            .expect("hls playlist cache mutex poisoned")
            .remove(&task.id);

        let subs = self.take_task_subtitles(task.id);
        if !subs.is_empty() {
            process_task_subtitles_with_settings(&task, &target_path, &subs, &settings, &cancel)
                .await;
        }

        let final_size = tokio::fs::metadata(&target_path)
            .await
            .map(|m| m.len())
            .unwrap_or(total_dl);
        self.complete_task_with_output(&mut task, &runtime, target_path, final_size);
    }

    async fn execute_dash_task(
        &self,
        mut task: DownloadTask,
        settings: AppSettings,
        policy: DuplicatePolicy,
        cancel: CancellationToken,
        stop_reason: Arc<StdMutex<Option<StopReason>>>,
        runtime: Arc<StdMutex<TaskRuntimeState>>,
    ) {
        if task.status != DownloadStatus::Connecting {
            self.transition_status(&mut task, &runtime, DownloadStatus::Connecting);
        }

        if let Err(err) = tokio::fs::create_dir_all(&task.destination_dir).await {
            self.fail_task(&mut task, DdmError::Io(err), false);
            return;
        }

        let output_filename = ensure_mp4_filename(&task.filename, &[".mpd", ".txt"]);
        match resolve_destination_path(&task.destination_dir, &output_filename, policy) {
            Ok(ResolvedDestination::Skip(existing)) => {
                self.complete_skipped_task(&mut task, &runtime, existing, None);
                return;
            }
            Ok(ResolvedDestination::Write(_)) => {}
            Err(err) => {
                self.fail_task(&mut task, err, false);
                return;
            }
        }

        let req_cfg = build_hls_request_config(&task, &settings);
        let manifest_url = task.final_url.as_deref().unwrap_or(&task.url).to_string();
        let manifest_res = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(DdmError::Cancelled),
            res = fetch_mpd(&manifest_url, &req_cfg) => res,
        };
        let manifest = match manifest_res {
            Ok(m) => m,
            Err(DdmError::Cancelled) => {
                self.handle_cancellation(&mut task, &stop_reason, None, None)
                    .await;
                return;
            }
            Err(err) => {
                let retryable = is_error_retryable(&err);
                self.fail_task(&mut task, err, retryable);
                return;
            }
        };

        let best_video = manifest.best_video_representation();
        let best_audio = manifest.best_audio_representation();
        let (primary_rep, secondary_rep) = match (best_video, best_audio) {
            (Some(v), a) => (v, a),
            (None, Some(a)) => (a, None),
            (None, None) => {
                self.fail_task(
                    &mut task,
                    DdmError::MediaError("DASH manifest contains no downloadable representations".into()),
                    false,
                );
                return;
            }
        };

        let temp_dir = dash_temp_dir(&settings, task.id);
        let mut dash_cfg = DashDownloadConfig::new(&temp_dir);
        dash_cfg.concurrency = (task.max_segments as usize).clamp(1, MAX_CONNECTIONS as usize);
        dash_cfg.max_retries = settings.max_retries;
        dash_cfg.retry_base_delay = retry_base_delay(&settings);
        dash_cfg.request = req_cfg;
        dash_cfg.assemble_track = true;

        let runtime_cb = Arc::clone(&runtime);
        let db_cb = Arc::clone(&self.db);
        let tx_cb = self.event_tx.clone();
        let task_id = task.id;
        dash_cfg.progress_callback = Some(Arc::new(move |prog: DashProgress| {
            let estimated_total = estimate_total_from_segments(
                prog.downloaded_bytes,
                prog.completed_segments,
                prog.total_segments,
            );
            emit_direct_progress(
                &runtime_cb,
                &db_cb,
                &tx_cb,
                task_id,
                prog.downloaded_bytes,
                estimated_total,
                prog.speed_bps,
            );
        }));

        {
            let mut rt = runtime.lock().expect("runtime mutex poisoned");
            rt.downloaded_counter.store(0, Ordering::Relaxed);
            rt.last_sampled_bytes = 0;
            rt.speed_tracker.reset();
        }
        self.transition_status(&mut task, &runtime, DownloadStatus::Downloading);

        let dual_res = match download_dash_tracks(primary_rep, secondary_rep, &dash_cfg, cancel.clone()).await {
            Ok(res) => res,
            Err(DdmError::Cancelled) => {
                self.handle_media_cancellation(&mut task, &stop_reason, &runtime, &temp_dir)
                    .await;
                return;
            }
            Err(err) => {
                if cancel.is_cancelled() {
                    self.handle_media_cancellation(&mut task, &stop_reason, &runtime, &temp_dir)
                        .await;
                    return;
                }
                let retryable = is_error_retryable(&err);
                self.fail_task(&mut task, err, retryable);
                return;
            }
        };

        if cancel.is_cancelled() {
            self.handle_media_cancellation(&mut task, &stop_reason, &runtime, &temp_dir)
                .await;
            return;
        }

        let total_dl = dual_res.video.total_bytes
            + dual_res.audio.as_ref().map_or(0, |a| a.total_bytes);
        task.downloaded_bytes = total_dl;
        let _ = self
            .db
            .update_download_progress(task.id, total_dl, Some(total_dl));
        self.transition_status(&mut task, &runtime, DownloadStatus::Merging);

        let target_path =
            match resolve_destination_path(&task.destination_dir, &output_filename, policy) {
                Ok(ResolvedDestination::Skip(existing)) => {
                    let _ = tokio::fs::remove_dir_all(&temp_dir).await;
                    self.complete_skipped_task(&mut task, &runtime, existing, None);
                    return;
                }
                Ok(ResolvedDestination::Write(p)) => p,
                Err(err) => {
                    self.fail_task(&mut task, err, false);
                    return;
                }
            };

        let Some(video_track_path) = dual_res.video.assembled_track_path else {
            self.fail_task(
                &mut task,
                DdmError::MediaError("DASH primary track assembly missing".into()),
                false,
            );
            return;
        };

        let temp_muxed = temp_dir.join("muxed.mp4");
        let mux_res = if let Some(audio_track_path) = dual_res
            .audio
            .as_ref()
            .and_then(|a| a.assembled_track_path.as_ref())
        {
            if detect_ffmpeg(settings.ffmpeg_path.as_deref()).is_ok() {
                match mux_video_audio(
                    settings.ffmpeg_path.as_deref(),
                    &video_track_path,
                    audio_track_path,
                    &temp_muxed,
                )
                .await
                {
                    Ok(_) => Ok(()),
                    Err(err) => {
                        tracing::warn!(
                            task_id = %task.id,
                            "ffmpeg DASH mux failed ({err}); falling back to primary track copy"
                        );
                        tokio::fs::copy(&video_track_path, &temp_muxed)
                            .await
                            .map(|_| ())
                            .map_err(DdmError::Io)
                    }
                }
            } else {
                tokio::fs::copy(&video_track_path, &temp_muxed)
                    .await
                    .map(|_| ())
                    .map_err(DdmError::Io)
            }
        } else {
            move_or_copy_file(&video_track_path, &temp_muxed).await
        };

        if let Err(err) = mux_res {
            self.fail_task(&mut task, err, false);
            return;
        }

        if let Err(err) = self
            .verify_optional_checksum(&mut task, &runtime, &settings, &temp_muxed)
            .await
        {
            self.fail_task(&mut task, err, false);
            return;
        }

        if let Err(err) = move_or_copy_file(&temp_muxed, &target_path).await {
            self.fail_task(&mut task, err, false);
            return;
        }
        let _ = tokio::fs::remove_dir_all(&temp_dir).await;

        self.hls_playlist_cache
            .lock()
            .expect("hls playlist cache mutex poisoned")
            .remove(&task.id);

        let subs = self.take_task_subtitles(task.id);
        if !subs.is_empty() {
            process_task_subtitles_with_settings(&task, &target_path, &subs, &settings, &cancel)
                .await;
        }

        let final_size = tokio::fs::metadata(&target_path)
            .await
            .map(|m| m.len())
            .unwrap_or(total_dl);
        self.complete_task_with_output(&mut task, &runtime, target_path, final_size);
    }

    async fn execute_ytdlp_task(
        &self,
        mut task: DownloadTask,
        settings: AppSettings,
        policy: DuplicatePolicy,
        cancel: CancellationToken,
        stop_reason: Arc<StdMutex<Option<StopReason>>>,
        runtime: Arc<StdMutex<TaskRuntimeState>>,
    ) {
        if task.status != DownloadStatus::Connecting {
            self.transition_status(&mut task, &runtime, DownloadStatus::Connecting);
        }

        if let Err(err) = tokio::fs::create_dir_all(&task.destination_dir).await {
            self.fail_task(&mut task, DdmError::Io(err), false);
            return;
        }

        let quality = header_value_ci(&task.headers, "X-DDM-Quality");
        let output_filename = normalize_ytdlp_filename(&task.filename, quality.as_deref());
        let target_path =
            match resolve_destination_path(&task.destination_dir, &output_filename, policy) {
                Ok(ResolvedDestination::Skip(existing)) => {
                    self.complete_skipped_task(&mut task, &runtime, existing, None);
                    return;
                }
                Ok(ResolvedDestination::Write(p)) => p,
                Err(err) => {
                    self.fail_task(&mut task, err, false);
                    return;
                }
            };

        let temp_dir = ytdlp_temp_dir(&settings, task.id);
        let temp_output = temp_dir.join(&output_filename);

        {
            let mut rt = runtime.lock().expect("runtime mutex poisoned");
            rt.downloaded_counter.store(0, Ordering::Relaxed);
            rt.last_sampled_bytes = 0;
            rt.speed_tracker.reset();
        }
        self.transition_status(&mut task, &runtime, DownloadStatus::Downloading);

        let runtime_cb = Arc::clone(&runtime);
        let db_cb = Arc::clone(&self.db);
        let tx_cb = self.event_tx.clone();
        let task_id = task.id;
        let on_progress = Arc::new(move |prog: YtdlpProgress| {
            emit_ytdlp_progress(&runtime_cb, &db_cb, &tx_cb, task_id, prog);
        });

        let target_url = task.final_url.as_deref().unwrap_or(&task.url).to_string();
        let ytdlp_res = download_ytdlp_with_options(
            &target_url,
            &temp_output,
            quality.as_deref(),
            settings.ffmpeg_path.as_deref(),
            &task.headers,
            task.user_agent.as_deref(),
            task.referer.as_deref(),
            task.cookies.as_deref(),
            cancel.clone(),
            Some(on_progress),
        )
        .await;

        let final_size = match ytdlp_res {
            Ok(sz) => sz,
            Err(DdmError::Cancelled) => {
                self.handle_media_cancellation(&mut task, &stop_reason, &runtime, &temp_dir)
                    .await;
                return;
            }
            Err(err) => {
                if cancel.is_cancelled() {
                    self.handle_media_cancellation(&mut task, &stop_reason, &runtime, &temp_dir)
                        .await;
                    return;
                }
                let _ = tokio::fs::remove_dir_all(&temp_dir).await;
                let retryable = is_error_retryable(&err);
                self.fail_task(&mut task, err, retryable);
                return;
            }
        };

        if cancel.is_cancelled() {
            self.handle_media_cancellation(&mut task, &stop_reason, &runtime, &temp_dir)
                .await;
            return;
        }

        if let Err(err) = self
            .verify_optional_checksum(&mut task, &runtime, &settings, &temp_output)
            .await
        {
            let _ = tokio::fs::remove_dir_all(&temp_dir).await;
            self.fail_task(&mut task, err, false);
            return;
        }

        if let Err(err) = move_or_copy_file(&temp_output, &target_path).await {
            let _ = tokio::fs::remove_dir_all(&temp_dir).await;
            self.fail_task(&mut task, err, false);
            return;
        }
        move_ytdlp_sidecar_subtitles(&temp_dir, &temp_output, &target_path).await;
        let _ = tokio::fs::remove_dir_all(&temp_dir).await;

        let subs = self.take_task_subtitles(task.id);
        if !subs.is_empty() {
            process_task_subtitles_with_settings(&task, &target_path, &subs, &settings, &cancel)
                .await;
        }

        let actual_size = tokio::fs::metadata(&target_path)
            .await
            .map(|m| m.len())
            .unwrap_or(final_size);
        self.complete_task_with_output(&mut task, &runtime, target_path, actual_size);
    }

    async fn execute_ftp_task(
        &self,
        mut task: DownloadTask,
        settings: AppSettings,
        policy: DuplicatePolicy,
        cancel: CancellationToken,
        stop_reason: Arc<StdMutex<Option<StopReason>>>,
        runtime: Arc<StdMutex<TaskRuntimeState>>,
    ) {
        self.transition_status(&mut task, &runtime, DownloadStatus::Connecting);

        if let Err(err) = tokio::fs::create_dir_all(&task.destination_dir).await {
            self.fail_task(&mut task, DdmError::Io(err), false);
            return;
        }

        let connect_timeout = Duration::from_secs(settings.connect_timeout_secs.max(1));
        let io_timeout = connect_timeout.max(Duration::from_secs(30));
        let probe_opts = FtpOptions {
            auth: task.auth.clone(),
            connect_timeout,
            io_timeout,
            offset: 0,
            progress_callback: None,
        };

        let probe_res = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(DdmError::Cancelled),
            res = probe_ftp(&task.url, &probe_opts) => res,
        };
        let info = match probe_res {
            Ok(info) => info,
            Err(DdmError::Cancelled) => {
                self.handle_cancellation(&mut task, &stop_reason, None, None)
                    .await;
                return;
            }
            Err(err) => {
                let retryable = is_error_retryable(&err);
                self.fail_task(&mut task, err, retryable);
                return;
            }
        };

        match resolve_destination_path(&task.destination_dir, &task.filename, policy) {
            Ok(ResolvedDestination::Skip(existing)) => {
                self.complete_skipped_task(&mut task, &runtime, existing, None);
                return;
            }
            Ok(ResolvedDestination::Write(_)) => {}
            Err(err) => {
                self.fail_task(&mut task, err, false);
                return;
            }
        }

        let part_path = PositionalFileWriter::part_path_for(&task.destination_dir, &task.filename);
        let offset = if info.resumable && part_path.exists() {
            let existing_len = tokio::fs::metadata(&part_path)
                .await
                .map(|m| m.len())
                .unwrap_or(0);
            if existing_len > 0 && info.size.is_none_or(|total| existing_len <= total) {
                existing_len
            } else {
                0
            }
        } else {
            0
        };

        task.total_bytes = info.size;
        task.resumable = info.resumable;
        task.downloaded_bytes = offset;
        task.error_message = None;
        task.updated_at = Utc::now();
        if let Err(err) = self.db.update_download(&task) {
            self.fail_task(&mut task, err, false);
            return;
        }

        {
            let mut rt = runtime.lock().expect("runtime mutex poisoned");
            rt.total_bytes = info.size;
            rt.downloaded_counter.store(offset, Ordering::Relaxed);
            rt.last_sampled_bytes = offset;
            rt.speed_tracker.reset();
        }
        self.transition_status(&mut task, &runtime, DownloadStatus::Downloading);

        let runtime_cb = Arc::clone(&runtime);
        let db_cb = Arc::clone(&self.db);
        let tx_cb = self.event_tx.clone();
        let task_id = task.id;
        let ftp_opts = FtpOptions {
            auth: task.auth.clone(),
            connect_timeout,
            io_timeout,
            offset,
            progress_callback: Some(Arc::new(move |prog: FtpProgress| {
                emit_direct_progress(
                    &runtime_cb,
                    &db_cb,
                    &tx_cb,
                    task_id,
                    prog.downloaded_bytes,
                    prog.total_bytes,
                    prog.speed_bps,
                );
            })),
        };

        let ftp_res = match download_ftp(&task.url, &part_path, &ftp_opts, cancel.clone()).await {
            Ok(res) => res,
            Err(DdmError::Cancelled) => {
                self.persist_runtime_progress(&mut task, &runtime);
                self.handle_cancellation(&mut task, &stop_reason, None, Some(part_path))
                    .await;
                return;
            }
            Err(err) => {
                if cancel.is_cancelled() {
                    self.persist_runtime_progress(&mut task, &runtime);
                    self.handle_cancellation(&mut task, &stop_reason, None, Some(part_path))
                        .await;
                    return;
                }
                self.persist_runtime_progress(&mut task, &runtime);
                let retryable = is_error_retryable(&err);
                self.fail_task(&mut task, err, retryable);
                return;
            }
        };

        if cancel.is_cancelled() {
            self.persist_runtime_progress(&mut task, &runtime);
            self.handle_cancellation(&mut task, &stop_reason, None, Some(part_path))
                .await;
            return;
        }

        let final_size = ftp_res.bytes_written;
        let _ = self
            .db
            .update_download_progress(task.id, final_size, Some(final_size));

        if let Err(err) = self
            .verify_optional_checksum(&mut task, &runtime, &settings, &part_path)
            .await
        {
            self.fail_task(&mut task, err, false);
            return;
        }

        let target_path =
            match resolve_destination_path(&task.destination_dir, &task.filename, policy) {
                Ok(ResolvedDestination::Skip(existing)) => {
                    let _ = tokio::fs::remove_file(&part_path).await;
                    self.complete_skipped_task(&mut task, &runtime, existing, Some(final_size));
                    return;
                }
                Ok(ResolvedDestination::Write(p)) => p,
                Err(err) => {
                    self.fail_task(&mut task, err, false);
                    return;
                }
            };

        if let Err(err) = move_or_copy_file(&part_path, &target_path).await {
            self.fail_task(&mut task, err, false);
            return;
        }

        self.complete_task_with_output(&mut task, &runtime, target_path, final_size);
    }

    async fn verify_optional_checksum(
        &self,
        task: &mut DownloadTask,
        runtime: &Arc<StdMutex<TaskRuntimeState>>,
        settings: &AppSettings,
        file_path: &Path,
    ) -> DdmResult<()> {
        if settings.verify_checksums {
            if let (Some(expected), Some(algo)) =
                (task.expected_checksum.clone(), task.checksum_algo)
            {
                self.transition_status(task, runtime, DownloadStatus::Verifying);
                verify_checksum(file_path, algo, &expected).await?;
            }
        }
        Ok(())
    }

    fn persist_runtime_progress(
        &self,
        task: &mut DownloadTask,
        runtime: &Arc<StdMutex<TaskRuntimeState>>,
    ) {
        let (downloaded, total) = {
            let rt = runtime.lock().expect("runtime mutex poisoned");
            (
                rt.downloaded_counter.load(Ordering::Relaxed),
                rt.total_bytes,
            )
        };
        task.downloaded_bytes = downloaded;
        let _ = self.db.update_download_progress(task.id, downloaded, total);
    }

    async fn handle_media_cancellation(
        &self,
        task: &mut DownloadTask,
        stop_reason: &Arc<StdMutex<Option<StopReason>>>,
        runtime: &Arc<StdMutex<TaskRuntimeState>>,
        temp_dir: &Path,
    ) {
        self.persist_runtime_progress(task, runtime);
        if matches!(
            *stop_reason.lock().expect("stop_reason mutex poisoned"),
            Some(StopReason::Cancel { delete_file: true })
        ) {
            let _ = tokio::fs::remove_dir_all(temp_dir).await;
        }
        self.handle_cancellation(task, stop_reason, None, None).await;
    }

    fn take_task_subtitles(&self, task_id: Uuid) -> Vec<SubtitleTrack> {
        self.task_subtitles
            .lock()
            .expect("task subtitles mutex poisoned")
            .remove(&task_id)
            .unwrap_or_default()
    }

    fn complete_task_with_output(
        &self,
        task: &mut DownloadTask,
        runtime: &Arc<StdMutex<TaskRuntimeState>>,
        output_path: PathBuf,
        final_size: u64,
    ) {
        let final_name = output_path
            .file_name()
            .and_then(|s| s.to_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| task.filename.clone());
        let old_status = task.status;
        task.filename = final_name;
        task.status = DownloadStatus::Completed;
        task.downloaded_bytes = final_size;
        task.total_bytes = Some(final_size);
        task.completed_at = Some(Utc::now());
        task.updated_at = Utc::now();
        let _ = self.db.update_download(task);
        {
            let mut rt = runtime.lock().expect("runtime mutex poisoned");
            rt.status = DownloadStatus::Completed;
            rt.total_bytes = Some(final_size);
            rt.downloaded_counter.store(final_size, Ordering::Relaxed);
        }
        self.emit_status_change(task.id, old_status, DownloadStatus::Completed);
        let _ = self.event_tx.send(DownloadEvent::TaskCompleted {
            task_id: task.id,
            output_path,
            total_bytes: final_size,
        });
    }

    fn complete_skipped_task(
        &self,
        task: &mut DownloadTask,
        runtime: &Arc<StdMutex<TaskRuntimeState>>,
        existing_path: PathBuf,
        fallback_size: Option<u64>,
    ) {
        let existing_size = std::fs::metadata(&existing_path)
            .map(|m| m.len())
            .unwrap_or_else(|_| fallback_size.unwrap_or(0));
        let old_status = task.status;
        task.status = DownloadStatus::Completed;
        task.downloaded_bytes = existing_size;
        task.total_bytes = Some(existing_size);
        task.completed_at = Some(Utc::now());
        task.updated_at = Utc::now();
        let _ = self.db.update_download(task);
        {
            let mut rt = runtime.lock().expect("runtime mutex poisoned");
            rt.status = DownloadStatus::Completed;
            rt.total_bytes = Some(existing_size);
            rt.downloaded_counter.store(existing_size, Ordering::Relaxed);
        }
        self.emit_status_change(task.id, old_status, DownloadStatus::Completed);
        let _ = self.event_tx.send(DownloadEvent::TaskCompleted {
            task_id: task.id,
            output_path: existing_path,
            total_bytes: existing_size,
        });
    }

    async fn await_workers_with_checkpoint(
        &self,
        task_id: Uuid,
        total_size: Option<u64>,
        table: &SegmentTable,
        worker_handles: Vec<JoinHandle<DdmResult<()>>>,
    ) -> Vec<DdmResult<()>> {
        if worker_handles.is_empty() {
            return Vec::new();
        }

        let all_workers = futures::future::join_all(worker_handles);
        tokio::pin!(all_workers);

        let mut interval = tokio::time::interval(PERSIST_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Consume immediate first tick.
        interval.tick().await;

        let join_results = loop {
            tokio::select! {
                res = &mut all_workers => break res,
                _ = interval.tick() => {
                    let _ = self.db.upsert_segments(&table.to_persisted_segments());
                    let committed = table.total_committed_bytes();
                    let _ = self.db.update_download_progress(task_id, committed, total_size);
                }
            }
        };

        join_results
            .into_iter()
            .map(|res| match res {
                Ok(inner) => inner,
                Err(e) => Err(DdmError::Internal(format!("worker task panicked: {e}"))),
            })
            .collect()
    }

    async fn handle_cancellation(
        &self,
        task: &mut DownloadTask,
        stop_reason: &Arc<StdMutex<Option<StopReason>>>,
        table: Option<&SegmentTable>,
        part_path: Option<PathBuf>,
    ) {
        let reason = *stop_reason.lock().expect("stop_reason mutex poisoned");
        match reason {
            Some(StopReason::Cancel { delete_file }) => {
                self.take_task_subtitles(task.id);
                if let Some(t) = table {
                    t.mark_incomplete_paused();
                    let _ = self.db.upsert_segments(&t.to_persisted_segments());
                }
                if delete_file {
                    if let Some(p) = part_path {
                        if p.exists() {
                            let _ = tokio::fs::remove_file(&p).await;
                        }
                    } else {
                        let p = PositionalFileWriter::part_path_for(
                            &task.destination_dir,
                            &task.filename,
                        );
                        if p.exists() {
                            let _ = tokio::fs::remove_file(&p).await;
                        }
                    }
                    let out = task.destination_dir.join(&task.filename);
                    if out.exists() {
                        let _ = tokio::fs::remove_file(&out).await;
                    }
                }
                let old = task.status;
                task.status = DownloadStatus::Cancelled;
                let _ = self
                    .db
                    .update_download_status(task.id, DownloadStatus::Cancelled, None);
                self.emit_status_change(task.id, old, DownloadStatus::Cancelled);
            }
            Some(StopReason::Pause) | Some(StopReason::Shutdown) | None => {
                if let Some(t) = table {
                    t.mark_incomplete_paused();
                    let _ = self.db.upsert_segments(&t.to_persisted_segments());
                    let committed = t.total_committed_bytes();
                    let _ = self
                        .db
                        .update_download_progress(task.id, committed, task.total_bytes);
                }
                let old = task.status;
                task.status = DownloadStatus::Paused;
                let _ = self
                    .db
                    .update_download_status(task.id, DownloadStatus::Paused, None);
                self.emit_status_change(task.id, old, DownloadStatus::Paused);
            }
        }
    }

    fn transition_status(
        &self,
        task: &mut DownloadTask,
        runtime: &Arc<StdMutex<TaskRuntimeState>>,
        new_status: DownloadStatus,
    ) {
        let old_status = task.status;
        task.status = new_status;
        {
            let mut rt = runtime.lock().expect("runtime mutex poisoned");
            rt.status = new_status;
        }
        let _ = self
            .db
            .update_download_status(task.id, new_status, None);
        self.emit_status_change(task.id, old_status, new_status);
    }

    fn fail_task(&self, task: &mut DownloadTask, err: DdmError, retryable: bool) {
        let old = task.status;
        let msg = err.to_string();
        task.status = DownloadStatus::Failed;
        task.error_message = Some(msg.clone());
        task.updated_at = Utc::now();
        let _ = self.db.update_download(task);
        self.emit_status_change(task.id, old, DownloadStatus::Failed);
        let _ = self.event_tx.send(DownloadEvent::TaskFailed {
            task_id: task.id,
            error: msg,
            retryable,
        });
    }
}

fn validators_match(task: &DownloadTask, probe: &ProbeResult) -> bool {
    if let (Some(old_sz), Some(new_sz)) = (task.total_bytes, probe.total_size) {
        if old_sz != new_sz {
            return false;
        }
    }
    if let (Some(old_etag), Some(new_etag)) = (&task.etag, &probe.etag) {
        return old_etag == new_etag;
    }
    if let (Some(old_lm), Some(new_lm)) = (&task.last_modified, &probe.last_modified) {
        return old_lm == new_lm;
    }
    true
}

fn is_error_retryable(err: &DdmError) -> bool {
    match err {
        DdmError::ChecksumMismatch { .. }
        | DdmError::ProtocolUnsupported(_)
        | DdmError::InvalidInput(_)
        | DdmError::InvalidUrl(_)
        | DdmError::AlreadyExists { .. }
        | DdmError::Cancelled => false,
        DdmError::HttpStatus { status, .. } => {
            *status >= 500 || *status == 429 || *status == 403 || *status == 410 || *status == 408
        }
        DdmError::Network(_)
        | DdmError::Timeout(_)
        | DdmError::AuthRequired(_)
        | DdmError::Io(_) => true,
        _ => false,
    }
}

async fn probe_with_failover(
    client: &reqwest::Client,
    urls: &[String],
    auth: Option<&AuthConfig>,
    settings: &AppSettings,
    cancel: &CancellationToken,
) -> DdmResult<(ProbeResult, usize)> {
    let mut last_err: Option<DdmError> = None;
    let total_attempts = (settings.max_retries as usize + 1).max(urls.len());

    for attempt in 0..total_attempts {
        if cancel.is_cancelled() {
            return Err(DdmError::Cancelled);
        }
        let idx = attempt % urls.len();
        let url = &urls[idx];

        let probe_fut = http_probe_url(client, url, auth);
        let res = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(DdmError::Cancelled),
            r = probe_fut => r,
        };

        match res {
            Ok(probe) => return Ok((probe, idx)),
            Err(err) => {
                let is_fast_fail_http = matches!(
                    err,
                    DdmError::AuthRequired(_)
                        | DdmError::HttpStatus { status: 400 | 403 | 404 | 410, .. }
                );
                last_err = Some(err);

                // If fast-fail HTTP error and we've tried every URL in pool once, fail immediately.
                if is_fast_fail_http && attempt + 1 >= urls.len() {
                    break;
                }
                if attempt + 1 >= total_attempts {
                    break;
                }

                // If switching immediately to another untried mirror, use minimal delay.
                let delay = if attempt + 1 < urls.len() {
                    Duration::from_millis(25)
                } else {
                    let base_ms = if settings.retry_delay_secs == 0 {
                        50u64
                    } else {
                        settings.retry_delay_secs.saturating_mul(1000)
                    };
                    let shift = (attempt.saturating_sub(urls.len() - 1)).min(5) as u32;
                    Duration::from_millis(base_ms.saturating_mul(1u64 << shift).min(30_000))
                };

                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Err(DdmError::Cancelled),
                    _ = tokio::time::sleep(delay) => {}
                }
            }
        }
    }

    Err(last_err.unwrap_or_else(|| DdmError::Internal("probe failed without error".to_string())))
}

async fn progress_emitter_loop(
    active_tasks: Arc<Mutex<HashMap<Uuid, ActiveTask>>>,
    event_tx: broadcast::Sender<DownloadEvent>,
    cancel: CancellationToken,
) {
    let mut interval = tokio::time::interval(PROGRESS_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => break,
            _ = interval.tick() => {}
        }

        let snapshots = {
            let guard = active_tasks.lock().await;
            let mut batch = Vec::with_capacity(guard.len());
            let now = Utc::now();

            for (&task_id, active) in guard.iter() {
                let mut rt = active.runtime.lock().expect("runtime mutex poisoned");
                if rt.status != DownloadStatus::Downloading {
                    continue;
                }

                let current_downloaded = rt.downloaded_counter.load(Ordering::Relaxed);
                let delta = current_downloaded.saturating_sub(rt.last_sampled_bytes);
                rt.last_sampled_bytes = current_downloaded;
                rt.speed_tracker.record(delta);

                let speed_bps = rt.speed_tracker.speed_bps();
                let eta_seconds = calculate_eta(current_downloaded, rt.total_bytes, speed_bps);
                let percent = rt.total_bytes.map(|total| {
                    if total == 0 {
                        100.0
                    } else {
                        ((current_downloaded as f64 / total as f64) * 100.0).min(100.0)
                    }
                });

                let (active_segments, segments) = match &rt.table {
                    Some(t) => t.progress_snapshot(),
                    None => (0, Vec::new()),
                };

                batch.push(TaskProgressSnapshot {
                    task_id,
                    status: rt.status,
                    downloaded_bytes: current_downloaded,
                    total_bytes: rt.total_bytes,
                    speed_bps,
                    eta_seconds,
                    percent,
                    active_segments,
                    segments,
                    timestamp: now,
                });
            }
            batch
        };

        for snapshot in snapshots {
            let _ = event_tx.send(DownloadEvent::Progress(snapshot));
        }
    }
}

fn is_supported_execution_protocol(protocol: Protocol) -> bool {
    matches!(
        protocol,
        Protocol::Http | Protocol::Https | Protocol::Hls | Protocol::Dash | Protocol::Ftp
    )
}

fn hls_temp_dir(settings: &AppSettings, task_id: Uuid) -> PathBuf {
    settings.temp_dir.join(format!("hls_{task_id}"))
}

fn dash_temp_dir(settings: &AppSettings, task_id: Uuid) -> PathBuf {
    settings.temp_dir.join(format!("dash_{task_id}"))
}

fn ytdlp_temp_dir(settings: &AppSettings, task_id: Uuid) -> PathBuf {
    settings.temp_dir.join(format!("ytdlp_{task_id}"))
}

fn protocol_temp_dir(settings: &AppSettings, task: &DownloadTask) -> Option<PathBuf> {
    if is_ytdlp_task(task) {
        return Some(ytdlp_temp_dir(settings, task.id));
    }
    match task.protocol {
        Protocol::Hls => Some(hls_temp_dir(settings, task.id)),
        Protocol::Dash => Some(dash_temp_dir(settings, task.id)),
        _ => None,
    }
}

fn is_ytdlp_task(task: &DownloadTask) -> bool {
    is_ytdlp_url(&task.url)
        || header_value_ci(&task.headers, "X-DDM-Media-Type")
            .is_some_and(|s| s.eq_ignore_ascii_case("ytdlp"))
}

fn header_value_ci(headers: &HashMap<String, String>, target: &str) -> Option<String> {
    headers
        .iter()
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(target))
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn normalize_ytdlp_filename(filename: &str, quality: Option<&str>) -> String {
    let trimmed = filename.trim();
    let is_audio = quality.is_some_and(|q| q.trim().eq_ignore_ascii_case("audio"));
    let target_ext = if is_audio { "m4a" } else { "mp4" };

    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("watch") || trimmed.eq_ignore_ascii_case("download") {
        return if is_audio {
            "audio.m4a".to_string()
        } else {
            "video.mp4".to_string()
        };
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.ends_with(&format!(".{target_ext}")) {
        return trimmed.to_string();
    }
    for bad in [".txt", ".m3u8", ".m3u", ".mpd", ".html", ".htm", ".webm"] {
        if lower.ends_with(bad) {
            let stem = trimmed[..trimmed.len() - bad.len()].trim_end_matches('.');
            if stem.is_empty() {
                return format!("media.{target_ext}");
            }
            return format!("{stem}.{target_ext}");
        }
    }
    if Path::new(trimmed).extension().is_none() {
        return format!("{trimmed}.{target_ext}");
    }
    trimmed.to_string()
}

fn ensure_mp4_filename(filename: &str, manifest_exts: &[&str]) -> String {
    let lower = filename.to_ascii_lowercase();
    for ext in manifest_exts {
        if lower.ends_with(ext) {
            let stem = &filename[..filename.len() - ext.len()];
            if stem.is_empty() {
                return "video.mp4".to_string();
            }
            return format!("{stem}.mp4");
        }
    }
    if Path::new(filename).extension().is_none() {
        return format!("{filename}.mp4");
    }
    filename.to_string()
}

fn build_hls_request_config(task: &DownloadTask, settings: &AppSettings) -> HlsRequestConfig {
    HlsRequestConfig {
        headers: task.headers.clone(),
        user_agent: task
            .user_agent
            .clone()
            .or_else(|| Some(settings.user_agent.clone())),
        cookies: task.cookies.clone(),
        referer: task.referer.clone(),
        timeout: Duration::from_secs(settings.connect_timeout_secs.max(1)),
    }
}

fn retry_base_delay(settings: &AppSettings) -> Duration {
    if settings.retry_delay_secs == 0 {
        Duration::from_millis(50)
    } else {
        Duration::from_millis(settings.retry_delay_secs.saturating_mul(250))
    }
}

fn estimate_total_from_segments(
    downloaded_bytes: u64,
    completed_segments: usize,
    total_segments: usize,
) -> Option<u64> {
    if completed_segments > 0 && total_segments > 0 {
        Some(
            downloaded_bytes.saturating_mul(total_segments as u64) / (completed_segments as u64),
        )
    } else {
        None
    }
}

fn emit_direct_progress(
    runtime: &Arc<StdMutex<TaskRuntimeState>>,
    db: &Arc<Database>,
    event_tx: &broadcast::Sender<DownloadEvent>,
    task_id: Uuid,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    speed_bps: u64,
) {
    {
        let mut rt = runtime.lock().expect("runtime mutex poisoned");
        rt.downloaded_counter
            .store(downloaded_bytes, Ordering::Relaxed);
        if total_bytes.is_some() {
            rt.total_bytes = total_bytes;
        }
    }
    let _ = db.update_download_progress(task_id, downloaded_bytes, total_bytes);
    let percent = total_bytes.map(|total| {
        if total == 0 {
            100.0
        } else {
            ((downloaded_bytes as f64 / total as f64) * 100.0).min(100.0)
        }
    });
    let _ = event_tx.send(DownloadEvent::Progress(TaskProgressSnapshot {
        task_id,
        status: DownloadStatus::Downloading,
        downloaded_bytes,
        total_bytes,
        speed_bps,
        eta_seconds: calculate_eta(downloaded_bytes, total_bytes, speed_bps),
        percent,
        active_segments: 1,
        segments: Vec::new(),
        timestamp: Utc::now(),
    }));
}

fn emit_ytdlp_progress(
    runtime: &Arc<StdMutex<TaskRuntimeState>>,
    db: &Arc<Database>,
    event_tx: &broadcast::Sender<DownloadEvent>,
    task_id: Uuid,
    prog: YtdlpProgress,
) {
    {
        let mut rt = runtime.lock().expect("runtime mutex poisoned");
        rt.downloaded_counter
            .store(prog.downloaded_bytes, Ordering::Relaxed);
        if prog.total_bytes.is_some() {
            rt.total_bytes = prog.total_bytes;
        }
    }
    let _ = db.update_download_progress(task_id, prog.downloaded_bytes, prog.total_bytes);
    let percent = prog.total_bytes.map(|total| {
        if total == 0 {
            100.0
        } else {
            ((prog.downloaded_bytes as f64 / total as f64) * 100.0).min(100.0)
        }
    });
    let eta = prog
        .eta_seconds
        .or_else(|| calculate_eta(prog.downloaded_bytes, prog.total_bytes, prog.speed_bps));
    let _ = event_tx.send(DownloadEvent::Progress(TaskProgressSnapshot {
        task_id,
        status: DownloadStatus::Downloading,
        downloaded_bytes: prog.downloaded_bytes,
        total_bytes: prog.total_bytes,
        speed_bps: prog.speed_bps,
        eta_seconds: eta,
        percent,
        active_segments: 1,
        segments: Vec::new(),
        timestamp: Utc::now(),
    }));
}

async fn raw_concat_files(
    init_paths: &[PathBuf],
    segment_paths: &[PathBuf],
    output_path: &Path,
) -> DdmResult<()> {
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }
    }
    let mut out = tokio::fs::File::create(output_path).await?;
    for path in init_paths.iter().chain(segment_paths.iter()) {
        let mut src = tokio::fs::File::open(path).await?;
        tokio::io::copy(&mut src, &mut out).await?;
    }
    out.flush().await?;
    Ok(())
}

async fn move_or_copy_file(src: &Path, dst: &Path) -> DdmResult<()> {
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }
    }
    match tokio::fs::rename(src, dst).await {
        Ok(()) => Ok(()),
        Err(_) => {
            tokio::fs::copy(src, dst).await?;
            let _ = tokio::fs::remove_file(src).await;
            Ok(())
        }
    }
}

async fn remux_hls_stream(
    ffmpeg_path: Option<&Path>,
    res: &HlsDownloadResult,
    output_path: &Path,
    task_id: Uuid,
) -> DdmResult<()> {
    if detect_ffmpeg(ffmpeg_path).is_ok() {
        let ffmpeg_res = if let Some(init_path) = res.init_segment_paths.first() {
            concat_hls_fmp4(ffmpeg_path, init_path, &res.segment_paths, output_path).await
        } else {
            concat_hls_segments(ffmpeg_path, &res.segment_paths, output_path).await
        };

        match ffmpeg_res {
            Ok(_) => Ok(()),
            Err(err) => {
                tracing::warn!(
                    task_id = %task_id,
                    "ffmpeg HLS remux failed ({err}); falling back to raw concatenation"
                );
                raw_concat_files(&res.init_segment_paths, &res.segment_paths, output_path).await
            }
        }
    } else {
        raw_concat_files(&res.init_segment_paths, &res.segment_paths, output_path).await
    }
}

fn is_potential_hls_probe(probe: &ProbeResult, task_filename: &str) -> bool {
    if probe.total_size.is_some_and(|sz| sz > 2 * 1024 * 1024) {
        return false;
    }

    let mime_ok = match probe.mime_type.as_deref() {
        None => true,
        Some(m) => {
            let lower = m.trim().to_ascii_lowercase();
            lower.starts_with("text/")
                || lower == "application/octet-stream"
                || lower.contains("mpegurl")
                || lower.contains("m3u")
        }
    };
    if !mime_ok {
        return false;
    }

    let check_name = |s: &str| {
        let lower = s.trim().to_ascii_lowercase();
        lower.ends_with(".txt")
            || lower.ends_with(".m3u8")
            || lower.ends_with(".m3u")
            || !lower.contains('.')
    };

    if probe
        .mime_type
        .as_deref()
        .is_some_and(|m| m.trim().to_ascii_lowercase().starts_with("text/"))
    {
        return true;
    }

    check_name(&probe.filename) || check_name(task_filename)
}

async fn sniff_hls_manifest(
    client: &reqwest::Client,
    url: &str,
    auth: Option<&AuthConfig>,
    cancel: &CancellationToken,
) -> DdmResult<bool> {
    let req = apply_auth(
        client
            .get(url)
            .header(reqwest::header::RANGE, "bytes=0-127"),
        auth,
    );

    let mut resp = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(DdmError::Cancelled),
        res = req.send() => res?,
    };

    if !resp.status().is_success() {
        return Ok(false);
    }

    let mut prefix = Vec::with_capacity(128);
    while prefix.len() < 128 {
        let chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(DdmError::Cancelled),
            res = resp.chunk() => res?,
        };
        let Some(bytes) = chunk else { break };
        let take = bytes.len().min(128 - prefix.len());
        prefix.extend_from_slice(&bytes[..take]);
    }

    let text = String::from_utf8_lossy(&prefix);
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    Ok(trimmed.starts_with("#EXTM3U"))
}

/// Fetches/prepares browser-captured or explicit subtitles, saves sidecar `.vtt`/`.srt` files
/// next to `final_video_path`, and embeds soft subtitles (`mov_text`) into `.mp4` videos when FFmpeg is available.
///
/// Subtitle errors are logged as warnings and never fail a completed video download.
pub async fn process_task_subtitles(
    task: &DownloadTask,
    final_video_path: &Path,
    subtitles: &[SubtitleTrack],
    cancel: &CancellationToken,
) {
    process_task_subtitles_with_settings(
        task,
        final_video_path,
        subtitles,
        &AppSettings::default(),
        cancel,
    )
    .await;
}

async fn process_task_subtitles_with_settings(
    task: &DownloadTask,
    final_video_path: &Path,
    subtitles: &[SubtitleTrack],
    settings: &AppSettings,
    cancel: &CancellationToken,
) {
    if subtitles.is_empty() || cancel.is_cancelled() {
        return;
    }

    let Ok(meta) = tokio::fs::metadata(final_video_path).await else {
        return;
    };
    if meta.len() == 0 {
        return;
    }

    let dest_dir = final_video_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let video_stem = final_video_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("video");

    let client = match build_subtitle_http_client(task, settings) {
        Ok(c) => Some(c),
        Err(err) => {
            tracing::warn!(task_id = %task.id, "failed to build subtitle HTTP client: {err}");
            None
        }
    };
    let timeout = Duration::from_secs(settings.connect_timeout_secs.max(15));

    let mut prepared_files: Vec<SubtitleFile> = Vec::new();
    let mut used_paths: HashSet<PathBuf> = HashSet::new();

    for track in subtitles {
        if cancel.is_cancelled() {
            return;
        }

        let inline_text = track
            .content
            .as_deref()
            .filter(|c| !c.trim().is_empty())
            .map(ToString::to_string);

        let raw_text = if let Some(txt) = inline_text {
            txt
        } else {
            let sub_url = track.url.trim();
            if !sub_url.to_ascii_lowercase().starts_with("http://")
                && !sub_url.to_ascii_lowercase().starts_with("https://")
            {
                continue;
            }
            let Some(http) = client.as_ref() else {
                continue;
            };
            match fetch_subtitle_text_with_timeout(http, sub_url, timeout, cancel).await {
                Ok(txt) => txt,
                Err(err) => {
                    tracing::warn!(
                        task_id = %task.id,
                        subtitle_url = %sub_url,
                        "failed to fetch subtitle track: {err}"
                    );
                    continue;
                }
            }
        };

        let trimmed_raw = raw_text.trim_start_matches('\u{feff}').trim_start();
        if trimmed_raw.is_empty() {
            continue;
        }

        let (final_text, forced_ext) = if trimmed_raw.starts_with("#EXTM3U") {
            let Some(http) = client.as_ref() else {
                continue;
            };
            let base_url = if track.url.trim().to_ascii_lowercase().starts_with("http") {
                track.url.trim()
            } else {
                task.final_url.as_deref().unwrap_or(&task.url)
            };
            match fetch_and_merge_hls_subtitles(http, trimmed_raw, base_url, timeout, cancel).await
            {
                Ok(merged) if !merged.trim().is_empty() => (merged, Some("vtt")),
                Ok(_) => continue,
                Err(err) => {
                    tracing::warn!(
                        task_id = %task.id,
                        subtitle_url = %track.url,
                        "failed to fetch/merge HLS WebVTT subtitle playlist: {err}"
                    );
                    continue;
                }
            }
        } else {
            (
                raw_text.trim_start_matches('\u{feff}').to_string(),
                None,
            )
        };

        let ext = forced_ext
            .unwrap_or_else(|| infer_subtitle_extension(&final_text, track.format.as_deref(), &track.url));
        let sidecar_path = allocate_sidecar_subtitle_path(
            dest_dir,
            video_stem,
            track.language.as_deref(),
            track.label.as_deref(),
            ext,
            subtitles.len() > 1,
            &mut used_paths,
        );

        if let Err(err) = tokio::fs::write(&sidecar_path, final_text.as_bytes()).await {
            tracing::warn!(
                task_id = %task.id,
                path = %sidecar_path.display(),
                "failed to write sidecar subtitle file: {err}"
            );
            continue;
        }

        prepared_files.push(SubtitleFile {
            path: sidecar_path,
            language: track.language.clone(),
            title: track.label.clone(),
        });
    }

    if cancel.is_cancelled() || prepared_files.is_empty() {
        return;
    }

    let is_mp4 = final_video_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("mp4"));
    if is_mp4 && detect_ffmpeg(settings.ffmpeg_path.as_deref()).is_ok() {
        let staging_mp4 = dest_dir.join(format!(
            ".{video_stem}_{}_sub.mp4",
            Uuid::new_v4()
        ));
        if let Err(err) = embed_subtitles_into_mp4_with_ffmpeg(
            settings.ffmpeg_path.as_deref(),
            final_video_path,
            &prepared_files,
            &staging_mp4,
        )
        .await
        {
            tracing::warn!(
                task_id = %task.id,
                path = %final_video_path.display(),
                "ffmpeg soft-subtitle embedding failed ({err}); keeping mp4 and sidecar subtitles"
            );
            let _ = tokio::fs::remove_file(&staging_mp4).await;
        }
    }
}

fn build_subtitle_http_client(
    task: &DownloadTask,
    settings: &AppSettings,
) -> DdmResult<reqwest::Client> {
    let mut sub_headers = task.headers.clone();
    let has_origin = sub_headers
        .keys()
        .any(|k| k.trim().eq_ignore_ascii_case("origin"));
    if !has_origin {
        if let Some(origin) = task
            .referer
            .as_deref()
            .and_then(derive_origin_from_referer)
        {
            sub_headers.insert("Origin".to_string(), origin);
        }
    }
    build_http_client(
        task.proxy.as_ref().or(Some(&settings.proxy)),
        task.user_agent.as_deref().or(Some(&settings.user_agent)),
        settings.connect_timeout_secs,
        &sub_headers,
        task.cookies.as_deref(),
        task.referer.as_deref(),
    )
}

async fn fetch_subtitle_text_with_timeout(
    client: &reqwest::Client,
    url: &str,
    timeout: Duration,
    cancel: &CancellationToken,
) -> DdmResult<String> {
    let req = client.get(url).header(reqwest::header::ACCEPT, "*/*");
    let resp = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(DdmError::Cancelled),
        res = tokio::time::timeout(timeout, req.send()) => {
            res.map_err(|_| DdmError::Timeout(format!("subtitle fetch timed out: {url}")))??
        }
    };
    let status = resp.status();
    if !status.is_success() {
        return Err(DdmError::HttpStatus {
            status: status.as_u16(),
            message: format!("failed to fetch subtitle {url}"),
        });
    }
    let text = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(DdmError::Cancelled),
        res = tokio::time::timeout(timeout, resp.text()) => {
            res.map_err(|_| DdmError::Timeout(format!("subtitle body read timed out: {url}")))??
        }
    };
    Ok(text)
}

async fn fetch_and_merge_hls_subtitles(
    client: &reqwest::Client,
    playlist_text: &str,
    base_url: &str,
    timeout: Duration,
    cancel: &CancellationToken,
) -> DdmResult<String> {
    let media = match parse_m3u8(playlist_text, base_url)? {
        HlsPlaylist::Media(m) => m,
        HlsPlaylist::Master(master) => {
            let sub_uri = master
                .media_renditions
                .iter()
                .find(|r| r.media_type.eq_ignore_ascii_case("SUBTITLES") && r.uri.is_some())
                .and_then(|r| r.uri.clone())
                .or_else(|| master.variants.first().map(|v| v.uri.clone()))
                .ok_or_else(|| {
                    DdmError::MediaError("HLS subtitle master playlist had no renditions".into())
                })?;
            let sub_text = fetch_subtitle_text_with_timeout(client, &sub_uri, timeout, cancel).await?;
            match parse_m3u8(&sub_text, &sub_uri)? {
                HlsPlaylist::Media(m) => m,
                HlsPlaylist::Master(_) => {
                    return Err(DdmError::MediaError(
                        "nested HLS subtitle master playlist unsupported".into(),
                    ))
                }
            }
        }
    };

    let mut segments = Vec::with_capacity(media.segments.len());
    for seg in &media.segments {
        if cancel.is_cancelled() {
            return Err(DdmError::Cancelled);
        }
        match fetch_subtitle_text_with_timeout(client, &seg.uri, timeout, cancel).await {
            Ok(seg_text) => segments.push(seg_text),
            Err(DdmError::Cancelled) => return Err(DdmError::Cancelled),
            Err(err) => {
                tracing::warn!(
                    segment_url = %seg.uri,
                    "skipping failed HLS subtitle segment: {err}"
                );
            }
        }
    }

    if segments.is_empty() {
        return Err(DdmError::MediaError(
            "no HLS subtitle segments could be fetched".into(),
        ));
    }

    Ok(merge_webvtt_segments(&segments))
}

/// Merges multiple HLS WebVTT segment bodies into a single valid `WEBVTT` document.
pub fn merge_webvtt_segments(segments: &[String]) -> String {
    let mut blocks: Vec<String> = Vec::new();
    for seg in segments {
        let normalized = seg.replace("\r\n", "\n").replace('\r', "\n");
        let trimmed = normalized.trim_start_matches('\u{feff}').trim();
        if trimmed.is_empty() {
            continue;
        }
        let body = strip_webvtt_header(trimmed).trim();
        if body.is_empty() {
            continue;
        }
        if blocks.last().is_some_and(|prev| prev == body) {
            continue;
        }
        blocks.push(body.to_string());
    }

    if blocks.is_empty() {
        "WEBVTT\n\n".to_string()
    } else {
        format!("WEBVTT\n\n{}\n", blocks.join("\n\n"))
    }
}

fn strip_webvtt_header(text: &str) -> &str {
    let mut lines = text.split_inclusive('\n');
    let Some(first_line) = lines.next() else {
        return text;
    };
    if !first_line.trim_end().starts_with("WEBVTT") {
        return text;
    }

    let mut offset = first_line.len();
    for line in lines {
        let stripped = line.trim();
        if stripped.is_empty() {
            offset += line.len();
            // Advance past any extra blank lines right after header
            let rest = &text[offset..];
            let non_ws_offset = rest.len() - rest.trim_start_matches('\n').len();
            return &rest[non_ws_offset..];
        }
        if stripped.contains("-->") {
            return &text[offset..];
        }
        let lower = stripped.to_ascii_lowercase();
        if lower.starts_with("x-timestamp-map")
            || lower.starts_with("kind:")
            || lower.starts_with("language:")
        {
            offset += line.len();
            continue;
        }
        // Cue identifier or cue text before blank line
        return &text[offset..];
    }

    ""
}

fn infer_subtitle_extension(content: &str, format: Option<&str>, url: &str) -> &'static str {
    let trimmed = content.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with("WEBVTT") {
        return "vtt";
    }
    if trimmed.starts_with("[Script Info]") || trimmed.contains("[V4+ Styles]") {
        return "ass";
    }
    if let Some(fmt) = format.map(|f| f.trim().trim_start_matches('.').to_ascii_lowercase()) {
        match fmt.as_str() {
            "srt" | "subrip" => return "srt",
            "ass" => return "ass",
            "ssa" => return "ssa",
            "vtt" | "webvtt" => return "vtt",
            _ => {}
        }
    }
    let clean_url = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
    if clean_url.ends_with(".srt") {
        "srt"
    } else if clean_url.ends_with(".ass") {
        "ass"
    } else if clean_url.ends_with(".ssa") {
        "ssa"
    } else if trimmed
        .lines()
        .take(4)
        .any(|l| l.contains("-->") && l.contains(','))
    {
        "srt"
    } else {
        "vtt"
    }
}

fn sanitize_subtitle_tag(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else if c.is_whitespace() {
                '_'
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c| c == '-' || c == '_');
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.chars().take(16).collect())
    }
}

fn allocate_sidecar_subtitle_path(
    dest_dir: &Path,
    video_stem: &str,
    language: Option<&str>,
    label: Option<&str>,
    ext: &str,
    has_multiple: bool,
    used_paths: &mut HashSet<PathBuf>,
) -> PathBuf {
    let lang_tag = sanitize_subtitle_tag(language);
    let label_tag = sanitize_subtitle_tag(label);

    let base = if let Some(lang) = lang_tag {
        format!("{video_stem}.{lang}")
    } else if let (true, Some(lbl)) = (has_multiple, label_tag) {
        format!("{video_stem}.{lbl}")
    } else {
        video_stem.to_string()
    };

    let first = dest_dir.join(format!("{base}.{ext}"));
    if !used_paths.contains(&first) && !first.exists() {
        used_paths.insert(first.clone());
        return first;
    }

    for counter in 2..=10_000 {
        let candidate = dest_dir.join(format!("{base}.{counter}.{ext}"));
        if !used_paths.contains(&candidate) && !candidate.exists() {
            used_paths.insert(candidate.clone());
            return candidate;
        }
    }

    let fallback = dest_dir.join(format!("{base}.{}.{ext}", Uuid::new_v4()));
    used_paths.insert(fallback.clone());
    fallback
}

async fn move_ytdlp_sidecar_subtitles(temp_dir: &Path, temp_output: &Path, target_path: &Path) {
    let Some(dest_dir) = target_path.parent() else {
        return;
    };
    let temp_stem = temp_output
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let target_stem = target_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(temp_stem);

    let Ok(mut entries) = tokio::fs::read_dir(temp_dir).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_sub = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "vtt" | "srt" | "ass" | "ssa"));
        if !is_sub {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let dest_name = if !temp_stem.is_empty() && fname.starts_with(temp_stem) {
            format!("{target_stem}{}", &fname[temp_stem.len()..])
        } else {
            fname.to_string()
        };
        let dest_path = dest_dir.join(dest_name);
        if let Err(err) = move_or_copy_file(&path, &dest_path).await {
            tracing::warn!(
                src = %path.display(),
                dst = %dest_path.display(),
                "failed to move yt-dlp sidecar subtitle: {err}"
            );
        }
    }
}
