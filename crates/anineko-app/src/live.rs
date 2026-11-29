//! Live production backend runtime wiring all 5 Anineko engine crates into [`crate::AninekoApp`]:
//! - [`anineko_tracker::TrackerService`] (Bangumi OAuth2 / PAT, 5-state collections, episode check-ins, versioned cache)
//! - [`anineko_source::SourceAggregator`] (Mikan + DMHY + online HLS + deterministic `0..=100` quality scoring)
//! - [`anineko_download::DownloadManager`] (`librqbit` + HTTP/HLS + speed limiter + NTFS hardlink + local HTTP Range stream bridge)
//! - [`anineko_media::MediaPlayer`] (dynamic `libmpv` + DX12/ANGLE zero-copy / CPU RGBA / simulated preview + [`VideoFrameSlot`])
//! - [`anineko_danmaku::DanmakuLayoutEngine`] + [`FallbackDanmakuProvider`] (Dandanplay + demo fallback + collision-free lanes)

use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anineko_core::{
    AppPaths, AppSettings, BangumiAccountConfig, BangumiSubject, CollectionStatus, DanmakuComment,
    DownloadId, DownloadTaskSnapshot, EpisodeStatus, FilePriority, MediaSourceItem, ScheduleDay,
    SpeedLimitMode, StorageIntent,
};
use anineko_danmaku::{
    DandanplayClient, DanmakuFilter, DanmakuLayoutConfig, DanmakuLayoutEngine, DanmakuMatchQuery,
    DanmakuProvider, DemoDanmakuProvider, FallbackDanmakuProvider, PositionedDanmaku,
};
use anineko_download::{
    AddDownloadRequest, DownloadHandle, DownloadManager, DownloadManagerConfig,
    DownloadManagerSnapshot,
};
use anineko_media::{MediaPlayer, MediaPlayerConfig, PlaybackSnapshot, VideoFrameSlot};
use anineko_source::{
    MockHlsAdapter, OnlineSourceProvider, SourceAggregator, SourcePreference, SourceQuery,
};
use anineko_tracker::{
    BangumiTracker, SearchSort, StoredToken, TrackerService, calendar_to_schedule_days,
};

use crate::services::AppServiceHooks;

/// Startup configuration for [`LiveServiceHooks`].
#[derive(Debug, Clone)]
pub struct LiveRuntimeConfig {
    pub paths: AppPaths,
    pub settings: AppSettings,
    /// When `true`, skips live HTTP calls in tracker/source/danmaku providers (ideal for offline tests).
    pub offline_mode: bool,
    /// Enables `librqbit` torrent session inside [`DownloadManager`].
    pub enable_librqbit: bool,
    /// Forces deterministic simulated playback frames even if `libmpv` is installed.
    pub force_simulated_player: bool,
}

impl LiveRuntimeConfig {
    #[must_use]
    pub fn production(paths: AppPaths, settings: AppSettings) -> Self {
        Self {
            paths,
            settings,
            offline_mode: false,
            enable_librqbit: true,
            force_simulated_player: false,
        }
    }

    #[must_use]
    pub fn offline_for_tests(paths: AppPaths, settings: AppSettings) -> Self {
        Self {
            paths,
            settings,
            offline_mode: true,
            enable_librqbit: false,
            force_simulated_player: true,
        }
    }
}

/// Production implementation of [`AppServiceHooks`] owning the background Tokio runtime
/// and coordinating all 5 real Anineko backend crates.
pub struct LiveServiceHooks {
    tokio_rt: tokio::runtime::Runtime,
    tracker: Arc<TrackerService>,
    sources: Arc<SourceAggregator>,
    source_pref: RwLock<SourcePreference>,
    downloads: DownloadHandle,
    player: Mutex<MediaPlayer>,
    frame_slot: Arc<VideoFrameSlot>,
    last_player_tick: Mutex<Instant>,
    danmaku_provider: Arc<dyn DanmakuProvider>,
    danmaku_layout: Mutex<DanmakuLayoutEngine>,
}

