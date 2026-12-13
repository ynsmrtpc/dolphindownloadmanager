//! Shared application state and `QueueExecutor` adapter for the Tauri backend.

use async_trait::async_trait;
use ddm_core::engine::DownloadEngine;
use ddm_core::media::find_ffmpeg;
use ddm_core::queue::{QueueExecutor, QueueScheduler};
use ddm_core::{Database, DdmResult, DownloadStatus};
use ddm_ipc::{default_socket_path, BrowserDownloadPayload, DEFAULT_HTTP_BRIDGE_ADDR};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock as StdRwLock};
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Adapter implementing [`QueueExecutor`] for [`DownloadEngine`].
pub struct EngineQueueExecutor {
    engine: Arc<DownloadEngine>,
}

impl EngineQueueExecutor {
    /// Creates a new queue executor backed by `engine`.
    pub fn new(engine: Arc<DownloadEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl QueueExecutor for EngineQueueExecutor {
    async fn start_task(&self, task_id: Uuid) -> DdmResult<()> {
        let task = self.engine.database().get_download(task_id)?;
        match task.map(|t| t.status) {
            Some(DownloadStatus::Paused | DownloadStatus::Failed) => {
                self.engine.resume_download(task_id).await
            }
            _ => self.engine.start_download(task_id).await,
        }
    }

    async fn pause_task(&self, task_id: Uuid) -> DdmResult<()> {
        self.engine.pause_download(task_id).await
    }

    async fn is_task_active(&self, task_id: Uuid) -> bool {
        self.engine.is_task_active(task_id).await
    }
}

/// Shared Tauri managed state for Dolphin Download Manager.
#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Database>,
    pub engine: Arc<DownloadEngine>,
    pub scheduler: Arc<QueueScheduler>,
    pub grabber_jobs: Arc<RwLock<HashMap<String, CancellationToken>>>,
    pub pending_browser_downloads: Arc<RwLock<HashMap<String, BrowserDownloadPayload>>>,
    pub ipc_socket_path: String,
    pub http_bridge_addr: Arc<StdRwLock<String>>,
    pub bridge_running: Arc<AtomicBool>,
    pub ffmpeg_available: bool,
    pub shutdown_token: CancellationToken,
}

impl AppState {
    /// Opens the default on-disk SQLite database and initializes [`AppState`].
    ///
    /// Should be called inside a Tokio runtime context so `DownloadEngine` can spawn
    /// its progress emitter task.
    pub fn open_default() -> Result<Self, String> {
        let db_path = default_database_path();
        let db = Database::open(&db_path)
            .map_err(|e| format!("failed to open database at '{}': {e}", db_path.display()))?;
        Ok(Self::from_database(Arc::new(db)))
    }

    /// Initializes [`AppState`] with an in-memory SQLite database (for tests).
    pub fn new_in_memory() -> Result<Self, String> {
        let db = Database::in_memory().map_err(|e| format!("failed to open in-memory db: {e}"))?;
        Ok(Self::from_database(Arc::new(db)))
    }

    /// Constructs [`AppState`] from an existing [`Database`] instance.
    pub fn from_database(db: Arc<Database>) -> Self {
        let engine = Arc::new(DownloadEngine::new(Arc::clone(&db)));
        let executor: Arc<dyn QueueExecutor> = Arc::new(EngineQueueExecutor::new(Arc::clone(&engine)));
        let scheduler = Arc::new(QueueScheduler::new((*db).clone(), executor));

        let custom_ffmpeg = db
            .get_settings()
            .ok()
            .and_then(|s| s.ffmpeg_path);
        let ffmpeg_available = find_ffmpeg(custom_ffmpeg.as_deref()).is_some();

        Self {
            db,
            engine,
            scheduler,
            grabber_jobs: Arc::new(RwLock::new(HashMap::new())),
            pending_browser_downloads: Arc::new(RwLock::new(HashMap::new())),
            ipc_socket_path: default_socket_path().to_string_lossy().into_owned(),
            http_bridge_addr: Arc::new(StdRwLock::new(DEFAULT_HTTP_BRIDGE_ADDR.to_string())),
            bridge_running: Arc::new(AtomicBool::new(false)),
            ffmpeg_available,
            shutdown_token: CancellationToken::new(),
        }
    }

    /// Returns the currently active HTTP bridge address string.
    pub fn current_http_bridge_addr(&self) -> String {
        self.http_bridge_addr
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_else(|_| DEFAULT_HTTP_BRIDGE_ADDR.to_string())
    }

    /// Updates the stored HTTP bridge address string.
    pub fn set_http_bridge_addr(&self, addr: impl Into<String>) {
        if let Ok(mut guard) = self.http_bridge_addr.write() {
            *guard = addr.into();
        }
    }

    /// Returns whether the local IPC / HTTP bridge is currently serving.
    pub fn is_bridge_running(&self) -> bool {
        self.bridge_running.load(Ordering::Relaxed)
    }

    /// Updates whether the local IPC / HTTP bridge is currently serving.
    pub fn set_bridge_running(&self, running: bool) {
        self.bridge_running.store(running, Ordering::Relaxed);
    }

    /// Checks FFmpeg availability dynamically against persisted settings, falling back to startup state.
    pub fn check_ffmpeg_available(&self) -> bool {
        match self.db.get_settings() {
            Ok(settings) => find_ffmpeg(settings.ffmpeg_path.as_deref()).is_some(),
            Err(_) => self.ffmpeg_available,
        }
    }

    /// Pauses all active, connecting, queued, or pending downloads and returns the paused count.
    pub async fn pause_all_tasks(&self) -> Result<usize, String> {
        let tasks = self
            .db
            .list_downloads(None, None, None)
            .map_err(|e| e.to_string())?;
        let mut paused = 0usize;
        for task in tasks {
            if matches!(
                task.status,
                DownloadStatus::Downloading
                    | DownloadStatus::Connecting
                    | DownloadStatus::Queued
                    | DownloadStatus::Pending
            ) && self.engine.pause_download(task.id).await.is_ok()
            {
                paused += 1;
            }
        }
        Ok(paused)
    }

    /// Resumes all paused downloads and returns the resumed count.
    pub async fn resume_all_tasks(&self) -> Result<usize, String> {
        let tasks = self
            .db
            .list_downloads(None, None, None)
            .map_err(|e| e.to_string())?;
        let mut resumed = 0usize;
        for task in tasks {
            if task.status == DownloadStatus::Paused
                && self.engine.resume_download(task.id).await.is_ok()
            {
                resumed += 1;
            }
        }
        Ok(resumed)
    }

    /// Gracefully stops background services, active grabbers, and running downloads.
    pub async fn shutdown(&self) {
        self.shutdown_token.cancel();
        let tokens: Vec<CancellationToken> = {
            let mut jobs = self.grabber_jobs.write().await;
            jobs.drain().map(|(_, token)| token).collect()
        };
        for token in tokens {
            token.cancel();
        }
        self.engine.shutdown().await;
        self.set_bridge_running(false);
    }
}

/// Returns the platform-appropriate persistent SQLite database path for DDM.
pub fn default_database_path() -> PathBuf {
    dirs::data_local_dir()
        .or_else(dirs::data_dir)
        .or_else(dirs::home_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("ddm")
        .join("ddm.db")
}
