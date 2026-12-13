//! Thread-safe SQLite WAL persistence layer for Dolphin Download Manager.

use crate::error::{DdmError, DdmResult};
use crate::models::{
    AppSettings, AuthConfig, Category, ChecksumAlgo, DownloadQueue, DownloadStatus, DownloadTask,
    PostAction, Protocol, ProxyConfig, QueueSchedule, Segment, SegmentStatus, SpeedSample,
};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use uuid::Uuid;

const CURRENT_SCHEMA_VERSION: i64 = 1;
const SETTINGS_ROW_KEY: &str = "app_settings";

/// Thread-safe handle to the SQLite database using WAL mode.
#[derive(Clone, Debug)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    /// Opens (or creates) a file-backed SQLite database in WAL mode and runs migrations/seeds.
    pub fn open(path: impl AsRef<Path>) -> DdmResult<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }

        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Self::configure_and_migrate(conn)
    }

    /// Opens an isolated in-memory SQLite database (useful for tests).
    pub fn in_memory() -> DdmResult<Self> {
        let conn = Connection::open_in_memory()?;
        Self::configure_and_migrate(conn)
    }

    fn configure_and_migrate(conn: Connection) -> DdmResult<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5000_i64)?;

        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.migrate()?;
        db.seed_defaults()?;
        Ok(db)
    }

    fn lock(&self) -> DdmResult<MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|e| DdmError::Internal(format!("database mutex poisoned: {e}")))
    }

    fn migrate(&self) -> DdmResult<()> {
        let conn = self.lock()?;
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at TEXT NOT NULL
            );
            "#,
        )?;

        let current_version: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);

        if current_version < 1 {
            conn.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS categories (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL UNIQUE,
                    extensions_json TEXT NOT NULL,
                    save_dir TEXT NOT NULL,
                    icon TEXT,
                    is_default INTEGER NOT NULL DEFAULT 0
                );

                CREATE TABLE IF NOT EXISTS queues (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL UNIQUE,
                    max_concurrent INTEGER NOT NULL,
                    speed_limit_bps INTEGER,
                    schedule_json TEXT NOT NULL,
                    post_action_json TEXT NOT NULL,
                    is_default INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS downloads (
                    id TEXT PRIMARY KEY,
                    url TEXT NOT NULL,
                    audio_url TEXT,
                    final_url TEXT,
                    filename TEXT NOT NULL,
                    destination_dir TEXT NOT NULL,
                    protocol TEXT NOT NULL,
                    status TEXT NOT NULL,
                    total_bytes INTEGER,
                    downloaded_bytes INTEGER NOT NULL DEFAULT 0,
                    resumable INTEGER NOT NULL DEFAULT 0,
                    max_segments INTEGER NOT NULL DEFAULT 8,
                    etag TEXT,
                    last_modified TEXT,
                    mime_type TEXT,
                    category_id TEXT REFERENCES categories(id) ON DELETE SET NULL,
                    queue_id TEXT REFERENCES queues(id) ON DELETE SET NULL,
                    speed_limit_bps INTEGER,
                    headers_json TEXT NOT NULL,
                    cookies TEXT,
                    referer TEXT,
                    user_agent TEXT,
                    auth_json TEXT,
                    proxy_json TEXT,
                    expected_checksum TEXT,
                    checksum_algo TEXT,
                    post_action_json TEXT NOT NULL,
                    error_message TEXT,
                    retry_count INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL,
                    completed_at TEXT
                );

                CREATE TABLE IF NOT EXISTS segments (
                    id TEXT PRIMARY KEY,
                    task_id TEXT NOT NULL REFERENCES downloads(id) ON DELETE CASCADE,
                    segment_index INTEGER NOT NULL,
                    start_byte INTEGER NOT NULL,
                    end_byte INTEGER,
                    downloaded_bytes INTEGER NOT NULL DEFAULT 0,
                    status TEXT NOT NULL,
                    temp_path TEXT NOT NULL,
                    updated_at TEXT NOT NULL,
                    UNIQUE(task_id, segment_index)
                );

                CREATE TABLE IF NOT EXISTS settings (
                    key TEXT PRIMARY KEY,
                    value_json TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS speed_history (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    task_id TEXT REFERENCES downloads(id) ON DELETE CASCADE,
                    speed_bps INTEGER NOT NULL,
                    recorded_at TEXT NOT NULL
                );

                CREATE INDEX IF NOT EXISTS idx_downloads_status ON downloads(status);
                CREATE INDEX IF NOT EXISTS idx_downloads_queue ON downloads(queue_id);
                CREATE INDEX IF NOT EXISTS idx_downloads_category ON downloads(category_id);
                CREATE INDEX IF NOT EXISTS idx_downloads_created_at ON downloads(created_at DESC);
                CREATE INDEX IF NOT EXISTS idx_segments_task_id ON segments(task_id);
                CREATE INDEX IF NOT EXISTS idx_speed_history_recorded ON speed_history(recorded_at DESC);
                "#,
            )?;

            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                params![CURRENT_SCHEMA_VERSION, Utc::now().to_rfc3339()],
            )?;
        }

        // Safe column upgrade for existing user SQLite databases created prior to `audio_url`.
        let _ = conn.execute("ALTER TABLE downloads ADD COLUMN audio_url TEXT", []);

        Ok(())
    }

    fn seed_defaults(&self) -> DdmResult<()> {
        let base_dir = AppSettings::default().default_download_dir;
        let conn = self.lock()?;

        type CategorySeed<'a> = (&'a str, &'a str, Vec<&'a str>, PathBuf, &'a str, bool);
        let default_categories: Vec<CategorySeed<'_>> = vec![
            (
                "compressed",
                "Compressed",
                vec!["zip", "rar", "7z", "tar", "gz", "bz2", "xz", "zst", "iso", "dmg"],
                base_dir.join("Compressed"),
                "archive",
                false,
            ),
            (
                "documents",
                "Documents",
                vec![
                    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "md", "csv", "epub",
                ],
                base_dir.join("Documents"),
                "file-text",
                false,
            ),
            (
                "music",
                "Music",
                vec!["mp3", "flac", "wav", "aac", "ogg", "m4a", "opus", "wma"],
                base_dir.join("Music"),
                "music",
                false,
            ),
            (
                "programs",
                "Programs",
                vec!["exe", "msi", "pkg", "deb", "rpm", "appimage", "apk", "bin"],
                base_dir.join("Programs"),
                "package",
                false,
            ),
            (
                "video",
                "Video",
                vec!["mp4", "mkv", "webm", "avi", "mov", "flv", "wmv", "m4v", "ts"],
                base_dir.join("Video"),
                "film",
                false,
            ),
            (
                "general",
                "General",
                vec![],
                base_dir.clone(),
                "folder",
                true,
            ),
        ];

        for (id, name, exts, save_dir, icon, is_default) in default_categories {
            let exts_json = serde_json::to_string(&exts)?;
            conn.execute(
                r#"
                INSERT OR IGNORE INTO categories (id, name, extensions_json, save_dir, icon, is_default)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                "#,
                params![
                    id,
                    name,
                    exts_json,
                    save_dir.to_string_lossy().to_string(),
                    icon,
                    i32::from(is_default),
                ],
            )?;
        }

        let now = Utc::now().to_rfc3339();
        let default_schedule = serde_json::to_string(&QueueSchedule::default())?;
        let default_post_action = serde_json::to_string(&PostAction::None)?;

        let default_queues = [
            ("main", "Main Queue", 4_i64, true),
            ("sync", "Synchronization Queue", 2_i64, false),
        ];

        for (id, name, max_concurrent, is_default) in default_queues {
            conn.execute(
                r#"
                INSERT OR IGNORE INTO queues
                    (id, name, max_concurrent, speed_limit_bps, schedule_json, post_action_json, is_default, created_at)
                VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?6, ?7)
                "#,
                params![
                    id,
                    name,
                    max_concurrent,
                    default_schedule,
                    default_post_action,
                    i32::from(is_default),
                    now,
                ],
            )?;
        }

        Ok(())
    }

    // -------------------------------------------------------------------------
    // Downloads CRUD
    // -------------------------------------------------------------------------

    /// Inserts a new [`DownloadTask`] record.
    pub fn insert_download(&self, task: &DownloadTask) -> DdmResult<()> {
        let conn = self.lock()?;
        let headers_json = serde_json::to_string(&task.headers)?;
        let auth_json = task.auth.as_ref().map(serde_json::to_string).transpose()?;
        let proxy_json = task.proxy.as_ref().map(serde_json::to_string).transpose()?;
        let checksum_algo = task
            .checksum_algo
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let post_action_json = serde_json::to_string(&task.post_action)?;

        conn.execute(
            r#"
            INSERT INTO downloads (
                id, url, audio_url, final_url, filename, destination_dir, protocol, status,
                total_bytes, downloaded_bytes, resumable, max_segments, etag, last_modified,
                mime_type, category_id, queue_id, speed_limit_bps, headers_json, cookies,
                referer, user_agent, auth_json, proxy_json, expected_checksum, checksum_algo,
                post_action_json, error_message, retry_count, created_at, updated_at, completed_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                ?9, ?10, ?11, ?12, ?13, ?14,
                ?15, ?16, ?17, ?18, ?19, ?20,
                ?21, ?22, ?23, ?24, ?25, ?26,
                ?27, ?28, ?29, ?30, ?31, ?32
            )
            "#,
            params![
                task.id.to_string(),
                task.url,
                task.audio_url,
                task.final_url,
                task.filename,
                task.destination_dir.to_string_lossy().to_string(),
                task.protocol.as_str(),
                task.status.as_str(),
                task.total_bytes.map(|v| v as i64),
                task.downloaded_bytes as i64,
                i32::from(task.resumable),
                i64::from(task.max_segments),
                task.etag,
                task.last_modified,
                task.mime_type,
                task.category_id,
                task.queue_id,
                task.speed_limit_bps.map(|v| v as i64),
                headers_json,
                task.cookies,
                task.referer,
                task.user_agent,
                auth_json,
                proxy_json,
                task.expected_checksum,
                checksum_algo,
                post_action_json,
                task.error_message,
                i64::from(task.retry_count),
                task.created_at.to_rfc3339(),
                task.updated_at.to_rfc3339(),
                task.completed_at.map(|dt| dt.to_rfc3339()),
            ],
        )?;
        Ok(())
    }

    /// Fetches a single [`DownloadTask`] by UUID.
    pub fn get_download(&self, id: Uuid) -> DdmResult<Option<DownloadTask>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT * FROM downloads WHERE id = ?1",
            params![id.to_string()],
            row_to_download_task,
        )
        .optional()
        .map_err(DdmError::from)
    }

    /// Lists download tasks ordered newest first, with optional filters.
    pub fn list_downloads(
        &self,
        status: Option<DownloadStatus>,
        category_id: Option<&str>,
        queue_id: Option<&str>,
    ) -> DdmResult<Vec<DownloadTask>> {
        let conn = self.lock()?;
        let mut sql = String::from("SELECT * FROM downloads WHERE 1=1");
        let mut values: Vec<rusqlite::types::Value> = Vec::new();

        if let Some(s) = status {
            sql.push_str(" AND status = ?");
            values.push(s.as_str().to_string().into());
        }
        if let Some(cat) = category_id {
            sql.push_str(" AND category_id = ?");
            values.push(cat.to_string().into());
        }
        if let Some(q) = queue_id {
            sql.push_str(" AND queue_id = ?");
            values.push(q.to_string().into());
        }
        sql.push_str(" ORDER BY created_at DESC");

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(values), row_to_download_task)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Replaces mutable fields of an existing [`DownloadTask`].
    pub fn update_download(&self, task: &DownloadTask) -> DdmResult<()> {
        let conn = self.lock()?;
        let headers_json = serde_json::to_string(&task.headers)?;
        let auth_json = task.auth.as_ref().map(serde_json::to_string).transpose()?;
        let proxy_json = task.proxy.as_ref().map(serde_json::to_string).transpose()?;
        let checksum_algo = task
            .checksum_algo
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let post_action_json = serde_json::to_string(&task.post_action)?;

        let affected = conn.execute(
            r#"
            UPDATE downloads SET
                url = ?2,
                audio_url = ?3,
                final_url = ?4,
                filename = ?5,
                destination_dir = ?6,
                protocol = ?7,
                status = ?8,
                total_bytes = ?9,
                downloaded_bytes = ?10,
                resumable = ?11,
                max_segments = ?12,
                etag = ?13,
                last_modified = ?14,
                mime_type = ?15,
                category_id = ?16,
                queue_id = ?17,
                speed_limit_bps = ?18,
                headers_json = ?19,
                cookies = ?20,
                referer = ?21,
                user_agent = ?22,
                auth_json = ?23,
                proxy_json = ?24,
                expected_checksum = ?25,
                checksum_algo = ?26,
                post_action_json = ?27,
                error_message = ?28,
                retry_count = ?29,
                updated_at = ?30,
                completed_at = ?31
            WHERE id = ?1
            "#,
            params![
                task.id.to_string(),
                task.url,
                task.audio_url,
                task.final_url,
                task.filename,
                task.destination_dir.to_string_lossy().to_string(),
                task.protocol.as_str(),
                task.status.as_str(),
                task.total_bytes.map(|v| v as i64),
                task.downloaded_bytes as i64,
                i32::from(task.resumable),
                i64::from(task.max_segments),
                task.etag,
                task.last_modified,
                task.mime_type,
                task.category_id,
                task.queue_id,
                task.speed_limit_bps.map(|v| v as i64),
                headers_json,
                task.cookies,
                task.referer,
                task.user_agent,
                auth_json,
                proxy_json,
                task.expected_checksum,
                checksum_algo,
                post_action_json,
                task.error_message,
                i64::from(task.retry_count),
                task.updated_at.to_rfc3339(),
                task.completed_at.map(|dt| dt.to_rfc3339()),
            ],
        )?;

        if affected == 0 {
            return Err(DdmError::NotFound {
                entity: "download",
                id: task.id.to_string(),
            });
        }
        Ok(())
    }

    /// Updates status, error message, and timestamps for a download task.
    pub fn update_download_status(
        &self,
        id: Uuid,
        status: DownloadStatus,
        error_message: Option<&str>,
    ) -> DdmResult<()> {
        let conn = self.lock()?;
        let now = Utc::now().to_rfc3339();
        let completed_at = if status == DownloadStatus::Completed {
            Some(now.clone())
        } else {
            None
        };

        let affected = conn.execute(
            r#"
            UPDATE downloads
            SET status = ?2,
                error_message = ?3,
                updated_at = ?4,
                completed_at = COALESCE(?5, completed_at)
            WHERE id = ?1
            "#,
            params![
                id.to_string(),
                status.as_str(),
                error_message,
                now,
                completed_at,
            ],
        )?;

        if affected == 0 {
            return Err(DdmError::NotFound {
                entity: "download",
                id: id.to_string(),
            });
        }
        Ok(())
    }

    /// Updates byte progress counters for a download task.
    pub fn update_download_progress(
        &self,
        id: Uuid,
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
    ) -> DdmResult<()> {
        let conn = self.lock()?;
        let now = Utc::now().to_rfc3339();
        let affected = conn.execute(
            r#"
            UPDATE downloads
            SET downloaded_bytes = ?2,
                total_bytes = COALESCE(?3, total_bytes),
                updated_at = ?4
            WHERE id = ?1
            "#,
            params![
                id.to_string(),
                downloaded_bytes as i64,
                total_bytes.map(|v| v as i64),
                now,
            ],
        )?;

        if affected == 0 {
            return Err(DdmError::NotFound {
                entity: "download",
                id: id.to_string(),
            });
        }
        Ok(())
    }

    /// Deletes a download task and cascades to its segments and speed history.
    pub fn delete_download(&self, id: Uuid) -> DdmResult<bool> {
        let conn = self.lock()?;
        let affected = conn.execute(
            "DELETE FROM downloads WHERE id = ?1",
            params![id.to_string()],
        )?;
        Ok(affected > 0)
    }

    // -------------------------------------------------------------------------
    // Segments CRUD
    // -------------------------------------------------------------------------

    /// Inserts or updates a batch of [`Segment`] records inside a transaction.
    pub fn upsert_segments(&self, segments: &[Segment]) -> DdmResult<()> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                r#"
                INSERT INTO segments (
                    id, task_id, segment_index, start_byte, end_byte,
                    downloaded_bytes, status, temp_path, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                ON CONFLICT(id) DO UPDATE SET
                    start_byte = excluded.start_byte,
                    end_byte = excluded.end_byte,
                    downloaded_bytes = excluded.downloaded_bytes,
                    status = excluded.status,
                    temp_path = excluded.temp_path,
                    updated_at = excluded.updated_at
                "#,
            )?;

            for seg in segments {
                stmt.execute(params![
                    seg.id.to_string(),
                    seg.task_id.to_string(),
                    i64::from(seg.index),
                    seg.start_byte as i64,
                    seg.end_byte.map(|v| v as i64),
                    seg.downloaded_bytes as i64,
                    seg.status.as_str(),
                    seg.temp_path.to_string_lossy().to_string(),
                    seg.updated_at.to_rfc3339(),
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Returns all segments for a task ordered by `segment_index`.
    pub fn get_segments_for_task(&self, task_id: Uuid) -> DdmResult<Vec<Segment>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT * FROM segments WHERE task_id = ?1 ORDER BY segment_index ASC",
        )?;
        let rows = stmt.query_map(params![task_id.to_string()], row_to_segment)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Updates progress and status for a single segment.
    pub fn update_segment_progress(
        &self,
        segment_id: Uuid,
        downloaded_bytes: u64,
        status: SegmentStatus,
    ) -> DdmResult<()> {
        let conn = self.lock()?;
        let now = Utc::now().to_rfc3339();
        let affected = conn.execute(
            r#"
            UPDATE segments
            SET downloaded_bytes = ?2,
                status = ?3,
                updated_at = ?4
            WHERE id = ?1
            "#,
            params![
                segment_id.to_string(),
                downloaded_bytes as i64,
                status.as_str(),
                now,
            ],
        )?;

        if affected == 0 {
            return Err(DdmError::NotFound {
                entity: "segment",
                id: segment_id.to_string(),
            });
        }
        Ok(())
    }

    /// Deletes all segments belonging to `task_id` and returns the removed count.
    pub fn delete_segments_for_task(&self, task_id: Uuid) -> DdmResult<usize> {
        let conn = self.lock()?;
        let affected = conn.execute(
            "DELETE FROM segments WHERE task_id = ?1",
            params![task_id.to_string()],
        )?;
        Ok(affected)
    }

    // -------------------------------------------------------------------------
    // Categories CRUD
    // -------------------------------------------------------------------------

    /// Creates or updates a [`Category`].
    pub fn upsert_category(&self, category: &Category) -> DdmResult<()> {
        let conn = self.lock()?;
        let extensions_json = serde_json::to_string(&category.extensions)?;
        conn.execute(
            r#"
            INSERT INTO categories (id, name, extensions_json, save_dir, icon, is_default)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                extensions_json = excluded.extensions_json,
                save_dir = excluded.save_dir,
                icon = excluded.icon,
                is_default = excluded.is_default
            "#,
            params![
                category.id,
                category.name,
                extensions_json,
                category.save_dir.to_string_lossy().to_string(),
                category.icon,
                i32::from(category.is_default),
            ],
        )?;
        Ok(())
    }

    /// Fetches a [`Category`] by id.
    pub fn get_category(&self, id: &str) -> DdmResult<Option<Category>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT * FROM categories WHERE id = ?1",
            params![id],
            row_to_category,
        )
        .optional()
        .map_err(DdmError::from)
    }

    /// Lists all categories sorted alphabetically, with default category last or first.
    pub fn list_categories(&self) -> DdmResult<Vec<Category>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT * FROM categories ORDER BY is_default ASC, name ASC")?;
        let rows = stmt.query_map([], row_to_category)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Resolves the best matching category for a filename extension, falling back to General.
    pub fn match_category_for_filename(&self, filename: &str) -> DdmResult<Category> {
        let categories = self.list_categories()?;
        let ext = Path::new(filename)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.trim().to_ascii_lowercase());

        if let Some(ext) = ext {
            if let Some(found) = categories
                .iter()
                .find(|c| c.extensions.iter().any(|e| e.eq_ignore_ascii_case(&ext)))
            {
                return Ok(found.clone());
            }
        }

        categories
            .into_iter()
            .find(|c| c.is_default || c.id == "general")
            .ok_or(DdmError::NotFound {
                entity: "category",
                id: "general".to_string(),
            })
    }

    /// Deletes a category by id.
    pub fn delete_category(&self, id: &str) -> DdmResult<bool> {
        let conn = self.lock()?;
        let affected = conn.execute("DELETE FROM categories WHERE id = ?1", params![id])?;
        Ok(affected > 0)
    }

    // -------------------------------------------------------------------------
    // Queues CRUD
    // -------------------------------------------------------------------------

    /// Creates or updates a [`DownloadQueue`].
    pub fn upsert_queue(&self, queue: &DownloadQueue) -> DdmResult<()> {
        let conn = self.lock()?;
        let schedule_json = serde_json::to_string(&queue.schedule)?;
        let post_action_json = serde_json::to_string(&queue.post_action)?;
        conn.execute(
            r#"
            INSERT INTO queues (
                id, name, max_concurrent, speed_limit_bps,
                schedule_json, post_action_json, is_default, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                max_concurrent = excluded.max_concurrent,
                speed_limit_bps = excluded.speed_limit_bps,
                schedule_json = excluded.schedule_json,
                post_action_json = excluded.post_action_json,
                is_default = excluded.is_default
            "#,
            params![
                queue.id,
                queue.name,
                i64::from(queue.max_concurrent),
                queue.speed_limit_bps.map(|v| v as i64),
                schedule_json,
                post_action_json,
                i32::from(queue.is_default),
                queue.created_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    /// Fetches a [`DownloadQueue`] by id.
    pub fn get_queue(&self, id: &str) -> DdmResult<Option<DownloadQueue>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT * FROM queues WHERE id = ?1",
            params![id],
            row_to_queue,
        )
        .optional()
        .map_err(DdmError::from)
    }

    /// Lists all configured download queues.
    pub fn list_queues(&self) -> DdmResult<Vec<DownloadQueue>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT * FROM queues ORDER BY is_default DESC, name ASC")?;
        let rows = stmt.query_map([], row_to_queue)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Deletes a queue by id.
    pub fn delete_queue(&self, id: &str) -> DdmResult<bool> {
        let conn = self.lock()?;
        let affected = conn.execute("DELETE FROM queues WHERE id = ?1", params![id])?;
        Ok(affected > 0)
    }

    // -------------------------------------------------------------------------
    // Settings CRUD
    // -------------------------------------------------------------------------

    /// Loads [`AppSettings`], returning [`AppSettings::default()`] if not yet saved.
    pub fn get_settings(&self) -> DdmResult<AppSettings> {
        let conn = self.lock()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = ?1",
                params![SETTINGS_ROW_KEY],
                |row| row.get(0),
            )
            .optional()?;

        match raw {
            Some(json) => Ok(serde_json::from_str(&json)?),
            None => Ok(AppSettings::default()),
        }
    }

    /// Persists [`AppSettings`].
    pub fn save_settings(&self, settings: &AppSettings) -> DdmResult<()> {
        let conn = self.lock()?;
        let value_json = serde_json::to_string(settings)?;
        conn.execute(
            r#"
            INSERT INTO settings (key, value_json, updated_at)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(key) DO UPDATE SET
                value_json = excluded.value_json,
                updated_at = excluded.updated_at
            "#,
            params![SETTINGS_ROW_KEY, value_json, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Speed History CRUD
    // -------------------------------------------------------------------------

    /// Records a bandwidth sample (global when `task_id` is `None`, or per-task).
    pub fn record_speed_sample(&self, task_id: Option<Uuid>, speed_bps: u64) -> DdmResult<i64> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO speed_history (task_id, speed_bps, recorded_at) VALUES (?1, ?2, ?3)",
            params![
                task_id.map(|id| id.to_string()),
                speed_bps as i64,
                Utc::now().to_rfc3339(),
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Lists recent speed samples (newest first), optionally scoped to a task.
    pub fn list_speed_history(
        &self,
        task_id: Option<Uuid>,
        limit: usize,
    ) -> DdmResult<Vec<SpeedSample>> {
        let conn = self.lock()?;
        let limit_i64 = limit as i64;
        let mut out = Vec::new();

        match task_id {
            Some(id) => {
                let mut stmt = conn.prepare(
                    "SELECT id, task_id, speed_bps, recorded_at FROM speed_history WHERE task_id = ?1 ORDER BY id DESC LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![id.to_string(), limit_i64], row_to_speed_sample)?;
                for row in rows {
                    out.push(row?);
                }
            }
            None => {
                let mut stmt = conn.prepare(
                    "SELECT id, task_id, speed_bps, recorded_at FROM speed_history WHERE task_id IS NULL ORDER BY id DESC LIMIT ?1",
                )?;
                let rows = stmt.query_map(params![limit_i64], row_to_speed_sample)?;
                for row in rows {
                    out.push(row?);
                }
            }
        }
        Ok(out)
    }

    /// Deletes speed history samples older than `before`.
    pub fn prune_speed_history_before(&self, before: DateTime<Utc>) -> DdmResult<usize> {
        let conn = self.lock()?;
        let affected = conn.execute(
            "DELETE FROM speed_history WHERE recorded_at < ?1",
            params![before.to_rfc3339()],
        )?;
        Ok(affected)
    }
}

// =============================================================================
// Row mapping helpers
// =============================================================================

fn parse_uuid(raw: &str, col_idx: usize) -> rusqlite::Result<Uuid> {
    Uuid::parse_str(raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(col_idx, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn parse_datetime(raw: &str, col_idx: usize) -> rusqlite::Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                col_idx,
                rusqlite::types::Type::Text,
                Box::new(e),
            )
        })
}

fn parse_json<T: serde::de::DeserializeOwned>(raw: &str, col_idx: usize) -> rusqlite::Result<T> {
    serde_json::from_str(raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(col_idx, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn row_to_download_task(row: &Row<'_>) -> rusqlite::Result<DownloadTask> {
    let id_str: String = row.get("id")?;
    let protocol_str: String = row.get("protocol")?;
    let status_str: String = row.get("status")?;
    let headers_json: String = row.get("headers_json")?;
    let auth_json: Option<String> = row.get("auth_json")?;
    let proxy_json: Option<String> = row.get("proxy_json")?;
    let checksum_algo_json: Option<String> = row.get("checksum_algo")?;
    let post_action_json: String = row.get("post_action_json")?;
    let created_str: String = row.get("created_at")?;
    let updated_str: String = row.get("updated_at")?;
    let completed_str: Option<String> = row.get("completed_at")?;

    let protocol = Protocol::from_str_name(&protocol_str).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            5,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unknown protocol: {protocol_str}"),
            )),
        )
    })?;
    let status = DownloadStatus::from_str_name(&status_str).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            6,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unknown download status: {status_str}"),
            )),
        )
    })?;

    let headers: HashMap<String, String> = parse_json(&headers_json, 17)?;
    let auth: Option<AuthConfig> = auth_json
        .as_deref()
        .map(|s| parse_json(s, 21))
        .transpose()?;
    let proxy: Option<ProxyConfig> = proxy_json
        .as_deref()
        .map(|s| parse_json(s, 22))
        .transpose()?;
    let checksum_algo: Option<ChecksumAlgo> = checksum_algo_json
        .as_deref()
        .map(|s| parse_json(s, 24))
        .transpose()?;
    let post_action: PostAction = parse_json(&post_action_json, 25)?;

    let total_bytes: Option<i64> = row.get("total_bytes")?;
    let downloaded_bytes: i64 = row.get("downloaded_bytes")?;
    let resumable: i32 = row.get("resumable")?;
    let max_segments: i64 = row.get("max_segments")?;
    let speed_limit_bps: Option<i64> = row.get("speed_limit_bps")?;
    let retry_count: i64 = row.get("retry_count")?;
    let dest_str: String = row.get("destination_dir")?;

    Ok(DownloadTask {
        id: parse_uuid(&id_str, 0)?,
        url: row.get("url")?,
        audio_url: row.get("audio_url")?,
        final_url: row.get("final_url")?,
        filename: row.get("filename")?,
        destination_dir: PathBuf::from(dest_str),
        protocol,
        status,
        total_bytes: total_bytes.map(|v| v.max(0) as u64),
        downloaded_bytes: downloaded_bytes.max(0) as u64,
        resumable: resumable != 0,
        max_segments: max_segments.clamp(1, u16::MAX as i64) as u16,
        etag: row.get("etag")?,
        last_modified: row.get("last_modified")?,
        mime_type: row.get("mime_type")?,
        category_id: row.get("category_id")?,
        queue_id: row.get("queue_id")?,
        speed_limit_bps: speed_limit_bps.map(|v| v.max(0) as u64),
        headers,
        cookies: row.get("cookies")?,
        referer: row.get("referer")?,
        user_agent: row.get("user_agent")?,
        auth,
        proxy,
        expected_checksum: row.get("expected_checksum")?,
        checksum_algo,
        post_action,
        error_message: row.get("error_message")?,
        retry_count: retry_count.max(0) as u32,
        created_at: parse_datetime(&created_str, 28)?,
        updated_at: parse_datetime(&updated_str, 29)?,
        completed_at: completed_str
            .as_deref()
            .map(|s| parse_datetime(s, 30))
            .transpose()?,
    })
}

