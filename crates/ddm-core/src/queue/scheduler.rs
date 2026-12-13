//! Multi-queue scheduler, time-window evaluator, and concurrency slot controller.

use crate::error::DdmResult;
use crate::models::{DownloadEvent, DownloadQueue, DownloadStatus, DownloadTask, PostAction, QueueSchedule};
use crate::post_action::{execute_post_action_async, PostActionResult};
use crate::storage::Database;
use async_trait::async_trait;
use chrono::{DateTime, Datelike, Duration as ChronoDuration, Local, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, Mutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};
use uuid::Uuid;

/// Execution interface decoupling [`QueueScheduler`] from the concrete download engine.
#[async_trait]
pub trait QueueExecutor: Send + Sync {
    /// Starts or resumes the download task identified by `task_id`.
    async fn start_task(&self, task_id: Uuid) -> DdmResult<()>;

    /// Pauses an active download task identified by `task_id`.
    async fn pause_task(&self, task_id: Uuid) -> DdmResult<()>;

    /// Returns `true` if `task_id` is currently running inside the executor.
    async fn is_task_active(&self, task_id: Uuid) -> bool;
}

/// Extended scheduling behavior for recurring windows and periodic synchronization queues.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueSchedulePolicy {
    /// If `true`, the schedule repeats on every matching window. If `false`, it fires once
    /// per scheduled activation until re-armed.
    pub recurring: bool,
    /// Optional interval in minutes for periodic synchronization runs (e.g. for `sync` queue).
    pub periodic_sync_mins: Option<u64>,
    /// Whether active tasks in the queue should be paused when the scheduled window closes.
    pub auto_pause_outside_window: bool,
}

impl Default for QueueSchedulePolicy {
    fn default() -> Self {
        Self {
            recurring: true,
            periodic_sync_mins: None,
            auto_pause_outside_window: true,
        }
    }
}

/// Summary of actions performed for a single queue during a scheduler tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueTickReport {
    pub queue_id: String,
    pub active: bool,
    pub started_tasks: Vec<Uuid>,
    pub paused_tasks: Vec<Uuid>,
    pub post_action_triggered: Option<PostActionResult>,
}

#[derive(Debug, Default)]
struct SchedulerState {
    manually_started: HashSet<String>,
    manually_stopped: HashSet<String>,
    pending_manual_stop: HashSet<String>,
    active_queues: HashSet<String>,
    paused_by_scheduler: HashSet<Uuid>,
    completed_post_action_fired: HashSet<String>,
    policies: HashMap<String, QueueSchedulePolicy>,
    last_sync_at: HashMap<String, DateTime<Utc>>,
    one_shot_consumed: HashSet<String>,
    was_in_window: HashMap<String, bool>,
    post_action_history: Vec<(String, PostActionResult)>,
}

/// Evaluates [`QueueSchedule`] windows against a local timestamp.
///
/// Rules:
/// - Returns `false` when `schedule.enabled` is `false`.
/// - When `days_of_week` is non-empty, only ISO weekdays `1..=7` (Monday..Sunday) match.
/// - Supports same-day windows (`start <= stop`), overnight windows (`start > stop`),
///   start-only (`stop == None`), stop-only (`start == None`), and all-day (`None, None`).
pub fn is_schedule_active_at(schedule: &QueueSchedule, now: DateTime<Local>) -> bool {
    if !schedule.enabled {
        return false;
    }

    let today_iso = now.weekday().number_from_monday() as u8;
    let yesterday_iso = now.weekday().pred().number_from_monday() as u8;
    let current_time = now.time();

    let day_matches = |iso_day: u8| -> bool {
        schedule.days_of_week.is_empty() || schedule.days_of_week.contains(&iso_day)
    };

    match (schedule.start_time, schedule.stop_time) {
        (Some(start), Some(stop)) => evaluate_time_pair(
            start,
            stop,
            current_time,
            day_matches(today_iso),
            day_matches(yesterday_iso),
        ),
        (Some(start), None) => day_matches(today_iso) && current_time >= start,
        (None, Some(stop)) => day_matches(today_iso) && current_time < stop,
        (None, None) => day_matches(today_iso),
    }
}

fn evaluate_time_pair(
    start: NaiveTime,
    stop: NaiveTime,
    now: NaiveTime,
    today_allowed: bool,
    yesterday_allowed: bool,
) -> bool {
    if start < stop {
        today_allowed && now >= start && now < stop
    } else if start > stop {
        // Overnight window: [start..24:00) belongs to today's weekday;
        // [00:00..stop) is the continuation of yesterday's weekday.
        (today_allowed && now >= start) || (yesterday_allowed && now < stop)
    } else {
        // Degenerate zero-length window where start == stop.
        false
    }
}

