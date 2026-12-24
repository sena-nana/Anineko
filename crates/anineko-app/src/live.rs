//! Live production backend runtime wiring all 4 Anineko engine crates into [`crate::AninekoApp`]:
//! - [`anineko_tracker::TrackerService`] (Bangumi OAuth2 / PAT, 5-state collections, episode check-ins, versioned cache)
//! - [`anineko_source::SourceAggregator`] (Mikan + DMHY + online HLS + deterministic `0..=100` quality scoring)
//! - [`anineko_download::DownloadManager`] (`librqbit` + HTTP/HLS + speed limiter + NTFS hardlink + local HTTP Range stream bridge)
//! - [`anineko_media::MediaPlayer`] (dynamic `libmpv` + DX12/ANGLE zero-copy / CPU RGBA / simulated preview + [`VideoFrameSlot`])

use crate::services::{
    BangumiHooks, DanmakuHooks, DownloadHooks, LibraryHooks, NetworkHooks, PlaybackHooks,
    SourceHooks,
};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anineko_core::{
    AppPaths, AppSettings, AspectRatioMode, BangumiAccountConfig, BangumiSubject, CollectionStatus,
    DownloadId, DownloadTaskSnapshot, EpisodeStatus, FilePriority, HdrPreference, LocalMediaItem,
    MediaSourceItem, NetworkProxySettings, PlayerSettings, RssRuleKind, RssSeenEpisodeRecord,
    RssSubscriptionRule, ScheduleDay, StorageIntent, StreamingSourceConfig, StreamingSourceKind,
    SuperResolutionPreference, title_before_season,
};
use anineko_danmaku::{
    DandanplayClient, DandanplayConfig, DanmakuError, DanmakuMatchQuery, DanmakuProvider,
    DemoDanmakuProvider, compute_dandanplay_hash,
};
use anineko_download::{
    AddDownloadRequest, DownloadHandle, DownloadManager, DownloadManagerConfig,
    DownloadManagerSnapshot,
};
use anineko_media::{
    DisplayCapabilities, EnhancementStatus, HdrMode, MediaPlaybackHeaders, MediaPlayer,
    MediaPlayerConfig, PlaybackSnapshot, PlayerBackendState, SuperResolutionMode,
    VideoEnhancementConfig, VideoFrameSlot, loaded_libmpv_info,
};
use anineko_source::{
    MockHlsAdapter, OnlineSourceProvider, SourceAggregator, SourcePreference, SourceQuery,
    build_source_agent_with_proxy, default_source_agent_with_proxy, evaluate_rss_candidates,
    fetch_animeko_subscription_with_proxy, fetch_rss_feed_with_agent, match_release,
};
use anineko_tracker::{
    AniSkipCacheStore, BangumiClient, BangumiClientConfig, BangumiSort, BangumiTracker,
    BroadcastCache, OAuthLoopbackSession, SearchSort, SearchSubjectsRequest, SessionRestoreOutcome,
    StoredToken, TrackerError, TrackerService, calendar_to_schedule_days, fetch_aniskip_segments,
    fetch_broadcast_slots,
};

use crate::SubjectId;
use crate::is_synthetic_local_subject_id;
use crate::services::{
    BangumiAsyncEvent, CachedBangumiStartupState, DanmakuFetchRequest, DanmakuFetchResult,
    DiscoverQueryRequest, DiscoverQueryResponse, DownloadAsyncEvent, LocalLibraryScanResult,
    PlayerRuntimeInfo, ProxyTestResult, RssPollResult, SkipSegmentsResponse, SourcesQueryResponse,
    SubscriptionAsyncEvent,
};

/// Target cadence for the dedicated background video playback pump (~60 FPS).
const PLAYER_PUMP_CADENCE: Duration = Duration::from_millis(16);

#[derive(Debug)]
enum PlayerCommand {
    Open {
        uri: String,
        headers: MediaPlaybackHeaders,
        start_position_secs: Option<f64>,
    },
    SetPlaying(bool),
    Seek(f64),
    SetVolume(f32),
    SetSpeed(f64),
    SetAudioTrack(Option<i64>),
    SetSubtitleTrack(Option<i64>),
    AddExternalSubtitle(String),
    SetEnhancement(VideoEnhancementConfig),
    SetAspectRatio(AspectRatioMode),
    TakeScreenshot {
        path: PathBuf,
        ack: mpsc::SyncSender<Result<(), String>>,
    },
    SetSubtitleDelay(f64),
    SetSubtitleScale(f64),
    SetDx12ZeroCopy(bool),
    SetAssOverlay {
        res_x: u32,
        res_y: u32,
        ass_events: String,
    },
    ClearAssOverlay,
    ReloadRuntime(Option<String>),
    Shutdown,
}

#[derive(Debug, Default)]
struct PlayerPumpQueue {
    commands: VecDeque<PlayerCommand>,
    playing: bool,
    watch_active: bool,
    shutdown: bool,
}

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
    /// Allows falling back to simulated preview frames when `libmpv` is missing.
    pub allow_simulated_player_fallback: bool,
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
            allow_simulated_player_fallback: false,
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
            allow_simulated_player_fallback: true,
        }
    }
}

/// Production implementation of [`AppServiceHooks`] owning the background Tokio runtime
/// and coordinating all 4 real Anineko backend crates.
pub struct LiveServiceHooks {
    tokio_rt: tokio::runtime::Runtime,
    offline_mode: bool,
    proxy: Arc<RwLock<NetworkProxySettings>>,
    streaming_sources_cache: RwLock<Vec<StreamingSourceConfig>>,
    tracker: Arc<TrackerService>,
    sources: RwLock<Arc<SourceAggregator>>,
    source_pref: RwLock<SourcePreference>,
    downloads: DownloadHandle,
    last_dl_revision: Mutex<u64>,
    player_pump: Arc<(Mutex<PlayerPumpQueue>, Condvar)>,
    player_thread: Mutex<Option<JoinHandle<()>>>,
    latest_playback_snapshot: Arc<RwLock<Option<PlaybackSnapshot>>>,
    latest_enhancement: Arc<RwLock<crate::EnhancementTelemetry>>,
    player_unavailable_reason: Arc<RwLock<Option<String>>>,
    player_runtime_info: Arc<RwLock<PlayerRuntimeInfo>>,
    render_target: Arc<(AtomicU32, AtomicU32)>,
    frame_slot: Arc<VideoFrameSlot>,
    discover_tx: mpsc::Sender<DiscoverQueryResponse>,
    discover_rx: Mutex<mpsc::Receiver<DiscoverQueryResponse>>,
    bangumi_tx: mpsc::Sender<BangumiAsyncEvent>,
    bangumi_rx: Mutex<mpsc::Receiver<BangumiAsyncEvent>>,
    sources_tx: mpsc::Sender<SourcesQueryResponse>,
    sources_rx: Mutex<mpsc::Receiver<SourcesQueryResponse>>,
    subscription_tx: mpsc::Sender<SubscriptionAsyncEvent>,
    subscription_rx: Mutex<mpsc::Receiver<SubscriptionAsyncEvent>>,
    download_events_tx: mpsc::Sender<DownloadAsyncEvent>,
    download_events_rx: Mutex<mpsc::Receiver<DownloadAsyncEvent>>,
    library_scan_tx: mpsc::Sender<Vec<LocalMediaItem>>,
    library_scan_rx: Mutex<mpsc::Receiver<Vec<LocalMediaItem>>>,
    library_scan_full_tx: mpsc::Sender<LocalLibraryScanResult>,
    library_scan_full_rx: Mutex<mpsc::Receiver<LocalLibraryScanResult>>,
    proxy_test_tx: mpsc::Sender<ProxyTestResult>,
    proxy_test_rx: Mutex<mpsc::Receiver<ProxyTestResult>>,
    source_test_tx: mpsc::Sender<(String, ProxyTestResult)>,
    source_test_rx: Mutex<mpsc::Receiver<(String, ProxyTestResult)>>,
    rss_tx: mpsc::Sender<Vec<RssPollResult>>,
    rss_rx: Mutex<mpsc::Receiver<Vec<RssPollResult>>>,
    aniskip_cache_path: PathBuf,
    aniskip_cache: Arc<Mutex<AniSkipCacheStore>>,
    aniskip_tx: mpsc::Sender<SkipSegmentsResponse>,
    aniskip_rx: Mutex<mpsc::Receiver<SkipSegmentsResponse>>,
    danmaku_tx: mpsc::Sender<DanmakuFetchResult>,
    danmaku_rx: Mutex<mpsc::Receiver<DanmakuFetchResult>>,
    air_times_rx: Mutex<mpsc::Receiver<BTreeMap<u64, u16>>>,
    oauth_cancel: Mutex<Option<Arc<AtomicBool>>>,
    shut_down: AtomicBool,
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

        let http_proxy = if config.offline_mode {
            None
        } else {
            config.settings.proxy.effective_http_proxy_url()
        };