impl std::fmt::Debug for LiveServiceHooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveServiceHooks")
            .field("tracker", &self.tracker)
            .field("danmaku_provider", &self.danmaku_provider.provider_name())
            .finish()
    }
}

impl LiveServiceHooks {
    /// Starts the complete production backend stack using standard [`AppPaths`] and [`AppSettings`].
    pub fn start_default(paths: AppPaths, settings: AppSettings) -> Result<Arc<Self>, String> {
        Self::start(LiveRuntimeConfig::production(paths, settings))
    }

    /// Starts the backend stack with explicit [`LiveRuntimeConfig`].
    pub fn start(config: LiveRuntimeConfig) -> Result<Arc<Self>, String> {
        let _ = config.paths.ensure_dirs();

        let tokio_rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("anineko-backend")
            .build()
            .map_err(|err| format!("failed to build tokio runtime: {err}"))?;

        // 1. Bangumi TrackerService (with versioned cache + OS keyring/file token store)
        let tracker = if config.offline_mode {
            Arc::new(TrackerService::offline_only(
                config.paths.cache_dir.join("tracker_cache.json"),
            ))
        } else {
            Arc::new(TrackerService::with_app_paths(&config.paths))
        };

        // 2. Multi-source aggregator (Mikan + DMHY + MockHLS in production; MockHLS in offline tests)
        let sources = if config.offline_mode {
            let mut agg = SourceAggregator::new();
            agg.register(Box::new(OnlineSourceProvider::new(
                MockHlsAdapter::default(),
            )));
            Arc::new(agg)
        } else {
            Arc::new(SourceAggregator::with_default_providers())
        };
        let source_pref = SourcePreference::from_app_settings(&config.settings);

        // 3. Pure-Rust DownloadManager (librqbit + HTTP/HLS + SpeedLimiter + NTFS Hardlink + HTTP Range bridge)
        let mut dl_cfg = DownloadManagerConfig::from_app_paths(
            config.paths.clone(),
            config.settings.download.clone(),
        );
        dl_cfg.enable_torrent_engine = config.enable_librqbit;
        dl_cfg.enable_stream_bridge = true;
        dl_cfg.snapshot_interval = Duration::from_millis(250);
        let downloads = tokio_rt
            .block_on(DownloadManager::start(dl_cfg))
            .map_err(|err| format!("failed to start DownloadManager: {err}"))?;

        // 4. MediaPlayer (dynamic libmpv + DX12/ANGLE / CPU fallback / SimulatedPreview)
        let player_cfg = MediaPlayerConfig {
            prefer_dx12_zero_copy: config.settings.player.prefer_dx12_zero_copy,
            allow_simulated_fallback: true,
            default_volume: config.settings.player.volume,
            simulated_resolution: (960, 540),
            simulated_duration_secs: 1440.0,
            audio_output: config.offline_mode.then(|| "null".into()),
        };
        let player = if config.force_simulated_player {
            MediaPlayer::with_simulated_preview(player_cfg)
        } else {
            MediaPlayer::new(player_cfg)
        };
        let frame_slot = player.frame_slot();

        // 5. Multi-source Danmaku provider + collision-free DanmakuLayoutEngine
        let danmaku_provider: Arc<dyn DanmakuProvider> = if config.offline_mode {
            Arc::new(DemoDanmakuProvider)
        } else {
            Arc::new(FallbackDanmakuProvider::new(
                vec![Box::new(DandanplayClient::with_default_config())],
                true,
            ))
        };
        let layout_cfg = DanmakuLayoutConfig {
            opacity: config.settings.player.danmaku_opacity,
            density: config.settings.player.danmaku_density,
            lane_height_norm: 0.085,
            horizontal_gap_norm: 0.12,
            reference_viewport_width_px: 760.0,
            ..DanmakuLayoutConfig::default()
        };
        let mut danmaku_layout = DanmakuLayoutEngine::new(layout_cfg);
        if !config.settings.danmaku_filters.is_empty() {
            danmaku_layout.set_filter(DanmakuFilter::from_rules_lossy(
                &config.settings.danmaku_filters,
            ));
        }

        Ok(Arc::new(Self {
            tokio_rt,
            tracker,
            sources,
            source_pref: RwLock::new(source_pref),
            downloads,
            player: Mutex::new(player),
            frame_slot,
            last_player_tick: Mutex::new(Instant::now()),
            danmaku_provider,
            danmaku_layout: Mutex::new(danmaku_layout),
        }))
    }

