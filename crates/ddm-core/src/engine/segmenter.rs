//! Dynamic IDM-style work-stealing multi-segment download scheduler and workers.

use crate::engine::http_client::{apply_auth, map_http_status_error};
use crate::error::{DdmError, DdmResult};
use crate::io::PositionalFileWriter;
use crate::models::{AuthConfig, Segment, SegmentProgress, SegmentStatus};
use crate::throttle::{acquire_with_limiters, RateLimiter, SpeedTracker};
use chrono::Utc;
use reqwest::header::RANGE;
use reqwest::{Client, StatusCode};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Minimum remaining bytes required to split or steal a segment (256 KiB).
pub const MIN_SPLIT_SIZE: u64 = 256 * 1024;

/// Maximum concurrent connections allowed per download task.
pub const MAX_CONNECTIONS: u16 = 32;

#[derive(Debug, Clone)]
struct SegmentRuntime {
    id: Uuid,
    index: u32,
    start_byte: u64,
    end_byte: Option<u64>,
    claimed_bytes: u64,
    committed_bytes: u64,
    status: SegmentStatus,
    temp_path: PathBuf,
    speed_tracker: SpeedTracker,
}

#[derive(Debug)]
struct TableInner {
    task_id: Uuid,
    segments: Vec<SegmentRuntime>,
    next_index: u32,
}

/// Thread-safe shared segment table supporting dynamic work-stealing.
#[derive(Debug, Clone)]
pub struct SegmentTable {
    inner: Arc<Mutex<TableInner>>,
}

/// Assignment returned when a worker claims a pending segment or steals half of an active one.
#[derive(Debug, Clone)]
pub struct ClaimedWork {
    pub segment_id: Uuid,
    pub index: u32,
    pub start_byte: u64,
    pub current_pos: u64,
    pub end_byte: Option<u64>,
}

impl SegmentTable {
    /// Plans a fresh segment layout for a download task.
    pub fn plan_new(
        task_id: Uuid,
        total_size: Option<u64>,
        supports_range: bool,
        max_connections: u16,
        part_path: &Path,
    ) -> Self {
        let mut segments = Vec::new();
        let conns = max_connections.clamp(1, MAX_CONNECTIONS);

        match (supports_range, total_size) {
            (true, Some(0)) => {
                // Empty 0-byte file needs no network range transfer.
            }
            (true, Some(size)) if size >= MIN_SPLIT_SIZE && conns > 1 => {
                let count = (conns as u64).min((size / MIN_SPLIT_SIZE).max(1)).max(1) as u32;
                let chunk = size / count as u64;
                for i in 0..count {
                    let start = i as u64 * chunk;
                    let end = if i + 1 == count {
                        size - 1
                    } else {
                        (i as u64 + 1) * chunk - 1
                    };
                    segments.push(SegmentRuntime {
                        id: Uuid::new_v4(),
                        index: i,
                        start_byte: start,
                        end_byte: Some(end),
                        claimed_bytes: 0,
                        committed_bytes: 0,
                        status: SegmentStatus::Pending,
                        temp_path: part_path.to_path_buf(),
                        speed_tracker: SpeedTracker::new(),
                    });
                }
            }
            (_, maybe_size) => {
                let end_byte = maybe_size.and_then(|s| s.checked_sub(1));
                if maybe_size != Some(0) {
                    segments.push(SegmentRuntime {
                        id: Uuid::new_v4(),
                        index: 0,
                        start_byte: 0,
                        end_byte,
                        claimed_bytes: 0,
                        committed_bytes: 0,
                        status: SegmentStatus::Pending,
                        temp_path: part_path.to_path_buf(),
                        speed_tracker: SpeedTracker::new(),
                    });
                }
            }
        }

        let next_index = segments.len() as u32;
        Self {
            inner: Arc::new(Mutex::new(TableInner {
                task_id,
                segments,
                next_index,
            })),
        }
    }