fn row_to_segment(row: &Row<'_>) -> rusqlite::Result<Segment> {
    let id_str: String = row.get("id")?;
    let task_id_str: String = row.get("task_id")?;
    let status_str: String = row.get("status")?;
    let updated_str: String = row.get("updated_at")?;
    let temp_str: String = row.get("temp_path")?;

    let status = SegmentStatus::from_str_name(&status_str).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            6,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unknown segment status: {status_str}"),
            )),
        )
    })?;

    let index: i64 = row.get("segment_index")?;
    let start_byte: i64 = row.get("start_byte")?;
    let end_byte: Option<i64> = row.get("end_byte")?;
    let downloaded_bytes: i64 = row.get("downloaded_bytes")?;

    Ok(Segment {
        id: parse_uuid(&id_str, 0)?,
        task_id: parse_uuid(&task_id_str, 1)?,
        index: index.max(0) as u32,
        start_byte: start_byte.max(0) as u64,
        end_byte: end_byte.map(|v| v.max(0) as u64),
        downloaded_bytes: downloaded_bytes.max(0) as u64,
        status,
        temp_path: PathBuf::from(temp_str),
        updated_at: parse_datetime(&updated_str, 8)?,
    })
}

fn row_to_category(row: &Row<'_>) -> rusqlite::Result<Category> {
    let extensions_json: String = row.get("extensions_json")?;
    let save_dir: String = row.get("save_dir")?;
    let is_default: i32 = row.get("is_default")?;

    Ok(Category {
        id: row.get("id")?,
        name: row.get("name")?,
        extensions: parse_json(&extensions_json, 2)?,
        save_dir: PathBuf::from(save_dir),
        icon: row.get("icon")?,
        is_default: is_default != 0,
    })
}

