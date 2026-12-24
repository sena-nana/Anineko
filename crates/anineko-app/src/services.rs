//! Pluggable service callback/trait hooks for live backend integration.
//!
//! `AninekoApp` delegates side-effectful operations (Bangumi sync, source search,
//! pure-Rust `librqbit` downloads, and `libmpv` playback)
//! through [`AppServiceHooks`]. Production desktop startup mounts
//! [`crate::live::LiveServiceHooks`]; offline preview, unit tests, and
//! `--visual-capture` use [`NoopServiceHooks`] for deterministic zero-I/O execution.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use anineko_core::{
    AppSettings, AspectRatioMode, BangumiAccountConfig, BangumiSubject, CollectionStatus,
    DanmakuComment, DownloadId, DownloadTaskSnapshot, EpisodeStatus, FilePriority, LibraryEntry,
    LocalMediaItem, MediaSourceItem, NetworkProxySettings, PlayerSettings, RssSeenEpisodeRecord,
    RssSubscriptionRule, ScheduleDay, StorageIntent, StreamingSourceConfig,
};
use anineko_download::{AddDownloadRequest, DownloadManagerSnapshot};
use anineko_media::{MediaPlaybackHeaders, PlaybackSnapshot, VideoFrameSlot};
use anineko_source::{RssMatchedCandidate, SourceQuery};
use anineko_tracker::{BangumiSort, SearchSort, SearchSubjectsRequest, SkipSegment};

use crate::SubjectId;

/// Which Discover surface triggered an asynchronous Bangumi query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiscoverQueryTarget {
    Season,
    Index,
    FeaturedGenre,
    CommandPaletteSearch,
}

/// Asynchronous Bangumi catalog query dispatched off the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoverQueryRequest {
    pub request_id: u64,
    pub target: DiscoverQueryTarget,
    pub request: SearchSubjectsRequest,
    pub limit: usize,
    pub offset: usize,
}

/// Completed asynchronous Bangumi catalog query returned to [`crate::AninekoApp`].
#[derive(Debug, Clone)]
pub struct DiscoverQueryResponse {
    pub request_id: u64,
    pub target: DiscoverQueryTarget,
    pub offset: usize,
    pub items: Vec<BangumiSubject>,
    pub has_more: bool,
    pub error: Option<String>,
}

/// Asynchronous Bangumi account authentication and collection sync event delivered
/// off the UI thread and polled via [`AppServiceHooks::poll_bangumi_events`].
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum BangumiAsyncEvent {
    /// Startup check found no saved token in the OS credential store.
    SessionMissing,
    /// Startup check found a saved token, but Bangumi rejected it (HTTP 401) and it was cleared.
    SessionExpired(String),
    /// Authentication (Personal Access Token, OAuth2, or startup session restore) succeeded
    /// and returned the verified profile plus real collections.
    AuthSucceeded {
        account: BangumiAccountConfig,
        collections: Vec<BangumiSubject>,
        synced_at_unix: u64,
        silent: bool,
    },
    /// Authentication attempt failed with a human-readable message.
    AuthFailed(String),
    /// Local loopback OAuth2 listener is ready; UI should open `authorize_url` in the browser.
    OAuthAuthorizeReady { authorize_url: String },
    /// Pending browser OAuth2 authorization was cancelled.
    OAuthCancelled,
    /// Real user collections finished syncing from Bangumi.
    CollectionsSynced {
        collections: Vec<BangumiSubject>,
        synced_at_unix: u64,
        silent: bool,
    },
    /// Full subject detail (including real per-episode watched state) was refreshed.
    SubjectDetailRefreshed(BangumiSubject),
    /// Subject detail refresh failed over the network.
    SubjectDetailFailed {
        subject_id: SubjectId,
        message: String,
    },
    /// A live Bangumi write or sync operation failed.
    SyncError { operation: String, message: String },
}

/// Completed asynchronous media source query returned to [`crate::AninekoApp`].
#[derive(Debug, Clone)]
pub struct SourcesQueryResponse {
    pub subject_id: SubjectId,
    pub episode_number: f32,
    pub items: Vec<MediaSourceItem>,
    pub failures: Vec<(String, String)>,
}

/// Completed asynchronous Animeko source subscription sync event.
#[derive(Debug, Clone)]
pub enum SubscriptionAsyncEvent {
    Synced {
        subscription_id: String,
        sources: Vec<StreamingSourceConfig>,
        synced_at_unix: u64,
    },
    Failed {
        subscription_id: String,
        error: String,
    },
}

