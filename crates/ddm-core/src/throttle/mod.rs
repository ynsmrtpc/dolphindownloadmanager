//! Token-bucket bandwidth throttling (global and per-task) and sliding-window speed tracking.

use crate::error::{DdmError, DdmResult};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

/// Default sliding window duration for [`SpeedTracker`].
pub const DEFAULT_SPEED_WINDOW: Duration = Duration::from_secs(3);

/// Minimum effective window span used to prevent division-by-near-zero spikes at startup.
const MIN_SPAN: Duration = Duration::from_millis(100);

#[derive(Debug)]
struct LimiterState {
    limit_bps: Option<u64>,
    tokens: f64,
    last_refill: Instant,
}

/// Async token-bucket rate limiter supporting live dynamic updates.
#[derive(Debug)]
pub struct RateLimiter {
    state: Mutex<LimiterState>,
    notify: Notify,
}

impl RateLimiter {
    /// Creates a new rate limiter with an optional bytes-per-second limit (`None` = unlimited).
    pub fn new(limit_bps: Option<u64>) -> Self {
        Self {
            state: Mutex::new(LimiterState {
                limit_bps,
                tokens: 0.0,
                last_refill: Instant::now(),
            }),
            notify: Notify::new(),
        }
    }

    /// Creates an unlimited rate limiter.
    pub fn unlimited() -> Self {
        Self::new(None)
    }

    /// Returns the current limit in bytes/sec (`None` = unlimited).
    pub fn limit(&self) -> Option<u64> {
        self.state.lock().expect("limiter mutex poisoned").limit_bps
    }

    /// Dynamically updates the rate limit (`None` = unlimited).
    /// Takes effect immediately for any waiting tasks.
    pub fn set_limit(&self, limit_bps: Option<u64>) {
        {
            let mut guard = self.state.lock().expect("limiter mutex poisoned");
            guard.limit_bps = limit_bps;
            guard.tokens = 0.0;
            guard.last_refill = Instant::now();
        }
        self.notify.notify_waiters();
    }

    /// Acquires permission to transfer `bytes`, sleeping as required by the token bucket.
    pub async fn acquire(&self, bytes: usize) {
        let never_cancel = CancellationToken::new();
        let _ = self.acquire_cancellable(bytes, &never_cancel).await;
    }

    /// Acquires permission to transfer `bytes`, aborting early with [`DdmError::Cancelled`]
    /// if `cancel` is triggered.
    pub async fn acquire_cancellable(
        &self,
        bytes: usize,
        cancel: &CancellationToken,
    ) -> DdmResult<()> {
        if cancel.is_cancelled() {
            return Err(DdmError::Cancelled);
        }
        if bytes == 0 {
            return Ok(());
        }

        let mut remaining = bytes;
        while remaining > 0 {
            if cancel.is_cancelled() {
                return Err(DdmError::Cancelled);
            }

            let maybe_wait = {
                let mut guard = self
                    .state
                    .lock()
                    .map_err(|e| DdmError::Internal(format!("limiter mutex poisoned: {e}")))?;
                let Some(bps) = guard.limit_bps else {
                    return Ok(());
                };
                let bps = bps.max(1);

                let now = Instant::now();
                let elapsed = now.saturating_duration_since(guard.last_refill).as_secs_f64();
                guard.last_refill = now;

                let max_burst = (bps as f64 * 0.05).max(1.0);
                guard.tokens = (guard.tokens + elapsed * bps as f64).min(max_burst);

                if guard.tokens >= 0.0 {
                    let slice_cap = ((bps / 20) as usize).clamp(512, 16 * 1024);
                    let take = remaining.min(slice_cap);
                    guard.tokens -= take as f64;
                    remaining -= take;
                    if guard.tokens >= 0.0 {
                        None
                    } else {
                        let debt_secs = (-guard.tokens) / bps as f64;
                        Some(Duration::from_secs_f64(debt_secs))
                    }
                } else {
                    let debt_secs = (-guard.tokens) / bps as f64;
                    Some(Duration::from_secs_f64(debt_secs).min(Duration::from_millis(50)))
                }
            };

            if let Some(wait) = maybe_wait {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Err(DdmError::Cancelled),
                    _ = self.notify.notified() => {}
                    _ = tokio::time::sleep(wait) => {}
                }
            }
        }

        Ok(())
    }
}

/// Acquires `bytes` across both an optional per-task limiter and the global limiter
/// in small slices so both limits remain smooth and responsive.
pub async fn acquire_with_limiters(
    global: &Arc<RateLimiter>,
    task: Option<&Arc<RateLimiter>>,
    bytes: usize,
    cancel: &CancellationToken,
) -> DdmResult<()> {
    if bytes == 0 {
        return Ok(());
    }
    let slice_size = 16 * 1024;
    let mut remaining = bytes;
    while remaining > 0 {
        let take = remaining.min(slice_size);
        if let Some(task_limiter) = task {
            task_limiter.acquire_cancellable(take, cancel).await?;
        }
        global.acquire_cancellable(take, cancel).await?;
        remaining -= take;
    }
    Ok(())
}