fn row_to_queue(row: &Row<'_>) -> rusqlite::Result<DownloadQueue> {
    let schedule_json: String = row.get("schedule_json")?;
    let post_action_json: String = row.get("post_action_json")?;
    let created_str: String = row.get("created_at")?;
    let max_concurrent: i64 = row.get("max_concurrent")?;
    let speed_limit_bps: Option<i64> = row.get("speed_limit_bps")?;
    let is_default: i32 = row.get("is_default")?;

    Ok(DownloadQueue {
        id: row.get("id")?,
        name: row.get("name")?,
        max_concurrent: max_concurrent.clamp(1, u16::MAX as i64) as u16,
        speed_limit_bps: speed_limit_bps.map(|v| v.max(0) as u64),
        schedule: parse_json(&schedule_json, 4)?,
        post_action: parse_json(&post_action_json, 5)?,
        is_default: is_default != 0,
        created_at: parse_datetime(&created_str, 7)?,
    })
}

fn row_to_speed_sample(row: &Row<'_>) -> rusqlite::Result<SpeedSample> {
    let task_id_str: Option<String> = row.get("task_id")?;
    let speed_bps: i64 = row.get("speed_bps")?;
    let recorded_str: String = row.get("recorded_at")?;

    Ok(SpeedSample {
        id: row.get("id")?,
        task_id: task_id_str
            .as_deref()
            .map(|s| parse_uuid(s, 1))
            .transpose()?,
        speed_bps: speed_bps.max(0) as u64,
        recorded_at: parse_datetime(&recorded_str, 3)?,
    })
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn sample_task(id: Uuid, filename: &str) -> DownloadTask {
        let now = Utc::now();
        let mut headers = HashMap::new();
        headers.insert("Accept".to_string(), "*/*".to_string());

        DownloadTask {
            id,
            url: format!("https://example.com/{filename}"),
            audio_url: None,
            final_url: Some(format!("https://cdn.example.com/{filename}")),
            filename: filename.to_string(),
            destination_dir: PathBuf::from("/tmp/downloads"),
            protocol: Protocol::Https,
            status: DownloadStatus::Pending,
            total_bytes: Some(10_240),
            downloaded_bytes: 0,
            resumable: true,
            max_segments: 8,
            etag: Some("\"abc123\"".to_string()),
            last_modified: None,
            mime_type: Some("application/zip".to_string()),
            category_id: Some("compressed".to_string()),
            queue_id: Some("main".to_string()),
            speed_limit_bps: Some(1_048_576),
            headers,
            cookies: Some("session=xyz".to_string()),
            referer: Some("https://example.com".to_string()),
            user_agent: Some("DDM-Test/1.0".to_string()),
            auth: Some(AuthConfig::Basic {
                username: "alice".to_string(),
                password: "secret".to_string(),
            }),
            proxy: Some(ProxyConfig::System),
            expected_checksum: Some("deadbeef".to_string()),
            checksum_algo: Some(ChecksumAlgo::Sha256),
            post_action: PostAction::None,
            error_message: None,
            retry_count: 0,
            created_at: now,
            updated_at: now,
            completed_at: None,
        }
    }

    #[test]
    fn seeds_default_categories_and_queues() {
        let db = Database::in_memory().expect("in-memory db should initialize");

        let categories = db.list_categories().expect("list categories");
        let cat_names: Vec<&str> = categories.iter().map(|c| c.name.as_str()).collect();
        for expected in ["Compressed", "Documents", "Music", "Programs", "Video", "General"] {
            assert!(
                cat_names.contains(&expected),
                "missing seeded category {expected}: {cat_names:?}"
            );
        }

        let matched = db
            .match_category_for_filename("archive.tar.gz")
            .expect("match gz");
        assert_eq!(matched.id, "compressed");

        let fallback = db
            .match_category_for_filename("unknown.customext")
            .expect("fallback general");
        assert_eq!(fallback.id, "general");

        let queues = db.list_queues().expect("list queues");
        assert_eq!(queues.len(), 2);
        assert!(queues.iter().any(|q| q.id == "main" && q.is_default));
        assert!(queues.iter().any(|q| q.id == "sync" && !q.is_default));
    }

    #[test]
    fn downloads_crud_and_cascade_segments() {
        let db = Database::in_memory().expect("db init");
        let task_id = Uuid::new_v4();
        let mut task = sample_task(task_id, "release.zip");

        db.insert_download(&task).expect("insert download");

        let fetched = db
            .get_download(task_id)
            .expect("get download")
            .expect("task should exist");
        assert_eq!(fetched.filename, "release.zip");
        assert_eq!(fetched.protocol, Protocol::Https);
        assert_eq!(fetched.checksum_algo, Some(ChecksumAlgo::Sha256));

        // Update progress & status
        db.update_download_progress(task_id, 4096, Some(10_240))
            .expect("update progress");
        db.update_download_status(task_id, DownloadStatus::Downloading, None)
            .expect("update status");

        let filtered = db
            .list_downloads(
                Some(DownloadStatus::Downloading),
                Some("compressed"),
                Some("main"),
            )
            .expect("list filtered");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].downloaded_bytes, 4096);

        // Full update
        task.status = DownloadStatus::Completed;
        task.downloaded_bytes = 10_240;
        task.completed_at = Some(Utc::now());
        db.update_download(&task).expect("full update");
        assert_eq!(
            db.get_download(task_id).unwrap().unwrap().status,
            DownloadStatus::Completed
        );

        // Segments CRUD
        let seg1 = Segment {
            id: Uuid::new_v4(),
            task_id,
            index: 0,
            start_byte: 0,
            end_byte: Some(5119),
            downloaded_bytes: 1024,
            status: SegmentStatus::Active,
            temp_path: PathBuf::from("/tmp/seg0.part"),
            updated_at: Utc::now(),
        };
        let seg2 = Segment {
            id: Uuid::new_v4(),
            task_id,
            index: 1,
            start_byte: 5120,
            end_byte: Some(10239),
            downloaded_bytes: 0,
            status: SegmentStatus::Pending,
            temp_path: PathBuf::from("/tmp/seg1.part"),
            updated_at: Utc::now(),
        };
        db.upsert_segments(&[seg1.clone(), seg2.clone()])
            .expect("upsert segments");

        db.update_segment_progress(seg1.id, 5120, SegmentStatus::Completed)
            .expect("update seg progress");
        let segs = db.get_segments_for_task(task_id).expect("get segments");
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].status, SegmentStatus::Completed);
        assert_eq!(segs[0].downloaded_bytes, 5120);

        // Speed history
        db.record_speed_sample(Some(task_id), 2_000_000)
            .expect("record task speed");
        db.record_speed_sample(None, 5_000_000)
            .expect("record global speed");
        assert_eq!(
            db.list_speed_history(Some(task_id), 10).unwrap().len(),
            1
        );
        assert_eq!(db.list_speed_history(None, 10).unwrap().len(), 1);

        // Delete download cascades segments & task speed samples
        assert!(db.delete_download(task_id).expect("delete download"));
        assert!(db.get_download(task_id).unwrap().is_none());
        assert!(db.get_segments_for_task(task_id).unwrap().is_empty());
        assert!(db.list_speed_history(Some(task_id), 10).unwrap().is_empty());
    }

    #[test]
    fn categories_queues_settings_and_speed_prune() {
        let db = Database::in_memory().expect("db init");

        // Custom category
        let custom_cat = Category {
            id: "datasets".to_string(),
            name: "Datasets".to_string(),
            extensions: vec!["parquet".to_string(), "arrow".to_string()],
            save_dir: PathBuf::from("/tmp/datasets"),
            icon: Some("database".to_string()),
            is_default: false,
        };
        db.upsert_category(&custom_cat).expect("upsert category");
        assert_eq!(
            db.get_category("datasets").unwrap().unwrap().name,
            "Datasets"
        );
        assert_eq!(
            db.match_category_for_filename("train.parquet").unwrap().id,
            "datasets"
        );
        assert!(db.delete_category("datasets").unwrap());

        // Custom queue
        let custom_queue = DownloadQueue {
            id: "nightly".to_string(),
            name: "Nightly".to_string(),
            max_concurrent: 3,
            speed_limit_bps: Some(500_000),
            schedule: QueueSchedule {
                enabled: true,
                start_time: chrono::NaiveTime::from_hms_opt(1, 0, 0),
                stop_time: chrono::NaiveTime::from_hms_opt(6, 0, 0),
                days_of_week: vec![1, 2, 3, 4, 5],
                start_on_launch: false,
            },
            post_action: PostAction::SleepSystem,
            is_default: false,
            created_at: Utc::now(),
        };
        db.upsert_queue(&custom_queue).expect("upsert queue");
        let fetched_q = db.get_queue("nightly").unwrap().unwrap();
        assert_eq!(fetched_q.max_concurrent, 3);
        assert_eq!(fetched_q.post_action, PostAction::SleepSystem);
        assert!(db.delete_queue("nightly").unwrap());

        // Settings
        let mut settings = db.get_settings().expect("default settings");
        settings.max_concurrent_downloads = 6;
        settings.global_speed_limit_bps = Some(10_000_000);
        db.save_settings(&settings).expect("save settings");
        let loaded = db.get_settings().expect("load settings");
        assert_eq!(loaded.max_concurrent_downloads, 6);
        assert_eq!(loaded.global_speed_limit_bps, Some(10_000_000));

        // Prune speed history
        db.record_speed_sample(None, 1234).unwrap();
        let pruned = db
            .prune_speed_history_before(Utc::now() + Duration::seconds(60))
            .unwrap();
        assert_eq!(pruned, 1);
    }

    #[test]
    fn upgrades_legacy_downloads_table_without_audio_url() {
        let dir = std::env::temp_dir().join(format!("ddm_db_upgrade_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("legacy.db");

        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                r#"
                CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);
                INSERT INTO schema_migrations (version, applied_at) VALUES (1, '2026-01-01T00:00:00Z');
                CREATE TABLE categories (id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, extensions_json TEXT NOT NULL, save_dir TEXT NOT NULL, icon TEXT, is_default INTEGER NOT NULL DEFAULT 0);
                CREATE TABLE queues (id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, max_concurrent INTEGER NOT NULL, speed_limit_bps INTEGER, schedule_json TEXT NOT NULL, post_action_json TEXT NOT NULL, is_default INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL);
                CREATE TABLE downloads (
                    id TEXT PRIMARY KEY, url TEXT NOT NULL, final_url TEXT, filename TEXT NOT NULL,
                    destination_dir TEXT NOT NULL, protocol TEXT NOT NULL, status TEXT NOT NULL,
                    total_bytes INTEGER, downloaded_bytes INTEGER NOT NULL DEFAULT 0,
                    resumable INTEGER NOT NULL DEFAULT 0, max_segments INTEGER NOT NULL DEFAULT 8,
                    etag TEXT, last_modified TEXT, mime_type TEXT, category_id TEXT, queue_id TEXT,
                    speed_limit_bps INTEGER, headers_json TEXT NOT NULL, cookies TEXT, referer TEXT,
                    user_agent TEXT, auth_json TEXT, proxy_json TEXT, expected_checksum TEXT,
                    checksum_algo TEXT, post_action_json TEXT NOT NULL, error_message TEXT,
                    retry_count INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL, completed_at TEXT
                );
                CREATE TABLE segments (id TEXT PRIMARY KEY, task_id TEXT NOT NULL, segment_index INTEGER NOT NULL, start_byte INTEGER NOT NULL, end_byte INTEGER, downloaded_bytes INTEGER NOT NULL DEFAULT 0, status TEXT NOT NULL, temp_path TEXT NOT NULL, updated_at TEXT NOT NULL);
                CREATE TABLE settings (key TEXT PRIMARY KEY, value_json TEXT NOT NULL, updated_at TEXT NOT NULL);
                CREATE TABLE speed_history (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, speed_bps INTEGER NOT NULL, recorded_at TEXT NOT NULL);
                "#,
            )
            .unwrap();
        }

        let db = Database::open(&db_path).expect("open legacy db and upgrade");
        let mut task = sample_task(Uuid::new_v4(), "video.mp4");
        task.audio_url = Some("https://cdn.example.com/sublist_aud1.txt".to_string());
        db.insert_download(&task).expect("insert with audio_url");
        let loaded = db.get_download(task.id).unwrap().unwrap();
        assert_eq!(loaded.audio_url, task.audio_url);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