/// Completed asynchronous local library & archived media scan result.
#[derive(Debug, Clone, Default)]
pub struct LocalLibraryScanResult {
    pub user_items: Vec<LocalMediaItem>,
    pub cached_disk_items: Vec<LocalMediaItem>,
    pub archived_entries: Vec<LibraryEntry>,
}

/// Asynchronous download enqueue / local HTTP streaming event delivered off the UI thread
/// and polled via [`AppServiceHooks::poll_download_events`].
#[derive(Debug, Clone)]
pub enum DownloadAsyncEvent {
    /// A download task finished enqueueing into the live `DownloadManager`.
    Enqueued(Box<DownloadTaskSnapshot>),
    /// Enqueueing a download task failed or timed out in the live `DownloadManager`.
    EnqueueFailed(String),
    /// Local HTTP Byte-Range stream URL is ready for an active or pending Watch session.
    StreamingReady {
        download_id: DownloadId,
        subject_id: SubjectId,
        episode_id: u64,
        stream_uri: String,
    },
    /// Local HTTP Byte-Range stream activation failed or timed out.
    StreamingFailed {
        download_id: DownloadId,
        subject_id: SubjectId,
        episode_id: u64,
    },
}

/// Result of an asynchronous proxy connectivity probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyTestResult {
    pub success: bool,
    pub latency_ms: Option<u64>,
    pub message: String,
}

/// Result of polling a single RSS auto-follow subscription rule off the UI thread.
#[derive(Debug, Clone)]
pub struct RssPollResult {
    pub rule_id: String,
    pub checked_at_unix: u64,
    pub matched: Vec<RssMatchedCandidate>,
    pub error: Option<String>,
}

/// System-level native notification queued for the desktop shell (e.g. Windows Toast).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSystemNotification {
    pub title: String,
    pub body: String,
    pub subject_id: Option<SubjectId>,
    pub target_route: Option<crate::Route>,
    pub cover_path: Option<String>,
    /// Episode to play when the notification is clicked.
    pub play_episode: Option<u64>,
}

/// Runtime availability and active backend metadata for the `libmpv` player engine.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlayerRuntimeInfo {
    pub initialized: bool,
    pub available: bool,
    pub dll_path: Option<String>,
    pub backend_label: String,
    pub unavailable_reason: Option<String>,
}

/// Asynchronous OP/ED skip segment query result returned off the UI thread.
#[derive(Debug, Clone)]
pub struct SkipSegmentsResponse {
    pub subject_id: SubjectId,
    pub episode_number: f32,
    pub segments: Vec<SkipSegment>,
}

/// Request parameters for fetching episode danmaku (DandanPlay API / local hash).
#[derive(Debug, Clone)]
pub struct DanmakuFetchRequest {
    pub subject_id: SubjectId,
    pub episode_id: u64,
    pub anime_title: String,
    pub episode_title: String,
    pub episode_number: f32,
    pub file_path: Option<PathBuf>,
    pub base_url: String,
    pub app_id: Option<String>,
    pub app_secret: Option<String>,
    pub with_related: bool,
}

/// Asynchronous danmaku fetch result returned off the UI thread.
#[derive(Debug, Clone)]
pub struct DanmakuFetchResult {
    pub subject_id: SubjectId,
    pub episode_id: u64,
    pub comments: Vec<DanmakuComment>,
    pub source_label: String,
    pub error: Option<String>,
}

/// Cached Bangumi account, subject catalog, and airing schedule loaded from disk at startup.
#[derive(Debug, Clone, Default)]
pub struct CachedBangumiStartupState {
    pub account: BangumiAccountConfig,
    pub subjects: Vec<BangumiSubject>,
    pub schedule: Vec<ScheduleDay>,
}

/// Bangumi account, catalog, search and check-in sync.
pub trait BangumiHooks: Send + Sync {
    /// Returns `true` when backed by a real live Bangumi tracker runtime (as opposed to
    /// offline deterministic `NoopServiceHooks` or unit test stubs).
    fn is_live_bangumi_service(&self) -> bool {
        false
    }

    /// Returns `true` when running in real production live mode (no demo/mock catalog seeding).
    fn is_live_runtime(&self) -> bool {
        self.is_live_bangumi_service()
    }

    /// Loads previously persisted authenticated Bangumi account, subjects, and schedule
    /// from local cache so startup renders instantly while background sync refreshes.
    fn load_cached_bangumi_state(&self) -> Option<CachedBangumiStartupState> {
        None
    }

