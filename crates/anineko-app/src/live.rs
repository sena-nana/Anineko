//! Live production backend runtime wiring all 4 Anineko engine crates into [`crate::AninekoApp`]:
//! - [`anineko_tracker::TrackerService`] (Bangumi OAuth2 / PAT, 5-state collections, episode check-ins, versioned cache)
//! - [`anineko_source::SourceAggregator`] (Mikan + DMHY + online HLS + deterministic `0..=100` quality scoring)
//! - [`anineko_download::DownloadManager`] (`librqbit` + HTTP/HLS + speed limiter + NTFS hardlink + local HTTP Range stream bridge)
//! - [`anineko_media::MediaPlayer`] (dynamic `libmpv` + DX12/ANGLE zero-copy / CPU RGBA / simulated preview + [`VideoFrameSlot`])

use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::time::{Duration, Instant};

use anineko_core::{
    AppPaths, AppSettings, BangumiAccountConfig, BangumiSubject, CollectionStatus, DownloadId,
    DownloadTaskSnapshot, EpisodeStatus, FilePriority, HdrPreference, MediaSourceItem,
    PlayerSettings, ScheduleDay, SpeedLimitMode, StorageIntent, SuperResolutionPreference,
};
use anineko_download::{
    AddDownloadRequest, DownloadHandle, DownloadManager, DownloadManagerConfig,
    DownloadManagerSnapshot,
};
use anineko_media::{
    DisplayCapabilities, EnhancementStatus, HdrMode, MediaPlayer, MediaPlayerConfig,
    PlaybackSnapshot, SuperResolutionMode, VideoEnhancementConfig, VideoFrameSlot,
};
use anineko_source::{
    MockHlsAdapter, OnlineSourceProvider, SourceAggregator, SourcePreference, SourceQuery,
};
use anineko_tracker::{
    BangumiSort, BangumiTracker, SearchSort, SearchSubjectsRequest, StoredToken, TrackerService,
    calendar_to_schedule_days,
};

use crate::services::{AppServiceHooks, DiscoverQueryRequest, DiscoverQueryResponse};