    /// Direct reference to the underlying [`TrackerService`].
    #[must_use]
    pub fn tracker(&self) -> &Arc<TrackerService> {
        &self.tracker
    }

    /// Direct reference to the underlying [`DownloadHandle`].
    #[must_use]
    pub fn downloads(&self) -> &DownloadHandle {
        &self.downloads
    }

    /// Direct reference to the underlying [`SourceAggregator`].
    #[must_use]
    pub fn sources(&self) -> &Arc<SourceAggregator> {
        &self.sources
    }

    /// Updates the cached source scoring preference from refreshed [`AppSettings`].
    pub fn update_source_preferences(&self, settings: &AppSettings) {
        if let Ok(mut pref) = self.source_pref.write() {
            *pref = SourcePreference::from_app_settings(settings);
        }
    }

    /// Explicitly flushes persisted download state and shuts down the background manager cleanly.
    pub fn shutdown(&self) {
        let handle = self.downloads.clone();
        self.tokio_rt.block_on(async move {
            let _ = tokio::time::timeout(Duration::from_secs(2), handle.flush_persistence()).await;
            handle.shutdown().await;
        });
    }
}

impl Drop for LiveServiceHooks {
    fn drop(&mut self) {
        let handle = self.downloads.clone();
        self.tokio_rt.block_on(async move {
            let _ =
                tokio::time::timeout(Duration::from_millis(500), handle.flush_persistence()).await;
            handle.shutdown().await;
        });
    }
}

impl AppServiceHooks for LiveServiceHooks {
    fn on_bangumi_connect(
        &self,
        access_token: &str,
        username: Option<&str>,
    ) -> Option<BangumiAccountConfig> {
        let token = StoredToken {
            access_token: access_token.trim().to_owned(),
            refresh_token: None,
            expires_at_unix: None,
            username: username.map(ToOwned::to_owned),
        };
        self.tracker.connect_with_token(token).ok()
    }

    fn on_bangumi_disconnect(&self) {
        let _ = self.tracker.disconnect();
    }

    fn on_collection_updated(&self, subject_id: u64, status: CollectionStatus) {
        let tracker = Arc::clone(&self.tracker);
        self.tokio_rt.spawn_blocking(move || {
            let _ = tracker.set_collection_status(subject_id, status);
        });
    }

    fn on_episode_status_updated(&self, subject_id: u64, episode_id: u64, status: EpisodeStatus) {
        let tracker = Arc::clone(&self.tracker);
        self.tokio_rt.spawn_blocking(move || {
            let _ = tracker.set_episode_status(subject_id, episode_id, status);
        });
    }

    fn fetch_live_calendar(&self) -> Option<(Vec<ScheduleDay>, Vec<BangumiSubject>)> {
        let calendar = self.tracker.fetch_calendar().ok()?;
        if calendar.is_empty() {
            return None;
        }
        let schedule = calendar_to_schedule_days(&calendar);
        let mut subjects = Vec::new();
        for (_, items) in calendar {
            for sub in items {
                if !subjects
                    .iter()
                    .any(|existing: &BangumiSubject| existing.id == sub.id)
                {
                    subjects.push(sub);
                }
            }
        }
        Some((schedule, subjects))
    }

    fn fetch_live_trending(&self, limit: usize) -> Option<Vec<BangumiSubject>> {
        self.tracker
            .fetch_trending(limit)
            .ok()
            .filter(|items| !items.is_empty())
    }

    fn search_bangumi(
        &self,
        keyword: &str,
        sort: SearchSort,
        tag: Option<&str>,
        limit: usize,
    ) -> Option<Vec<BangumiSubject>> {
        self.tracker
            .search_subjects_filtered(keyword, sort, tag, limit, 0)
            .ok()
            .map(|r| r.items)
    }

