//! Async request handler trait, request dispatcher, and `ddm-core` engine adapter.

use crate::error::{IpcError, IpcResult};
use crate::types::{
    BrowserBatchPayload, BrowserDownloadPayload, IpcRequest, IpcResponse, StatusSummary, APP_NAME,
    APP_VERSION,
};
use async_trait::async_trait;
use ddm_core::engine::DownloadEngine;
use ddm_core::{DownloadEvent, DownloadStatus};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

type DialogHook = Arc<dyn Fn(BrowserDownloadPayload) -> IpcResult<()> + Send + Sync>;

/// Application handler implemented by the DDM desktop daemon or test doubles.
#[async_trait]
pub trait IpcHandler: Send + Sync {
    /// Returns `(version, app_name)` for ping/healthchecks.
    async fn handle_ping(&self) -> IpcResult<(String, String)> {
        Ok((APP_VERSION.to_string(), APP_NAME.to_string()))
    }

    /// Registers and starts a single browser download, returning its task UUID.
    async fn handle_add_download(&self, payload: BrowserDownloadPayload) -> IpcResult<Uuid>;

    /// Dispatches a single browser download and returns the full [`IpcResponse`].
    ///
    /// By default this calls [`IpcHandler::handle_add_download`] and wraps the UUID in
    /// [`IpcResponse::DownloadAdded`]. Handlers with a UI dialog notifier override this
    /// to return `"dialog-pending"` without starting the download immediately.
    async fn handle_add_download_request(
        &self,
        payload: BrowserDownloadPayload,
    ) -> IpcResult<IpcResponse> {
        let task_id = self.handle_add_download(payload).await?;
        Ok(IpcResponse::download_added(task_id))
    }

    /// Registers and starts a batch of browser downloads, returning created task UUIDs.
    async fn handle_add_batch(&self, payload: BrowserBatchPayload) -> IpcResult<Vec<Uuid>>;

    /// Returns active download count and aggregate transfer speed in bytes/sec.
    async fn handle_status(&self) -> IpcResult<StatusSummary>;
}

/// Validates and dispatches an [`IpcRequest`] against an [`IpcHandler`].
pub async fn dispatch_request(handler: &dyn IpcHandler, req: IpcRequest) -> IpcResponse {
    match dispatch_inner(handler, req).await {
        Ok(resp) => resp,
        Err(err) => IpcResponse::error(err.to_string()),
    }
}

pub(crate) async fn dispatch_inner(
    handler: &dyn IpcHandler,
    req: IpcRequest,
) -> IpcResult<IpcResponse> {
    match req {
        IpcRequest::Ping => {
            let (version, app) = handler.handle_ping().await?;
            Ok(IpcResponse::pong_with(version, app))
        }
        IpcRequest::AddDownload { payload } => {
            validate_download_payload(&payload)?;
            handler.handle_add_download_request(payload).await
        }
        IpcRequest::AddBatch { payload } => {
            validate_batch_payload(&payload)?;
            let task_ids = handler.handle_add_batch(payload).await?;
            Ok(IpcResponse::batch_added(task_ids))
        }
        IpcRequest::GetStatus => {
            let summary = handler.handle_status().await?;
            Ok(IpcResponse::status(summary))
        }
    }
}

pub(crate) fn validate_download_payload(payload: &BrowserDownloadPayload) -> IpcResult<()> {
    if payload.url.trim().is_empty() {
        return Err(IpcError::InvalidRequest("download url must not be empty".into()));
    }
    Ok(())
}

pub(crate) fn validate_batch_payload(payload: &BrowserBatchPayload) -> IpcResult<()> {
    if payload.items.is_empty() {
        return Err(IpcError::InvalidRequest("batch items must not be empty".into()));
    }
    for (idx, item) in payload.items.iter().enumerate() {
        if item.url.trim().is_empty() {
            return Err(IpcError::InvalidRequest(format!(
                "batch item at index {idx} has an empty url"
            )));
        }
    }
    Ok(())
}

/// Ready-to-use [`IpcHandler`] backed directly by `ddm_core::engine::DownloadEngine`.
pub struct EngineIpcHandler {
    engine: DownloadEngine,
    speeds: Arc<Mutex<HashMap<Uuid, u64>>>,
    dialog_notifier: Option<DialogHook>,
}