    /// Reconstructs a [`SegmentTable`] from persisted SQLite [`Segment`] rows for resume.
    pub fn from_persisted(task_id: Uuid, persisted: Vec<Segment>, part_path: &Path) -> Self {
        let mut max_idx = 0u32;
        let mut segments = Vec::with_capacity(persisted.len());

        for seg in persisted {
            max_idx = max_idx.max(seg.index.saturating_add(1));
            let already_done = seg.status == SegmentStatus::Completed
                || seg
                    .end_byte
                    .map(|end| seg.start_byte.saturating_add(seg.downloaded_bytes) > end)
                    .unwrap_or(false);

            segments.push(SegmentRuntime {
                id: seg.id,
                index: seg.index,
                start_byte: seg.start_byte,
                end_byte: seg.end_byte,
                claimed_bytes: seg.downloaded_bytes,
                committed_bytes: seg.downloaded_bytes,
                status: if already_done {
                    SegmentStatus::Completed
                } else {
                    SegmentStatus::Pending
                },
                temp_path: if seg.temp_path.as_os_str().is_empty() {
                    part_path.to_path_buf()
                } else {
                    seg.temp_path
                },
                speed_tracker: SpeedTracker::new(),
            });
        }

        Self {
            inner: Arc::new(Mutex::new(TableInner {
                task_id,
                segments,
                next_index: max_idx,
            })),
        }
    }

    /// Returns the number of segments that are not yet completed.
    pub fn incomplete_count(&self) -> usize {
        let guard = self.inner.lock().expect("segment table mutex poisoned");
        guard
            .segments
            .iter()
            .filter(|s| s.status != SegmentStatus::Completed)
            .count()
    }

    /// Computes total remaining bytes across all incomplete segments (if known).
    pub fn remaining_bytes(&self) -> Option<u64> {
        let guard = self.inner.lock().expect("segment table mutex poisoned");
        let mut total = 0u64;
        for seg in &guard.segments {
            if seg.status == SegmentStatus::Completed {
                continue;
            }
            let end = seg.end_byte?;
            let pos = seg.start_byte.saturating_add(seg.claimed_bytes);
            total = total.saturating_add((end + 1).saturating_sub(pos));
        }
        Some(total)
    }

    /// Claims the next `Pending` segment, or steals the upper half of the largest
    /// active segment with `remaining >= MIN_SPLIT_SIZE`.
    pub fn claim_next_or_steal(&self, allow_steal: bool) -> Option<ClaimedWork> {
        let mut guard = self.inner.lock().expect("segment table mutex poisoned");

        // 1. Prefer any Pending segment first.
        for seg in &mut guard.segments {
            if seg.status == SegmentStatus::Pending {
                let current_pos = seg.start_byte.saturating_add(seg.claimed_bytes);
                if let Some(end) = seg.end_byte {
                    if current_pos > end {
                        seg.status = SegmentStatus::Completed;
                        continue;
                    }
                }
                seg.status = SegmentStatus::Active;
                seg.speed_tracker.reset();
                return Some(ClaimedWork {
                    segment_id: seg.id,
                    index: seg.index,
                    start_byte: seg.start_byte,
                    current_pos,
                    end_byte: seg.end_byte,
                });
            }
        }

        if !allow_steal {
            return None;
        }

        // 2. Scan active segments for the one with the largest remaining bytes >= MIN_SPLIT_SIZE.
        let mut best_idx: Option<usize> = None;
        let mut best_remaining: u64 = 0;
        for (idx, seg) in guard.segments.iter().enumerate() {
            if seg.status != SegmentStatus::Active {
                continue;
            }
            let Some(end) = seg.end_byte else {
                continue;
            };
            let claimed_pos = seg.start_byte.saturating_add(seg.claimed_bytes);
            let remaining = (end + 1).saturating_sub(claimed_pos);
            if remaining >= MIN_SPLIT_SIZE && remaining > best_remaining {
                best_remaining = remaining;
                best_idx = Some(idx);
            }
        }

        let donor_idx = best_idx?;
        let new_index = guard.next_index;
        guard.next_index = guard.next_index.saturating_add(1);

        let (split_point, old_end, temp_path) = {
            let donor = &mut guard.segments[donor_idx];
            let claimed_pos = donor.start_byte.saturating_add(donor.claimed_bytes);
            let old_end = donor.end_byte?;
            let remaining = (old_end + 1).saturating_sub(claimed_pos);
            let split_point = claimed_pos + remaining / 2;
            donor.end_byte = Some(split_point - 1);
            (split_point, old_end, donor.temp_path.clone())
        };

        let new_id = Uuid::new_v4();
        guard.segments.push(SegmentRuntime {
            id: new_id,
            index: new_index,
            start_byte: split_point,
            end_byte: Some(old_end),
            claimed_bytes: 0,
            committed_bytes: 0,
            status: SegmentStatus::Active,
            temp_path,
            speed_tracker: SpeedTracker::new(),
        });

        Some(ClaimedWork {
            segment_id: new_id,
            index: new_index,
            start_byte: split_point,
            current_pos: split_point,
            end_byte: Some(old_end),
        })
    }

