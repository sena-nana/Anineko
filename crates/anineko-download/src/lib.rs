//! Pure-Rust download engine (`librqbit` + HTTP/HLS), local HTTP Range streaming bridge,
//! dual-domain storage policy, and Windows NTFS hardlink archiving.

use anineko_core::{DownloadId, DownloadTaskSnapshot, FilePriority, StorageIntent};
use std::path::PathBuf;
use thiserror::Error;

/// Errors produced by the download manager or its engine adapters.
#[derive(Debug, Error)]
pub enum DownloadError {
    #[error("download task not found: {0}")]
    NotFound(DownloadId),
    #[error("invalid download URI: {0}")]
    InvalidUri(String),
    #[error("engine error: {0}")]
    Engine(String),
    #[error("filesystem error: {0}")]
    Io(#[from] std::io::Error),
}

/// Request payload for enqueuing a new BitTorrent, HTTP, or HLS download.
#[derive(Debug, Clone, PartialEq)]
pub struct AddDownloadRequest {
    pub uri: String,
    pub save_dir: PathBuf,
    pub intent: StorageIntent,
    pub subject_id: Option<u64>,
    pub episode_number: Option<f32>,
    pub start_paused: bool,
}

/// Engine-agnostic BitTorrent backend boundary isolating `librqbit` (and future adapters).
pub trait TorrentEngine: Send + Sync {
    fn backend_name(&self) -> &'static str;
    fn list_snapshots(&self) -> Vec<DownloadTaskSnapshot>;
    fn pause(&self, id: &DownloadId) -> Result<(), DownloadError>;
    fn resume(&self, id: &DownloadId) -> Result<(), DownloadError>;
    fn remove(&self, id: &DownloadId, delete_files: bool) -> Result<(), DownloadError>;
    fn set_file_priority(
        &self,
        id: &DownloadId,
        file_index: usize,
        priority: FilePriority,
    ) -> Result<(), DownloadError>;
}

/// Verifies `librqbit` linkage and exposes the pure-Rust engine identifier.
#[must_use]
pub fn builtin_torrent_engine_name() -> &'static str {
    let _ = std::any::type_name::<librqbit::SessionOptions>();
    "librqbit"
}
