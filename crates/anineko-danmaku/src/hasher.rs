//! Dandanplay 16 MiB MD5 file hasher for anime episode fingerprinting.

use std::fmt::Write as _;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use md5::{Digest, Md5};

use crate::{DanmakuError, DanmakuMatchQuery};

/// Exact byte prefix hashed by Dandanplay `/api/v2/match`: first 16 MiB (`16_777_216` bytes).
pub const DANDANPLAY_HASH_LIMIT_BYTES: u64 = 16 * 1024 * 1024;

/// Computes lowercase hexadecimal MD5 digest over an in-memory byte slice.
#[must_use]
pub fn compute_md5_hex(bytes: &[u8]) -> String {
    format_md5_digest(&Md5::digest(bytes))
}

/// Computes the Dandanplay 16 MiB file hash (MD5 of the first 16 MiB of `path`)
/// without loading the entire file into memory.
pub fn compute_dandanplay_hash(path: impl AsRef<Path>) -> Result<String, DanmakuError> {
    let file = File::open(path.as_ref())?;
    compute_dandanplay_hash_from_reader(file)
}

/// Streams at most [`DANDANPLAY_HASH_LIMIT_BYTES`] from `reader` and returns the lowercase MD5 hex.
pub fn compute_dandanplay_hash_from_reader<R: Read>(reader: R) -> Result<String, DanmakuError> {
    let mut limited = reader.take(DANDANPLAY_HASH_LIMIT_BYTES);
    let mut hasher = Md5::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = limited.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format_md5_digest(&hasher.finalize()))
}

/// Local media file fingerprint ready to query Dandanplay `/api/v2/match`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFingerprint {
    pub file_name: String,
    pub file_size_bytes: u64,
    pub head_16mb_md5: String,
}

impl FileFingerprint {
    /// Computes the filename, total byte size, and first-16-MiB MD5 of a local media file.
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self, DanmakuError> {
        let path = path.as_ref();
        let meta = std::fs::metadata(path)?;
        let head_16mb_md5 = compute_dandanplay_hash(path)?;
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_string();
        Ok(Self {
            file_name,
            file_size_bytes: meta.len(),
            head_16mb_md5,
        })
    }

    #[must_use]
    pub fn into_match_query(
        self,
        subject_id: Option<u64>,
        episode: Option<f32>,
    ) -> DanmakuMatchQuery {
        DanmakuMatchQuery {
            file_name: self.file_name,
            file_size_bytes: Some(self.file_size_bytes),
            head_16mb_md5: Some(self.head_16mb_md5),
            subject_id,
            episode,
        }
    }
}

fn format_md5_digest(digest: &[u8]) -> String {
    let mut out = String::with_capacity(32);
    for byte in digest {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}