    fn fetch_subject_detail(&self, subject_id: u64) -> Option<BangumiSubject> {
        self.tracker.fetch_subject(subject_id).ok()
    }

    fn query_sources(&self, query: &SourceQuery) -> Option<Vec<MediaSourceItem>> {
        let pref = self
            .source_pref
            .read()
            .map(|p| p.clone())
            .unwrap_or_default();
        self.sources
            .search(query, &pref)
            .ok()
            .filter(|items| !items.is_empty())
    }

    fn on_download_enqueued(&self, request: &AddDownloadRequest) -> Option<DownloadTaskSnapshot> {
        let handle = self.downloads.clone();
        let req = request.clone();
        let uri_lower = req.uri.trim().to_ascii_lowercase();
        let is_torrent = uri_lower.starts_with("magnet:") || uri_lower.ends_with(".torrent");

        let added_id = self.tokio_rt.block_on(async move {
            let fut = async {
                if is_torrent {
                    handle.add_magnet(req, None).await
                } else {
                    handle.add_http(req, None).await
                }
            };
            tokio::time::timeout(Duration::from_secs(3), fut)
                .await
                .ok()
                .and_then(Result::ok)
        })?;

        let snap = self.downloads.latest_snapshot();
        snap.tasks.into_iter().find(|t| t.id == added_id)
    }

    fn on_download_paused(&self, id: &DownloadId) {
        let handle = self.downloads.clone();
        let id = id.clone();
        self.tokio_rt.spawn(async move {
            let _ = handle.pause(id).await;
        });
    }

    fn on_download_resumed(&self, id: &DownloadId) {
        let handle = self.downloads.clone();
        let id = id.clone();
        self.tokio_rt.spawn(async move {
            let _ = handle.resume(id).await;
        });
    }

    fn on_pause_all_downloads(&self) {
        let handle = self.downloads.clone();
        self.tokio_rt.spawn(async move {
            let _ = handle.pause_all().await;
        });
    }

    fn on_resume_all_downloads(&self) {
        let handle = self.downloads.clone();
        self.tokio_rt.spawn(async move {
            let _ = handle.resume_all().await;
        });
    }

    fn on_download_removed(&self, id: &DownloadId, delete_files: bool) {
        let handle = self.downloads.clone();
        let id = id.clone();
        self.tokio_rt.spawn(async move {
            let _ = handle.remove(id, delete_files).await;
        });
    }

    fn on_download_promoted(&self, id: &DownloadId, target_intent: StorageIntent) {
        if target_intent != StorageIntent::PermanentLibrary {
            return;
        }
        let handle = self.downloads.clone();
        let id = id.clone();
        self.tokio_rt.spawn(async move {
            let _ = handle.promote_to_permanent(id).await;
        });
    }

    fn on_hardlink_to_library(
        &self,
        id: &DownloadId,
        file_index: usize,
        title: &str,
        season: u32,
        episode: f32,
        group: Option<&str>,
    ) {
        let handle = self.downloads.clone();
        let id = id.clone();
        let title = title.to_owned();
        let group = group.map(ToOwned::to_owned);
        self.tokio_rt.spawn(async move {
            let _ = handle
                .hardlink_to_library(id, file_index, title, season, episode, group)
                .await;
        });
    }

    fn on_evict_stream_cache(&self) {
        let handle = self.downloads.clone();
        self.tokio_rt.spawn(async move {
            let _ = handle.evict_stream_cache().await;
        });
    }

    fn on_start_streaming(&self, id: &DownloadId, file_index: usize) -> Option<String> {
        let handle = self.downloads.clone();
        let id = id.clone();
        self.tokio_rt.block_on(async move {
            tokio::time::timeout(
                Duration::from_secs(2),
                handle.start_streaming(id, file_index),
            )
            .await
            .ok()
            .and_then(Result::ok)
        })
    }

    fn on_file_priority_changed(&self, id: &DownloadId, file_index: usize, priority: FilePriority) {
        let handle = self.downloads.clone();
        let id = id.clone();
        self.tokio_rt.spawn(async move {
            let _ = handle.set_file_priority(id, file_index, priority).await;
        });
    }