        // 1. Bangumi TrackerService (with versioned cache + OS keyring/file token store)
        let tracker = if config.offline_mode {
            Arc::new(TrackerService::offline_only(
                config.paths.cache_dir.join("tracker_cache.json"),
            ))
        } else {
            let svc = Arc::new(TrackerService::with_app_paths(&config.paths));
            svc.set_proxy(http_proxy.clone());
            svc
        };

        // 2. Multi-source aggregator built from persisted streaming_sources in production;
        //    MockHLS in offline tests.
        let sources = if config.offline_mode {
            let mut agg = SourceAggregator::new();
            agg.register(Box::new(OnlineSourceProvider::new(
                MockHlsAdapter::default(),
            )));
            RwLock::new(Arc::new(agg))
        } else {
            RwLock::new(Arc::new(SourceAggregator::from_configs_with_proxy(
                &config.settings.streaming_sources,
                http_proxy.as_deref(),
            )))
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
        dl_cfg.http_proxy_url = http_proxy.clone();
        dl_cfg.socks5_proxy_url = if config.offline_mode {
            None
        } else {
            config.settings.proxy.effective_bt_socks5_url()
        };
        let downloads = tokio_rt
            .block_on(DownloadManager::start(dl_cfg))
            .map_err(|err| format!("failed to start DownloadManager: {err}"))?;

        // 4. MediaPlayer (dynamic libmpv + DX12/ANGLE zero-copy / CPU RGBA fallback / unavailable)
        //    In production mode, defer DLL probing, DXGI enumeration, and libmpv context creation
        //    onto `anineko-player-pump` so desktop startup is never blocked before frame 0.
        let player_cfg = MediaPlayerConfig {
            prefer_dx12_zero_copy: config.settings.player.prefer_dx12_zero_copy,
            allow_simulated_fallback: config.allow_simulated_player_fallback
                || config.force_simulated_player,
            default_volume: config.settings.player.volume,
            simulated_resolution: (960, 540),
            simulated_duration_secs: 1440.0,
            audio_output: config.offline_mode.then(|| "null".into()),
            enhancement: player_settings_to_enhancement_config(&config.settings.player),
            display_capabilities_override: None,
            custom_libmpv_path: config.settings.player.custom_libmpv_path.clone(),
        };
        let initial_aspect = config.settings.player.aspect_ratio;
        let frame_slot = Arc::new(VideoFrameSlot::new());
        let (prebuilt_player, initial_enhancement, initial_unavailable, initial_runtime_info) =
            if config.force_simulated_player {
                let mut player = MediaPlayer::with_simulated_preview_and_slot(
                    player_cfg.clone(),
                    Arc::clone(&frame_slot),
                );
                let _ = player.set_aspect_ratio(
                    initial_aspect.mpv_aspect_override(),
                    initial_aspect.keepaspect(),
                );
                let enhancement = enhancement_telemetry_from_media(
                    player.display_capabilities(),
                    player.enhancement_status(),
                );
                let info = runtime_info_from_player(&player);
                let unavailable = info.unavailable_reason.clone();
                (Some(player), enhancement, unavailable, info)
            } else {
                (
                    None,
                    crate::EnhancementTelemetry::from_settings(&config.settings.player),
                    None,
                    PlayerRuntimeInfo::default(),
                )
            };

        let latest_playback_snapshot = Arc::new(RwLock::new(None));
        let latest_enhancement = Arc::new(RwLock::new(initial_enhancement));
        let player_unavailable_reason = Arc::new(RwLock::new(initial_unavailable));
        let player_runtime_info = Arc::new(RwLock::new(initial_runtime_info));
        let render_target = Arc::new((AtomicU32::new(1280), AtomicU32::new(720)));
        let player_pump = Arc::new((Mutex::new(PlayerPumpQueue::default()), Condvar::new()));

        let pump_queue = Arc::clone(&player_pump);
        let pump_snapshot = Arc::clone(&latest_playback_snapshot);
        let pump_enhancement = Arc::clone(&latest_enhancement);
        let pump_unavailable = Arc::clone(&player_unavailable_reason);
        let pump_runtime_info = Arc::clone(&player_runtime_info);
        let pump_target = Arc::clone(&render_target);
        let pump_slot = Arc::clone(&frame_slot);
        let player_thread = std::thread::Builder::new()
            .name("anineko-player-pump".into())
            .spawn(move || {
                let mut player = prebuilt_player
                    .unwrap_or_else(|| MediaPlayer::with_frame_slot(player_cfg, pump_slot));
                let _ = player.set_aspect_ratio(
                    initial_aspect.mpv_aspect_override(),
                    initial_aspect.keepaspect(),
                );
                let info = runtime_info_from_player(&player);
                if let Ok(mut guard) = pump_unavailable.write() {
                    *guard = info.unavailable_reason.clone();
                }
                if let Ok(mut guard) = pump_runtime_info.write() {
                    *guard = info;
                }
                let enhancement = enhancement_telemetry_from_media(
                    player.display_capabilities(),
                    player.enhancement_status(),
                );
                if let Ok(mut guard) = pump_enhancement.write() {
                    *guard = enhancement;
                }
                run_player_pump_loop(
                    player,
                    pump_queue,
                    pump_snapshot,
                    pump_enhancement,
                    pump_unavailable,
                    pump_runtime_info,
                    pump_target,
                );
            })
            .map_err(|err| format!("failed to spawn anineko-player-pump thread: {err}"))?;

        let (discover_tx, discover_rx) = mpsc::channel();
        let (bangumi_tx, bangumi_rx) = mpsc::channel();
        let (sources_tx, sources_rx) = mpsc::channel();
        let (subscription_tx, subscription_rx) = mpsc::channel();
        let (download_events_tx, download_events_rx) = mpsc::channel();
        let (library_scan_tx, library_scan_rx) = mpsc::channel();
        let (library_scan_full_tx, library_scan_full_rx) = mpsc::channel();
        let (proxy_test_tx, proxy_test_rx) = mpsc::channel();
        let (source_test_tx, source_test_rx) = mpsc::channel();
        let (rss_tx, rss_rx) = mpsc::channel();
        let (aniskip_tx, aniskip_rx) = mpsc::channel();
        let (danmaku_tx, danmaku_rx) = mpsc::channel();
        let proxy = Arc::new(RwLock::new(config.settings.proxy.clone()));
        let (air_times_tx, air_times_rx) = mpsc::channel();
        tokio_rt.spawn(keep_air_times_fresh(
            config.paths.broadcast_cache_file(),
            Arc::clone(&proxy),
            config.offline_mode,
            air_times_tx,
        ));
        let aniskip_cache_path = config.paths.aniskip_cache_file();
        let initial_aniskip_cache =
            anineko_core::storage::load_json_versioned::<AniSkipCacheStore>(&aniskip_cache_path, 1)
                .ok()
                .flatten()
                .map(|env| env.payload)
                .unwrap_or_default();
        let aniskip_cache = Arc::new(Mutex::new(initial_aniskip_cache));

        Ok(Arc::new(Self {
            tokio_rt,
            offline_mode: config.offline_mode,
            proxy,
            streaming_sources_cache: RwLock::new(config.settings.streaming_sources.clone()),
            tracker,
            sources,
            source_pref: RwLock::new(source_pref),
            downloads,
            last_dl_revision: Mutex::new(0),
            player_pump,
            player_thread: Mutex::new(Some(player_thread)),
            latest_playback_snapshot,
            latest_enhancement,
            player_unavailable_reason,
            player_runtime_info,
            render_target,
            frame_slot,
            discover_tx,
            discover_rx: Mutex::new(discover_rx),
            bangumi_tx,
            bangumi_rx: Mutex::new(bangumi_rx),
            sources_tx,
            sources_rx: Mutex::new(sources_rx),
            subscription_tx,
            subscription_rx: Mutex::new(subscription_rx),
            download_events_tx,
            download_events_rx: Mutex::new(download_events_rx),
            library_scan_tx,
            library_scan_rx: Mutex::new(library_scan_rx),
            library_scan_full_tx,
            library_scan_full_rx: Mutex::new(library_scan_full_rx),
            proxy_test_tx,
            proxy_test_rx: Mutex::new(proxy_test_rx),
            source_test_tx,
            source_test_rx: Mutex::new(source_test_rx),
            rss_tx,
            rss_rx: Mutex::new(rss_rx),
            aniskip_cache_path,
            aniskip_cache,
            aniskip_tx,
            aniskip_rx: Mutex::new(aniskip_rx),
            danmaku_tx,
            danmaku_rx: Mutex::new(danmaku_rx),
            air_times_rx: Mutex::new(air_times_rx),
            oauth_cancel: Mutex::new(None),
            shut_down: AtomicBool::new(false),
        }))
    }

