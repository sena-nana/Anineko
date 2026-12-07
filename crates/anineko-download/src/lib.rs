//! Pure-Rust download engine (`librqbit` + HTTP/HLS), local HTTP Range streaming bridge,
//! dual-domain storage policy, and Windows NTFS hardlink archiving.

pub mod http_hls;
pub mod manager;
pub mod organizer;
pub mod speed;
pub mod stream_bridge;
pub mod torrent;

use anineko_core::{DownloadId, DownloadTaskSnapshot, FilePriority, StorageIntent};
use std::path::PathBuf;
use thiserror::Error;

pub use http_hls::{
    HlsSegment, HlsVariant, HttpHlsDownloader, HttpRangeChunk, HttpResumeMetadata, M3u8Playlist,
    parse_m3u8, plan_http_chunks,
};
pub use manager::{
    DOWNLOADS_STATE_SCHEMA_VERSION, DownloadCommand, DownloadHandle, DownloadManager,
    DownloadManagerConfig, DownloadManagerSnapshot, PersistedDownloadState, PersistedTaskRecord,
};
pub use organizer::{
    ArchiveOutcome, EvictionReport, StorageDomainConfig, available_disk_space_bytes,
    dir_size_bytes, evict_stream_cache_lru, hardlink_to_library, is_ntfs_hardlinked,
    promote_to_permanent, sanitize_task_dir_name, touch_cache_entry,
};
pub use speed::{
    EffectiveRateLimit, SpeedLimitPreset, SpeedLimiter, current_day_and_hour, evaluate_preset,
    evaluate_speed_mode, evaluate_speed_settings, is_schedule_active_at, unix_secs_to_day_and_hour,
};
pub use stream_bridge::{
    ByteRange, DEFAULT_HEADER_PIN_BYTES, DEFAULT_LOOKAHEAD_BYTES, DEFAULT_TRAILER_PIN_BYTES,
    InvalidByteRange, LocalStreamBridge, PieceScheduler, StreamBacking, StreamWindowPlan,
    parse_byte_range,
};
pub use torrent::{LibrqbitEngine, LibrqbitEngineConfig, TorrentStreamTarget};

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
    pub http_headers: Vec<(String, String)>,
    pub proxy_url: Option<String>,
}

impl Default for AddDownloadRequest {
    fn default() -> Self {
        Self {
            uri: String::new(),
            save_dir: PathBuf::new(),
            intent: StorageIntent::StreamCache,
            subject_id: None,
            episode_number: None,
            start_paused: false,
            http_headers: Vec::new(),
            proxy_url: None,
        }
    }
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