    /// Reads current `(start_byte, claimed_bytes, committed_bytes, end_byte)` for a segment.
    fn get_bounds(&self, segment_id: Uuid) -> Option<(u64, u64, u64, Option<u64>)> {
        let guard = self.inner.lock().expect("segment table mutex poisoned");
        guard
            .segments
            .iter()
            .find(|s| s.id == segment_id)
            .map(|s| (s.start_byte, s.claimed_bytes, s.committed_bytes, s.end_byte))
    }

    /// Atomically reserves up to `chunk_len` bytes against the segment's current `end_byte`,
    /// returning `(write_offset, accepted_len, segment_now_complete)`.
    fn accept_chunk(&self, segment_id: Uuid, chunk_len: usize) -> (u64, usize, bool) {
        let mut guard = self.inner.lock().expect("segment table mutex poisoned");
        let Some(seg) = guard.segments.iter_mut().find(|s| s.id == segment_id) else {
            return (0, 0, true);
        };

        let claimed_pos = seg.start_byte.saturating_add(seg.claimed_bytes);
        let to_take = match seg.end_byte {
            Some(end) => {
                let remaining = (end + 1).saturating_sub(claimed_pos);
                chunk_len.min(remaining as usize)
            }
            None => chunk_len,
        };

        if to_take > 0 {
            seg.claimed_bytes = seg.claimed_bytes.saturating_add(to_take as u64);
            seg.speed_tracker.record(to_take as u64);
        }

        let done = seg
            .end_byte
            .map(|end| seg.start_byte.saturating_add(seg.claimed_bytes) > end)
            .unwrap_or(false);

        (claimed_pos, to_take, done)
    }

    fn record_flushed(&self, segment_id: Uuid, flushed: u64) {
        if flushed == 0 {
            return;
        }
        let mut guard = self.inner.lock().expect("segment table mutex poisoned");
        if let Some(seg) = guard.segments.iter_mut().find(|s| s.id == segment_id) {
            seg.committed_bytes = seg.committed_bytes.saturating_add(flushed);
        }
    }

    fn reset_claimed_to_committed(&self, segment_id: Uuid) {
        let mut guard = self.inner.lock().expect("segment table mutex poisoned");
        if let Some(seg) = guard.segments.iter_mut().find(|s| s.id == segment_id) {
            seg.claimed_bytes = seg.committed_bytes;
        }
    }

    fn set_status(&self, segment_id: Uuid, status: SegmentStatus) {
        let mut guard = self.inner.lock().expect("segment table mutex poisoned");
        if let Some(seg) = guard.segments.iter_mut().find(|s| s.id == segment_id) {
            seg.status = status;
        }
    }

    /// Marks all non-completed segments as `Paused` (used when pausing/shutting down).
    pub fn mark_incomplete_paused(&self) {
        let mut guard = self.inner.lock().expect("segment table mutex poisoned");
        for seg in &mut guard.segments {
            if seg.status != SegmentStatus::Completed {
                seg.claimed_bytes = seg.committed_bytes;
                seg.status = SegmentStatus::Paused;
            }
        }
    }

    /// Returns total committed bytes across all segments.
    pub fn total_committed_bytes(&self) -> u64 {
        let guard = self.inner.lock().expect("segment table mutex poisoned");
        guard.segments.iter().map(|s| s.committed_bytes).sum()
    }

    /// Returns total claimed (received) bytes across all segments.
    pub fn total_claimed_bytes(&self) -> u64 {
        let guard = self.inner.lock().expect("segment table mutex poisoned");
        guard.segments.iter().map(|s| s.claimed_bytes).sum()
    }

    /// Returns how many segments exist (including stolen ones).
    pub fn segment_count(&self) -> usize {
        self.inner
            .lock()
            .expect("segment table mutex poisoned")
            .segments
            .len()
    }

