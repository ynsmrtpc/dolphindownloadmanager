//! Zero-merge direct positional disk I/O with per-segment write buffering and atomic finalization.

use crate::error::{DdmError, DdmResult};
use crate::models::DuplicatePolicy;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Default per-segment write buffer flush threshold (256 KiB).
pub const DEFAULT_WRITE_BUFFER_BYTES: usize = 256 * 1024;

/// Result of resolving a target destination path under a [`DuplicatePolicy`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedDestination {
    /// Proceed with writing/renaming to this path.
    Write(PathBuf),
    /// Existing file should be preserved and the download skipped.
    Skip(PathBuf),
}

/// Outcome of finalizing a `.ddmpart` file into its destination path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinalizeOutcome {
    /// File was atomically finalized at the returned path.
    Finalized(PathBuf),
    /// Target already existed under [`DuplicatePolicy::Skip`]; temp file removed.
    Skipped(PathBuf),
}

impl FinalizeOutcome {
    /// Returns the destination path regardless of whether it was finalized or skipped.
    pub fn path(&self) -> &Path {
        match self {
            Self::Finalized(p) | Self::Skipped(p) => p,
        }
    }
}

/// Concurrent direct-offset writer targeting a `<filename>.ddmpart` backing file.
#[derive(Debug, Clone)]
pub struct PositionalFileWriter {
    file: Arc<File>,
    part_path: PathBuf,
    total_size: Option<u64>,
    flush_threshold: usize,
}

impl PositionalFileWriter {
    /// Returns the canonical `<filename>.ddmpart` path inside `destination_dir`.
    pub fn part_path_for(destination_dir: &Path, filename: &str) -> PathBuf {
        destination_dir.join(format!("{filename}.ddmpart"))
    }

    /// Opens or creates `part_path`, preallocating `total_size` bytes when known.
    pub async fn open(part_path: PathBuf, total_size: Option<u64>) -> DdmResult<Self> {
        Self::open_with_buffer(part_path, total_size, DEFAULT_WRITE_BUFFER_BYTES).await
    }

    /// Opens or creates `part_path` with a custom per-segment write buffer threshold.
    pub async fn open_with_buffer(
        part_path: PathBuf,
        total_size: Option<u64>,
        flush_threshold: usize,
    ) -> DdmResult<Self> {
        let path_clone = part_path.clone();
        let file = tokio::task::spawn_blocking(move || -> DdmResult<File> {
            if let Some(parent) = path_clone.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            let f = OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(&path_clone)?;
            if let Some(size) = total_size {
                let current_len = f.metadata()?.len();
                if current_len != size {
                    f.set_len(size)?;
                }
            }
            Ok(f)
        })
        .await
        .map_err(|e| DdmError::Internal(format!("open positional file panicked: {e}")))??;

        Ok(Self {
            file: Arc::new(file),
            part_path,
            total_size,
            flush_threshold: flush_threshold.max(4096),
        })
    }

    /// Creates a new per-segment buffered writer starting at `start_offset`.
    pub fn segment_buffer(&self, start_offset: u64) -> SegmentWriteBuffer {
        SegmentWriteBuffer::new(self.clone(), start_offset, self.flush_threshold)
    }

    /// Returns the path to the `.ddmpart` file.
    pub fn part_path(&self) -> &Path {
        &self.part_path
    }

    /// Returns the expected preallocated size, if known.
    pub fn total_size(&self) -> Option<u64> {
        self.total_size
    }

    /// Writes `data` directly at byte `offset` without moving a shared file cursor.
    pub async fn write_at(&self, offset: u64, data: &[u8]) -> DdmResult<()> {
        if data.is_empty() {
            return Ok(());
        }
        let file = Arc::clone(&self.file);
        let owned = data.to_vec();
        tokio::task::spawn_blocking(move || write_all_at_platform(&file, &owned, offset))
            .await
            .map_err(|e| DdmError::Internal(format!("positional write panicked: {e}")))?
    }

    /// Truncates or extends the underlying `.ddmpart` file to `len` bytes.
    pub async fn set_len(&self, len: u64) -> DdmResult<()> {
        let file = Arc::clone(&self.file);
        tokio::task::spawn_blocking(move || -> DdmResult<()> {
            file.set_len(len)?;
            Ok(())
        })
        .await
        .map_err(|e| DdmError::Internal(format!("set_len panicked: {e}")))?
    }

    /// Flushes OS buffers to disk.
    pub async fn sync_all(&self) -> DdmResult<()> {
        let file = Arc::clone(&self.file);
        tokio::task::spawn_blocking(move || -> DdmResult<()> {
            file.sync_all()?;
            Ok(())
        })
        .await
        .map_err(|e| DdmError::Internal(format!("sync_all panicked: {e}")))?
    }