/// Sliding-window throughput calculator and ETA estimator.
#[derive(Debug, Clone)]
pub struct SpeedTracker {
    window: Duration,
    started_at: Instant,
    samples: VecDeque<(Instant, u64)>,
    window_bytes: u64,
}

impl Default for SpeedTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl SpeedTracker {
    /// Creates a speed tracker using [`DEFAULT_SPEED_WINDOW`].
    pub fn new() -> Self {
        Self::with_window(DEFAULT_SPEED_WINDOW)
    }

    /// Creates a speed tracker with a custom sliding window duration.
    pub fn with_window(window: Duration) -> Self {
        let now = Instant::now();
        Self {
            window: window.max(MIN_SPAN),
            started_at: now,
            samples: VecDeque::new(),
            window_bytes: 0,
        }
    }

    /// Resets all accumulated samples and restarts the window clock.
    pub fn reset(&mut self) {
        self.started_at = Instant::now();
        self.samples.clear();
        self.window_bytes = 0;
    }

    /// Records `bytes` transferred at the current instant.
    pub fn record(&mut self, bytes: u64) {
        self.record_at(Instant::now(), bytes);
    }

    /// Records `bytes` transferred at `now` (useful for deterministic testing).
    pub fn record_at(&mut self, now: Instant, bytes: u64) {
        if bytes > 0 {
            self.samples.push_back((now, bytes));
            self.window_bytes = self.window_bytes.saturating_add(bytes);
        }
        self.prune(now);
    }

    /// Returns the smoothed bytes-per-second rate over the current sliding window.
    pub fn speed_bps(&mut self) -> u64 {
        self.speed_bps_at(Instant::now())
    }

    /// Returns the smoothed bytes-per-second rate evaluated at `now`.
    pub fn speed_bps_at(&mut self, now: Instant) -> u64 {
        self.prune(now);
        if self.window_bytes == 0 {
            return 0;
        }
        let span = now
            .saturating_duration_since(self.started_at)
            .min(self.window)
            .max(MIN_SPAN);
        (self.window_bytes as f64 / span.as_secs_f64()).round() as u64
    }

    /// Estimates remaining seconds given `downloaded_bytes` and optional `total_bytes`.
    pub fn eta_seconds(&mut self, downloaded_bytes: u64, total_bytes: Option<u64>) -> Option<u64> {
        let speed = self.speed_bps();
        calculate_eta(downloaded_bytes, total_bytes, speed)
    }

    fn prune(&mut self, now: Instant) {
        let cutoff = now.checked_sub(self.window);
        if let Some(cutoff) = cutoff {
            while let Some(&(ts, bytes)) = self.samples.front() {
                if ts < cutoff {
                    self.samples.pop_front();
                    self.window_bytes = self.window_bytes.saturating_sub(bytes);
                } else {
                    break;
                }
            }
        }
    }
}

/// Computes estimated remaining seconds from byte counts and current speed.
pub fn calculate_eta(
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    speed_bps: u64,
) -> Option<u64> {
    let total = total_bytes?;
    if downloaded_bytes >= total {
        return Some(0);
    }
    if speed_bps == 0 {
        return None;
    }
    let remaining = total - downloaded_bytes;
    Some((remaining as f64 / speed_bps as f64).ceil() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_tracker_sliding_window_and_eta() {
        let mut tracker = SpeedTracker::with_window(Duration::from_secs(2));
        let t0 = tracker.started_at;

        tracker.record_at(t0 + Duration::from_millis(500), 500);
        tracker.record_at(t0 + Duration::from_millis(1000), 500);
        // 1000 bytes over 1.0s => 1000 B/s
        assert_eq!(tracker.speed_bps_at(t0 + Duration::from_millis(1000)), 1000);

        // Advance past window so first sample expires
        tracker.record_at(t0 + Duration::from_millis(2600), 1000);
        // Remaining in window [600ms..2600ms]: 500 + 1000 = 1500 bytes over 2.0s = 750 B/s
        assert_eq!(tracker.speed_bps_at(t0 + Duration::from_millis(2600)), 750);

        assert_eq!(calculate_eta(500, Some(2000), 750), Some(2));
        assert_eq!(calculate_eta(2000, Some(2000), 750), Some(0));
        assert_eq!(calculate_eta(500, Some(2000), 0), None);
        assert_eq!(calculate_eta(500, None, 750), None);
    }

    #[tokio::test]
    async fn rate_limiter_enforces_and_updates_live() {
        let limiter = Arc::new(RateLimiter::new(Some(100_000))); // 100 KB/s
        let cancel = CancellationToken::new();

        let start = Instant::now();
        // Acquire 30 KB -> should take ~0.30s
        limiter
            .acquire_cancellable(30_000, &cancel)
            .await
            .unwrap();
        let elapsed = start.elapsed();
        assert!(
            elapsed >= Duration::from_millis(200),
            "expected >=200ms, got {elapsed:?}"
        );

        // Switch to unlimited dynamically
        limiter.set_limit(None);
        let fast_start = Instant::now();
        limiter
            .acquire_cancellable(1_000_000, &cancel)
            .await
            .unwrap();
        assert!(fast_start.elapsed() < Duration::from_millis(50));
    }
}