    /// Exports current segment states as SQLite [`Segment`] models using `committed_bytes`
    /// so persisted state never outpaces flushed bytes on disk.
    pub fn to_persisted_segments(&self) -> Vec<Segment> {
        let guard = self.inner.lock().expect("segment table mutex poisoned");
        let now = Utc::now();
        guard
            .segments
            .iter()
            .map(|s| Segment {
                id: s.id,
                task_id: guard.task_id,
                index: s.index,
                start_byte: s.start_byte,
                end_byte: s.end_byte,
                downloaded_bytes: s.committed_bytes,
                status: s.status,
                temp_path: s.temp_path.clone(),
                updated_at: now,
            })
            .collect()
    }

    /// Exports live [`SegmentProgress`] snapshots and active segment count for UI events.
    pub fn progress_snapshot(&self) -> (u16, Vec<SegmentProgress>) {
        let mut guard = self.inner.lock().expect("segment table mutex poisoned");
        let mut active_count = 0u16;
        let mut out = Vec::with_capacity(guard.segments.len());

        for seg in &mut guard.segments {
            if seg.status == SegmentStatus::Active {
                active_count = active_count.saturating_add(1);
            }
            let speed_bps = if seg.status == SegmentStatus::Active {
                seg.speed_tracker.speed_bps()
            } else {
                0
            };
            out.push(SegmentProgress {
                segment_id: seg.id,
                index: seg.index,
                start_byte: seg.start_byte,
                end_byte: seg.end_byte,
                downloaded_bytes: seg.claimed_bytes,
                speed_bps,
                status: seg.status,
            });
        }
        (active_count, out)
    }
}

/// Shared execution parameters passed to each segment worker.
#[derive(Clone)]
pub struct WorkerContext {
    pub client: Client,
    pub urls: Arc<Vec<String>>,
    pub auth: Option<AuthConfig>,
    pub supports_range: bool,
    pub table: SegmentTable,
    pub writer: PositionalFileWriter,
    pub global_limiter: Arc<RateLimiter>,
    pub task_limiter: Arc<RateLimiter>,
    pub total_downloaded_counter: Arc<AtomicU64>,
    pub max_retries: u32,
    pub retry_delay_secs: u64,
    pub cancel: CancellationToken,
}

/// Runs a segment worker loop: claims an initial segment, streams its bytes, and
/// steals work from active peers until no splittable work remains or cancelled.
pub async fn run_segment_worker(ctx: WorkerContext) -> DdmResult<()> {
    let mut url_cursor: usize = 0;

    loop {
        if ctx.cancel.is_cancelled() {
            return Err(DdmError::Cancelled);
        }

        let Some(work) = ctx.table.claim_next_or_steal(ctx.supports_range) else {
            return Ok(());
        };

        download_claimed_segment(&ctx, work, &mut url_cursor).await?;
    }
}