    /// Atomically finalizes the `.ddmpart` file into `destination_dir/filename`
    /// according to `policy`.
    pub async fn finalize(
        self,
        destination_dir: &Path,
        filename: &str,
        policy: DuplicatePolicy,
    ) -> DdmResult<FinalizeOutcome> {
        self.sync_all().await?;
        let part_path = self.part_path.clone();
        drop(self);

        let dest_dir = destination_dir.to_path_buf();
        let name = filename.to_string();
        tokio::task::spawn_blocking(move || finalize_sync(&part_path, &dest_dir, &name, policy))
            .await
            .map_err(|e| DdmError::Internal(format!("finalize panicked: {e}")))?
    }
}

/// Per-segment in-memory write buffer that flushes to [`PositionalFileWriter`]
/// once the configured threshold (default 256 KiB) is reached.
#[derive(Debug)]
pub struct SegmentWriteBuffer {
    writer: PositionalFileWriter,
    base_offset: u64,
    buf: Vec<u8>,
    flush_threshold: usize,
}

impl SegmentWriteBuffer {
    fn new(writer: PositionalFileWriter, start_offset: u64, flush_threshold: usize) -> Self {
        Self {
            writer,
            base_offset: start_offset,
            buf: Vec::with_capacity(flush_threshold.min(DEFAULT_WRITE_BUFFER_BYTES)),
            flush_threshold,
        }
    }

    /// Appends `data` at `offset`, flushing automatically if the offset jumps or
    /// the buffer reaches `flush_threshold`. Returns the number of bytes flushed to disk.
    pub async fn write(&mut self, offset: u64, data: &[u8]) -> DdmResult<u64> {
        if data.is_empty() {
            return Ok(0);
        }

        let mut flushed_bytes = 0u64;
        if self.buf.is_empty() {
            self.base_offset = offset;
        } else if offset != self.base_offset + self.buf.len() as u64 {
            flushed_bytes += self.flush().await?;
            self.base_offset = offset;
        }

        self.buf.extend_from_slice(data);
        if self.buf.len() >= self.flush_threshold {
            flushed_bytes += self.flush().await?;
        }
        Ok(flushed_bytes)
    }

    /// Flushes any buffered bytes to disk and returns how many bytes were written.
    pub async fn flush(&mut self) -> DdmResult<u64> {
        if self.buf.is_empty() {
            return Ok(0);
        }
        let len = self.buf.len() as u64;
        let offset = self.base_offset;
        let data = std::mem::take(&mut self.buf);
        self.writer.write_at(offset, &data).await?;
        self.base_offset += len;
        Ok(len)
    }

    /// Discards buffered unwritten bytes without writing them to disk (e.g., on stream retry).
    pub fn discard(&mut self, new_offset: u64) {
        self.buf.clear();
        self.base_offset = new_offset;
    }

    /// Returns the number of buffered (not yet flushed) bytes.
    pub fn buffered_len(&self) -> usize {
        self.buf.len()
    }
}

/// Resolves the target destination path for `filename` inside `destination_dir`
/// according to `policy`.
pub fn resolve_destination_path(
    destination_dir: &Path,
    filename: &str,
    policy: DuplicatePolicy,
) -> DdmResult<ResolvedDestination> {
    let candidate = destination_dir.join(filename);
    if !candidate.exists() {
        return Ok(ResolvedDestination::Write(candidate));
    }

    match policy {
        DuplicatePolicy::Overwrite => Ok(ResolvedDestination::Write(candidate)),
        DuplicatePolicy::Skip => Ok(ResolvedDestination::Skip(candidate)),
        DuplicatePolicy::Prompt => Err(DdmError::AlreadyExists {
            entity: "file",
            id: candidate.display().to_string(),
        }),
        DuplicatePolicy::AutoRename => {
            let (stem, ext) = split_stem_and_ext(filename);
            let mut counter = 1u32;
            loop {
                let next_name = match ext {
                    Some(e) if !e.is_empty() => format!("{stem} ({counter}).{e}"),
                    _ => format!("{stem} ({counter})"),
                };
                let path = destination_dir.join(next_name);
                if !path.exists() {
                    return Ok(ResolvedDestination::Write(path));
                }
                counter = counter.checked_add(1).ok_or_else(|| {
                    DdmError::Internal("exhausted auto-rename filename counters".to_string())
                })?;
            }
        }
    }
}