    fn enqueue_player_command(&self, cmd: PlayerCommand) {
        let (queue_lock, cvar) = &*self.player_pump;
        if let Ok(mut queue) = queue_lock.lock() {
            match &cmd {
                PlayerCommand::Open { .. } => {
                    queue.playing = true;
                }
                PlayerCommand::SetPlaying(playing) => {
                    queue.playing = *playing;
                }
                PlayerCommand::Seek(_) => {
                    // Coalesce queued seek commands so rapid scrubbing never builds backlog.
                    if matches!(queue.commands.back(), Some(PlayerCommand::Seek(_))) {
                        queue.commands.pop_back();
                    }
                }
                PlayerCommand::SetVolume(_) => {
                    if matches!(queue.commands.back(), Some(PlayerCommand::SetVolume(_))) {
                        queue.commands.pop_back();
                    }
                }
                PlayerCommand::Shutdown => {
                    queue.shutdown = true;
                }
                PlayerCommand::SetSpeed(_)
                | PlayerCommand::SetAudioTrack(_)
                | PlayerCommand::SetSubtitleTrack(_)
                | PlayerCommand::AddExternalSubtitle(_)
                | PlayerCommand::SetEnhancement(_)
                | PlayerCommand::SetAspectRatio(_)
                | PlayerCommand::TakeScreenshot { .. }
                | PlayerCommand::SetSubtitleDelay(_)
                | PlayerCommand::SetSubtitleScale(_)
                | PlayerCommand::SetDx12ZeroCopy(_)
                | PlayerCommand::ReloadRuntime(_) => {}
                PlayerCommand::SetAssOverlay { .. } | PlayerCommand::ClearAssOverlay => {
                    while matches!(
                        queue.commands.back(),
                        Some(PlayerCommand::SetAssOverlay { .. } | PlayerCommand::ClearAssOverlay)
                    ) {
                        queue.commands.pop_back();
                    }
                }
            }
            queue.commands.push_back(cmd);
            cvar.notify_one();
        }
    }

    fn stop_player_pump(&self) {
        let (queue_lock, cvar) = &*self.player_pump;
        if let Ok(mut queue) = queue_lock.lock() {
            queue.shutdown = true;
            queue.commands.push_back(PlayerCommand::Shutdown);
            cvar.notify_all();
        }
        if let Ok(mut handle_guard) = self.player_thread.lock()
            && let Some(handle) = handle_guard.take()
        {
            let _ = handle.join();
        }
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
    pub fn sources(&self) -> Arc<SourceAggregator> {
        self.sources
            .read()
            .map(|guard| Arc::clone(&guard))
            .unwrap_or_else(|_| Arc::new(SourceAggregator::new()))
    }

    /// Updates the cached source scoring preference from refreshed [`AppSettings`].
    pub fn update_source_preferences(&self, settings: &AppSettings) {
        if let Ok(mut pref) = self.source_pref.write() {
            *pref = SourcePreference::from_app_settings(settings);
        }
    }

    /// Explicitly stops the playback pump thread, flushes dirty tracker & download persistence,
    /// and shuts down the background download manager cleanly.
    pub fn shutdown(&self) {
        self.stop_player_pump();
        let _ = self.tracker.flush_cache_if_dirty();
        if self.shut_down.swap(true, Ordering::SeqCst) {
            return;
        }
        let handle = self.downloads.clone();
        self.tokio_rt.block_on(async move {
            let _ = tokio::time::timeout(Duration::from_secs(2), handle.flush_persistence()).await;
            handle.shutdown().await;
        });
    }
}

impl Drop for LiveServiceHooks {
    fn drop(&mut self) {
        self.stop_player_pump();
        let _ = self.tracker.flush_cache_if_dirty();
        if self.shut_down.swap(true, Ordering::SeqCst) {
            return;
        }
        let handle = self.downloads.clone();
        self.tokio_rt.block_on(async move {
            let _ =
                tokio::time::timeout(Duration::from_millis(500), handle.flush_persistence()).await;
            handle.shutdown().await;
        });
    }
}

impl BangumiHooks for LiveServiceHooks {
    fn is_live_bangumi_service(&self) -> bool {
        !self.offline_mode
    }

    fn load_cached_bangumi_state(&self) -> Option<CachedBangumiStartupState> {
        if self.offline_mode {
            return None;
        }
        let (account, subjects, schedule) = self.tracker.cached_startup_state()?;
        Some(CachedBangumiStartupState {
            account,
            subjects,
            schedule,
        })
    }