async fn download_claimed_segment(
    ctx: &WorkerContext,
    work: ClaimedWork,
    url_cursor: &mut usize,
) -> DdmResult<()> {
    let mut write_buf = ctx.writer.segment_buffer(work.current_pos);
    let mut attempt: u32 = 0;

    loop {
        if ctx.cancel.is_cancelled() {
            let flushed = write_buf.flush().await?;
            ctx.table.record_flushed(work.segment_id, flushed);
            ctx.table.reset_claimed_to_committed(work.segment_id);
            ctx.table.set_status(work.segment_id, SegmentStatus::Paused);
            return Err(DdmError::Cancelled);
        }

        let Some((start_byte, _claimed, committed, end_byte)) =
            ctx.table.get_bounds(work.segment_id)
        else {
            return Ok(());
        };
        let current_pos = start_byte.saturating_add(committed);

        if let Some(end) = end_byte {
            if current_pos > end {
                let flushed = write_buf.flush().await?;
                ctx.table.record_flushed(work.segment_id, flushed);
                ctx.table
                    .set_status(work.segment_id, SegmentStatus::Completed);
                return Ok(());
            }
        }

        // Ensure buffer offset matches committed position if starting or retrying.
        if write_buf.buffered_len() == 0 {
            write_buf.discard(current_pos);
        }

        let url = &ctx.urls[*url_cursor % ctx.urls.len()];
        let mut req = ctx.client.get(url);
        req = apply_auth(req, ctx.auth.as_ref());

        if ctx.supports_range {
            if let Some(end) = end_byte {
                req = req.header(RANGE, format!("bytes={current_pos}-{end}"));
            } else if current_pos > 0 {
                req = req.header(RANGE, format!("bytes={current_pos}-"));
            }
        }

        let send_result = tokio::select! {
            biased;
            _ = ctx.cancel.cancelled() => {
                let flushed = write_buf.flush().await?;
                ctx.table.record_flushed(work.segment_id, flushed);
                ctx.table.reset_claimed_to_committed(work.segment_id);
                ctx.table.set_status(work.segment_id, SegmentStatus::Paused);
                return Err(DdmError::Cancelled);
            }
            res = req.send() => res,
        };

        let mut resp = match send_result {
            Ok(r) => r,
            Err(e) => {
                let err = DdmError::Network(e);
                if should_retry_or_failover(&err, attempt, ctx, url_cursor).await? {
                    attempt += 1;
                    continue;
                }
                ctx.table.set_status(work.segment_id, SegmentStatus::Failed);
                return Err(err);
            }
        };

        let status = resp.status();
        if !status.is_success() {
            let err = map_http_status_error(status);
            if is_non_retryable_client_status(status) {
                // Try switching to an alternate mirror once per mirror before failing fast.
                if ctx.urls.len() > 1 && (attempt as usize) + 1 < ctx.urls.len() {
                    *url_cursor = (*url_cursor + 1) % ctx.urls.len();
                    attempt += 1;
                    continue;
                }
                ctx.table.set_status(work.segment_id, SegmentStatus::Failed);
                return Err(err);
            }
            if should_retry_or_failover(&err, attempt, ctx, url_cursor).await? {
                attempt += 1;
                continue;
            }
            ctx.table.set_status(work.segment_id, SegmentStatus::Failed);
            return Err(err);
        }

        if ctx.supports_range && current_pos > 0 && status == StatusCode::OK {
            let err = DdmError::HttpStatus {
                status: 200,
                message: "server ignored Range header for resumed segment".to_string(),
            };
            ctx.table.set_status(work.segment_id, SegmentStatus::Failed);
            return Err(err);
        }

        // Stream response body chunks.
        let mut stream_err: Option<DdmError> = None;
        let mut finished_segment = false;

        loop {
            let next_chunk = tokio::select! {
                biased;
                _ = ctx.cancel.cancelled() => {
                    let flushed = write_buf.flush().await?;
                    ctx.table.record_flushed(work.segment_id, flushed);
                    ctx.table.reset_claimed_to_committed(work.segment_id);
                    ctx.table.set_status(work.segment_id, SegmentStatus::Paused);
                    return Err(DdmError::Cancelled);
                }
                chunk = resp.chunk() => chunk,
            };

            match next_chunk {
                Ok(Some(chunk)) => {
                    if chunk.is_empty() {
                        continue;
                    }

                    if let Err(e) = acquire_with_limiters(
                        &ctx.global_limiter,
                        Some(&ctx.task_limiter),
                        chunk.len(),
                        &ctx.cancel,
                    )
                    .await
                    {
                        let flushed = write_buf.flush().await?;
                        ctx.table.record_flushed(work.segment_id, flushed);
                        ctx.table.reset_claimed_to_committed(work.segment_id);
                        ctx.table.set_status(work.segment_id, SegmentStatus::Paused);
                        return Err(e);
                    }

                    // Determine how many bytes of this chunk still fall inside our (possibly shrunk) end_byte.
                    let (write_offset, to_take, done_now) =
                        ctx.table.accept_chunk(work.segment_id, chunk.len());

                    if to_take > 0 {
                        ctx.total_downloaded_counter
                            .fetch_add(to_take as u64, Ordering::Relaxed);

                        let flushed = write_buf.write(write_offset, &chunk[..to_take]).await?;
                        ctx.table.record_flushed(work.segment_id, flushed);
                    }

                    if done_now {
                        let flushed = write_buf.flush().await?;
                        ctx.table.record_flushed(work.segment_id, flushed);
                        ctx.table
                            .set_status(work.segment_id, SegmentStatus::Completed);
                        finished_segment = true;
                        break;
                    }
                }
                Ok(None) => {
                    let flushed = write_buf.flush().await?;
                    ctx.table.record_flushed(work.segment_id, flushed);

                    let Some((seg_start, _claimed, seg_committed, seg_end)) =
                        ctx.table.get_bounds(work.segment_id)
                    else {
                        finished_segment = true;
                        break;
                    };

                    match seg_end {
                        None => {
                            ctx.table
                                .set_status(work.segment_id, SegmentStatus::Completed);
                            finished_segment = true;
                        }
                        Some(end) if seg_start.saturating_add(seg_committed) > end => {
                            ctx.table
                                .set_status(work.segment_id, SegmentStatus::Completed);
                            finished_segment = true;
                        }
                        Some(_) => {
                            stream_err = Some(DdmError::Io(std::io::Error::new(
                                std::io::ErrorKind::UnexpectedEof,
                                "remote stream ended before segment end_byte",
                            )));
                        }
                    }
                    break;
                }
                Err(e) => {
                    // Flush any already-accepted bytes before retrying so we don't lose progress.
                    if let Ok(flushed) = write_buf.flush().await {
                        ctx.table.record_flushed(work.segment_id, flushed);
                    }
                    ctx.table.reset_claimed_to_committed(work.segment_id);
                    stream_err = Some(DdmError::Network(e));
                    break;
                }
            }
        }

        if finished_segment {
            return Ok(());
        }

        if let Some(err) = stream_err {
            if should_retry_or_failover(&err, attempt, ctx, url_cursor).await? {
                attempt += 1;
                continue;
            }
            ctx.table.set_status(work.segment_id, SegmentStatus::Failed);
            return Err(err);
        }
    }
}