fn is_terminal_status(status: DownloadStatus) -> bool {
    matches!(
        status,
        DownloadStatus::Completed | DownloadStatus::Failed | DownloadStatus::Cancelled
    )
}

/// Asynchronous multi-queue scheduler coordinating concurrency limits, time windows,
/// periodic synchronization, and queue completion [`PostAction`]s.
pub struct QueueScheduler {
    db: Database,
    executor: Arc<dyn QueueExecutor>,
    event_tx: broadcast::Sender<DownloadEvent>,
    tick_interval: Duration,
    post_action_dry_run: bool,
    state: Arc<Mutex<SchedulerState>>,
}

impl QueueScheduler {
    /// Creates a new [`QueueScheduler`] with a 1-second default tick interval.
    pub fn new(db: Database, executor: Arc<dyn QueueExecutor>) -> Self {
        let (event_tx, _) = broadcast::channel(256);
        Self {
            db,
            executor,
            event_tx,
            tick_interval: Duration::from_secs(1),
            post_action_dry_run: false,
            state: Arc::new(Mutex::new(SchedulerState::default())),
        }
    }

    /// Attaches an external [`broadcast::Sender<DownloadEvent>`] for queue state events.
    pub fn with_event_sender(mut self, event_tx: broadcast::Sender<DownloadEvent>) -> Self {
        self.event_tx = event_tx;
        self
    }

    /// Configures the periodic tick interval for [`QueueScheduler::spawn`].
    pub fn with_tick_interval(mut self, interval: Duration) -> Self {
        self.tick_interval = interval.max(Duration::from_millis(50));
        self
    }

    /// When `true`, triggered queue [`PostAction`]s execute in dry-run mode.
    pub fn with_post_action_dry_run(mut self, dry_run: bool) -> Self {
        self.post_action_dry_run = dry_run;
        self
    }

    /// Subscribes to [`DownloadEvent`] notifications emitted by the scheduler.
    pub fn subscribe(&self) -> broadcast::Receiver<DownloadEvent> {
        self.event_tx.subscribe()
    }

    /// Configures extended schedule policy (`recurring`, `periodic_sync_mins`, etc.) for a queue.
    pub async fn set_queue_policy(
        &self,
        queue_id: impl Into<String>,
        policy: QueueSchedulePolicy,
    ) {
        let queue_id = queue_id.into();
        let mut state = self.state.lock().await;
        state.one_shot_consumed.remove(&queue_id);
        state.policies.insert(queue_id, policy);
    }

    /// Manually activates a queue and dispatches eligible tasks immediately.
    pub async fn start_queue(&self, queue_id: &str) -> DdmResult<()> {
        let _queue = self
            .db
            .get_queue(queue_id)?
            .ok_or(crate::error::DdmError::NotFound {
                entity: "queue",
                id: queue_id.to_string(),
            })?;

        {
            let mut state = self.state.lock().await;
            state.manually_stopped.remove(queue_id);
            state.pending_manual_stop.remove(queue_id);
            state.manually_started.insert(queue_id.to_string());
        }

        self.tick_at(Local::now()).await?;
        Ok(())
    }

    /// Manually stops a queue, pausing any currently active tasks belonging to it.
    pub async fn stop_queue(&self, queue_id: &str) -> DdmResult<()> {
        let _queue = self
            .db
            .get_queue(queue_id)?
            .ok_or(crate::error::DdmError::NotFound {
                entity: "queue",
                id: queue_id.to_string(),
            })?;

        {
            let mut state = self.state.lock().await;
            state.manually_started.remove(queue_id);
            state.manually_stopped.insert(queue_id.to_string());
            state.pending_manual_stop.insert(queue_id.to_string());
        }

        self.tick_at(Local::now()).await?;
        Ok(())
    }

    /// Returns `true` if `queue_id` is currently marked active by the scheduler.
    pub async fn is_queue_active(&self, queue_id: &str) -> bool {
        let state = self.state.lock().await;
        state.active_queues.contains(queue_id)
    }

    /// Returns a snapshot of post-actions triggered by completed queues.
    pub async fn recorded_post_actions(&self) -> Vec<(String, PostActionResult)> {
        let state = self.state.lock().await;
        state.post_action_history.clone()
    }