    /// Connects a Bangumi account token via `TrackerService`.
    fn on_bangumi_connect(
        &self,
        _access_token: &str,
        _username: Option<&str>,
    ) -> Option<BangumiAccountConfig> {
        None
    }

    /// Starts an asynchronous startup restore of any saved Bangumi credential from the OS keyring.
    /// Returns `true` if queued asynchronously.
    fn request_restore_bangumi_session(&self) -> bool {
        false
    }

    /// Submits a Personal Access Token for asynchronous live verification (`/v0/me`)
    /// and initial real collection sync. Returns `true` if queued asynchronously.
    fn submit_bangumi_token_login(&self, _access_token: &str) -> bool {
        false
    }

    /// Starts an asynchronous OAuth2 loopback authorization flow in the system browser.
    /// Returns `true` if queued asynchronously.
    fn start_bangumi_oauth_login(&self, _client_id: &str, _client_secret: &str) -> bool {
        false
    }

    /// Cancels any in-flight OAuth2 loopback callback wait.
    fn cancel_bangumi_oauth_login(&self) {}

    /// Triggers an asynchronous refresh of the signed-in user's real Bangumi collections.
    /// Returns `true` if queued asynchronously.
    fn request_sync_bangumi_collections(&self) -> bool {
        false
    }

    /// Triggers an asynchronous refresh of a subject's full metadata and user episode progress.
    /// Returns `true` if queued asynchronously.
    fn request_refresh_subject_detail(&self, _subject_id: u64) -> bool {
        false
    }

    /// Non-blocking drain of completed asynchronous Bangumi account & sync events.
    fn poll_bangumi_events(&self) -> Vec<BangumiAsyncEvent> {
        Vec::new()
    }

    /// Weekly broadcast slots, once loaded from disk or refreshed online.
    fn poll_air_times(&self) -> Option<BTreeMap<SubjectId, u16>> {
        None
    }

    /// Disconnects the Bangumi account and clears persisted credentials.
    fn on_bangumi_disconnect(&self) {}

    /// Ensures `subject` is seeded into the tracker's offline cache before queuing a mutation.
    fn ensure_cached_subject(&self, _subject: &BangumiSubject) {}

    /// Syncs a Bangumi 5-state collection update.
    fn on_collection_updated(&self, _subject_id: u64, _status: CollectionStatus) {}

    /// Syncs Bangumi 1-10 rating, short comment, and user tags.
    fn on_subject_review_updated(
        &self,
        _subject_id: u64,
        _status: CollectionStatus,
        _rate: Option<u8>,
        _comment: Option<String>,
        _tags: Vec<String>,
    ) {
    }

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
}

/// Episode sources, source subscriptions and RSS polling.
pub trait SourceHooks: Send + Sync {
    /// Queries aggregated media sources (Mikan / DMHY / online HLS) ranked `0..=100`.
    /// Returning `None` keeps cached/local results.
    fn query_sources(&self, _query: &SourceQuery) -> Option<Vec<MediaSourceItem>> {
        None
    }

    /// Submits a non-blocking background RSS/online media source query.
    /// Returns `true` if queued asynchronously (results arrive via [`Self::poll_sources_responses`]);
    /// returns `false` to let callers fall back to synchronous [`Self::query_sources`].
    fn submit_sources_query(
        &self,
        _subject_id: SubjectId,
        _episode_number: f32,
        _query: SourceQuery,
    ) -> bool {
        false
    }

    /// Non-blocking drain of completed asynchronous media source query responses.
    fn poll_sources_responses(&self) -> Vec<SourcesQueryResponse> {
        Vec::new()
    }

    /// Hot-reloads the runtime `SourceAggregator` with updated streaming source configurations.
    fn on_streaming_sources_changed(&self, _configs: &[StreamingSourceConfig]) {}

    /// Fetches and parses an Animeko-compatible remote subscription URL asynchronously.
    fn submit_fetch_source_subscription(&self, _subscription_id: String, _url: String) -> bool {
        false
    }

    /// Non-blocking drain of completed asynchronous source subscription sync events.
    fn poll_subscription_events(&self) -> Vec<SubscriptionAsyncEvent> {
        Vec::new()
    }

    /// Submits a non-blocking HTTP reachability probe for a configured streaming source.
    fn submit_source_connectivity_test(
        &self,
        _source_id: &str,
        _url: &str,
        _proxy: &NetworkProxySettings,
    ) -> bool {
        false
    }

