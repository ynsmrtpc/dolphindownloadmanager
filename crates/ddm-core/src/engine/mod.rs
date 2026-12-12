//! Download orchestration engine (dynamic multi-segment HTTP/HTTPS, lifecycle, events).

pub mod http_client;
pub mod segmenter;

use crate::error::{DdmError, DdmResult};
use crate::io::{
    resolve_destination_path, verify_checksum, FinalizeOutcome, PositionalFileWriter,
    ResolvedDestination,
};
use crate::models::{
    AppSettings, AuthConfig, DownloadEvent, DownloadStatus, DownloadTask, DuplicatePolicy,
    NewDownloadRequest, Protocol, ProxyConfig, TaskProgressSnapshot,
};
use crate::storage::Database;
use crate::throttle::{calculate_eta, RateLimiter, SpeedTracker};
use chrono::Utc;
use http_client::{build_http_client, filename_from_url, probe_url as http_probe_url, ProbeResult};
use segmenter::{run_segment_worker, SegmentTable, WorkerContext, MAX_CONNECTIONS, MIN_SPLIT_SIZE};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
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
        let protocol = Protocol::from_str_name(parsed.scheme())
            .ok_or_else(|| DdmError::ProtocolUnsupported(parsed.scheme().to_string()))?;

        let settings = self.db.get_settings()?;
        let explicit_name = req
            .filename
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let filename = explicit_name
            .clone()
            .unwrap_or_else(|| filename_from_url(&req.url));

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

        if task.protocol != Protocol::Http && task.protocol != Protocol::Https {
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
        }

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
        let protocol = Protocol::from_str_name(parsed.scheme())
            .ok_or_else(|| DdmError::ProtocolUnsupported(parsed.scheme().to_string()))?;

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
                let existing_size = std::fs::metadata(&existing).map(|m| m.len()).unwrap_or(0);
                let old = task.status;
                task.status = DownloadStatus::Completed;
                task.downloaded_bytes = existing_size;
                task.total_bytes = Some(existing_size);
                task.completed_at = Some(Utc::now());
                task.updated_at = Utc::now();
                let _ = self.db.update_download(&task);
                self.emit_status_change(task.id, old, DownloadStatus::Completed);
                let _ = self.event_tx.send(DownloadEvent::TaskCompleted {
                    task_id: task.id,
                    output_path: existing,
                    total_bytes: existing_size,
                });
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
                let _ = self.db.update_download(&task);
                {
                    let mut rt = runtime.lock().expect("runtime mutex poisoned");
                    rt.status = DownloadStatus::Completed;
                }
                self.emit_status_change(task.id, old_status, DownloadStatus::Completed);
                let _ = self.event_tx.send(DownloadEvent::TaskCompleted {
                    task_id: task.id,
                    output_path,
                    total_bytes: final_size,
                });
            }
            Ok(FinalizeOutcome::Skipped(existing_path)) => {
                let existing_size = std::fs::metadata(&existing_path)
                    .map(|m| m.len())
                    .unwrap_or(final_size);
                let old_status = task.status;
                task.status = DownloadStatus::Completed;
                task.downloaded_bytes = existing_size;
                task.total_bytes = Some(existing_size);
                task.completed_at = Some(Utc::now());
                task.updated_at = Utc::now();
                let _ = self.db.update_download(&task);
                self.emit_status_change(task.id, old_status, DownloadStatus::Completed);
                let _ = self.event_tx.send(DownloadEvent::TaskCompleted {
                    task_id: task.id,
                    output_path: existing_path,
                    total_bytes: existing_size,
                });
            }
            Err(e) => {
                self.fail_task(&mut task, e, false);
            }
        }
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