    fn ensure_cached_subject(&self, subject: &BangumiSubject) {
        self.tracker.cache_subject_if_missing(subject.clone());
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
            oauth_client_id: None,
            oauth_client_secret: None,
            oauth_redirect_uri: None,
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
            .spawn_blocking(move || match tracker.restore_saved_session_status() {
                Ok(SessionRestoreOutcome::Missing) => {
                    let _ = tx.send(BangumiAsyncEvent::SessionMissing);
                }
                Ok(SessionRestoreOutcome::Verified(account)) => {
                    match tracker.sync_user_collections() {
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
                            let cached = tracker.cached_collections(None).unwrap_or_default();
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
                    }
                }
                Ok(SessionRestoreOutcome::OfflineCached { account, reason }) => {
                    let cached = tracker.cached_collections(None).unwrap_or_default();
                    let _ = tx.send(BangumiAsyncEvent::AuthSucceeded {
                        account,
                        collections: cached,
                        synced_at_unix: now_unix_secs(),
                        silent: true,
                    });
                    let _ = tx.send(BangumiAsyncEvent::SyncError {
                        operation: "启动同步".into(),
                        message: format!("网络不可达，已载入本地缓存：{reason}"),
                    });
                }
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
                oauth_client_id: None,
                oauth_client_secret: None,
                oauth_redirect_uri: None,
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
            let session = match OAuthLoopbackSession::bind_registered() {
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
        if self.offline_mode || subject_id == 0 || is_synthetic_local_subject_id(subject_id) {
            return false;
        }
        let tracker = Arc::clone(&self.tracker);
        let tx = self.bangumi_tx.clone();
        self.tokio_rt
            .spawn_blocking(move || match tracker.fetch_subject(subject_id) {
                Ok(subject) => {
                    let _ = tx.send(BangumiAsyncEvent::SubjectDetailRefreshed(subject));
                }
                Err(err) => {
                    let _ = tx.send(BangumiAsyncEvent::SubjectDetailFailed {
                        subject_id,
                        message: tracker_error_zh(&err),
                    });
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

    fn poll_air_times(&self) -> Option<BTreeMap<u64, u16>> {
        self.air_times_rx.lock().ok()?.try_iter().last()
    }

    fn on_bangumi_disconnect(&self) {
        self.cancel_bangumi_oauth_login();
        let _ = self.tracker.disconnect();
    }

    fn on_collection_updated(&self, subject_id: u64, status: CollectionStatus) {
        if subject_id == 0 || is_synthetic_local_subject_id(subject_id) {
            return;
        }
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

    fn on_subject_review_updated(
        &self,
        subject_id: u64,
        status: CollectionStatus,
        rate: Option<u8>,
        comment: Option<String>,
        tags: Vec<String>,
    ) {
        if subject_id == 0 || is_synthetic_local_subject_id(subject_id) {
            return;
        }
        let tracker = Arc::clone(&self.tracker);
        let tx = self.bangumi_tx.clone();
        let offline = self.offline_mode;
        self.tokio_rt.spawn_blocking(move || {
            if let Err(err) = tracker.update_subject_review(subject_id, status, rate, comment, tags)
                && !offline
            {
                let _ = tx.send(BangumiAsyncEvent::SyncError {
                    operation: "评分与短评同步".into(),
                    message: tracker_error_zh(&err),
                });
            }
        });
    }

    fn on_episode_status_updated(&self, subject_id: u64, episode_id: u64, status: EpisodeStatus) {
        if subject_id == 0 || is_synthetic_local_subject_id(subject_id) {
            return;
        }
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
        let mut seen_ids = HashSet::new();
        for (_, items) in calendar {
            for sub in items {
                if seen_ids.insert(sub.id) {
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
            match tracker.search_subjects_request(&query.request, query.limit, query.offset) {
                Ok(result) => {
                    let loaded_end = query.offset + result.items.len();
                    let has_more = !result.items.is_empty() && loaded_end < result.total as usize;
                    let _ = tx.send(DiscoverQueryResponse {
                        request_id: query.request_id,
                        target: query.target,
                        offset: query.offset,
                        items: result.items,
                        has_more,
                        error: None,
                    });
                }
                Err(err) => {
                    let _ = tx.send(DiscoverQueryResponse {
                        request_id: query.request_id,
                        target: query.target,
                        offset: query.offset,
                        items: Vec::new(),
                        has_more: false,
                        error: Some(tracker_error_zh(&err)),
                    });
                }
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
}

impl SourceHooks for LiveServiceHooks {
    fn query_sources(&self, query: &SourceQuery) -> Option<Vec<MediaSourceItem>> {
        let pref = self
            .source_pref
            .read()
            .map(|p| p.clone())
            .unwrap_or_default();
        self.sources()
            .search(query, &pref)
            .ok()
            .filter(|items| !items.is_empty())
    }

    fn submit_sources_query(
        &self,
        subject_id: SubjectId,
        episode_number: f32,
        query: SourceQuery,
    ) -> bool {
        let sources = self.sources();
        let pref = self
            .source_pref
            .read()
            .map(|p| p.clone())
            .unwrap_or_default();
        let tx = self.sources_tx.clone();
        self.tokio_rt.spawn_blocking(move || {
            let report = sources.search_with_report(&query, &pref);
            let failures = report
                .failures
                .into_iter()
                .map(|f| (f.provider_id, f.error))
                .collect();
            let _ = tx.send(SourcesQueryResponse {
                subject_id,
                episode_number,
                items: report.items,
                failures,
            });
        });
        true
    }

    fn poll_sources_responses(&self) -> Vec<SourcesQueryResponse> {
        let Ok(rx) = self.sources_rx.lock() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while let Ok(resp) = rx.try_recv() {
            out.push(resp);
        }
        out
    }

    fn on_streaming_sources_changed(&self, configs: &[StreamingSourceConfig]) {
        if let Ok(mut cache) = self.streaming_sources_cache.write() {
            *cache = configs.to_vec();
        }
        if self.offline_mode {
            return;
        }
        let proxy_url = self
            .proxy
            .read()
            .ok()
            .and_then(|p| p.effective_http_proxy_url());
        let updated = Arc::new(SourceAggregator::from_configs_with_proxy(
            configs,
            proxy_url.as_deref(),
        ));
        if let Ok(mut guard) = self.sources.write() {
            *guard = updated;
        }
    }

    fn submit_fetch_source_subscription(&self, subscription_id: String, url: String) -> bool {
        let tx = self.subscription_tx.clone();
        let proxy_url = if self.offline_mode {
            None
        } else {
            self.proxy
                .read()
                .ok()
                .and_then(|p| p.effective_http_proxy_url())
        };
        self.tokio_rt.spawn_blocking(move || {
            match fetch_animeko_subscription_with_proxy(&url, proxy_url.as_deref()) {
                Ok(sources) => {
                    let _ = tx.send(SubscriptionAsyncEvent::Synced {
                        subscription_id,
                        sources,
                        synced_at_unix: now_unix_secs(),
                    });
                }
                Err(err) => {
                    let _ = tx.send(SubscriptionAsyncEvent::Failed {
                        subscription_id,
                        error: err.to_string(),
                    });
                }
            }
        });
        true
    }

    fn poll_subscription_events(&self) -> Vec<SubscriptionAsyncEvent> {
        let Ok(rx) = self.subscription_rx.lock() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            out.push(ev);
        }
        out
    }

    fn submit_source_connectivity_test(
        &self,
        source_id: &str,
        url: &str,
        proxy: &NetworkProxySettings,
    ) -> bool {
        let trimmed = url.trim().to_owned();
        if trimmed.is_empty() {
            return false;
        }
        let sid = source_id.to_owned();
        let proxy_url = proxy.effective_http_proxy_url();
        let tx = self.source_test_tx.clone();
        self.tokio_rt.spawn_blocking(move || {
            let proxy_cfg = proxy_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|raw| ureq::Proxy::new(raw).ok());
            let agent = ureq::Agent::config_builder()
                .timeout_connect(Some(std::time::Duration::from_secs(5)))
                .timeout_global(Some(std::time::Duration::from_secs(8)))
                .http_status_as_error(false)
                .proxy(proxy_cfg)
                .build()
                .new_agent();
            let start = std::time::Instant::now();
            let result = match agent.head(&trimmed).call() {
                Ok(resp) => {
                    let ms = start.elapsed().as_millis() as u64;
                    let code = resp.status().as_u16();
                    if code < 500 {
                        ProxyTestResult {
                            success: true,
                            latency_ms: Some(ms),
                            message: format!("可用 · {ms} ms (HTTP {code})"),
                        }
                    } else {
                        ProxyTestResult {
                            success: false,
                            latency_ms: Some(ms),
                            message: format!("服务端返回异常状态 ({code})"),
                        }
                    }
                }
                Err(_) => match agent.get(&trimmed).call() {
                    Ok(resp) => {
                        let ms = start.elapsed().as_millis() as u64;
                        let code = resp.status().as_u16();
                        ProxyTestResult {
                            success: code < 500,
                            latency_ms: Some(ms),
                            message: if code < 500 {
                                format!("可用 · {ms} ms (HTTP {code})")
                            } else {
                                format!("服务端返回异常状态 ({code})")
                            },
                        }
                    }
                    Err(err) => ProxyTestResult {
                        success: false,
                        latency_ms: None,
                        message: format!("连接失败：{err}"),
                    },
                },
            };
            let _ = tx.send((sid, result));
        });
        true
    }

    fn poll_source_test_results(&self) -> Vec<(String, ProxyTestResult)> {
        let mut out = Vec::new();
        if let Ok(rx) = self.source_test_rx.lock() {
            while let Ok(item) = rx.try_recv() {
                out.push(item);
            }
        }
        out
    }

    fn on_source_preferences_changed(&self, settings: &AppSettings) {
        self.update_source_preferences(settings);
    }

    fn submit_rss_poll(
        &self,
        rules: Vec<RssSubscriptionRule>,
        seen: Vec<RssSeenEpisodeRecord>,
        settings: AppSettings,
    ) -> bool {
        if self.offline_mode || rules.is_empty() {
            return false;
        }
        let bt_configs: Vec<StreamingSourceConfig> = self
            .streaming_sources_cache
            .read()
            .map(|list| {
                list.iter()
                    .filter(|c| {
                        c.enabled
                            && matches!(
                                c.kind,
                                StreamingSourceKind::Mikan { .. }
                                    | StreamingSourceKind::Dmhy { .. }
                                    | StreamingSourceKind::BangumiMoe { .. }
                                    | StreamingSourceKind::AcgRip { .. }
                                    | StreamingSourceKind::Nyaa { .. }
                                    | StreamingSourceKind::AnimesGarden { .. }
                                    | StreamingSourceKind::Kisssub { .. }
                                    | StreamingSourceKind::GenericRss { .. }
                            )
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let tx = self.rss_tx.clone();
        self.tokio_rt.spawn_blocking(move || {
            let proxy_url = settings.proxy.effective_http_proxy_url();
            let prefs = SourcePreference::from_app_settings(&settings);
            let agent = default_source_agent_with_proxy(proxy_url.as_deref());
            let bt_agg =
                SourceAggregator::from_configs_with_proxy(&bt_configs, proxy_url.as_deref());
            let checked_at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);

            let mut results = Vec::with_capacity(rules.len());
            for rule in rules {
                if !rule.enabled {
                    continue;
                }
                let seen_for_rule: Vec<RssSeenEpisodeRecord> = seen
                    .iter()
                    .filter(|s| s.rule_id == rule.id)
                    .cloned()
                    .collect();

                let (raw_items, error) = if let Some(url) = rule
                    .rss_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    match fetch_rss_feed_with_agent(url, &rule.id, &rule.name, &agent) {
                        Ok(items) => (items, None),
                        Err(err) => (Vec::new(), Some(err.to_string())),
                    }
                } else if let RssRuleKind::SingleAnime {
                    subject_id, title, ..
                } = &rule.kind
                {
                    let mut query = SourceQuery::new(title.clone()).with_subject(*subject_id);
                    query.season = rule.season;
                    query.series_keyword = title_before_season(title).map(str::to_owned);
                    let report = bt_agg.search_with_report(&query, &prefs);
                    let err = if report.items.is_empty() && !report.failures.is_empty() {
                        Some(
                            report
                                .failures
                                .iter()
                                .map(|f| format!("{}: {}", f.provider_id, f.error))
                                .collect::<Vec<_>>()
                                .join("; "),
                        )
                    } else {
                        None
                    };
                    (report.items, err)
                } else {
                    (Vec::new(), Some("未指定 RSS 地址".to_owned()))
                };

                let matched = evaluate_rss_candidates(&rule, &raw_items, &seen_for_rule, &prefs);
                results.push(RssPollResult {
                    rule_id: rule.id.clone(),
                    checked_at_unix: checked_at,
                    matched,
                    error,
                });
            }
            let _ = tx.send(results);
        });
        true
    }

    fn poll_rss_results(&self) -> Vec<RssPollResult> {
        let mut out = Vec::new();
        if let Ok(rx) = self.rss_rx.lock() {
            while let Ok(mut batch) = rx.try_recv() {
                out.append(&mut batch);
            }
        }
        out
    }
}

impl DownloadHooks for LiveServiceHooks {
    fn on_download_enqueued(&self, request: &AddDownloadRequest) -> Option<DownloadTaskSnapshot> {
        let _ = self.submit_download_enqueue(request);
        None
    }

    fn submit_download_enqueue(&self, request: &AddDownloadRequest) -> bool {
        let handle = self.downloads.clone();
        let req = request.clone();
        let uri_lower = req.uri.trim().to_ascii_lowercase();
        let is_torrent = uri_lower.starts_with("magnet:") || uri_lower.contains(".torrent");
        let tx = self.download_events_tx.clone();

        self.tokio_rt.spawn(async move {
            let fut = async {
                if is_torrent {
                    handle.add_magnet(req, None).await
                } else {
                    handle.add_http(req, None).await
                }
            };
            match tokio::time::timeout(Duration::from_secs(25), fut).await {
                Ok(Ok(added_id)) => {
                    let snap = handle.latest_snapshot();
                    if let Some(task) = snap.tasks.into_iter().find(|t| t.id == added_id) {
                        let _ = tx.send(DownloadAsyncEvent::Enqueued(Box::new(task)));
                    } else {
                        let _ = tx.send(DownloadAsyncEvent::EnqueueFailed(format!(
                            "任务 {added_id} 已提交但暂未返回快照"
                        )));
                    }
                }
                Ok(Err(err)) => {
                    let _ = tx.send(DownloadAsyncEvent::EnqueueFailed(err.to_string()));
                }
                Err(_) => {
                    let _ = tx.send(DownloadAsyncEvent::EnqueueFailed(
                        "添加下载任务超时，请检查磁力链或网络连接".into(),
                    ));
                }
            }
        });
        true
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

    fn on_clear_stream_cache(&self) {
        let handle = self.downloads.clone();
        self.tokio_rt.spawn(async move {
            let _ = handle.clear_stream_cache().await;
        });
    }

    fn submit_cache_episodes(
        &self,
        query: SourceQuery,
        episodes: Vec<(u64, f32)>,
        intent: StorageIntent,
        save_dir: PathBuf,
    ) -> bool {
        if episodes.is_empty() {
            return false;
        }
        let sources = self.sources();
        let pref = self
            .source_pref
            .read()
            .map(|p| p.clone())
            .unwrap_or_default();
        let handle = self.downloads.clone();
        let tx = self.download_events_tx.clone();
        let rt_handle = self.tokio_rt.handle().clone();
        let batch_proxy = if self.offline_mode {
            None
        } else {
            self.proxy
                .read()
                .ok()
                .and_then(|p| p.effective_http_proxy_url())
        };

        self.tokio_rt.spawn(async move {
            let subject_title = query.keyword.clone();
            let search_query = query.clone();
            let search_res = tokio::task::spawn_blocking(move || {
                sources.search(&search_query, &pref)
            })
            .await;

            let candidates = match search_res {
                Ok(Ok(items)) => items,
                Ok(Err(err)) => {
                    let _ = tx.send(DownloadAsyncEvent::EnqueueFailed(format!(
                        "检索《{subject_title}》资源失败：{err}"
                    )));
                    return;
                }
                Err(err) => {
                    let _ = tx.send(DownloadAsyncEvent::EnqueueFailed(format!(
                        "检索《{subject_title}》资源任务异常：{err}"
                    )));
                    return;
                }
            };

            let mut queued_uris = HashSet::new();
            let mut matched_requests: Vec<AddDownloadRequest> = Vec::new();
            for (_ep_id, ep_num) in &episodes {
                // Prefer a release whose season is certain over one where only the number agrees.
                let matched = [true, false].into_iter().find_map(|certain| {
                    candidates
                        .iter()
                        .find(|item| match_release(item, *ep_num, &query) == Some(certain))
                });
                if let Some(src) = matched {
                    let uri_key = src.uri.trim().to_owned();
                    if queued_uris.insert(uri_key.clone()) {
                        let mut hdrs = src.http_headers.clone();
                        if let Some(ref r) = src.referer
                            && !r.trim().is_empty()
                        {
                            hdrs.push(("Referer".to_owned(), r.clone()));
                        }
                        if let Some(ref ua) = src.user_agent
                            && !ua.trim().is_empty()
                        {
                            hdrs.push(("User-Agent".to_owned(), ua.clone()));
                        }
                        matched_requests.push(AddDownloadRequest {
                            uri: uri_key,
                            save_dir: save_dir.clone(),
                            intent,
                            subject_id: query.subject_id,
                            episode_number: Some(*ep_num),
                            start_paused: false,
                            http_headers: hdrs,
                            proxy_url: batch_proxy.clone(),
                        });
                    }
                }
            }

            if matched_requests.is_empty() {
                let _ = tx.send(DownloadAsyncEvent::EnqueueFailed(format!(
                    "未在 Mikan / DMHY 找到《{subject_title}》的可用下载源，请在「缓存 → 新建任务」手动粘贴磁力链"
                )));
                return;
            }

            for req in matched_requests {
                let uri_lower = req.uri.trim().to_ascii_lowercase();
                let is_torrent =
                    uri_lower.starts_with("magnet:") || uri_lower.ends_with(".torrent");
                let fut = async {
                    if is_torrent {
                        handle.add_magnet(req, None).await
                    } else {
                        handle.add_http(req, None).await
                    }
                };
                match tokio::time::timeout(Duration::from_secs(5), fut).await {
                    Ok(Ok(added_id)) => {
                        let snap = handle.latest_snapshot();
                        if let Some(task) = snap.tasks.into_iter().find(|t| t.id == added_id) {
                            let _ = tx.send(DownloadAsyncEvent::Enqueued(Box::new(task)));
                        } else {
                            let _ = tx.send(DownloadAsyncEvent::EnqueueFailed(format!(
                                "任务 {added_id} 已提交但暂未返回快照"
                            )));
                        }
                    }
                    Ok(Err(err)) => {
                        let _ = tx.send(DownloadAsyncEvent::EnqueueFailed(err.to_string()));
                    }
                    Err(_) => {
                        let _ = tx.send(DownloadAsyncEvent::EnqueueFailed(
                            "添加下载任务超时，请检查磁力链或网络连接".into(),
                        ));
                    }
                }
            }
            drop(rt_handle);
        });
        true
    }

    fn on_start_streaming(&self, _id: &DownloadId, _file_index: usize) -> Option<String> {
        None
    }

    fn submit_start_streaming(
        &self,
        id: &DownloadId,
        file_index: usize,
        subject_id: SubjectId,
        episode_id: u64,
    ) -> bool {
        let handle = self.downloads.clone();
        let id = id.clone();
        let tx = self.download_events_tx.clone();
        self.tokio_rt.spawn(async move {
            let result = tokio::time::timeout(
                Duration::from_secs(10),
                handle.start_streaming(id.clone(), file_index),
            )
            .await;
            match result {
                Ok(Ok(stream_uri)) => {
                    let _ = tx.send(DownloadAsyncEvent::StreamingReady {
                        download_id: id,
                        subject_id,
                        episode_id,
                        stream_uri,
                    });
                }
                _ => {
                    let _ = tx.send(DownloadAsyncEvent::StreamingFailed {
                        download_id: id,
                        subject_id,
                        episode_id,
                    });
                }
            }
        });
        true
    }

    fn on_stop_streaming(&self, id: &DownloadId) {
        let handle = self.downloads.clone();
        let id = id.clone();
        self.tokio_rt.spawn(async move {
            let _ = handle.stop_streaming(id).await;
        });
    }

    fn poll_download_events(&self) -> Vec<DownloadAsyncEvent> {
        let Ok(rx) = self.download_events_rx.lock() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            out.push(ev);
        }
        out
    }

    fn on_file_priority_changed(&self, id: &DownloadId, file_index: usize, priority: FilePriority) {
        let handle = self.downloads.clone();
        let id = id.clone();
        self.tokio_rt.spawn(async move {
            let _ = handle.set_file_priority(id, file_index, priority).await;
        });
    }

    fn on_download_speed_settings_changed(&self, settings: &anineko_core::DownloadSettings) {
        let handle = self.downloads.clone();
        let mode = settings.speed_limit_mode;
        let dl = Some(settings.manual_max_download_kib_s);
        let ul = Some(settings.manual_max_upload_kib_s);
        let sched = Some(settings.schedule.clone());
        self.tokio_rt.spawn(async move {
            let _ = handle.set_speed_mode(mode, dl, ul, sched).await;
        });
    }

    fn on_download_runtime_options_changed(
        &self,
        settings: &anineko_core::DownloadSettings,
        sequential: bool,
    ) {
        let handle = self.downloads.clone();
        let auto_hl = settings.auto_hardlink_on_complete;
        let dht = settings.enable_dht;
        let max_active = settings.max_active_downloads;
        self.tokio_rt.spawn(async move {
            let _ = handle
                .set_runtime_options(Some(sequential), Some(auto_hl), Some(dht), Some(max_active))
                .await;
        });
    }

    fn on_storage_domains_changed(
        &self,
        stream_cache_dir: &str,
        permanent_library_dir: &str,
        stream_cache_quota_gib: u32,
    ) {
        let handle = self.downloads.clone();
        let cache_dir = PathBuf::from(stream_cache_dir);
        let perm_dir = PathBuf::from(permanent_library_dir);
        let quota_bytes = u64::from(stream_cache_quota_gib.max(1)) * 1024 * 1024 * 1024;
        self.tokio_rt.spawn(async move {
            let _ = handle
                .update_storage_domains(Some(cache_dir), Some(perm_dir), Some(quota_bytes))
                .await;
        });
    }

    fn poll_download_manager_snapshot(&self) -> Option<DownloadManagerSnapshot> {
        let mut last_rev = self.last_dl_revision.lock().ok()?;
        self.downloads.latest_snapshot_if_newer(&mut last_rev)
    }
}

impl LibraryHooks for LiveServiceHooks {
    fn submit_local_library_scan(&self, user_dirs: Vec<String>) -> bool {
        let tx = self.library_scan_tx.clone();
        self.tokio_rt.spawn_blocking(move || {
            let items = crate::library::scan_user_library_dirs(&user_dirs, &[]);
            let _ = tx.send(items);
        });
        true
    }

    fn poll_local_library_scans(&self) -> Vec<Vec<LocalMediaItem>> {
        let Ok(rx) = self.library_scan_rx.lock() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while let Ok(items) = rx.try_recv() {
            out.push(items);
        }
        out
    }

    fn submit_local_library_scan_full(
        &self,
        user_dirs: Vec<String>,
        permanent_dir: String,
        stream_cache_dir: String,
    ) -> bool {
        let tx = self.library_scan_full_tx.clone();
        self.tokio_rt.spawn_blocking(move || {
            let user_items = crate::library::scan_user_library_dirs(&user_dirs, &[]);
            let cached_disk_items =
                crate::library::scan_cached_storage_dirs(&permanent_dir, &stream_cache_dir, &[]);
            let archived_entries = crate::library::scan_archived_library_entries(
                &permanent_dir,
                &stream_cache_dir,
                &[],
            );
            let _ = tx.send(LocalLibraryScanResult {
                user_items,
                cached_disk_items,
                archived_entries,
            });
        });
        true
    }

    fn poll_local_library_scan_results(&self) -> Vec<LocalLibraryScanResult> {
        let Ok(rx) = self.library_scan_full_rx.lock() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while let Ok(res) = rx.try_recv() {
            out.push(res);
        }
        out
    }
}

impl PlaybackHooks for LiveServiceHooks {
    fn on_playback_open(&self, uri: &str, subject_id: u64, episode_id: u64) {
        self.on_playback_open_at(
            uri,
            &MediaPlaybackHeaders::default(),
            subject_id,
            episode_id,
            None,
        );
    }

    fn on_playback_open_with_headers(
        &self,
        uri: &str,
        headers: &MediaPlaybackHeaders,
        subject_id: u64,
        episode_id: u64,
    ) {
        self.on_playback_open_at(uri, headers, subject_id, episode_id, None);
    }

    fn on_playback_open_at(
        &self,
        uri: &str,
        headers: &MediaPlaybackHeaders,
        _subject_id: u64,
        _episode_id: u64,
        start_position_secs: Option<f64>,
    ) {
        let mut effective_headers = headers.clone();
        if !self.offline_mode && effective_headers.http_proxy.is_none() {
            effective_headers.http_proxy = self
                .proxy
                .read()
                .ok()
                .and_then(|p| p.effective_http_proxy_url());
        }
        self.enqueue_player_command(PlayerCommand::Open {
            uri: uri.to_owned(),
            headers: effective_headers,
            start_position_secs,
        });
    }

    fn on_playback_set_playing(&self, playing: bool) {
        self.enqueue_player_command(PlayerCommand::SetPlaying(playing));
    }

    fn on_playback_seek(&self, position_secs: f64) {
        self.enqueue_player_command(PlayerCommand::Seek(position_secs));
    }

    fn on_playback_volume(&self, volume: f32) {
        self.enqueue_player_command(PlayerCommand::SetVolume(volume));
    }

    fn on_playback_set_speed(&self, speed: f64) {
        self.enqueue_player_command(PlayerCommand::SetSpeed(speed));
    }

    fn on_playback_set_audio_track(&self, track_id: Option<i64>) {
        self.enqueue_player_command(PlayerCommand::SetAudioTrack(track_id));
    }

    fn on_playback_set_subtitle_track(&self, track_id: Option<i64>) {
        self.enqueue_player_command(PlayerCommand::SetSubtitleTrack(track_id));
    }

    fn on_playback_add_external_subtitle(&self, path_or_url: &str) {
        self.enqueue_player_command(PlayerCommand::AddExternalSubtitle(path_or_url.to_owned()));
    }

    fn submit_aniskip_query(&self, subject_id: SubjectId, episode_number: f32) -> bool {
        if self.offline_mode
            || subject_id == 0
            || is_synthetic_local_subject_id(subject_id)
            || episode_number <= 0.0
        {
            return false;
        }
        let proxy_url = self
            .proxy
            .read()
            .ok()
            .and_then(|p| p.effective_http_proxy_url());
        let cache_arc = Arc::clone(&self.aniskip_cache);
        let cache_path = self.aniskip_cache_path.clone();
        let tx = self.aniskip_tx.clone();
        self.tokio_rt.spawn_blocking(move || {
            let mut local_cache = cache_arc.lock().map(|g| g.clone()).unwrap_or_default();
            if let Ok(segments) = fetch_aniskip_segments(
                subject_id,
                episode_number,
                proxy_url.as_deref(),
                &mut local_cache,
            ) {
                if let Ok(mut guard) = cache_arc.lock() {
                    *guard = local_cache.clone();
                }
                if let Some(parent) = cache_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = anineko_core::storage::save_json_atomic(&cache_path, 1, &local_cache);
                let _ = tx.send(SkipSegmentsResponse {
                    subject_id,
                    episode_number,
                    segments,
                });
            }
        });
        true
    }

    fn poll_aniskip_responses(&self) -> Vec<SkipSegmentsResponse> {
        let mut out = Vec::new();
        if let Ok(rx) = self.aniskip_rx.lock() {
            while let Ok(item) = rx.try_recv() {
                out.push(item);
            }
        }
        out
    }

    fn on_video_enhancement_changed(&self, settings: &PlayerSettings) {
        let cfg = player_settings_to_enhancement_config(settings);
        self.enqueue_player_command(PlayerCommand::SetEnhancement(cfg));
    }

    fn query_enhancement_telemetry(&self) -> Option<crate::EnhancementTelemetry> {
        self.latest_enhancement
            .read()
            .ok()
            .map(|guard| guard.clone())
    }

    fn query_player_unavailable_reason(&self) -> Option<String> {
        self.player_unavailable_reason
            .read()
            .ok()
            .and_then(|guard| guard.clone())
    }

    fn query_player_runtime_info(&self) -> Option<PlayerRuntimeInfo> {
        self.player_runtime_info
            .read()
            .ok()
            .map(|guard| guard.clone())
    }

    fn on_reload_player_runtime(&self, custom_path: Option<String>) {
        self.enqueue_player_command(PlayerCommand::ReloadRuntime(custom_path));
    }

    fn on_playback_set_viewport_size(&self, width: u32, height: u32) {
        self.render_target
            .0
            .store(width.clamp(320, 3840), Ordering::Relaxed);
        self.render_target
            .1
            .store(height.clamp(180, 2160), Ordering::Relaxed);
    }

    fn on_playback_set_aspect_ratio(&self, mode: AspectRatioMode) {
        self.enqueue_player_command(PlayerCommand::SetAspectRatio(mode));
    }

    fn on_playback_take_screenshot(&self, output_path: &std::path::Path) -> Result<(), String> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.enqueue_player_command(PlayerCommand::TakeScreenshot {
            path: output_path.to_path_buf(),
            ack: tx,
        });
        rx.recv_timeout(Duration::from_secs(2))
            .map_err(|_| "播放器截图超时".to_owned())?
    }

    fn on_playback_set_subtitle_delay(&self, secs: f64) {
        self.enqueue_player_command(PlayerCommand::SetSubtitleDelay(secs));
    }

    fn on_playback_set_subtitle_scale(&self, scale: f64) {
        self.enqueue_player_command(PlayerCommand::SetSubtitleScale(scale));
    }

    fn on_playback_set_dx12_zero_copy(&self, enabled: bool) {
        self.enqueue_player_command(PlayerCommand::SetDx12ZeroCopy(enabled));
    }

    fn set_watch_surface_active(&self, active: bool) {
        let (queue_lock, cvar) = &*self.player_pump;
        if let Ok(mut queue) = queue_lock.lock() {
            let changed = queue.watch_active != active;
            queue.watch_active = active;
            if changed && active {
                cvar.notify_one();
            }
        }
    }

    fn poll_playback_snapshot(&self) -> Option<PlaybackSnapshot> {
        self.latest_playback_snapshot
            .read()
            .ok()
            .and_then(|guard| guard.clone())
    }

    fn video_frame_slot(&self) -> Option<Arc<VideoFrameSlot>> {
        Some(Arc::clone(&self.frame_slot))
    }
}

impl DanmakuHooks for LiveServiceHooks {
    fn on_playback_set_danmaku_overlay(&self, res_x: u32, res_y: u32, ass_events: String) {
        self.enqueue_player_command(PlayerCommand::SetAssOverlay {
            res_x,
            res_y,
            ass_events,
        });
    }

    fn on_playback_clear_danmaku_overlay(&self) {
        self.enqueue_player_command(PlayerCommand::ClearAssOverlay);
    }

    fn submit_danmaku_fetch(&self, request: DanmakuFetchRequest) -> bool {
        let tx = self.danmaku_tx.clone();
        if self.offline_mode {
            let ep_num = (request.episode_number.round() as u32).max(1);
            let query = DanmakuMatchQuery {
                file_name: if !request.anime_title.trim().is_empty() {
                    format!("{} - {:02}", request.anime_title.trim(), ep_num)
                } else {
                    format!("Episode {:02}", ep_num)
                },
                file_size_bytes: None,
                head_16mb_md5: None,
                subject_id: (request.subject_id > 0).then_some(request.subject_id),
                episode: (request.episode_number > 0.0).then_some(request.episode_number),
            };
            let comments = DemoDanmakuProvider
                .fetch_comments(&query)
                .unwrap_or_default();
            let _ = tx.send(DanmakuFetchResult {
                subject_id: request.subject_id,
                episode_id: request.episode_id,
                comments,
                source_label: "内置示例弹幕".to_owned(),
                error: None,
            });
            return true;
        }
        let proxy_url = self
            .proxy
            .read()
            .ok()
            .and_then(|p| p.effective_http_proxy_url());
        self.tokio_rt.spawn_blocking(move || {
            let ep_num = (request.episode_number.round() as u32).max(1);
            let local_file = request.file_path.as_ref().filter(|p| p.is_file());
            let file_size_bytes =
                local_file.and_then(|p| std::fs::metadata(p).ok().map(|m| m.len()));
            let head_16mb_md5 = local_file.and_then(|p| compute_dandanplay_hash(p).ok());
            let file_name = if let Some(path) = local_file {
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| format!("{} - {:02}", request.anime_title, ep_num))
            } else if !request.anime_title.trim().is_empty() {
                format!("{} - {:02}", request.anime_title.trim(), ep_num)
            } else if !request.episode_title.trim().is_empty() {
                request.episode_title.trim().to_owned()
            } else {
                format!("Episode {:02}", ep_num)
            };
            let source_label = if head_16mb_md5.is_some() {
                "弹弹play (文件指纹)".to_owned()
            } else {
                "弹弹play (番剧标题)".to_owned()
            };
            let query = DanmakuMatchQuery {
                file_name,
                file_size_bytes,
                head_16mb_md5,
                subject_id: (request.subject_id > 0).then_some(request.subject_id),
                episode: (request.episode_number > 0.0).then_some(request.episode_number),
            };
            let mut cfg = DandanplayConfig {
                proxy_url,
                with_related: request.with_related,
                app_id: request.app_id.filter(|s| !s.trim().is_empty()),
                app_secret: request.app_secret.filter(|s| !s.trim().is_empty()),
                ..DandanplayConfig::default()
            };
            let trimmed_base = request.base_url.trim().trim_end_matches('/');
            if !trimmed_base.is_empty() {
                cfg.base_url = trimmed_base.to_owned();
            }
            let client = DandanplayClient::new(cfg);
            match client.fetch_comments(&query) {
                Ok(comments) => {
                    let _ = tx.send(DanmakuFetchResult {
                        subject_id: request.subject_id,
                        episode_id: request.episode_id,
                        comments,
                        source_label,
                        error: None,
                    });
                }
                Err(err) => {
                    let _ = tx.send(DanmakuFetchResult {
                        subject_id: request.subject_id,
                        episode_id: request.episode_id,
                        comments: Vec::new(),
                        source_label,
                        error: Some(match err {
                            DanmakuError::Unauthorized => {
                                "弹幕服务拒绝访问，请在「设置 → 播放与字幕 → 弹幕服务」检查 AppId 和 AppSecret"
                                    .to_owned()
                            }
                            DanmakuError::NoMatch => "没有找到这一话的弹幕".to_owned(),
                            err => err.to_string(),
                        }),
                    });
                }
            }
        });
        true
    }

    fn poll_danmaku_results(&self) -> Vec<DanmakuFetchResult> {
        let mut out = Vec::new();
        if let Ok(rx) = self.danmaku_rx.lock() {
            while let Ok(item) = rx.try_recv() {
                out.push(item);
            }
        }
        out
    }
}

impl NetworkHooks for LiveServiceHooks {
    fn on_proxy_changed(&self, proxy: &NetworkProxySettings) {
        if let Ok(mut guard) = self.proxy.write() {
            *guard = proxy.clone();
        }
        if self.offline_mode {
            return;
        }
        let http_proxy = proxy.effective_http_proxy_url();
        let socks5_proxy = proxy.effective_bt_socks5_url();
        self.tracker.set_proxy(http_proxy.clone());
        if let Ok(configs) = self.streaming_sources_cache.read() {
            let updated = Arc::new(SourceAggregator::from_configs_with_proxy(
                &configs,
                http_proxy.as_deref(),
            ));
            if let Ok(mut guard) = self.sources.write() {
                *guard = updated;
            }
        }
        let dl_handle = self.downloads.clone();
        self.tokio_rt.spawn(async move {
            let _ = dl_handle.update_proxy(http_proxy, socks5_proxy).await;
        });
    }

    fn submit_proxy_test(&self, proxy: NetworkProxySettings) -> bool {
        let tx = self.proxy_test_tx.clone();
        self.tokio_rt.spawn_blocking(move || {
            let proxy_url = proxy.effective_http_proxy_url();
            let client = BangumiClient::new(BangumiClientConfig {
                proxy_url: proxy_url.clone(),
                timeout: Duration::from_secs(8),
                ..BangumiClientConfig::default()
            });
            let start = Instant::now();
            let result = match client.fetch_calendar() {
                Ok(days) => {
                    let ms = start.elapsed().as_millis() as u64;
                    let total: usize = days.iter().map(|(_, list)| list.len()).sum();
                    let route_label = proxy_url.as_deref().unwrap_or("直连 (未启用代理)");
                    ProxyTestResult {
                        success: true,
                        latency_ms: Some(ms),
                        message: format!(
                            "Bangumi 连通成功 ({ms} ms · {total} 部放送 · {route_label})"
                        ),
                    }
                }
                Err(err) => ProxyTestResult {
                    success: false,
                    latency_ms: None,
                    message: format!("探测失败：{}", tracker_error_zh(&err)),
                },
            };
            let _ = tx.send(result);
        });
        true
    }

    fn poll_proxy_test_result(&self) -> Option<ProxyTestResult> {
        self.proxy_test_rx.lock().ok()?.try_recv().ok()
    }
}

fn runtime_info_from_player(player: &MediaPlayer) -> PlayerRuntimeInfo {
    match player.backend_state() {
        PlayerBackendState::Ready { render_mode, .. } => PlayerRuntimeInfo {
            initialized: true,
            available: true,
            dll_path: loaded_libmpv_info().map(|info| info.path),
            backend_label: render_mode.label().to_owned(),
            unavailable_reason: None,
        },
        PlayerBackendState::DegradedSimulated { reason } => PlayerRuntimeInfo {
            initialized: true,
            available: true,
            dll_path: None,
            backend_label: format!("Simulated ({reason})"),
            unavailable_reason: None,
        },
        PlayerBackendState::Unavailable { reason } => PlayerRuntimeInfo {
            initialized: true,
            available: false,
            dll_path: None,
            backend_label: "未就绪".to_owned(),
            unavailable_reason: Some(reason.clone()),
        },
    }
}

fn run_player_pump_loop(
    mut player: MediaPlayer,
    pump: Arc<(Mutex<PlayerPumpQueue>, Condvar)>,
    latest_snapshot: Arc<RwLock<Option<PlaybackSnapshot>>>,
    latest_enhancement: Arc<RwLock<crate::EnhancementTelemetry>>,
    player_unavailable_reason: Arc<RwLock<Option<String>>>,
    player_runtime_info: Arc<RwLock<PlayerRuntimeInfo>>,
    render_target: Arc<(AtomicU32, AtomicU32)>,
) {
    let mut last_tick = Instant::now();
    let mut next_tick = last_tick + PLAYER_PUMP_CADENCE;
    let mut pending_cmds: Vec<PlayerCommand> = Vec::with_capacity(8);

    loop {
        let is_active;
        {
            let (queue_lock, cvar) = &*pump;
            let Ok(mut queue) = queue_lock.lock() else {
                break;
            };
            loop {
                if queue.shutdown {
                    return;
                }
                if !queue.commands.is_empty() {
                    pending_cmds.extend(queue.commands.drain(..));
                    is_active = queue.playing && queue.watch_active;
                    break;
                }
                if queue.playing && queue.watch_active {
                    let now = Instant::now();
                    if now >= next_tick {
                        is_active = true;
                        break;
                    }
                    let wait = next_tick.saturating_duration_since(now);
                    let Ok((guard, _)) = cvar.wait_timeout(queue, wait) else {
                        return;
                    };
                    queue = guard;
                } else {
                    // Completely idle (paused or not on Watch): park on Condvar with zero CPU.
                    let Ok(guard) = cvar.wait(queue) else {
                        return;
                    };
                    queue = guard;
                    last_tick = Instant::now();
                    next_tick = last_tick;
                }
            }
        }

        let mut force_render = false;
        let mut enhancement_dirty = false;
        let mut did_work = !pending_cmds.is_empty();

        for cmd in pending_cmds.drain(..) {
            match cmd {
                PlayerCommand::Open {
                    uri,
                    headers,
                    start_position_secs,
                } => {
                    let gen_before = player.frame_slot().generation();
                    match player.open_at(&uri, &headers, start_position_secs) {
                        Ok(()) => {
                            let _ = player.play();
                            last_tick = Instant::now();
                            next_tick = last_tick + PLAYER_PUMP_CADENCE;
                            if player.frame_slot().generation() == gen_before {
                                force_render = true;
                            }
                        }
                        Err(err) => {
                            let mut snap = player.poll_snapshot();
                            snap.state = anineko_media::PlaybackState::Idle;
                            snap.playing = false;
                            snap.error = Some(err.to_string());
                            if let Ok(mut guard) = latest_snapshot.write() {
                                *guard = Some(snap);
                            }
                            if let Ok(mut queue) = pump.0.lock() {
                                queue.playing = false;
                            }
                        }
                    }
                }
                PlayerCommand::SetPlaying(playing) => {
                    let _ = if playing {
                        player.play()
                    } else {
                        player.pause()
                    };
                    if playing {
                        last_tick = Instant::now();
                        next_tick = last_tick + PLAYER_PUMP_CADENCE;
                    }
                }
                PlayerCommand::Seek(position_secs) => {
                    let _ = player.seek(position_secs);
                    force_render = true;
                }
                PlayerCommand::SetVolume(volume) => {
                    let _ = player.set_volume(volume);
                }
                PlayerCommand::SetSpeed(speed) => {
                    let _ = player.set_speed(speed);
                }
                PlayerCommand::SetAudioTrack(track_id) => {
                    let _ = player.set_audio_track(track_id);
                }
                PlayerCommand::SetSubtitleTrack(track_id) => {
                    let _ = player.set_subtitle_track(track_id);
                    force_render = true;
                }
                PlayerCommand::AddExternalSubtitle(path_or_url) => {
                    let _ = player.add_external_subtitle(&path_or_url);
                    force_render = true;
                }
                PlayerCommand::SetEnhancement(cfg) => {
                    let _ = player.set_enhancement_config(cfg);
                    enhancement_dirty = true;
                }
                PlayerCommand::SetAspectRatio(mode) => {
                    let _ = player.set_aspect_ratio(mode.mpv_aspect_override(), mode.keepaspect());
                    force_render = true;
                }
                PlayerCommand::TakeScreenshot { path, ack } => {
                    let res = player.take_screenshot(&path).map_err(|e| e.to_string());
                    let _ = ack.send(res);
                }
                PlayerCommand::SetSubtitleDelay(secs) => {
                    let _ = player.set_subtitle_delay(secs);
                    force_render = true;
                }
                PlayerCommand::SetSubtitleScale(scale) => {
                    let _ = player.set_subtitle_scale(scale);
                    force_render = true;
                }
                PlayerCommand::SetDx12ZeroCopy(enabled) => {
                    player.set_dx12_zero_copy(enabled);
                }
                PlayerCommand::SetAssOverlay {
                    res_x,
                    res_y,
                    ass_events,
                } => {
                    let _ =
                        player.set_ass_overlay(64, i64::from(res_x), i64::from(res_y), &ass_events);
                    force_render = true;
                }
                PlayerCommand::ClearAssOverlay => {
                    let _ = player.clear_ass_overlay(64);
                    force_render = true;
                }
                PlayerCommand::ReloadRuntime(custom_path) => {
                    let _ = player.reload_backend(custom_path);
                    let info = runtime_info_from_player(&player);
                    if let Ok(mut guard) = player_unavailable_reason.write() {
                        *guard = info.unavailable_reason.clone();
                    }
                    if let Ok(mut guard) = player_runtime_info.write() {
                        *guard = info;
                    }
                    enhancement_dirty = true;
                    force_render = true;
                }
                PlayerCommand::Shutdown => {
                    return;
                }
            }
        }

        if enhancement_dirty {
            let telemetry = enhancement_telemetry_from_media(
                player.display_capabilities(),
                player.enhancement_status(),
            );
            if let Ok(mut guard) = latest_enhancement.write() {
                *guard = telemetry;
            }
        }

        let target_w = render_target.0.load(Ordering::Relaxed);
        let target_h = render_target.1.load(Ordering::Relaxed);
        let now = Instant::now();
        if is_active && (force_render || now >= next_tick) {
            let dt = now
                .saturating_duration_since(last_tick)
                .min(Duration::from_millis(250));
            last_tick = now;
            next_tick = now + PLAYER_PUMP_CADENCE;
            let _ = player.tick_and_render(dt.as_secs_f64(), target_w, target_h);
            did_work = true;
        } else if force_render {
            let _ = player.tick_and_render(0.0, target_w, target_h);
            did_work = true;
        }

        if did_work {
            let snap = player.poll_snapshot();
            if let Ok(mut guard) = latest_snapshot.write() {
                *guard = Some(snap);
            }
        }
    }
}

fn player_settings_to_enhancement_config(settings: &PlayerSettings) -> VideoEnhancementConfig {
    let super_resolution = match settings.super_resolution {
        SuperResolutionPreference::Off => SuperResolutionMode::Off,
        SuperResolutionPreference::NvidiaVsr => SuperResolutionMode::NvidiaVsr,
        SuperResolutionPreference::QualityScaler => SuperResolutionMode::QualityScaler,
        SuperResolutionPreference::Anime4k => SuperResolutionMode::Anime4k(settings.anime4k_preset),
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
            if status.requested_super_resolution == SuperResolutionMode::NvidiaVsr
                || matches!(
                    status.requested_super_resolution,
                    SuperResolutionMode::Anime4k(_)
                )
            {
                "高质量回退".to_owned()
            } else {
                "高质量缩放".to_owned()
            }
        }
        SuperResolutionMode::Anime4k(preset) => format!("Anime4K {}", preset.label_zh()),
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

/// Publishes the cached broadcast times at once and refreshes them weekly.
async fn keep_air_times_fresh(
    path: PathBuf,
    proxy: Arc<RwLock<NetworkProxySettings>>,
    offline: bool,
    tx: mpsc::Sender<BTreeMap<u64, u16>>,
) {
    const REFRESH_AFTER_SECS: u64 = 7 * 86_400;
    const RETRY_AFTER: Duration = Duration::from_secs(6 * 3600);

    let mut cache = anineko_core::storage::load_json_versioned::<BroadcastCache>(&path, 1)
        .ok()
        .flatten()
        .map(|env| env.payload)
        .unwrap_or_default();
    if !cache.slots.is_empty() && tx.send(cache.slots.clone()).is_err() {
        return;
    }
    if offline {
        return;
    }
    loop {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        if now.saturating_sub(cache.fetched_at_unix) >= REFRESH_AFTER_SECS {
            let proxy_url = proxy.read().ok().and_then(|p| p.effective_http_proxy_url());
            let fetched = tokio::task::spawn_blocking(move || {
                let agent = build_source_agent_with_proxy(
                    Duration::from_secs(8),
                    Duration::from_secs(90),
                    proxy_url.as_deref(),
                );
                fetch_broadcast_slots(&agent, anineko_core::today_unix_day())
            })
            .await;
            if let Ok(Ok(slots)) = fetched {
                cache = BroadcastCache {
                    fetched_at_unix: now,
                    slots,
                };
                let _ = anineko_core::storage::save_json_atomic(&path, 1, &cache);
                if tx.send(cache.slots.clone()).is_err() {
                    return;
                }
            }
        }
        tokio::time::sleep(RETRY_AFTER).await;
    }
}