    /// Polls completed per-source connectivity probe results as `(source_id, result)`.
    fn poll_source_test_results(&self) -> Vec<(String, ProxyTestResult)> {
        Vec::new()
    }

    /// Updates runtime source ranking preferences (preferred fansub groups / subtitle languages).
    fn on_source_preferences_changed(&self, _settings: &anineko_core::AppSettings) {}

    /// Submits a non-blocking RSS subscription poll across enabled rules. Returns `true` if queued.
    fn submit_rss_poll(
        &self,
        _rules: Vec<RssSubscriptionRule>,
        _seen: Vec<RssSeenEpisodeRecord>,
        _settings: AppSettings,
    ) -> bool {
        false
    }

    /// Polls completed asynchronous RSS subscription poll batches.
    fn poll_rss_results(&self) -> Vec<RssPollResult> {
        Vec::new()
    }
}

/// Download engine, streaming bridge and storage domains.
pub trait DownloadHooks: Send + Sync {
    /// Enqueues a download task into the live `DownloadManager` (`librqbit` / HTTP / HLS).
    /// Returning `Some(snapshot)` lets the engine supply the authoritative task snapshot.
    fn on_download_enqueued(&self, _request: &AddDownloadRequest) -> Option<DownloadTaskSnapshot> {
        None
    }

    /// Submits a non-blocking download enqueue into the live `DownloadManager`.
    /// Returns `true` if queued asynchronously (result arrives via [`Self::poll_download_events`]);
    /// returns `false` to let callers fall back to synchronous [`Self::on_download_enqueued`].
    fn submit_download_enqueue(&self, _request: &AddDownloadRequest) -> bool {
        false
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

    /// Submits a non-blocking episode-caching request that resolves real sources (Mikan/DMHY)
    /// and enqueues real downloads off the UI thread.
    fn submit_cache_episodes(
        &self,
        _query: SourceQuery,
        _episodes: Vec<(u64, f32)>,
        _intent: StorageIntent,
        _save_dir: PathBuf,
    ) -> bool {
        false
    }

    /// Runs LRU eviction on the ephemeral stream cache domain.
    fn on_evict_stream_cache(&self) {}

    /// Clears all unprotected entries in the ephemeral stream cache domain.
    fn on_clear_stream_cache(&self) {
        self.on_evict_stream_cache();
    }

    /// Activates local HTTP Byte-Range streaming for a download task file and returns
    /// its `http://127.0.0.1:<port>/stream/{task_id}/{file_index}` URL.
    fn on_start_streaming(&self, _id: &DownloadId, _file_index: usize) -> Option<String> {
        None
    }

    /// Submits a non-blocking local HTTP Byte-Range stream activation for a download task file.
    /// Returns `true` if queued asynchronously (result arrives via [`Self::poll_download_events`]);
    /// returns `false` to let callers fall back to synchronous [`Self::on_start_streaming`].
    fn submit_start_streaming(
        &self,
        _id: &DownloadId,
        _file_index: usize,
        _subject_id: SubjectId,
        _episode_id: u64,
    ) -> bool {
        false
    }

    /// Stops any active local HTTP Byte-Range stream pump associated with `id`.
    fn on_stop_streaming(&self, _id: &DownloadId) {}

    /// Non-blocking drain of completed asynchronous download enqueue & stream-start events.
    fn poll_download_events(&self) -> Vec<DownloadAsyncEvent> {
        Vec::new()
    }

    /// Updates a torrent file priority.
    fn on_file_priority_changed(
        &self,
        _id: &DownloadId,
        _file_index: usize,
        _priority: FilePriority,
    ) {
    }

    /// Updates complete download speed limit mode, manual rates, and scheduled window.
    fn on_download_speed_settings_changed(&self, _settings: &anineko_core::DownloadSettings) {}

    /// Updates runtime download options (sequential mode, auto hardlink, DHT preference).
    fn on_download_runtime_options_changed(
        &self,
        _settings: &anineko_core::DownloadSettings,
        _sequential: bool,
    ) {
    }

    /// Updates runtime download storage domain folders and/or stream cache quota.
    fn on_storage_domains_changed(
        &self,
        _stream_cache_dir: &str,
        _permanent_library_dir: &str,
        _stream_cache_quota_gib: u32,
    ) {
    }

    /// Non-blocking poll of the latest throttled `DownloadManagerSnapshot`.
    fn poll_download_manager_snapshot(&self) -> Option<DownloadManagerSnapshot> {
        None
    }
}

/// Local folder scanning.
pub trait LibraryHooks: Send + Sync {
    /// Submits a non-blocking background scan of user-added local library directories.
    /// Returns `true` if queued asynchronously (results arrive via [`Self::poll_local_library_scans`]);
    /// returns `false` to let callers fall back to synchronous local scanning.
    fn submit_local_library_scan(&self, _user_dirs: Vec<String>) -> bool {
        false
    }

