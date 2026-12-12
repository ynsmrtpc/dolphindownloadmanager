//! Multi-queue manager, time-window scheduler, and batch URL expansion/import engine.

pub mod batch;
pub mod scheduler;

use crate::error::{DdmError, DdmResult};
use crate::models::{DownloadQueue, DownloadTask, PostAction, QueueSchedule};
use crate::storage::Database;
use chrono::Utc;
use uuid::Uuid;

pub use batch::{
    expand_wildcard_entries, expand_wildcard_url, expand_wildcard_url_with_limit,
    export_database_backup, export_database_backup_json, export_ef2, export_entries_json,
    export_txt_urls, import_database_backup_json, import_entries_json, parse_ef2, parse_txt_urls,
    preview_wildcard_count, BatchEntry, QueueBackup, BACKUP_FORMAT_VERSION,
    DEFAULT_MAX_BATCH_URLS,
};
pub use scheduler::{
    assign_task_to_queue, is_schedule_active_at, QueueExecutor, QueueSchedulePolicy,
    QueueScheduler, QueueTickReport,
};

/// High-level CRUD and assignment manager for download queues backed by [`Database`].
#[derive(Clone, Debug)]
pub struct QueueManager {
    db: Database,
}

impl QueueManager {
    /// Creates a new [`QueueManager`] wrapping `db`.
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    /// Creates or updates a named queue.
    pub fn create_queue(
        &self,
        id: impl Into<String>,
        name: impl Into<String>,
        max_concurrent: u16,
        speed_limit_bps: Option<u64>,
        schedule: QueueSchedule,
        post_action: PostAction,
    ) -> DdmResult<DownloadQueue> {
        let id = id.into();
        let name = name.into();
        if id.trim().is_empty() || name.trim().is_empty() {
            return Err(DdmError::InvalidInput(
                "queue id and name must not be empty".to_string(),
            ));
        }

        let queue = DownloadQueue {
            id,
            name,
            max_concurrent: max_concurrent.max(1),
            speed_limit_bps,
            schedule,
            post_action,
            is_default: false,
            created_at: Utc::now(),
        };
        self.db.upsert_queue(&queue)?;
        Ok(queue)
    }

    /// Fetches a queue by id.
    pub fn get_queue(&self, id: &str) -> DdmResult<Option<DownloadQueue>> {
        self.db.get_queue(id)
    }

    /// Lists all configured queues.
    pub fn list_queues(&self) -> DdmResult<Vec<DownloadQueue>> {
        self.db.list_queues()
    }

    /// Deletes a non-default queue by id.
    pub fn delete_queue(&self, id: &str) -> DdmResult<bool> {
        if let Some(q) = self.db.get_queue(id)? {
            if q.is_default {
                return Err(DdmError::InvalidInput(format!(
                    "cannot delete default queue '{id}'"
                )));
            }
        }
        self.db.delete_queue(id)
    }

    /// Assigns a download task to a queue (or clears its queue assignment when `None`).
    pub fn assign_task(&self, task_id: Uuid, queue_id: Option<&str>) -> DdmResult<DownloadTask> {
        assign_task_to_queue(&self.db, task_id, queue_id)
    }

    /// Lists all download tasks belonging to `queue_id`.
    pub fn list_tasks(&self, queue_id: &str) -> DdmResult<Vec<DownloadTask>> {
        self.db.list_downloads(None, None, Some(queue_id))
    }
}
