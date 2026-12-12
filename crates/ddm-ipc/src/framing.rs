//! 4-byte little-endian length-prefixed JSON framing (Chrome Native Messaging compatible).

use crate::error::{IpcError, IpcResult};
use crate::types::MAX_FRAME_SIZE;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::io::{Read, Write};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Writes a 4-byte little-endian length-prefixed payload asynchronously.
pub async fn write_frame<W: AsyncWrite + Unpin>(writer: &mut W, payload: &[u8]) -> IpcResult<()> {
    if payload.len() > MAX_FRAME_SIZE {
        return Err(IpcError::FrameTooLarge {
            size: payload.len(),
            max: MAX_FRAME_SIZE,
        });
    }
    let len_bytes = (payload.len() as u32).to_le_bytes();
    writer.write_all(&len_bytes).await?;
    writer.write_all(payload).await?;
    writer.flush().await?;
    Ok(())
}

/// Reads a 4-byte little-endian length-prefixed payload asynchronously.
///
/// Returns `Ok(None)` if the stream hits EOF cleanly at a frame boundary.
pub async fn read_frame<R: AsyncRead + Unpin>(reader: &mut R) -> IpcResult<Option<Vec<u8>>> {
    let mut len_buf = [0u8; 4];
    let mut read_so_far = 0usize;
    while read_so_far < 4 {
        let n = reader.read(&mut len_buf[read_so_far..]).await?;
        if n == 0 {
            if read_so_far == 0 {
                return Ok(None);
            }
            return Err(IpcError::UnexpectedEof);
        }
        read_so_far += n;
    }

    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_FRAME_SIZE {
        return Err(IpcError::FrameTooLarge {
            size: len,
            max: MAX_FRAME_SIZE,
        });
    }

    let mut payload = vec![0u8; len];
    if let Err(err) = reader.read_exact(&mut payload).await {
        if err.kind() == std::io::ErrorKind::UnexpectedEof {
            return Err(IpcError::UnexpectedEof);
        }
        return Err(err.into());
    }

    Ok(Some(payload))
}

/// Serializes `value` as JSON and writes it as a 4-byte LE framed message.
pub async fn write_json_frame<W: AsyncWrite + Unpin, T: Serialize>(
    writer: &mut W,
    value: &T,
) -> IpcResult<()> {
    let json = serde_json::to_vec(value)?;
    write_frame(writer, &json).await
}

/// Reads a 4-byte LE framed JSON message and deserializes it into `T`.
pub async fn read_json_frame<R: AsyncRead + Unpin, T: DeserializeOwned>(
    reader: &mut R,
) -> IpcResult<Option<T>> {
    match read_frame(reader).await? {
        Some(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        None => Ok(None),
    }
}

/// Writes a 4-byte little-endian length-prefixed payload synchronously.
pub fn write_frame_sync<W: Write>(writer: &mut W, payload: &[u8]) -> IpcResult<()> {
    if payload.len() > MAX_FRAME_SIZE {
        return Err(IpcError::FrameTooLarge {
            size: payload.len(),
            max: MAX_FRAME_SIZE,
        });
    }
    let len_bytes = (payload.len() as u32).to_le_bytes();
    writer.write_all(&len_bytes)?;
    writer.write_all(payload)?;
    writer.flush()?;
    Ok(())
}

/// Reads a 4-byte little-endian length-prefixed payload synchronously.
///
/// Returns `Ok(None)` if the stream hits EOF cleanly at a frame boundary.
pub fn read_frame_sync<R: Read>(reader: &mut R) -> IpcResult<Option<Vec<u8>>> {
    let mut len_buf = [0u8; 4];
    let mut read_so_far = 0usize;
    while read_so_far < 4 {
        let n = reader.read(&mut len_buf[read_so_far..])?;
        if n == 0 {
            if read_so_far == 0 {
                return Ok(None);
            }
            return Err(IpcError::UnexpectedEof);
        }
        read_so_far += n;
    }

    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_FRAME_SIZE {
        return Err(IpcError::FrameTooLarge {
            size: len,
            max: MAX_FRAME_SIZE,
        });
    }

    let mut payload = vec![0u8; len];
    if let Err(err) = reader.read_exact(&mut payload) {
        if err.kind() == std::io::ErrorKind::UnexpectedEof {
            return Err(IpcError::UnexpectedEof);
        }
        return Err(err.into());
    }

    Ok(Some(payload))
}

/// Serializes `value` as JSON and writes it synchronously as a 4-byte LE framed message.
pub fn write_json_frame_sync<W: Write, T: Serialize>(writer: &mut W, value: &T) -> IpcResult<()> {
    let json = serde_json::to_vec(value)?;
    write_frame_sync(writer, &json)
}

/// Reads a 4-byte LE framed JSON message synchronously and deserializes it into `T`.
pub fn read_json_frame_sync<R: Read, T: DeserializeOwned>(
    reader: &mut R,
) -> IpcResult<Option<T>> {
    match read_frame_sync(reader)? {
        Some(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        None => Ok(None),
    }
}
