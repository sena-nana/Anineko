//! Pluggable service callback/trait hooks for Wave 3 integration.
//!
//! `AninekoApp` delegates side-effectful operations (Bangumi sync, source search,
//! pure-Rust `librqbit` downloads, `libmpv` playback, and danmaku fetching) through
//! [`AppServiceHooks`]. During offline preview, tests, and `visual-capture`,
//! [`NoopServiceHooks`] handles all calls deterministically without network I/O.

use anineko_core::{
    CollectionStatus, DanmakuComment, DownloadId, DownloadTaskSnapshot, EpisodeStatus,
    FilePriority, MediaSourceItem, SpeedLimitMode, StorageIntent,
};
use anineko_danmaku::DanmakuMatchQuery;
use anineko_download::AddDownloadRequest;
use anineko_media::PlaybackSnapshot;
use anineko_source::SourceQuery;

/// Clean service integration boundary allowing Wave 3 live engines
/// (`TrackerService`, `SourceAggregator`, `DownloadManager`, `MediaPlayer`,
/// `DanmakuLayoutEngine`) to plug directly into [`crate::AninekoApp`] without
/// rewriting UI or state dispatch logic.
pub trait AppServiceHooks: Send + Sync {
    /// Syncs a Bangumi 5-state collection update.
    fn on_collection_updated(&self, _subject_id: u64, _status: CollectionStatus) {}

    /// Syncs a Bangumi episode check-in mutation.
    fn on_episode_status_updated(
        &self,
        _subject_id: u64,
        _episode_id: u64,
        _status: EpisodeStatus,
    ) {
    }

    /// Queries aggregated media sources (Mikan / DMHY / Nyaa / online streams).
    /// Returning `None` keeps cached/local results.
    fn query_sources(&self, _query: &SourceQuery) -> Option<Vec<MediaSourceItem>> {
        None
    }

    /// Enqueues a download task into the live `DownloadManager` (`librqbit` / HTTP / HLS).
    /// Returning `Some(snapshot)` lets the engine supply the authoritative task snapshot.
    fn on_download_enqueued(&self, _request: &AddDownloadRequest) -> Option<DownloadTaskSnapshot> {
        None
    }

    /// Pauses a download task in the live engine.
    fn on_download_paused(&self, _id: &DownloadId) {}

    /// Resumes a download task in the live engine.
    fn on_download_resumed(&self, _id: &DownloadId) {}

    /// Removes a download task in the live engine.
    fn on_download_removed(&self, _id: &DownloadId, _delete_files: bool) {}

    /// Promotes a `StreamCache` task to `PermanentLibrary` (triggers NTFS hardlink on completion).
    fn on_download_promoted(&self, _id: &DownloadId, _target_intent: StorageIntent) {}

    /// Updates a torrent file priority.
    fn on_file_priority_changed(
        &self,
        _id: &DownloadId,
        _file_index: usize,
        _priority: FilePriority,
    ) {
    }

    /// Updates global download speed limit mode.
    fn on_speed_limit_changed(&self, _mode: SpeedLimitMode) {}

    /// Starts or switches media playback in `libmpv` (DX12 zero-copy or CPU fallback).
    fn on_playback_open(&self, _uri: &str, _subject_id: u64, _episode_id: u64) {}

    /// Sends play/pause toggle to the media player.
    fn on_playback_set_playing(&self, _playing: bool) {}

    /// Seeks the active playback session to `position_secs`.
    fn on_playback_seek(&self, _position_secs: f64) {}

    /// Sets playback volume (`0.0..=1.0`).
    fn on_playback_volume(&self, _volume: f32) {}

    /// Polls live telemetry from the active media player if available.
    fn poll_playback_snapshot(&self) -> Option<PlaybackSnapshot> {
        None
    }

    /// Queries danmaku comments for an episode/file fingerprint.
    fn query_danmaku(&self, _query: &DanmakuMatchQuery) -> Option<Vec<DanmakuComment>> {
        None
    }

    /// Submits a newly posted danmaku comment.
    fn on_danmaku_posted(&self, _subject_id: u64, _episode_id: u64, _comment: &DanmakuComment) {}
}

/// Default deterministic no-op hooks used in offline mode, tests, and visual capture.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopServiceHooks;

impl AppServiceHooks for NoopServiceHooks {}