    /// Non-blocking drain of completed asynchronous local library directory scans.
    fn poll_local_library_scans(&self) -> Vec<Vec<LocalMediaItem>> {
        Vec::new()
    }

    /// Submits a non-blocking full scan of user-added local directories as well as
    /// `permanent_dir` / `stream_cache_dir` on disk.
    fn submit_local_library_scan_full(
        &self,
        _user_dirs: Vec<String>,
        _permanent_dir: String,
        _stream_cache_dir: String,
    ) -> bool {
        false
    }

    /// Non-blocking drain of completed full local library & archive scans.
    fn poll_local_library_scan_results(&self) -> Vec<LocalLibraryScanResult> {
        Vec::new()
    }
}

/// `libmpv` playback, picture enhancement and skip segments.
pub trait PlaybackHooks: Send + Sync {
    /// Starts or switches media playback in `libmpv` (DX12 zero-copy, CPU fallback, or simulated).
    fn on_playback_open(&self, _uri: &str, _subject_id: u64, _episode_id: u64) {}

    /// Starts or switches media playback in `libmpv` with HTTP `Referer`, `User-Agent`, and custom headers.
    fn on_playback_open_with_headers(
        &self,
        uri: &str,
        _headers: &MediaPlaybackHeaders,
        subject_id: u64,
        episode_id: u64,
    ) {
        self.on_playback_open(uri, subject_id, episode_id);
    }

    /// Starts or switches media playback at an optional starting timestamp (`start_position_secs`).
    fn on_playback_open_at(
        &self,
        uri: &str,
        headers: &MediaPlaybackHeaders,
        subject_id: u64,
        episode_id: u64,
        _start_position_secs: Option<f64>,
    ) {
        self.on_playback_open_with_headers(uri, headers, subject_id, episode_id);
    }

    /// Sends play/pause toggle to the media player.
    fn on_playback_set_playing(&self, _playing: bool) {}

    /// Seeks the active playback session to `position_secs`.
    fn on_playback_seek(&self, _position_secs: f64) {}

    /// Sets playback volume (`0.0..=1.0`).
    fn on_playback_volume(&self, _volume: f32) {}

    /// Sets playback speed multiplier (`0.25..=4.0`).
    fn on_playback_set_speed(&self, _speed: f64) {}

    /// Selects an audio track ID or disables audio (`None`).
    fn on_playback_set_audio_track(&self, _track_id: Option<i64>) {}

    /// Selects a subtitle track ID or disables subtitles (`None`).
    fn on_playback_set_subtitle_track(&self, _track_id: Option<i64>) {}

    /// Loads and selects an external subtitle file path (`.ass`, `.srt`, `.vtt`).
    fn on_playback_add_external_subtitle(&self, _path_or_url: &str) {}

    /// Queries AniSkip (via ARM `bangumi->mal` mapping) for `(subject_id, episode_number)`.
    fn submit_aniskip_query(&self, _subject_id: SubjectId, _episode_number: f32) -> bool {
        false
    }

    /// Polls completed asynchronous AniSkip OP/ED responses.
    fn poll_aniskip_responses(&self) -> Vec<SkipSegmentsResponse> {
        Vec::new()
    }

    /// Applies updated VSR / HDR video enhancement preferences to the live media player.
    fn on_video_enhancement_changed(&self, _settings: &PlayerSettings) {}

    /// Queries live GPU/display enhancement capabilities and active VSR/HDR telemetry.
    fn query_enhancement_telemetry(&self) -> Option<crate::EnhancementTelemetry> {
        None
    }

    /// Returns a human-readable reason if the native media player backend (e.g. `libmpv`) is unavailable.
    fn query_player_unavailable_reason(&self) -> Option<String> {
        None
    }

    /// Queries the live `libmpv` initialization/runtime status snapshot.
    fn query_player_runtime_info(&self) -> Option<PlayerRuntimeInfo> {
        None
    }