    fn on_speed_limit_changed(&self, mode: SpeedLimitMode) {
        let handle = self.downloads.clone();
        let (manual_dl, manual_ul) = match mode {
            SpeedLimitMode::Manual => (Some(4096), Some(512)),
            SpeedLimitMode::Unlimited | SpeedLimitMode::Scheduled => (None, None),
        };
        self.tokio_rt.spawn(async move {
            let _ = handle
                .set_speed_mode(mode, manual_dl, manual_ul, None)
                .await;
        });
    }

    fn poll_download_manager_snapshot(&self) -> Option<DownloadManagerSnapshot> {
        Some(self.downloads.latest_snapshot())
    }

    fn on_playback_open(&self, uri: &str, subject_id: u64, episode_id: u64) {
        if let Ok(mut player) = self.player.lock() {
            let _ = player.open(uri);
            let _ = player.play();
            let _ = player.render_frame_to_slot(960, 540);
        }
        if let Ok(mut last) = self.last_player_tick.lock() {
            *last = Instant::now();
        }
        // Populate danmaku layout engine with matching comments (gracefully falling back to demo pool).
        let query = DanmakuMatchQuery {
            file_name: uri.to_owned(),
            file_size_bytes: None,
            head_16mb_md5: None,
            subject_id: Some(subject_id),
            episode: Some((episode_id % 100) as f32),
        };
        if let Ok(comments) = self.danmaku_provider.fetch_comments(&query)
            && let Ok(mut engine) = self.danmaku_layout.lock()
        {
            engine.load_comments(comments);
        }
    }

    fn on_playback_set_playing(&self, playing: bool) {
        if let Ok(mut player) = self.player.lock() {
            let _ = if playing {
                player.play()
            } else {
                player.pause()
            };
        }
        if let Ok(mut last) = self.last_player_tick.lock() {
            *last = Instant::now();
        }
    }

    fn on_playback_seek(&self, position_secs: f64) {
        if let Ok(mut player) = self.player.lock() {
            let _ = player.seek(position_secs);
            let _ = player.render_frame_to_slot(960, 540);
        }
        if let Ok(mut engine) = self.danmaku_layout.lock() {
            engine.seek(position_secs);
        }
    }

    fn on_playback_volume(&self, volume: f32) {
        if let Ok(mut player) = self.player.lock() {
            let _ = player.set_volume(volume);
        }
    }

    fn poll_playback_snapshot(&self) -> Option<PlaybackSnapshot> {
        let dt = self
            .last_player_tick
            .lock()
            .ok()
            .map(|mut last| {
                let now = Instant::now();
                let elapsed = now.saturating_duration_since(*last);
                *last = now;
                elapsed.min(Duration::from_millis(250))
            })
            .unwrap_or_else(|| Duration::from_millis(33));

        let mut player = self.player.lock().ok()?;
        player.tick(dt.as_secs_f64());
        let _ = player.render_frame_to_slot(960, 540);
        Some(player.poll_snapshot())
    }

    fn video_frame_slot(&self) -> Option<Arc<VideoFrameSlot>> {
        Some(Arc::clone(&self.frame_slot))
    }

    fn query_danmaku(&self, query: &DanmakuMatchQuery) -> Option<Vec<DanmakuComment>> {
        let comments = self.danmaku_provider.fetch_comments(query).ok()?;
        if let Ok(mut engine) = self.danmaku_layout.lock() {
            engine.load_comments(comments.clone());
        }
        Some(comments)
    }

    fn on_danmaku_posted(&self, _subject_id: u64, _episode_id: u64, comment: &DanmakuComment) {
        if let Ok(mut engine) = self.danmaku_layout.lock() {
            let _ = engine.push_live_comment(
                comment.text.clone(),
                comment.mode,
                comment.color_rgb,
                comment.time_secs,
            );
        }
    }

    fn layout_danmaku_at(&self, time_secs: f64) -> Option<Vec<PositionedDanmaku>> {
        let mut engine = self.danmaku_layout.lock().ok()?;
        Some(engine.layout_at(time_secs))
    }
}