impl EngineIpcHandler {
    /// Wraps a [`DownloadEngine`] and subscribes to its events to track live transfer speeds.
    pub fn new(engine: DownloadEngine) -> Self {
        let speeds = Arc::new(Mutex::new(HashMap::new()));
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let mut rx = engine.subscribe();
            let speeds_ref = Arc::clone(&speeds);
            handle.spawn(async move {
                while let Ok(event) = rx.recv().await {
                    let mut map = speeds_ref.lock().expect("speeds mutex poisoned");
                    match event {
                        DownloadEvent::Progress(snap) => {
                            if matches!(
                                snap.status,
                                DownloadStatus::Downloading | DownloadStatus::Connecting
                            ) {
                                map.insert(snap.task_id, snap.speed_bps);
                            } else {
                                map.remove(&snap.task_id);
                            }
                        }
                        DownloadEvent::StatusChanged {
                            task_id,
                            new_status,
                            ..
                        } => {
                            if !matches!(
                                new_status,
                                DownloadStatus::Downloading | DownloadStatus::Connecting
                            ) {
                                map.remove(&task_id);
                            }
                        }
                        DownloadEvent::TaskCompleted { task_id, .. }
                        | DownloadEvent::TaskFailed { task_id, .. }
                        | DownloadEvent::TaskRemoved { task_id } => {
                            map.remove(&task_id);
                        }
                        DownloadEvent::TaskAdded { .. }
                        | DownloadEvent::QueueStateChanged { .. } => {}
                    }
                }
            });
        }
        Self {
            engine,
            speeds,
            dialog_notifier: None,
        }
    }

    /// Registers a Desktop UI channel that receives intercepted browser downloads
    /// so the app can show the "Download File Info" dialog before starting.
    pub fn with_dialog_notifier(mut self, tx: UnboundedSender<BrowserDownloadPayload>) -> Self {
        self.dialog_notifier = Some(Arc::new(move |payload| {
            tx.send(payload).map_err(|_| {
                IpcError::Handler("desktop dialog notifier channel disconnected".into())
            })
        }));
        self
    }

    /// Registers a synchronous callback invoked when a browser download requests the
    /// "Download File Info" dialog (`show_dialog != Some(false)`).
    pub fn with_dialog_callback(
        mut self,
        cb: Arc<dyn Fn(BrowserDownloadPayload) + Send + Sync>,
    ) -> Self {
        self.dialog_notifier = Some(Arc::new(move |payload| {
            cb(payload);
            Ok(())
        }));
        self
    }
}

#[async_trait]
impl IpcHandler for EngineIpcHandler {
    async fn handle_add_download(&self, payload: BrowserDownloadPayload) -> IpcResult<Uuid> {
        let req = payload.to_new_download_request();
        let task = self
            .engine
            .add_download(req)
            .await
            .map_err(|e| IpcError::Handler(e.to_string()))?;
        Ok(task.id)
    }

    async fn handle_add_download_request(
        &self,
        payload: BrowserDownloadPayload,
    ) -> IpcResult<IpcResponse> {
        if payload.show_dialog != Some(false) {
            if let Some(notifier) = &self.dialog_notifier {
                notifier(payload)?;
                return Ok(IpcResponse::DownloadAdded {
                    ok: true,
                    task_id: "dialog-pending".to_string(),
                });
            }
        }
        let task_id = self.handle_add_download(payload).await?;
        Ok(IpcResponse::download_added(task_id))
    }

    async fn handle_add_batch(&self, payload: BrowserBatchPayload) -> IpcResult<Vec<Uuid>> {
        let mut ids = Vec::with_capacity(payload.items.len());
        for item in payload.items {
            let task = self
                .engine
                .add_download(item.to_new_download_request())
                .await
                .map_err(|e| IpcError::Handler(e.to_string()))?;
            ids.push(task.id);
        }
        Ok(ids)
    }

    async fn handle_status(&self) -> IpcResult<StatusSummary> {
        let downloading = self
            .engine
            .database()
            .list_downloads(Some(DownloadStatus::Downloading), None, None)
            .map_err(|e| IpcError::Handler(e.to_string()))?;
        let connecting = self
            .engine
            .database()
            .list_downloads(Some(DownloadStatus::Connecting), None, None)
            .map_err(|e| IpcError::Handler(e.to_string()))?;

        let total_speed_bps: u64 = self
            .speeds
            .lock()
            .expect("speeds mutex poisoned")
            .values()
            .copied()
            .sum();

        Ok(StatusSummary {
            active_downloads: downloading.len() + connecting.len(),
            total_speed_bps,
        })
    }
}