    /// Applies `start_on_launch` for any queue configured to start automatically on startup.
    pub async fn apply_launch_schedules(&self) -> DdmResult<()> {
        let queues = self.db.list_queues()?;
        {
            let mut state = self.state.lock().await;
            for queue in queues {
                if queue.schedule.start_on_launch {
                    state.manually_started.insert(queue.id);
                }
            }
        }
        self.tick_at(Local::now()).await?;
        Ok(())
    }

    /// Runs a single scheduler pass against `Local::now()`.
    pub async fn tick_once(&self) -> DdmResult<Vec<QueueTickReport>> {
        self.tick_at(Local::now()).await
    }

    /// Runs a single scheduler pass using an explicit local timestamp (ideal for deterministic tests).
    pub async fn tick_at(&self, now: DateTime<Local>) -> DdmResult<Vec<QueueTickReport>> {
        let queues = self.db.list_queues()?;
        let mut reports = Vec::with_capacity(queues.len());

        for queue in queues {
            let report = self.process_queue(&queue, now).await?;
            reports.push(report);
        }

        Ok(reports)
    }

    /// Runs the background scheduler loop until `cancel` is triggered.
    pub async fn run(self: Arc<Self>, cancel: CancellationToken) {
        if let Err(err) = self.apply_launch_schedules().await {
            warn!("failed to apply queue launch schedules: {err}");
        }

        let mut ticker = tokio::time::interval(self.tick_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    debug!("queue scheduler shutting down");
                    break;
                }
                _ = ticker.tick() => {
                    if let Err(err) = self.tick_once().await {
                        warn!("queue scheduler tick error: {err}");
                    }
                }
            }
        }
    }

    /// Spawns the background tokio scheduler loop until `cancel` is triggered.
    ///
    /// Must be called from within an active Tokio runtime context.
    pub fn spawn(self: Arc<Self>, cancel: CancellationToken) -> JoinHandle<()> {
        tokio::spawn(self.run(cancel))
    }

    async fn process_queue(
        &self,
        queue: &DownloadQueue,
        now: DateTime<Local>,
    ) -> DdmResult<QueueTickReport> {
        // `list_downloads` returns newest first; reverse for FIFO queue order.
        let mut tasks = self.db.list_downloads(None, None, Some(&queue.id))?;
        tasks.reverse();

        let (should_be_active, _policy, prev_active, should_pause_active) = {
            let mut state = self.state.lock().await;
            let policy = state
                .policies
                .get(&queue.id)
                .cloned()
                .unwrap_or_default();

            let in_window = is_schedule_active_at(&queue.schedule, now);
            let prev_in_window = state.was_in_window.insert(queue.id.clone(), in_window).unwrap_or(false);

            // Reset manual override once a scheduled window ends so the next window runs normally.
            if !in_window && prev_in_window {
                state.manually_stopped.remove(&queue.id);
            }

            let periodic_due = match policy.periodic_sync_mins {
                Some(mins) if mins > 0 => {
                    let now_utc = now.with_timezone(&Utc);
                    let due = match state.last_sync_at.get(&queue.id) {
                        None => true,
                        Some(last) => {
                            now_utc.signed_duration_since(*last)
                                >= ChronoDuration::minutes(mins as i64)
                        }
                    };
                    if due {
                        state.last_sync_at.insert(queue.id.clone(), now_utc);
                        state.manually_stopped.remove(&queue.id);
                    }
                    due
                }
                _ => false,
            };

            let scheduled_active = if in_window {
                if !policy.recurring && state.one_shot_consumed.contains(&queue.id) {
                    false
                } else {
                    if !policy.recurring {
                        state.one_shot_consumed.insert(queue.id.clone());
                    }
                    true
                }
            } else {
                false
            };

            let is_manually_stopped = state.manually_stopped.contains(&queue.id);
            let is_manually_started = state.manually_started.contains(&queue.id);
            let stop_requested = state.pending_manual_stop.remove(&queue.id);

            let active = if is_manually_stopped {
                false
            } else {
                is_manually_started || scheduled_active || periodic_due
            };

            let prev_active = state.active_queues.contains(&queue.id);
            // Only auto-pause when a scheduled queue closes its active window (or on explicit stop_queue),
            // never pause manually started/resumed tasks in an unscheduled queue like "main".
            let should_pause_for_window = queue.schedule.enabled
                && !in_window
                && policy.auto_pause_outside_window
                && (prev_in_window || prev_active);
            let should_pause_active = stop_requested || should_pause_for_window;

            (active, policy, prev_active, should_pause_active)
        };

        let mut active_task_ids = Vec::new();
        for task in &tasks {
            if !is_terminal_status(task.status) && self.executor.is_task_active(task.id).await {
                active_task_ids.push(task.id);
            }
        }

        let mut started_tasks = Vec::new();
        let mut paused_tasks = Vec::new();
        let mut post_action_triggered = None;

        if should_be_active {
            let max_concurrent = queue.max_concurrent.max(1) as usize;
            let mut active_count = active_task_ids.len();

            let paused_by_sched: HashSet<Uuid> = {
                let state = self.state.lock().await;
                state.paused_by_scheduler.clone()
            };

            for task in &tasks {
                if active_count >= max_concurrent {
                    break;
                }
                if is_terminal_status(task.status) {
                    continue;
                }
                if active_task_ids.contains(&task.id) {
                    continue;
                }

                let eligible = matches!(
                    task.status,
                    DownloadStatus::Pending | DownloadStatus::Queued
                ) || (task.status == DownloadStatus::Paused
                    && paused_by_sched.contains(&task.id));

                if !eligible {
                    continue;
                }

                match self.executor.start_task(task.id).await {
                    Ok(()) => {
                        active_count += 1;
                        started_tasks.push(task.id);
                        let mut state = self.state.lock().await;
                        state.paused_by_scheduler.remove(&task.id);
                    }
                    Err(err) => {
                        warn!(
                            queue_id = %queue.id,
                            task_id = %task.id,
                            "queue scheduler failed to start task: {err}"
                        );
                    }
                }
            }
        } else if should_pause_active {
            for task_id in &active_task_ids {
                match self.executor.pause_task(*task_id).await {
                    Ok(()) => {
                        paused_tasks.push(*task_id);
                        let mut state = self.state.lock().await;
                        state.paused_by_scheduler.insert(*task_id);
                    }
                    Err(err) => {
                        warn!(
                            queue_id = %queue.id,
                            task_id = %task_id,
                            "queue scheduler failed to pause task: {err}"
                        );
                    }
                }
            }
        }

        // Check queue completion and post-action trigger.
        let has_non_terminal = tasks.iter().any(|t| !is_terminal_status(t.status));
        let all_finished = !tasks.is_empty() && !has_non_terminal && active_task_ids.is_empty();

        if has_non_terminal {
            let mut state = self.state.lock().await;
            state.completed_post_action_fired.remove(&queue.id);
        } else if all_finished {
            let should_fire_post_action = {
                let mut state = self.state.lock().await;
                state.manually_started.remove(&queue.id);
                if queue.post_action != PostAction::None
                    && !state.completed_post_action_fired.contains(&queue.id)
                {
                    state.completed_post_action_fired.insert(queue.id.clone());
                    true
                } else {
                    false
                }
            };

            if should_fire_post_action {
                match execute_post_action_async(&queue.post_action, None, self.post_action_dry_run)
                    .await
                {
                    Ok(res) => {
                        let mut state = self.state.lock().await;
                        state.post_action_history.push((queue.id.clone(), res.clone()));
                        post_action_triggered = Some(res);
                    }
                    Err(err) => {
                        warn!(
                            queue_id = %queue.id,
                            "failed to execute queue post-action: {err}"
                        );
                    }
                }
            }
        }

        let effective_active = should_be_active && !all_finished;
        if effective_active != prev_active {
            {
                let mut state = self.state.lock().await;
                if effective_active {
                    state.active_queues.insert(queue.id.clone());
                } else {
                    state.active_queues.remove(&queue.id);
                }
            }
            let _ = self.event_tx.send(DownloadEvent::QueueStateChanged {
                queue_id: queue.id.clone(),
                active: effective_active,
            });
        }

        Ok(QueueTickReport {
            queue_id: queue.id.clone(),
            active: effective_active,
            started_tasks,
            paused_tasks,
            post_action_triggered,
        })
    }
}

/// Helper to assign or move tasks between queues in [`Database`].
pub fn assign_task_to_queue(
    db: &Database,
    task_id: Uuid,
    queue_id: Option<&str>,
) -> DdmResult<DownloadTask> {
    if let Some(qid) = queue_id {
        if db.get_queue(qid)?.is_none() {
            return Err(crate::error::DdmError::NotFound {
                entity: "queue",
                id: qid.to_string(),
            });
        }
    }
    let mut task = db
        .get_download(task_id)?
        .ok_or(crate::error::DdmError::NotFound {
            entity: "download",
            id: task_id.to_string(),
        })?;
    task.queue_id = queue_id.map(str::to_string);
    task.updated_at = Utc::now();
    db.update_download(&task)?;
    Ok(task)
}
