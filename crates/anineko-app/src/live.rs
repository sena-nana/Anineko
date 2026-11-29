//! Live production backend runtime wiring all 4 Anineko engine crates into [`crate::AninekoApp`]:
//! - [`anineko_tracker::TrackerService`] (Bangumi OAuth2 / PAT, 5-state collections, episode check-ins, versioned cache)
//! - [`anineko_source::SourceAggregator`] (Mikan + DMHY + online HLS + deterministic `0..=100` quality scoring)
//! - [`anineko_download::DownloadManager`] (`librqbit` + HTTP/HLS + speed limiter + NTFS hardlink + local HTTP Range stream bridge)
//! - [`anineko_media::MediaPlayer`] (dynamic `libmpv` + DX12/ANGLE zero-copy / CPU RGBA / simulated preview + [`VideoFrameSlot`])

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
    BangumiSort, BangumiTracker, OAuthLoopbackSession, SearchSort, SearchSubjectsRequest,
    StoredToken, TrackerError, TrackerService, calendar_to_schedule_days,
};

use crate::services::{
    AppServiceHooks, BangumiAsyncEvent, DiscoverQueryRequest, DiscoverQueryResponse,
};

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
    offline_mode: bool,
    tracker: Arc<TrackerService>,
    sources: Arc<SourceAggregator>,
    source_pref: RwLock<SourcePreference>,
    downloads: DownloadHandle,
    player: Mutex<MediaPlayer>,
    frame_slot: Arc<VideoFrameSlot>,
    last_player_tick: Mutex<Instant>,
    discover_tx: mpsc::Sender<DiscoverQueryResponse>,
    discover_rx: Mutex<mpsc::Receiver<DiscoverQueryResponse>>,
    bangumi_tx: mpsc::Sender<BangumiAsyncEvent>,
    bangumi_rx: Mutex<mpsc::Receiver<BangumiAsyncEvent>>,
    oauth_cancel: Mutex<Option<Arc<AtomicBool>>>,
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
        let (bangumi_tx, bangumi_rx) = mpsc::channel();

        Ok(Arc::new(Self {
            tokio_rt,
            offline_mode: config.offline_mode,
            tracker,
            sources,
            source_pref: RwLock::new(source_pref),
            downloads,
            player: Mutex::new(player),
            frame_slot,
            last_player_tick: Mutex::new(Instant::now()),
            discover_tx,
            discover_rx: Mutex::new(discover_rx),
            bangumi_tx,
            bangumi_rx: Mutex::new(bangumi_rx),
            oauth_cancel: Mutex::new(None),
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
    fn is_live_bangumi_service(&self) -> bool {
        !self.offline_mode
    }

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

    fn request_restore_bangumi_session(&self) -> bool {
        if self.offline_mode {
            return false;
        }
        let tracker = Arc::clone(&self.tracker);
        let tx = self.bangumi_tx.clone();
        self.tokio_rt
            .spawn_blocking(move || match tracker.restore_saved_session() {
                Ok(None) => {
                    let _ = tx.send(BangumiAsyncEvent::SessionMissing);
                }
                Ok(Some(account)) => match tracker.sync_user_collections() {
                    Ok(collections) => {
                        let _ = tx.send(BangumiAsyncEvent::AuthSucceeded {
                            account,
                            collections,
                            synced_at_unix: now_unix_secs(),
                            silent: true,
                        });
                    }
                    Err(TrackerError::Unauthorized) => {
                        let _ = tracker.disconnect();
                        let _ = tx.send(BangumiAsyncEvent::SessionExpired(
                            "保存的 Bangumi 令牌已失效 (HTTP 401)，请重新登录".into(),
                        ));
                    }
                    Err(err) => {
                        let cached = tracker.list_collection(None).unwrap_or_default();
                        let _ = tx.send(BangumiAsyncEvent::AuthSucceeded {
                            account,
                            collections: cached,
                            synced_at_unix: now_unix_secs(),
                            silent: true,
                        });
                        let _ = tx.send(BangumiAsyncEvent::SyncError {
                            operation: "启动同步".into(),
                            message: tracker_error_zh(&err),
                        });
                    }
                },
                Err(TrackerError::Unauthorized) => {
                    let _ = tx.send(BangumiAsyncEvent::SessionExpired(
                        "保存的 Bangumi 令牌已失效或被撤销 (HTTP 401)，请重新登录".into(),
                    ));
                }
                Err(err) => {
                    let _ = tx.send(BangumiAsyncEvent::SyncError {
                        operation: "会话恢复".into(),
                        message: tracker_error_zh(&err),
                    });
                }
            });
        true
    }

    fn submit_bangumi_token_login(&self, access_token: &str) -> bool {
        if self.offline_mode {
            return false;
        }
        let token_str = access_token.trim().to_owned();
        let tracker = Arc::clone(&self.tracker);
        let tx = self.bangumi_tx.clone();
        self.tokio_rt.spawn_blocking(move || {
            let token = StoredToken {
                access_token: token_str,
                refresh_token: None,
                expires_at_unix: None,
                username: None,
            };
            match tracker.connect_with_token(token) {
                Ok(account) => match tracker.sync_user_collections() {
                    Ok(collections) => {
                        let _ = tx.send(BangumiAsyncEvent::AuthSucceeded {
                            account,
                            collections,
                            synced_at_unix: now_unix_secs(),
                            silent: false,
                        });
                    }
                    Err(err) => {
                        let _ = tx.send(BangumiAsyncEvent::AuthSucceeded {
                            account,
                            collections: Vec::new(),
                            synced_at_unix: now_unix_secs(),
                            silent: false,
                        });
                        let _ = tx.send(BangumiAsyncEvent::SyncError {
                            operation: "初始追番同步".into(),
                            message: tracker_error_zh(&err),
                        });
                    }
                },
                Err(err) => {
                    let _ = tx.send(BangumiAsyncEvent::AuthFailed(tracker_error_zh(&err)));
                }
            }
        });
        true
    }

    fn start_bangumi_oauth_login(&self, client_id: &str, client_secret: &str) -> bool {
        if self.offline_mode {
            return false;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = self.oauth_cancel.lock()
            && let Some(prev) = guard.replace(Arc::clone(&cancel))
        {
            prev.store(true, Ordering::SeqCst);
        }

        let client_id = client_id.trim().to_owned();
        let client_secret = client_secret.trim().to_owned();
        let tracker = Arc::clone(&self.tracker);
        let tx = self.bangumi_tx.clone();

        self.tokio_rt.spawn_blocking(move || {
            let session = match OAuthLoopbackSession::bind_ephemeral() {
                Ok(s) => s,
                Err(err) => {
                    let _ = tx.send(BangumiAsyncEvent::AuthFailed(tracker_error_zh(&err)));
                    return;
                }
            };
            let authorize_url = match session.authorize_url(&client_id) {
                Ok(url) => url,
                Err(err) => {
                    let _ = tx.send(BangumiAsyncEvent::AuthFailed(tracker_error_zh(&err)));
                    return;
                }
            };
            let oauth_cfg = session.oauth_config(&client_id);
            let _ = tx.send(BangumiAsyncEvent::OAuthAuthorizeReady { authorize_url });

            let code = match session.wait_for_code(Duration::from_secs(180), &cancel) {
                Ok(code) => code,
                Err(err) => {
                    if cancel.load(Ordering::SeqCst) {
                        let _ = tx.send(BangumiAsyncEvent::OAuthCancelled);
                    } else {
                        let _ = tx.send(BangumiAsyncEvent::AuthFailed(tracker_error_zh(&err)));
                    }
                    return;
                }
            };

            match tracker.connect_with_oauth_code(&oauth_cfg, &client_secret, &code) {
                Ok(account) => match tracker.sync_user_collections() {
                    Ok(collections) => {
                        let _ = tx.send(BangumiAsyncEvent::AuthSucceeded {
                            account,
                            collections,
                            synced_at_unix: now_unix_secs(),
                            silent: false,
                        });
                    }
                    Err(err) => {
                        let _ = tx.send(BangumiAsyncEvent::AuthSucceeded {
                            account,
                            collections: Vec::new(),
                            synced_at_unix: now_unix_secs(),
                            silent: false,
                        });
                        let _ = tx.send(BangumiAsyncEvent::SyncError {
                            operation: "初始追番同步".into(),
                            message: tracker_error_zh(&err),
                        });
                    }
                },
                Err(err) => {
                    let _ = tx.send(BangumiAsyncEvent::AuthFailed(tracker_error_zh(&err)));
                }
            }
        });
        true
    }

    fn cancel_bangumi_oauth_login(&self) {
        if let Ok(mut guard) = self.oauth_cancel.lock()
            && let Some(flag) = guard.take()
        {
            flag.store(true, Ordering::SeqCst);
        }
    }

    fn request_sync_bangumi_collections(&self) -> bool {
        if self.offline_mode {
            return false;
        }
        let tracker = Arc::clone(&self.tracker);
        let tx = self.bangumi_tx.clone();
        self.tokio_rt
            .spawn_blocking(move || match tracker.sync_user_collections() {
                Ok(collections) => {
                    let _ = tx.send(BangumiAsyncEvent::CollectionsSynced {
                        collections,
                        synced_at_unix: now_unix_secs(),
                        silent: false,
                    });
                }
                Err(TrackerError::Unauthorized) => {
                    let _ = tracker.disconnect();
                    let _ = tx.send(BangumiAsyncEvent::SessionExpired(
                        "Bangumi 令牌已过期或被撤销 (HTTP 401)，请重新登录".into(),
                    ));
                }
                Err(err) => {
                    let _ = tx.send(BangumiAsyncEvent::SyncError {
                        operation: "追番同步".into(),
                        message: tracker_error_zh(&err),
                    });
                }
            });
        true
    }

    fn request_refresh_subject_detail(&self, subject_id: u64) -> bool {
        if self.offline_mode {
            return false;
        }
        let tracker = Arc::clone(&self.tracker);
        let tx = self.bangumi_tx.clone();
        self.tokio_rt.spawn_blocking(move || {
            if let Ok(subject) = tracker.fetch_subject(subject_id) {
                let _ = tx.send(BangumiAsyncEvent::SubjectDetailRefreshed(subject));
            }
        });
        true
    }

    fn poll_bangumi_events(&self) -> Vec<BangumiAsyncEvent> {
        let Ok(rx) = self.bangumi_rx.lock() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            out.push(ev);
        }
        out
    }

    fn on_bangumi_disconnect(&self) {
        self.cancel_bangumi_oauth_login();
        let _ = self.tracker.disconnect();
    }

    fn on_collection_updated(&self, subject_id: u64, status: CollectionStatus) {
        let tracker = Arc::clone(&self.tracker);
        let tx = self.bangumi_tx.clone();
        let offline = self.offline_mode;
        self.tokio_rt.spawn_blocking(move || {
            if let Err(err) = tracker.set_collection_status(subject_id, status)
                && !offline
            {
                let _ = tx.send(BangumiAsyncEvent::SyncError {
                    operation: "收藏同步".into(),
                    message: tracker_error_zh(&err),
                });
            }
        });
    }

    fn on_episode_status_updated(&self, subject_id: u64, episode_id: u64, status: EpisodeStatus) {
        let tracker = Arc::clone(&self.tracker);
        let tx = self.bangumi_tx.clone();
        let offline = self.offline_mode;
        self.tokio_rt.spawn_blocking(move || {
            if let Err(err) = tracker.set_episode_status(subject_id, episode_id, status)
                && !offline
            {
                let _ = tx.send(BangumiAsyncEvent::SyncError {
                    operation: "点格子同步".into(),
                    message: tracker_error_zh(&err),
                });
            }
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

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn tracker_error_zh(err: &TrackerError) -> String {
    match err {
        TrackerError::Unauthorized => "Token 无效或已过期 (HTTP 401)".into(),
        TrackerError::InvalidRequest(msg) => format!("请求参数无效：{msg}"),
        TrackerError::Network(msg) => format!("网络请求失败：{msg}"),
        TrackerError::NotFound(id) => format!("未找到条目 #{id}"),
        TrackerError::EpisodeNotFound(id) => format!("未找到章节 #{id}"),
        TrackerError::InvalidResponse(msg) => format!("Bangumi 响应解析失败：{msg}"),
        TrackerError::Storage(msg) => format!("本地凭据/缓存读写失败：{msg}"),
    }
}