/// Startup configuration for [`LiveServiceHooks`].
#[derive(Debug, Clone)]
pub struct LiveRuntimeConfig {
    pub paths: AppPaths,
    pub settings: AppSettings,
    /// When `true`, skips live HTTP calls in tracker/source providers (ideal for offline tests).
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
/// and coordinating all 4 real Anineko backend crates.
pub struct LiveServiceHooks {
    tokio_rt: tokio::runtime::Runtime,
    tracker: Arc<TrackerService>,
    sources: Arc<SourceAggregator>,
    source_pref: RwLock<SourcePreference>,
    downloads: DownloadHandle,
    player: Mutex<MediaPlayer>,
    frame_slot: Arc<VideoFrameSlot>,
    last_player_tick: Mutex<Instant>,
    discover_tx: mpsc::Sender<DiscoverQueryResponse>,
    discover_rx: Mutex<mpsc::Receiver<DiscoverQueryResponse>>,
}

impl std::fmt::Debug for LiveServiceHooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveServiceHooks")
            .field("tracker", &self.tracker)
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
            enhancement: player_settings_to_enhancement_config(&config.settings.player),
            display_capabilities_override: None,
        };
        let player = if config.force_simulated_player {
            MediaPlayer::with_simulated_preview(player_cfg)
        } else {
            MediaPlayer::new(player_cfg)
        };
        let frame_slot = player.frame_slot();
        let (discover_tx, discover_rx) = mpsc::channel();

        Ok(Arc::new(Self {
            tokio_rt,
            tracker,
            sources,
            source_pref: RwLock::new(source_pref),
            downloads,
            player: Mutex::new(player),
            frame_slot,
            last_player_tick: Mutex::new(Instant::now()),
            discover_tx,
            discover_rx: Mutex::new(discover_rx),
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

    fn fetch_live_season(
        &self,
        year: u16,
        quarter: u8,
        sort: BangumiSort,
        limit: usize,
    ) -> Option<Vec<BangumiSubject>> {
        self.tracker
            .fetch_season(year, quarter, sort, limit)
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

    fn search_bangumi_request(
        &self,
        request: &SearchSubjectsRequest,
        limit: usize,
    ) -> Option<Vec<BangumiSubject>> {
        self.tracker
            .search_subjects_request(request, limit, 0)
            .ok()
            .map(|r| r.items)
    }

    fn submit_discover_query(&self, query: DiscoverQueryRequest) -> bool {
        let tracker = Arc::clone(&self.tracker);
        let tx = self.discover_tx.clone();
        self.tokio_rt.spawn_blocking(move || {
            if let Ok(result) = tracker.search_subjects_request(&query.request, query.limit, 0) {
                let _ = tx.send(DiscoverQueryResponse {
                    request_id: query.request_id,
                    target: query.target,
                    items: result.items,
                });
            }
        });
        true
    }

    fn poll_discover_responses(&self) -> Vec<DiscoverQueryResponse> {
        let Ok(rx) = self.discover_rx.lock() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while let Ok(resp) = rx.try_recv() {
            out.push(resp);
        }
        out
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

    fn on_playback_open(&self, uri: &str, _subject_id: u64, _episode_id: u64) {
        if let Ok(mut player) = self.player.lock() {
            let _ = player.open(uri);
            let _ = player.play();
            let _ = player.render_frame_to_slot(960, 540);
        }
        if let Ok(mut last) = self.last_player_tick.lock() {
            *last = Instant::now();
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
    }

    fn on_playback_volume(&self, volume: f32) {
        if let Ok(mut player) = self.player.lock() {
            let _ = player.set_volume(volume);
        }
    }

    fn on_video_enhancement_changed(&self, settings: &PlayerSettings) {
        if let Ok(mut player) = self.player.lock() {
            let cfg = player_settings_to_enhancement_config(settings);
            let _ = player.set_enhancement_config(cfg);
        }
    }

    fn query_enhancement_telemetry(&self) -> Option<crate::EnhancementTelemetry> {
        let player = self.player.lock().ok()?;
        let caps = player.display_capabilities();
        let status = player.enhancement_status();
        Some(enhancement_telemetry_from_media(caps, status))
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
}

fn player_settings_to_enhancement_config(settings: &PlayerSettings) -> VideoEnhancementConfig {
    let super_resolution = match settings.super_resolution {
        SuperResolutionPreference::Off => SuperResolutionMode::Off,
        SuperResolutionPreference::NvidiaVsr => SuperResolutionMode::NvidiaVsr,
        SuperResolutionPreference::QualityScaler => SuperResolutionMode::QualityScaler,
    };
    let hdr_mode = match settings.hdr_mode {
        HdrPreference::Auto => HdrMode::Auto,
        HdrPreference::Passthrough => HdrMode::Passthrough,
        HdrPreference::SdrToneMap => HdrMode::SdrToneMap,
        HdrPreference::Off => HdrMode::Off,
    };
    VideoEnhancementConfig {
        super_resolution,
        vsr_quality: settings.vsr_quality.clamp(1, 4),
        hdr_mode,
    }
}

fn enhancement_telemetry_from_media(
    caps: &DisplayCapabilities,
    status: &EnhancementStatus,
) -> crate::EnhancementTelemetry {
    let gpu_name = caps
        .adapter_name
        .clone()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "DX12 硬件渲染器".to_owned());
    let vsr_active = status.active_super_resolution != SuperResolutionMode::Off;
    let vsr_effective_label = match status.active_super_resolution {
        SuperResolutionMode::Off => "VSR 关".to_owned(),
        SuperResolutionMode::NvidiaVsr => format!("RTX VSR L{}", status.vsr_quality.clamp(1, 4)),
        SuperResolutionMode::QualityScaler => {
            if status.requested_super_resolution == SuperResolutionMode::NvidiaVsr {
                "高质量回退".to_owned()
            } else {
                "高质量缩放".to_owned()
            }
        }
    };
    let hdr_active = status.active_hdr_mode != HdrMode::Off;
    let hdr_effective_label = match status.active_hdr_mode {
        HdrMode::Auto => "Auto HDR".to_owned(),
        HdrMode::Passthrough => "HDR 直通".to_owned(),
        HdrMode::SdrToneMap => {
            if status.requested_hdr_mode == HdrMode::Passthrough {
                "色调映射回退".to_owned()
            } else {
                "SDR 色调映射".to_owned()
            }
        }
        HdrMode::Off => "HDR 关".to_owned(),
    };
    crate::EnhancementTelemetry {
        gpu_name,
        nvidia_gpu_detected: caps.is_nvidia_gpu,
        vsr_supported: caps.is_nvidia_gpu,
        display_hdr_supported: caps.display_hdr_supported || caps.display_hdr_enabled,
        display_max_luminance_nits: caps
            .max_luminance_nits
            .map_or(0, |nits| nits.round().max(0.0) as u32),
        vsr_active,
        vsr_effective_label,
        hdr_active,
        hdr_effective_label,
        fallback_reason: status.fallback_reason.clone(),
    }
}