fn split_stem_and_ext(filename: &str) -> (&str, Option<&str>) {
    let path = Path::new(filename);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);
    let ext = path.extension().and_then(|e| e.to_str());
    (stem, ext)
}

fn finalize_sync(
    part_path: &Path,
    destination_dir: &Path,
    filename: &str,
    policy: DuplicatePolicy,
) -> DdmResult<FinalizeOutcome> {
    std::fs::create_dir_all(destination_dir)?;
    match resolve_destination_path(destination_dir, filename, policy)? {
        ResolvedDestination::Skip(existing) => {
            if part_path.exists() {
                let _ = std::fs::remove_file(part_path);
            }
            Ok(FinalizeOutcome::Skipped(existing))
        }
        ResolvedDestination::Write(target) => {
            #[cfg(windows)]
            if policy == DuplicatePolicy::Overwrite && target.exists() {
                std::fs::remove_file(&target)?;
            }
            std::fs::rename(part_path, &target)?;
            Ok(FinalizeOutcome::Finalized(target))
        }
    }
}

#[cfg(unix)]
fn write_all_at_platform(file: &File, data: &[u8], offset: u64) -> DdmResult<()> {
    use std::os::unix::fs::FileExt;
    file.write_all_at(data, offset)?;
    Ok(())
}

#[cfg(windows)]
fn write_all_at_platform(file: &File, mut data: &[u8], mut offset: u64) -> DdmResult<()> {
    use std::os::windows::fs::FileExt;
    while !data.is_empty() {
        let written = file.seek_write(data, offset)?;
        if written == 0 {
            return Err(DdmError::Io(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "failed to write whole buffer via seek_write",
            )));
        }
        data = &data[written..];
        offset += written as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn concurrent_positional_writes_and_finalize_policies() {
        let dir = std::env::temp_dir().join(format!("ddm_io_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let part_path = PositionalFileWriter::part_path_for(&dir, "test.bin");
        let writer = PositionalFileWriter::open_with_buffer(part_path.clone(), Some(10_000), 4096)
            .await
            .unwrap();

        let mut buf1 = writer.segment_buffer(0);
        let mut buf2 = writer.segment_buffer(5_000);

        let left = vec![0xAAu8; 5_000];
        let right = vec![0xBBu8; 5_000];

        buf2.write(5_000, &right).await.unwrap();
        buf1.write(0, &left).await.unwrap();
        buf1.flush().await.unwrap();
        buf2.flush().await.unwrap();
        drop(buf1);
        drop(buf2);

        let outcome = writer
            .finalize(&dir, "test.bin", DuplicatePolicy::AutoRename)
            .await
            .unwrap();
        assert_eq!(outcome, FinalizeOutcome::Finalized(dir.join("test.bin")));

        let bytes = std::fs::read(dir.join("test.bin")).unwrap();
        assert_eq!(bytes.len(), 10_000);
        assert!(bytes[..5_000].iter().all(|&b| b == 0xAA));
        assert!(bytes[5_000..].iter().all(|&b| b == 0xBB));

        // Second file with AutoRename -> test (1).bin
        let part2 = PositionalFileWriter::part_path_for(&dir, "test.bin");
        let writer2 = PositionalFileWriter::open(part2, Some(4)).await.unwrap();
        writer2.write_at(0, b"1234").await.unwrap();
        let outcome2 = writer2
            .finalize(&dir, "test.bin", DuplicatePolicy::AutoRename)
            .await
            .unwrap();
        assert_eq!(
            outcome2,
            FinalizeOutcome::Finalized(dir.join("test (1).bin"))
        );

        // Prompt fails when existing
        let part3 = PositionalFileWriter::part_path_for(&dir, "test.bin");
        let writer3 = PositionalFileWriter::open(part3, Some(4)).await.unwrap();
        let err = writer3
            .finalize(&dir, "test.bin", DuplicatePolicy::Prompt)
            .await
            .unwrap_err();
        assert!(matches!(err, DdmError::AlreadyExists { .. }));

        // Skip preserves existing file
        let part4 = PositionalFileWriter::part_path_for(&dir, "test.bin");
        let writer4 = PositionalFileWriter::open(part4.clone(), Some(4))
            .await
            .unwrap();
        writer4.write_at(0, b"XXXX").await.unwrap();
        let outcome4 = writer4
            .finalize(&dir, "test.bin", DuplicatePolicy::Skip)
            .await
            .unwrap();
        assert_eq!(outcome4, FinalizeOutcome::Skipped(dir.join("test.bin")));
        assert!(!part4.exists());
        assert_eq!(std::fs::read(dir.join("test.bin")).unwrap().len(), 10_000);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
