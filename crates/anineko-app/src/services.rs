//! Pluggable service callback/trait hooks for live backend integration.
//!
//! `AninekoApp` delegates side-effectful operations (Bangumi sync, source search,
//! pure-Rust `librqbit` downloads, and `libmpv` playback)
//! through [`AppServiceHooks`]. Production desktop startup mounts
//! [`crate::live::LiveServiceHooks`]; offline preview, unit tests, and
//! `--visual-capture` use [`NoopServiceHooks`] for deterministic zero-I/O execution.

use std::sync::Arc;

use anineko_core::{
    BangumiAccountConfig, BangumiSubject, CollectionStatus, DownloadId, DownloadTaskSnapshot,
    EpisodeStatus, FilePriority, MediaSourceItem, PlayerSettings, ScheduleDay, SpeedLimitMode,
    StorageIntent,
};
use anineko_download::{AddDownloadRequest, DownloadManagerSnapshot};
use anineko_media::{PlaybackSnapshot, VideoFrameSlot};
use anineko_source::SourceQuery;
use anineko_tracker::{BangumiSort, SearchSort, SearchSubjectsRequest};

/// Which Discover surface triggered an asynchronous Bangumi query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiscoverQueryTarget {
    Season,
    Index,
    FeaturedGenre,
}

/// Asynchronous Bangumi catalog query dispatched off the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoverQueryRequest {
    pub request_id: u64,
    pub target: DiscoverQueryTarget,
    pub request: SearchSubjectsRequest,
    pub limit: usize,
}

/// Completed asynchronous Bangumi catalog query returned to [`crate::AninekoApp`].
#[derive(Debug, Clone)]
pub struct DiscoverQueryResponse {
    pub request_id: u64,
    pub target: DiscoverQueryTarget,
    pub items: Vec<BangumiSubject>,
}

/// Clean service integration boundary connecting all 4 real backend crates
/// (`TrackerService`, `SourceAggregator`, `DownloadManager`, `MediaPlayer`)
/// into [`crate::AninekoApp`].
pub trait AppServiceHooks: Send + Sync {
    /// Connects a Bangumi account token via `TrackerService`.
    fn on_bangumi_connect(
        &self,
        _access_token: &str,
        _username: Option<&str>,
    ) -> Option<BangumiAccountConfig> {
        None
    }

    /// Disconnects the Bangumi account and clears persisted credentials.
    fn on_bangumi_disconnect(&self) {}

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

    /// Fetches the live 7-day Bangumi airing calendar (`GET /calendar`) and flattened subjects.
    fn fetch_live_calendar(&self) -> Option<(Vec<ScheduleDay>, Vec<BangumiSubject>)> {
        None
    }

    /// Fetches live popular/trending Bangumi anime (`POST /v0/search/subjects`, `sort = heat`).
    fn fetch_live_trending(&self, _limit: usize) -> Option<Vec<BangumiSubject>> {
        None
    }

    /// Fetches live seasonal Bangumi anime (`POST /v0/search/subjects`, `filter.air_date`).
    fn fetch_live_season(
        &self,
        _year: u16,
        _quarter: u8,
        _sort: BangumiSort,
        _limit: usize,
    ) -> Option<Vec<BangumiSubject>> {
        None
    }

    /// Searches Bangumi subjects (`POST /v0/search/subjects`) with sort & optional tag filter.
    fn search_bangumi(
        &self,
        _keyword: &str,
        _sort: SearchSort,
        _tag: Option<&str>,
        _limit: usize,
    ) -> Option<Vec<BangumiSubject>> {
        None
    }

    /// Searches Bangumi subjects using a full [`SearchSubjectsRequest`] (`air_date`, `tag`, `sort`).
    fn search_bangumi_request(
        &self,
        _request: &SearchSubjectsRequest,
        _limit: usize,
    ) -> Option<Vec<BangumiSubject>> {
        None
    }

    /// Submits a non-blocking background Bangumi Discover query (returns `true` if queued async).
    fn submit_discover_query(&self, _query: DiscoverQueryRequest) -> bool {
        false
    }

    /// Non-blocking drain of completed asynchronous Bangumi Discover query responses.
    fn poll_discover_responses(&self) -> Vec<DiscoverQueryResponse> {
        Vec::new()
    }

    /// Fetches full Bangumi subject metadata + episodes (`GET /v0/subjects/{id}` + `/v0/episodes`).
    fn fetch_subject_detail(&self, _subject_id: u64) -> Option<BangumiSubject> {
        None
    }

    /// Queries aggregated media sources (Mikan / DMHY / online HLS) ranked `0..=100`.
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

    /// Pauses all active download tasks in the live engine.
    fn on_pause_all_downloads(&self) {}

    /// Resumes all paused download tasks in the live engine.
    fn on_resume_all_downloads(&self) {}

    /// Removes a download task in the live engine.
    fn on_download_removed(&self, _id: &DownloadId, _delete_files: bool) {}

    /// Promotes a `StreamCache` task to `PermanentLibrary`.
    fn on_download_promoted(&self, _id: &DownloadId, _target_intent: StorageIntent) {}

    /// Triggers NTFS hardlink archiving of a completed download file into the permanent library.
    fn on_hardlink_to_library(
        &self,
        _id: &DownloadId,
        _file_index: usize,
        _title: &str,
        _season: u32,
        _episode: f32,
        _group: Option<&str>,
    ) {
    }

    /// Runs LRU eviction on the ephemeral stream cache domain.
    fn on_evict_stream_cache(&self) {}

    /// Activates local HTTP Byte-Range streaming for a download task file and returns
    /// its `http://127.0.0.1:<port>/stream/{task_id}/{file_index}` URL.
    fn on_start_streaming(&self, _id: &DownloadId, _file_index: usize) -> Option<String> {
        None
    }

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

    /// Non-blocking poll of the latest throttled `DownloadManagerSnapshot`.
    fn poll_download_manager_snapshot(&self) -> Option<DownloadManagerSnapshot> {
        None
    }

    /// Starts or switches media playback in `libmpv` (DX12 zero-copy, CPU fallback, or simulated).
    fn on_playback_open(&self, _uri: &str, _subject_id: u64, _episode_id: u64) {}

    /// Sends play/pause toggle to the media player.
    fn on_playback_set_playing(&self, _playing: bool) {}

    /// Seeks the active playback session to `position_secs`.
    fn on_playback_seek(&self, _position_secs: f64) {}

    /// Sets playback volume (`0.0..=1.0`).
    fn on_playback_volume(&self, _volume: f32) {}

    /// Applies updated VSR / HDR video enhancement preferences to the live media player.
    fn on_video_enhancement_changed(&self, _settings: &PlayerSettings) {}

    /// Queries live GPU/display enhancement capabilities and active VSR/HDR telemetry.
    fn query_enhancement_telemetry(&self) -> Option<crate::EnhancementTelemetry> {
        None
    }

    /// Polls live telemetry (and advances frame rendering) from the active media player.
    fn poll_playback_snapshot(&self) -> Option<PlaybackSnapshot> {
        None
    }

    /// Exposes the lock-free `VideoFrameSlot` for NanaUI `HostTexture` presentation.
    fn video_frame_slot(&self) -> Option<Arc<VideoFrameSlot>> {
        None
    }
}

/// Default deterministic no-op hooks used in offline mode, tests, and `--visual-capture`.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopServiceHooks;

impl AppServiceHooks for NoopServiceHooks {}
