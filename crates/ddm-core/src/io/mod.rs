//! Disk I/O, direct positional writing, duplicate naming, and checksums.

pub mod checksum;
pub mod positional;

pub use checksum::{compute_checksum, verify_checksum};
pub use positional::{
    resolve_destination_path, FinalizeOutcome, PositionalFileWriter, ResolvedDestination,
    SegmentWriteBuffer, DEFAULT_WRITE_BUFFER_BYTES,
};