    /// Re-probes `libmpv` (using an optional custom DLL path) and reloads the playback backend.
    fn on_reload_player_runtime(&self, _custom_path: Option<String>) {}

    /// Updates the desired Watch render target pixel dimensions (`width`, `height`).
    fn on_playback_set_viewport_size(&self, _width: u32, _height: u32) {}

    /// Applies an explicit aspect ratio override / fill mode.
    fn on_playback_set_aspect_ratio(&self, _mode: AspectRatioMode) {}

    /// Captures a frame screenshot (with subtitles) to `output_path`.
    fn on_playback_take_screenshot(&self, _output_path: &std::path::Path) -> Result<(), String> {
        Err("当前模式暂不支持播放器截图".into())
    }

    /// Adjusts `sub-delay` in seconds.
    fn on_playback_set_subtitle_delay(&self, _secs: f64) {}

    /// Adjusts `sub-scale` multiplier.
    fn on_playback_set_subtitle_scale(&self, _scale: f64) {}

    /// Updates the DX12/ANGLE zero-copy backend preference on the media player.
    fn on_playback_set_dx12_zero_copy(&self, _enabled: bool) {}

    /// Notifies the media playback pump whether the `Route::Watch(_)` video surface is active.
    /// When `false`, the background playback pump thread parks with zero CPU usage.
    fn set_watch_surface_active(&self, _active: bool) {}

    /// Polls live telemetry from the active media player without blocking the UI thread.
    fn poll_playback_snapshot(&self) -> Option<PlaybackSnapshot> {
        None
    }

    /// Exposes the lock-free `VideoFrameSlot` for NanaUI `HostTexture` presentation.
    fn video_frame_slot(&self) -> Option<Arc<VideoFrameSlot>> {
        None
    }
}

/// Danmaku fetching and the subtitle overlay it is drawn with.
pub trait DanmakuHooks: Send + Sync {
    /// Pushes formatted ASS danmaku overlay events to the media player (`osd-overlay`).
    fn on_playback_set_danmaku_overlay(&self, _res_x: u32, _res_y: u32, _ass_events: String) {}

    /// Clears any active ASS danmaku overlay on the media player.
    fn on_playback_clear_danmaku_overlay(&self) {}

    /// Submits a non-blocking episode danmaku fetch off the UI thread.
    fn submit_danmaku_fetch(&self, _request: DanmakuFetchRequest) -> bool {
        false
    }

    /// Non-blocking drain of completed episode danmaku fetch results.
    fn poll_danmaku_results(&self) -> Vec<DanmakuFetchResult> {
        Vec::new()
    }
}

/// Outbound proxy settings and connectivity tests.
pub trait NetworkHooks: Send + Sync {
    /// Applies updated network proxy settings across Bangumi, media sources, and cover loader.
    fn on_proxy_changed(&self, _proxy: &NetworkProxySettings) {}

    /// Submits a non-blocking proxy connectivity probe. Returns `true` if queued asynchronously.
    fn submit_proxy_test(&self, _proxy: NetworkProxySettings) -> bool {
        false
    }

    /// Polls a completed proxy connectivity probe result.
    fn poll_proxy_test_result(&self) -> Option<ProxyTestResult> {
        None
    }
}

/// Everything [`crate::AninekoApp`] needs from the backend crates.
///
/// Implemented automatically by any type that implements all service traits. Use
/// [`impl_noop_services!`](crate::impl_noop_services) for the traits a type does not care about.
pub trait AppServiceHooks:
    BangumiHooks
    + SourceHooks
    + DownloadHooks
    + LibraryHooks
    + PlaybackHooks
    + DanmakuHooks
    + NetworkHooks
{
}

impl<S> AppServiceHooks for S where
    S: BangumiHooks
        + SourceHooks
        + DownloadHooks
        + LibraryHooks
        + PlaybackHooks
        + DanmakuHooks
        + NetworkHooks
{
}

/// Implements the listed service traits with their inert defaults.
#[macro_export]
macro_rules! impl_noop_services {
    ($ty:ty: $($service:ident),+ $(,)?) => {
        $(impl $crate::services::$service for $ty {})+
    };
}

/// Default deterministic no-op hooks used in offline mode, tests, and `--visual-capture`.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopServiceHooks;

impl_noop_services!(NoopServiceHooks: BangumiHooks, SourceHooks, DownloadHooks, LibraryHooks, PlaybackHooks, DanmakuHooks, NetworkHooks);
