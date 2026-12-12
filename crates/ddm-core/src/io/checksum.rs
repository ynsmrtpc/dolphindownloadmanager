//! Streaming cryptographic checksum calculation and verification.

use crate::error::{DdmError, DdmResult};
use crate::models::ChecksumAlgo;
use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

const CHUNK_SIZE: usize = 64 * 1024;

/// Computes the lowercase hex digest of `path` using `algo` in a streaming fashion.
pub async fn compute_checksum(path: &Path, algo: ChecksumAlgo) -> DdmResult<String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || compute_checksum_sync(&path, algo))
        .await
        .map_err(|e| DdmError::Internal(format!("checksum task panicked: {e}")))?
}

/// Computes the lowercase hex digest of `path`, returning `Ok(actual)` on match
/// or [`DdmError::ChecksumMismatch`] on mismatch.
pub async fn verify_checksum(
    path: &Path,
    algo: ChecksumAlgo,
    expected_hex: &str,
) -> DdmResult<String> {
    let expected_normalized = expected_hex.trim().to_ascii_lowercase();
    let actual = compute_checksum(path, algo).await?;
    if actual != expected_normalized {
        return Err(DdmError::ChecksumMismatch {
            algo: algo_name(algo).to_string(),
            expected: expected_normalized,
            actual,
        });
    }
    Ok(actual)
}

fn algo_name(algo: ChecksumAlgo) -> &'static str {
    match algo {
        ChecksumAlgo::Md5 => "md5",
        ChecksumAlgo::Sha1 => "sha1",
        ChecksumAlgo::Sha256 => "sha256",
    }
}

fn compute_checksum_sync(path: &Path, algo: ChecksumAlgo) -> DdmResult<String> {
    let mut file = std::fs::File::open(path)?;
    let mut buf = vec![0u8; CHUNK_SIZE];

    match algo {
        ChecksumAlgo::Md5 => {
            let mut hasher = Md5::new();
            hash_reader(&mut file, &mut buf, &mut hasher)?;
            Ok(hex::encode(hasher.finalize()))
        }
        ChecksumAlgo::Sha1 => {
            let mut hasher = Sha1::new();
            hash_reader(&mut file, &mut buf, &mut hasher)?;
            Ok(hex::encode(hasher.finalize()))
        }
        ChecksumAlgo::Sha256 => {
            let mut hasher = Sha256::new();
            hash_reader(&mut file, &mut buf, &mut hasher)?;
            Ok(hex::encode(hasher.finalize()))
        }
    }
}

fn hash_reader<D: Digest>(
    reader: &mut impl Read,
    buf: &mut [u8],
    hasher: &mut D,
) -> DdmResult<()> {
    loop {
        let n = reader.read(buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[tokio::test]
    async fn computes_and_verifies_all_algorithms() {
        let dir = std::env::temp_dir().join(format!("ddm_chk_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join("sample.bin");
        {
            let mut f = std::fs::File::create(&file_path).unwrap();
            f.write_all(b"dolphin download manager").unwrap();
        }

        let sha256 = compute_checksum(&file_path, ChecksumAlgo::Sha256)
            .await
            .unwrap();
        let sha1 = compute_checksum(&file_path, ChecksumAlgo::Sha1)
            .await
            .unwrap();
        let md5 = compute_checksum(&file_path, ChecksumAlgo::Md5)
            .await
            .unwrap();

        assert_eq!(sha256.len(), 64);
        assert_eq!(sha1.len(), 40);
        assert_eq!(md5.len(), 32);

        verify_checksum(&file_path, ChecksumAlgo::Sha256, &sha256.to_uppercase())
            .await
            .unwrap();

        let err = verify_checksum(&file_path, ChecksumAlgo::Sha256, "0000")
            .await
            .unwrap_err();
        assert!(matches!(err, DdmError::ChecksumMismatch { .. }));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