fn is_non_retryable_client_status(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::UNAUTHORIZED
            | StatusCode::PROXY_AUTHENTICATION_REQUIRED
            | StatusCode::FORBIDDEN
            | StatusCode::NOT_FOUND
            | StatusCode::GONE
            | StatusCode::BAD_REQUEST
    )
}

async fn should_retry_or_failover(
    _err: &DdmError,
    attempt: u32,
    ctx: &WorkerContext,
    url_cursor: &mut usize,
) -> DdmResult<bool> {
    if attempt >= ctx.max_retries {
        return Ok(false);
    }

    if ctx.urls.len() > 1 {
        *url_cursor = (*url_cursor + 1) % ctx.urls.len();
    }

    let base_ms = if ctx.retry_delay_secs == 0 {
        50u64
    } else {
        ctx.retry_delay_secs.saturating_mul(1000)
    };
    let shift = attempt.min(5);
    let backoff = Duration::from_millis(base_ms.saturating_mul(1u64 << shift).min(30_000));

    tokio::select! {
        biased;
        _ = ctx.cancel.cancelled() => Err(DdmError::Cancelled),
        _ = tokio::time::sleep(backoff) => Ok(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_table_splits_and_steals_largest_remaining() {
        let task_id = Uuid::new_v4();
        let part = PathBuf::from("/tmp/test.bin.ddmpart");
        let table = SegmentTable::plan_new(task_id, Some(2 * 1024 * 1024), true, 4, &part);
        assert_eq!(table.segment_count(), 4);

        let w1 = table.claim_next_or_steal(true).unwrap();
        assert_eq!(w1.start_byte, 0);
        assert_eq!(w1.end_byte, Some(512 * 1024 - 1));

        let w2 = table.claim_next_or_steal(true).unwrap();
        let w3 = table.claim_next_or_steal(true).unwrap();
        let w4 = table.claim_next_or_steal(true).unwrap();
        assert_eq!(w2.index, 1);
        assert_eq!(w3.index, 2);
        assert_eq!(w4.index, 3);

        // Complete w2 immediately and verify it steals half of an active segment
        table.set_status(w2.segment_id, SegmentStatus::Completed);
        let stolen = table.claim_next_or_steal(true).unwrap();
        assert_eq!(stolen.index, 4);
        assert_eq!(table.segment_count(), 5);
        assert!(stolen.end_byte.unwrap() > stolen.start_byte);

        // Verify no gaps or overlaps across all segments
        let mut ranges: Vec<(u64, u64)> = table
            .to_persisted_segments()
            .into_iter()
            .map(|s| (s.start_byte, s.end_byte.unwrap()))
            .collect();
        ranges.sort_by_key(|r| r.0);
        assert_eq!(ranges[0].0, 0);
        for pair in ranges.windows(2) {
            assert_eq!(pair[0].1 + 1, pair[1].0);
        }
        assert_eq!(ranges.last().unwrap().1, 2 * 1024 * 1024 - 1);
    }
}
