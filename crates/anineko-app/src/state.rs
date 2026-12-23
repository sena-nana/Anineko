use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Instant;

use anineko_core::{
    AirDay, AppPaths, AppSettings, BangumiAccountConfig, BangumiSubject, CollectionStatus,
    DanmakuComment, DanmakuFilterKind, DemoCatalog, DownloadId, EpisodeStatus, LocalLibraryFilter,
    LocalLibraryViewMode, LocalMediaItem, LocalTrackingState, RssSubscriptionRule,
    RssSubscriptionStore, SourceMemoryStore, StorageError, WatchHistoryEntry,
    normalize_home_sections, resolve_system_proxy_url,
};
use anineko_danmaku::{DanmakuLayoutConfig, DanmakuLayoutEngine};
use anineko_download::available_disk_space_bytes;
use anineko_media::{MediaTrack, PlaybackState, TrackKind, VideoBackendKind, VideoFrameSlot};

use crate::formatters::*;
use crate::library::LocalBindingStore;
use crate::persistence::{load_local_bindings, load_settings, save_settings};
use crate::seed::rich_demo_catalog;
use crate::services::{
    AppServiceHooks, NoopServiceHooks, PendingSystemNotification, ProxyTestResult,
};
use crate::types::*;

/// Complete UI-independent application state machine for Anineko.
pub struct AninekoApp {
    pub route: Route,
    pub previous_route: Route,
    pub detail_return_route: Route,
    pub nav_back_stack: Vec<Route>,
    pub nav_forward_stack: Vec<Route>,
    pub detail_subject_id: SubjectId,
    pub discover_hero_index: usize,
    pub home_layout_dialog_open: bool,
    pub schedule_watching_only: bool,
    pub schedule_selected_day: AirDay,
    pub schedule_view_mode: ScheduleViewMode,
    pub settings: AppSettings,
    pub paths: AppPaths,
    pub catalog: DemoCatalog,
    pub(crate) subject_index: HashMap<SubjectId, usize>,
    pub(crate) catalog_revision: u64,
    pub(crate) rec_cache: RwLock<Option<RecommendationCache>>,

    // Live Bangumi state
    pub bangumi_hydrated: bool,
    pub bangumi_hydrating: bool,
    pub bangumi_hydration_error: Option<String>,
    pub hydration_retry_requested: bool,
    pub cover_retry_requested: bool,
    pub detail_load_error: Option<(SubjectId, String)>,
    pub trending_subject_ids: Vec<SubjectId>,
    pub top_ranked_subject_ids: Vec<SubjectId>,

    // Bangumi Account modal & async auth/sync state (secrets kept in memory only, cleared on close/submit)
    pub bangumi_dialog_open: bool,
    pub bangumi_auth_method: BangumiAuthMethod,
    pub bangumi_token_input: String,
    pub bangumi_oauth_client_id: String,
    pub bangumi_oauth_client_secret: String,
    pub bangumi_auth_busy: bool,
    pub bangumi_oauth_waiting: bool,
    pub bangumi_auth_error: Option<String>,
    pub bangumi_sync_busy: bool,
    pub bangumi_session_checking: bool,
    pub(crate) bangumi_cached_session_unverified: bool,
    pub(crate) pending_external_urls: Vec<String>,

    // 找番 (Discover) state
    pub discover_tab: DiscoverTab,
    pub discover_day: AirDay,
    pub discover_search_query: String,
    pub discover_season_year: DiscoverSeasonYear,
    pub discover_quarter: DiscoverQuarter,
    pub discover_index_year: DiscoverSeasonYear,
    pub discover_index_quarter: DiscoverQuarter,
    pub featured_genre: String,
    pub discover_genre: Option<String>,
    pub discover_sort: DiscoverSort,
    pub discover_search_results: Option<Vec<SubjectId>>,
    pub discover_season_results: Option<Vec<SubjectId>>,
    pub discover_featured_genre_results: Option<Vec<SubjectId>>,
    pub discover_season_error: Option<String>,
    pub discover_index_error: Option<String>,
    pub discover_genre_error: Option<String>,
    pub discover_season_has_more: bool,
    pub discover_index_has_more: bool,
    pub command_palette_remote_results: Vec<SubjectId>,
    pub(crate) discover_query_seq: u64,
    pub(crate) pending_season_query_id: Option<u64>,
    pub(crate) pending_index_query_id: Option<u64>,
    pub(crate) pending_genre_query_id: Option<u64>,
    pub(crate) pending_palette_query_id: Option<u64>,

    // 我的追番 (Tracking) state
    pub selected_collection_tab: CollectionStatus,
    pub tracking_show_history: bool,
    pub tracking_view_mode: TrackingViewMode,
    pub tracking_visible_limit: usize,
    pub local_tracking: LocalTrackingState,
    pub watch_history: Vec<WatchHistoryEntry>,
    pub pending_local_bangumi_merge: Option<LocalBangumiMergeSummary>,

    // Unified Watch page state
    pub playback: PlaybackSession,
    pub player_unavailable_reason: Option<String>,
    pub player_runtime_info: crate::services::PlayerRuntimeInfo,
    pub update_state: crate::updater::UpdateState,
    pub(crate) update_rx: Option<std::sync::mpsc::Receiver<crate::updater::UpdateState>>,
    /// Rule being written in settings: kind, pattern, and why it was last refused.
    pub danmaku_rule_draft: (DanmakuFilterKind, String),
    pub danmaku_rule_error: Option<String>,
    /// Tasks picked for a batch operation; `None` outside multi-select.
    pub download_selection: Option<BTreeSet<DownloadId>>,
    pub libmpv_install_state: crate::runtime_installer::LibmpvInstallState,
    pub(crate) libmpv_install_rx:
        Option<std::sync::mpsc::Receiver<crate::runtime_installer::LibmpvInstallState>>,
    pub(crate) current_playback_source_id: Option<String>,
    pub(crate) playback_fallback_attempts: u8,
    pub(crate) playback_tried_source_ids: HashSet<String>,
    pub(crate) playback_bt_stall_since: Option<std::time::Instant>,
    pub danmaku_engine: DanmakuLayoutEngine,
    pub danmaku_comments: Vec<DanmakuComment>,
    pub danmaku_source_label: String,
    pub danmaku_error: Option<String>,
    pub danmaku_loading: bool,
    pub danmaku_send_draft: String,
    pub(crate) danmaku_fetched_key: Option<(SubjectId, u64)>,
    pub(crate) danmaku_last_overlay_hash: u64,
    pub(crate) danmaku_last_overlay_push_at: Option<Instant>,
    pub watch_side_tab: WatchSideTab,
    pub episode_display_mode: EpisodeDisplayMode,
    pub detail_episode_mode: DetailEpisodeMode,
    pub detail_episode_limit: usize,
    pub watch_viewport_mode: WatchViewportMode,
    pub watch_stage_hovered: bool,
    pub watch_overlay_panel: WatchOverlayPanel,
    pub source_memory: SourceMemoryStore,
    pub watch_source_search_query: String,
    pub watch_source_protocol_filter: Option<WatchSourceProtocolFilter>,
    pub watch_source_resolution_filter: Option<String>,
    pub watch_source_subtitle_filter: Option<String>,
    pub watch_source_fansub_filter: Option<String>,
    pub watch_sources_filters_open: bool,

    // 缓存 (Downloads & Local Library) state
    pub cache_section: CacheViewSection,
    pub selected_download_id: Option<DownloadId>,
    pub download_filter: DownloadFilter,
    pub download_search: String,
    pub download_inspector_tab: DownloadInspectorTab,
    pub cache_inspector_open: bool,
    pub sequential_download_enabled: bool,
    pub delete_confirm_target: Option<DeleteConfirmTarget>,
    pub delete_confirm_remove_files: bool,
    pub dht_nodes: u32,
    pub free_disk_gib: f32,
    pub free_disk_bytes: u64,
    pub stream_cache_used_bytes: u64,
    pub permanent_library_used_bytes: u64,

    // 本地库 (Local Library) state
    pub library_filter: LocalLibraryFilter,
    pub library_view_mode: LocalLibraryViewMode,
    pub add_library_dialog_open: bool,
    pub local_media_items: Vec<LocalMediaItem>,
    pub local_bindings: LocalBindingStore,
    pub local_library_search: String,
    pub local_library_sort: LocalLibrarySort,
    pub local_episodes_drawer_group: Option<String>,
    pub bangumi_bind_dialog_group: Option<String>,
    pub bangumi_bind_query: String,
    pub(crate) pending_local_library_scan: bool,
    pub(crate) notify_local_scan_complete: bool,

    // Async background tracking for sources & download enqueue/stream-start
    pub(crate) pending_sources_queries: usize,
    pub(crate) pending_sources_target: Option<(SubjectId, f32)>,
    pub(crate) pending_autoplay_target: Option<(SubjectId, f32)>,
    pub sources_subject_id: Option<SubjectId>,
    pub sources_episode: Option<f32>,
    pub last_source_failures: Vec<(String, String)>,
    pub(crate) pending_subscription_syncs: usize,
    pub source_dialog_open: bool,
    pub source_dialog_tab: SourceDialogTab,
    pub(crate) pending_download_ops: usize,
    pub(crate) pending_stream_target: Option<(SubjectId, u64)>,

    // Overlays & Toasts
    pub command_palette_open: bool,
    pub command_query: String,
    pub new_download_dialog_open: bool,
    pub new_download_draft: NewDownloadDraft,
    pub rss_store: RssSubscriptionStore,
    pub rss_rule_dialog_open: bool,
    pub rss_editing_rule: Option<RssSubscriptionRule>,
    pub rss_poll_busy: bool,
    pub(crate) rss_poll_manual: bool,
    pub(crate) last_rss_poll_at: Option<Instant>,
    pub(crate) notified_rss_complete_uris: HashSet<String>,
    pub(crate) pending_system_notifications: Vec<PendingSystemNotification>,
    pub close_confirm_dialog_open: bool,
    pub proxy_test_busy: bool,
    pub proxy_test_result: Option<ProxyTestResult>,
    pub detected_system_proxy: Option<String>,
    pub settings_section: SettingsSection,
    pub settings_show_all_sources: bool,
    pub source_editing_id: Option<String>,
    pub source_test_busy: HashSet<String>,
    pub source_test_results: HashMap<String, ProxyTestResult>,
    pub watch_osd_message: Option<(String, Instant)>,
    pub toasts: Vec<ToastMessage>,
    pub(crate) next_toast_id: u64,
    pub(crate) next_task_seq: u64,
    pub(crate) last_live_tick_at: Option<Instant>,

    // Pluggable live service integration hooks
    pub(crate) services: Arc<dyn AppServiceHooks>,
}

/// Legacy alias retained for compatibility.
pub type AppState = AninekoApp;

impl std::fmt::Debug for AninekoApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AninekoApp")
            .field("route", &self.route)
            .field("subjects", &self.catalog.subjects.len())
            .field("downloads", &self.catalog.downloads.len())
            .field("bangumi_hydrated", &self.bangumi_hydrated)
            .field("toasts", &self.toasts.len())
            .finish()
    }
}

impl Default for AninekoApp {
    fn default() -> Self {
        static DEFAULT_APP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = DEFAULT_APP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let paths = AppPaths::from_root(
            std::env::temp_dir().join(format!("anineko-default-app-{}-{seq}", std::process::id())),
        );
        Self::new(paths, Arc::new(NoopServiceHooks))
    }
}

impl AninekoApp {
    /// Constructs a new `AninekoApp` defaulting to `Route::Tracking` (`我的追番`).
    #[must_use]
    pub fn new(paths: AppPaths, services: Arc<dyn AppServiceHooks>) -> Self {
        Self::new_inner(paths, services, true)
    }

    #[must_use]
    pub(crate) fn new_inner(
        paths: AppPaths,
        services: Arc<dyn AppServiceHooks>,
        auto_scan_library: bool,
    ) -> Self {
        let is_live = services.is_live_runtime();
        let mut settings = AppSettings::default();
        if settings.download.permanent_library_dir.trim().is_empty()
            || settings.download.permanent_library_dir.contains('%')
        {
            settings.download.permanent_library_dir = paths
                .default_permanent_library_dir()
                .to_string_lossy()
                .into_owned();
        }
        if settings.download.stream_cache_dir.trim().is_empty()
            || settings.download.stream_cache_dir.contains('%')
        {
            settings.download.stream_cache_dir =
                paths.stream_cache_dir().to_string_lossy().into_owned();
        }
        // Default Bangumi account MUST be disconnected (no fake hardcoded account).
        settings.bangumi = BangumiAccountConfig::default();

        let (cur_year, cur_quarter) = current_year_and_quarter_utc();
        let mut catalog = if is_live {
            DemoCatalog {
                subjects: Vec::new(),
                schedule: Vec::new(),
                sources: Vec::new(),
                downloads: Vec::new(),
                library: Vec::new(),
            }
        } else {
            rich_demo_catalog()
        };
        // In live mode with no connected Bangumi account, clear synthetic demo collection flags
        // so `我的追番` honestly shows the unauthenticated onboarding state instead of fake items.
        if services.is_live_bangumi_service() && !settings.bangumi.connected {
            for sub in &mut catalog.subjects {
                sub.collection = None;
            }
        }
        let trending_subject_ids: Vec<SubjectId> = catalog.subjects.iter().map(|s| s.id).collect();
        let mut top_ranked: Vec<&BangumiSubject> = catalog.subjects.iter().collect();
        top_ranked.sort_by_key(|s| s.rank.unwrap_or(u32::MAX));
        let top_ranked_subject_ids = top_ranked.into_iter().map(|s| s.id).collect();
        let selected_download_id = catalog.downloads.first().map(|d| d.id.clone());

        let enhancement = services
            .query_enhancement_telemetry()
            .unwrap_or_else(|| EnhancementTelemetry::from_settings(&settings.player));
        let player_runtime_info = services.query_player_runtime_info().unwrap_or_default();
        let player_unavailable_reason = player_runtime_info
            .unavailable_reason
            .clone()
            .or_else(|| services.query_player_unavailable_reason());

        let playback = if is_live {
            PlaybackSession {
                subject_id: 0,
                episode_id: 0,
                episode_number: 0.0,
                episode_title: String::new(),
                source_label: "未选择播放源".into(),
                stream_uri: String::new(),
                download_id: None,
                state: PlaybackState::Idle,
                position_secs: 0.0,
                duration_secs: 0.0,
                buffered_until_secs: 0.0,
                buffer_speed_bps: 0,
                volume: settings.player.volume,
                muted: false,
                speed: settings.player.default_speed.clamp(0.25, 4.0),
                tracks: Vec::new(),
                active_audio_track: None,
                active_subtitle_track: None,
                chapters: Vec::new(),
                aniskip_segments: Vec::new(),
                skip_segments: Vec::new(),
                active_skip_segment: None,
                auto_skipped_keys: HashSet::new(),
                auto_marked_current_ep: false,
                auto_next_countdown_secs: None,
                last_resume_saved_at_secs: 0.0,
                backend: if settings.player.prefer_dx12_zero_copy {
                    VideoBackendKind::Dx12ZeroCopy
                } else {
                    VideoBackendKind::CpuFallback
                },
                enhancement,
                aspect_ratio: settings.player.aspect_ratio,
                subtitle_delay_secs: 0.0,
                subtitle_scale: 1.0,
                last_playback_error: None,
            }
        } else {
            let first_subject = &catalog.subjects[0];
            let default_ep = first_subject
                .episodes
                .iter()
                .find(|ep| {
                    ep.status == EpisodeStatus::Downloading || ep.status == EpisodeStatus::Cached
                })
                .or_else(|| first_subject.episodes.first());

            PlaybackSession {
                subject_id: first_subject.id,
                episode_id: default_ep.map_or(1_200_009, |e| e.id),
                episode_number: default_ep.map_or(9.0, |e| e.number),
                episode_title: default_ep
                    .map_or_else(|| "断头台阿乌拉".into(), |e| e.display_title().to_owned()),
                source_label: "LoliHouse · 1080p HEVC".into(),
                stream_uri: "http://127.0.0.1:18920/stream/dl-frieren-ep09/0".into(),
                download_id: selected_download_id.clone(),
                state: PlaybackState::Playing,
                position_secs: 412.5,
                duration_secs: 1440.0,
                buffered_until_secs: 980.0,
                buffer_speed_bps: 8_420_000,
                volume: settings.player.volume,
                muted: false,
                speed: settings.player.default_speed.clamp(0.25, 4.0),
                tracks: vec![
                    MediaTrack {
                        id: 1,
                        kind: TrackKind::Audio,
                        title: Some("日语原声 (AAC 2.0)".into()),
                        lang: Some("jpn".into()),
                        codec: Some("aac".into()),
                        selected: true,
                        external: false,
                    },
                    MediaTrack {
                        id: 1,
                        kind: TrackKind::Subtitle,
                        title: Some("简日双语 (ASS)".into()),
                        lang: Some("chs".into()),
                        codec: Some("ass".into()),
                        selected: true,
                        external: false,
                    },
                ],
                active_audio_track: Some(1),
                active_subtitle_track: Some(1),
                chapters: Vec::new(),
                aniskip_segments: Vec::new(),
                skip_segments: Vec::new(),
                active_skip_segment: None,
                auto_skipped_keys: HashSet::new(),
                auto_marked_current_ep: false,
                auto_next_countdown_secs: None,
                last_resume_saved_at_secs: 412.5,
                backend: VideoBackendKind::Dx12ZeroCopy,
                enhancement,
                aspect_ratio: settings.player.aspect_ratio,
                subtitle_delay_secs: 0.0,
                subtitle_scale: 1.0,
                last_playback_error: None,
            }
        };

        let free_disk_bytes = if is_live {
            available_disk_space_bytes(Path::new(&settings.download.permanent_library_dir))
                .or_else(|| {
                    available_disk_space_bytes(Path::new(&settings.download.stream_cache_dir))
                })
                .unwrap_or(0)
        } else {
            0
        };
        let free_disk_gib = if is_live {
            free_disk_bytes as f32 / (1024.0 * 1024.0 * 1024.0)
        } else {
            412.6
        };
        let dht_nodes = if is_live { 0 } else { 342 };

        let subject_index = build_subject_index(&catalog.subjects);
        let default_detail_id = catalog.subjects.first().map_or(0, |s| s.id);
        let mut app = Self {
            route: Route::Tracking,
            previous_route: Route::Tracking,
            detail_return_route: Route::Tracking,
            nav_back_stack: Vec::new(),
            nav_forward_stack: Vec::new(),
            detail_subject_id: default_detail_id,
            discover_hero_index: 0,
            home_layout_dialog_open: false,
            schedule_watching_only: false,
            schedule_selected_day: Self::today_air_day(),
            schedule_view_mode: ScheduleViewMode::DailyGrid,
            settings,
            paths,
            catalog,
            subject_index,
            catalog_revision: 1,
            rec_cache: RwLock::new(None),
            bangumi_hydrated: false,
            bangumi_hydrating: false,
            bangumi_hydration_error: None,
            hydration_retry_requested: false,
            cover_retry_requested: false,
            detail_load_error: None,
            trending_subject_ids,
            top_ranked_subject_ids,
            bangumi_dialog_open: false,
            bangumi_auth_method: BangumiAuthMethod::AccessToken,
            bangumi_token_input: String::new(),
            bangumi_oauth_client_id: String::new(),
            bangumi_oauth_client_secret: String::new(),
            bangumi_auth_busy: false,
            bangumi_oauth_waiting: false,
            bangumi_auth_error: None,
            bangumi_sync_busy: false,
            bangumi_session_checking: false,
            bangumi_cached_session_unverified: false,
            pending_external_urls: Vec::new(),
            discover_tab: DiscoverTab::Featured,
            discover_day: AirDay::Friday,
            discover_search_query: String::new(),
            discover_season_year: DiscoverSeasonYear::Year(cur_year),
            discover_quarter: cur_quarter,
            discover_index_year: DiscoverSeasonYear::All,
            discover_index_quarter: DiscoverQuarter::All,
            featured_genre: "奇幻".to_owned(),
            discover_genre: None,
            discover_sort: DiscoverSort::Recommended,
            discover_search_results: None,
            discover_season_results: None,
            discover_featured_genre_results: None,
            discover_season_error: None,
            discover_index_error: None,
            discover_genre_error: None,
            discover_season_has_more: false,
            discover_index_has_more: false,
            command_palette_remote_results: Vec::new(),
            discover_query_seq: 0,
            pending_season_query_id: None,
            pending_index_query_id: None,
            pending_genre_query_id: None,
            pending_palette_query_id: None,
            selected_collection_tab: CollectionStatus::Watching,
            tracking_show_history: false,
            tracking_view_mode: TrackingViewMode::PosterGrid,
            tracking_visible_limit: 36,
            local_tracking: LocalTrackingState::default(),
            watch_history: Vec::new(),
            pending_local_bangumi_merge: None,
            playback,
            player_unavailable_reason,
            player_runtime_info,
            update_state: crate::updater::UpdateState::Idle,
            update_rx: None,
            danmaku_rule_draft: (DanmakuFilterKind::Keyword, String::new()),
            danmaku_rule_error: None,
            download_selection: None,
            libmpv_install_state: crate::runtime_installer::LibmpvInstallState::Idle,
            libmpv_install_rx: None,
            current_playback_source_id: None,
            playback_fallback_attempts: 0,
            playback_tried_source_ids: HashSet::new(),
            playback_bt_stall_since: None,
            danmaku_engine: DanmakuLayoutEngine::new(DanmakuLayoutConfig::default()),
            danmaku_comments: Vec::new(),
            danmaku_source_label: String::new(),
            danmaku_error: None,
            danmaku_loading: false,
            danmaku_send_draft: String::new(),
            danmaku_fetched_key: None,
            danmaku_last_overlay_hash: 0,
            danmaku_last_overlay_push_at: None,
            watch_side_tab: WatchSideTab::Episodes,
            episode_display_mode: EpisodeDisplayMode::List,
            detail_episode_mode: DetailEpisodeMode::Cards,
            detail_episode_limit: 48,
            watch_viewport_mode: WatchViewportMode::Normal,
            watch_stage_hovered: false,
            watch_overlay_panel: WatchOverlayPanel::None,
            source_memory: SourceMemoryStore::default(),
            watch_source_search_query: String::new(),
            watch_source_protocol_filter: None,
            watch_source_resolution_filter: None,
            watch_source_subtitle_filter: None,
            watch_source_fansub_filter: None,
            watch_sources_filters_open: false,
            cache_section: CacheViewSection::Tasks,
            selected_download_id,
            download_filter: DownloadFilter::All,
            download_search: String::new(),
            download_inspector_tab: DownloadInspectorTab::Overview,
            cache_inspector_open: false,
            sequential_download_enabled: true,
            delete_confirm_target: None,
            delete_confirm_remove_files: false,
            dht_nodes,
            free_disk_gib,
            free_disk_bytes,
            stream_cache_used_bytes: 0,
            permanent_library_used_bytes: 0,
            library_filter: LocalLibraryFilter::All,
            library_view_mode: LocalLibraryViewMode::PosterGrid,
            add_library_dialog_open: false,
            local_media_items: Vec::new(),
            local_bindings: LocalBindingStore::default(),
            local_library_search: String::new(),
            local_library_sort: LocalLibrarySort::Title,
            local_episodes_drawer_group: None,
            bangumi_bind_dialog_group: None,
            bangumi_bind_query: String::new(),
            pending_local_library_scan: false,
            notify_local_scan_complete: false,
            pending_sources_queries: 0,
            pending_sources_target: None,
            pending_autoplay_target: None,
            sources_subject_id: None,
            sources_episode: None,
            last_source_failures: Vec::new(),
            pending_subscription_syncs: 0,
            source_dialog_open: false,
            source_dialog_tab: SourceDialogTab::CustomServer,
            pending_download_ops: 0,
            pending_stream_target: None,
            command_palette_open: false,
            command_query: String::new(),
            new_download_dialog_open: false,
            new_download_draft: NewDownloadDraft::default(),
            rss_store: RssSubscriptionStore::default(),
            rss_rule_dialog_open: false,
            rss_editing_rule: None,
            rss_poll_busy: false,
            rss_poll_manual: false,
            last_rss_poll_at: None,
            notified_rss_complete_uris: HashSet::new(),
            pending_system_notifications: Vec::new(),
            close_confirm_dialog_open: false,
            proxy_test_busy: false,
            proxy_test_result: None,
            detected_system_proxy: resolve_system_proxy_url(),
            settings_section: SettingsSection::default(),
            settings_show_all_sources: false,
            source_editing_id: None,
            source_test_busy: HashSet::new(),
            source_test_results: HashMap::new(),
            watch_osd_message: None,
            toasts: Vec::new(),
            next_toast_id: 1,
            next_task_seq: 100,
            last_live_tick_at: None,
            services,
        };
        if is_live && let Some(dl_snap) = app.services.poll_download_manager_snapshot() {
            app.apply_download_manager_snapshot(dl_snap);
        }
        if auto_scan_library {
            app.request_local_library_rescan(false);
        }
        app
    }

    /// Constructs an `AninekoApp` and loads persisted `AppSettings` from `paths` if present.
    pub fn load_or_default(
        paths: AppPaths,
        services: Arc<dyn AppServiceHooks>,
    ) -> Result<Self, StorageError> {
        let mut app = Self::new_inner(paths.clone(), services, false);
        if paths.settings_file().exists() {
            app.settings = load_settings(&paths)?;
            app.settings.home_sections =
                normalize_home_sections(std::mem::take(&mut app.settings.home_sections));
            let mut migrated = false;
            if app
                .settings
                .download
                .permanent_library_dir
                .trim()
                .is_empty()
                || app.settings.download.permanent_library_dir.contains('%')
            {
                app.settings.download.permanent_library_dir = paths
                    .default_permanent_library_dir()
                    .to_string_lossy()
                    .into_owned();
                migrated = true;
            }
            if app.settings.download.stream_cache_dir.trim().is_empty()
                || app.settings.download.stream_cache_dir.contains('%')
            {
                app.settings.download.stream_cache_dir =
                    paths.stream_cache_dir().to_string_lossy().into_owned();
                migrated = true;
            }
            if migrated {
                let _ = save_settings(&paths, &app.settings);
            }
            // In live mode, never blindly trust a persisted `connected = true` flag until
            // Windows Credential Manager confirms a real saved token via `load_cached_bangumi_state()`
            // and `restore_saved_session()`.
            if app.services.is_live_bangumi_service() {
                app.settings.bangumi = BangumiAccountConfig::default();
                app.clear_all_collection_flags();
            }
            if let Some(client_id) = app.settings.bangumi_oauth_client_id.clone() {
                app.bangumi_oauth_client_id = client_id;
            }
            app.playback.volume = app.settings.player.volume;
            app.playback.speed = app.settings.player.default_speed.clamp(0.25, 4.0);
            app.playback
                .enhancement
                .sync_from_settings(&app.settings.player);
            app.sync_danmaku_engine_settings();
            app.services
                .on_video_enhancement_changed(&app.settings.player);
            app.services
                .on_streaming_sources_changed(&app.settings.streaming_sources);
            app.services.on_proxy_changed(&app.settings.proxy);
            app.services.on_source_preferences_changed(&app.settings);
            if let Some(telemetry) = app.services.query_enhancement_telemetry() {
                app.playback.enhancement = telemetry;
            }
            if let Some(reason) = app.services.query_player_unavailable_reason() {
                app.player_unavailable_reason = Some(reason);
            }
            if app.services.is_live_runtime()
                && let Some(free) = available_disk_space_bytes(Path::new(
                    &app.settings.download.permanent_library_dir,
                ))
                .or_else(|| {
                    available_disk_space_bytes(Path::new(&app.settings.download.stream_cache_dir))
                })
            {
                app.free_disk_bytes = free;
                app.free_disk_gib = free as f32 / (1024.0 * 1024.0 * 1024.0);
            }
        }
        if app.services.is_live_bangumi_service() {
            app.hydrate_from_cached_bangumi_state();
        }
        app.local_bindings = load_local_bindings(&paths);
        app.load_local_tracking_and_history();
        app.load_rss_store();
        app.load_source_memory();
        app.request_local_library_rescan(false);
        if app.settings.check_updates_on_start && app.services.is_live_runtime() {
            app.update_rx = Some(crate::updater::spawn_check(
                app.settings.proxy.effective_http_proxy_url(),
            ));
        }
        Ok(app)
    }

    pub(crate) fn hydrate_from_cached_bangumi_state(&mut self) {
        let Some(cached) = self.services.load_cached_bangumi_state() else {
            return;
        };
        if cached.subjects.is_empty() && cached.schedule.is_empty() {
            return;
        }
        let logged_in = cached.account.connected;
        if logged_in {
            self.settings.bangumi = cached.account;
            self.bangumi_cached_session_unverified = true;
        }

        let subjects: Vec<BangumiSubject> = cached
            .subjects
            .into_iter()
            .filter(|s| !s.display_title().trim().is_empty())
            .map(|mut s| {
                if !logged_in {
                    s.collection = None;
                }
                s
            })
            .collect();
        if !subjects.is_empty() {
            let mut trending_pool: Vec<&BangumiSubject> = subjects
                .iter()
                .filter(|s| s.images.poster_url.starts_with("http"))
                .collect();
            trending_pool.sort_by(|a, b| b.score.total_cmp(&a.score));
            let trending_ids: Vec<SubjectId> =
                trending_pool.into_iter().take(25).map(|s| s.id).collect();

            let mut ranked: Vec<&BangumiSubject> = subjects.iter().collect();
            ranked.sort_by_key(|s| s.rank.unwrap_or(u32::MAX));
            let top_ranked_ids: Vec<SubjectId> = ranked.into_iter().map(|s| s.id).collect();

            self.replace_subjects(subjects);
            self.trending_subject_ids = trending_ids;
            self.top_ranked_subject_ids = top_ranked_ids;
        }

        if !cached.schedule.is_empty() {
            self.catalog.schedule = cached.schedule;
            if self.schedule_for_day(self.discover_day).is_empty()
                && let Some(first_non_empty) =
                    self.catalog.schedule.iter().find(|d| !d.items.is_empty())
            {
                self.discover_day = first_non_empty.day;
            }
            self.bangumi_hydrated = true;
        }
    }

    /// Returns `true` when Bangumi is connected or startup session verification is still in flight,
    /// allowing the UI to optimistically present the logged-in layout until proven unauthenticated.
    #[must_use]
    pub const fn is_bangumi_assumed_logged_in(&self) -> bool {
        self.settings.bangumi.connected || self.bangumi_session_checking
    }

    /// Triggers asynchronous startup restoration of any saved Bangumi credential from the OS keyring.
    ///
    /// Returns `true` when a new background check was started. Idempotent while connected or checking.
    pub fn request_bangumi_session_restore(&mut self) -> bool {
        if (self.settings.bangumi.connected && !self.bangumi_cached_session_unverified)
            || self.bangumi_session_checking
        {
            return false;
        }
        if self.services.request_restore_bangumi_session() {
            let had_cached_session = self.settings.bangumi.connected;
            self.bangumi_cached_session_unverified = false;
            self.bangumi_sync_busy = true;
            if !had_cached_session {
                self.bangumi_session_checking = true;
            }
            true
        } else {
            false
        }
    }

    /// Returns a cloned handle to the active service hooks (for async background hydration).
    #[must_use]
    pub fn services(&self) -> Arc<dyn AppServiceHooks> {
        Arc::clone(&self.services)
    }

    /// Synchronously fetches and merges live Bangumi calendar, trending subjects, and key
    /// subject details. Used by `--visual-capture` (and tests) with graceful offline fallback.
    pub fn hydrate_from_live_bangumi(&mut self) -> bool {
        let detail_ids = [400_602, 464_376, 467_461, 328_609, 431_767];
        let payload = fetch_bangumi_hydration(self.services.as_ref(), &detail_ids);
        self.apply_bangumi_hydration(payload)
    }

    /// Merges an asynchronously fetched [`BangumiHydrationPayload`] into `self.catalog`.
    ///
    /// Returns `true` when real Bangumi online data was merged.
    pub fn apply_bangumi_hydration(&mut self, payload: BangumiHydrationPayload) -> bool {
        if payload.is_empty() {
            return false;
        }

        let is_authenticated = self.settings.bangumi.connected;
        let prev_map: BTreeMap<SubjectId, BangumiSubject> = self
            .catalog
            .subjects
            .iter()
            .cloned()
            .map(|s| (s.id, s))
            .collect();

        let mut merged_map: BTreeMap<SubjectId, BangumiSubject> = BTreeMap::new();
        let mut ordered_ids: Vec<SubjectId> = Vec::new();
        let mut seen: HashSet<SubjectId> = HashSet::new();

        let mut ingest = |mut incoming: BangumiSubject| {
            // Skip subjects that lack a usable title or HTTP cover when we already have live data.
            if incoming.display_title().trim().is_empty() {
                return;
            }
            if !is_authenticated {
                incoming.collection = None;
            }
            if let Some(prev) = prev_map.get(&incoming.id) {
                if is_authenticated && incoming.collection.is_none() {
                    incoming.collection = prev.collection;
                }
                if incoming.user_rate.is_none() {
                    incoming.user_rate = prev.user_rate;
                }
                if incoming.user_comment.is_none() {
                    incoming.user_comment = prev.user_comment.clone();
                }
                if incoming.user_tags.is_empty() && !prev.user_tags.is_empty() {
                    incoming.user_tags = prev.user_tags.clone();
                }
                if incoming.summary.trim().is_empty() && !prev.summary.trim().is_empty() {
                    incoming.summary = prev.summary.clone();
                }
                if incoming.studio.is_none() {
                    incoming.studio = prev.studio.clone();
                }
                if incoming.tags.is_empty() {
                    incoming.tags = prev.tags.clone();
                } else {
                    for tag in &prev.tags {
                        if !incoming.tags.iter().any(|t| t == tag) && incoming.tags.len() < 16 {
                            incoming.tags.push(tag.clone());
                        }
                    }
                }
                if incoming.air_date.trim().is_empty() && !prev.air_date.trim().is_empty() {
                    incoming.air_date = prev.air_date.clone();
                }
                if !prev.episodes.is_empty() {
                    if incoming.episodes.is_empty() {
                        incoming.episodes = prev.episodes.clone();
                        if is_authenticated {
                            incoming.watched_episodes = prev.watched_episodes;
                        }
                    } else {
                        for ep in &mut incoming.episodes {
                            if let Some(old) = prev
                                .episodes
                                .iter()
                                .find(|e| (e.number - ep.number).abs() < 0.05)
                            {
                                if is_authenticated || old.status != EpisodeStatus::Watched {
                                    ep.status = old.status;
                                }
                                ep.download_progress = old.download_progress;
                                ep.local_path = old.local_path.clone();
                                ep.resume_position_secs = old.resume_position_secs;
                            }
                        }
                        incoming.watched_episodes = incoming
                            .episodes
                            .iter()
                            .filter(|e| e.status == EpisodeStatus::Watched)
                            .count() as u32;
                    }
                }
            }
            if incoming.episodes.is_empty() && !self.services.is_live_runtime() {
                let total = incoming.total_episodes.clamp(12, 24);
                incoming.episodes = synth_episodes_for_subject(&incoming, total);
                if incoming.total_episodes == 0 {
                    incoming.total_episodes = total;
                }
                if incoming.aired_episodes == 0 {
                    incoming.aired_episodes = total;
                }
            }
            if let Some(existing) = merged_map.get_mut(&incoming.id) {
                // Keep richer metadata (summary, studio, tags, episodes, collection) when merging.
                if incoming.summary.trim().is_empty() {
                    incoming.summary = existing.summary.clone();
                }
                if incoming.studio.is_none() {
                    incoming.studio = existing.studio.clone();
                }
                if incoming.tags.is_empty() {
                    incoming.tags = existing.tags.clone();
                } else {
                    for tag in &existing.tags {
                        if !incoming.tags.iter().any(|t| t == tag) && incoming.tags.len() < 16 {
                            incoming.tags.push(tag.clone());
                        }
                    }
                }
                if incoming.air_date.trim().is_empty() && !existing.air_date.trim().is_empty() {
                    incoming.air_date = existing.air_date.clone();
                }
                if incoming.collection.is_none() {
                    incoming.collection = existing.collection;
                }
                if incoming.user_rate.is_none() {
                    incoming.user_rate = existing.user_rate;
                }
                if incoming.user_comment.is_none() {
                    incoming.user_comment = existing.user_comment.clone();
                }
                if incoming.user_tags.is_empty() && !existing.user_tags.is_empty() {
                    incoming.user_tags = existing.user_tags.clone();
                }
                if incoming.air_day.is_none() {
                    incoming.air_day = existing.air_day;
                }
                if incoming.score <= 0.0 && existing.score > 0.0 {
                    incoming.score = existing.score;
                }
                if incoming.rank.is_none() {
                    incoming.rank = existing.rank;
                }
                if !incoming.images.poster_url.starts_with("http")
                    && existing.images.poster_url.starts_with("http")
                {
                    incoming.images = existing.images.clone();
                }
                if existing.episodes.len() > incoming.episodes.len() {
                    incoming.episodes = existing.episodes.clone();
                    incoming.watched_episodes = existing.watched_episodes;
                }
                *existing = incoming;
            } else {
                let id = incoming.id;
                merged_map.insert(id, incoming);
                if seen.insert(id) {
                    ordered_ids.push(id);
                }
            }
        };

        // 1. Ingest detailed known subjects first so Frieren/Bocchi/etc. retain rich episodes.
        for sub in payload.detailed_subjects {
            ingest(sub);
        }

        // 2. Ingest live Bangumi trending subjects and record their exact heat order.
        let mut trending_ids = Vec::new();
        for sub in payload.trending_subjects {
            if sub.images.poster_url.starts_with("http") {
                trending_ids.push(sub.id);
            }
            ingest(sub);
        }

        // 3. Ingest live Bangumi seasonal subjects (2026 Autumn / Summer / Spring / Winter).
        for sub in payload.seasonal_subjects {
            ingest(sub);
        }

        // 4. Ingest live Bangumi top-ranked masterpieces and record rank order.
        let mut top_ranked_ids = Vec::new();
        for sub in payload.top_ranked_subjects {
            if sub.images.poster_url.starts_with("http") {
                top_ranked_ids.push(sub.id);
            }
            ingest(sub);
        }

        // 5. Ingest default featured genre showcase subjects.
        for sub in payload.genre_subjects {
            ingest(sub);
        }

        // 6. Ingest live Bangumi 7-day calendar subjects.
        for sub in payload.calendar_subjects {
            ingest(sub);
        }
        drop(ingest);

        // 7. If authenticated, retain any real user-synced Bangumi collections even if they
        // are older classics not present in current seasonal/trending/calendar payloads.
        if is_authenticated {
            for prev in prev_map.values() {
                if prev.collection.is_some() && !merged_map.contains_key(&prev.id) {
                    let id = prev.id;
                    merged_map.insert(id, prev.clone());
                    if seen.insert(id) {
                        ordered_ids.push(id);
                    }
                }
            }
        }

        if merged_map.is_empty() {
            return false;
        }

        // Never synthesize fake collection flags when unauthenticated.
        if !is_authenticated {
            for sub in merged_map.values_mut() {
                sub.collection = None;
            }
        }

        // Rebuild catalog.subjects in deterministic order: trending order, then remaining subjects.
        // In offline/demo mode, keep Frieren first for deterministic visual/unit tests.
        let mut final_subjects = Vec::with_capacity(merged_map.len());
        let mut emitted = HashSet::new();
        if !self.services.is_live_runtime()
            && let Some(frieren) = merged_map.get(&400_602)
        {
            final_subjects.push(frieren.clone());
            emitted.insert(400_602);
        }
        for &id in &trending_ids {
            if emitted.insert(id)
                && let Some(sub) = merged_map.get(&id)
            {
                final_subjects.push(sub.clone());
            }
        }
        for id in ordered_ids {
            if emitted.insert(id)
                && let Some(sub) = merged_map.get(&id)
            {
                final_subjects.push(sub.clone());
            }
        }

        self.replace_subjects(final_subjects);
        if !trending_ids.is_empty() {
            self.trending_subject_ids = trending_ids;
        }
        if !top_ranked_ids.is_empty() {
            self.top_ranked_subject_ids = top_ranked_ids;
        } else {
            let mut ranked: Vec<&BangumiSubject> = self.catalog.subjects.iter().collect();
            ranked.sort_by_key(|s| s.rank.unwrap_or(u32::MAX));
            self.top_ranked_subject_ids = ranked.into_iter().map(|s| s.id).collect();
        }
        if !payload.schedule.is_empty() {
            // Select the busiest day or keep Friday if it has entries.
            self.catalog.schedule = payload.schedule;
            if self.schedule_for_day(self.discover_day).is_empty()
                && let Some(first_non_empty) =
                    self.catalog.schedule.iter().find(|d| !d.items.is_empty())
            {
                self.discover_day = first_non_empty.day;
            }
        }

        // Ensure the default featured season starts on a rich populated 2026 quarter.
        if self
            .seasonal_subjects(self.discover_season_year, self.discover_quarter)
            .len()
            < 5
        {
            let (cur_year, _) = current_year_and_quarter_utc();
            for q in [
                DiscoverQuarter::Autumn,
                DiscoverQuarter::Summer,
                DiscoverQuarter::Spring,
                DiscoverQuarter::Winter,
            ] {
                if self
                    .seasonal_subjects(DiscoverSeasonYear::Year(cur_year), q)
                    .len()
                    >= 5
                {
                    self.discover_season_year = DiscoverSeasonYear::Year(cur_year);
                    self.discover_quarter = q;
                    break;
                }
            }
        }

        self.bangumi_hydrated = true;

        // Re-sync active playback episode metadata with hydrated live Bangumi episodes.
        if let Some(sub) = self.subject(self.playback.subject_id).cloned()
            && let Some(ep) = sub
                .episodes
                .iter()
                .find(|e| (e.number - self.playback.episode_number).abs() < 0.05)
                .or_else(|| sub.episodes.first())
        {
            self.playback.episode_id = ep.id;
            self.playback.episode_number = ep.number;
            if !ep.display_title().is_empty() {
                self.playback.episode_title = ep.display_title().to_owned();
            }
        }

        self.request_local_library_rescan(false);

        true
    }

    /// Exposes the lock-free [`VideoFrameSlot`] from the active media player backend when available.
    #[must_use]
    pub fn video_frame_slot(&self) -> Option<Arc<VideoFrameSlot>> {
        self.services.video_frame_slot()
    }

    /// Returns `true` when closing the main window should warn about active downloads or playback.
    #[must_use]
    pub fn has_active_tasks_for_close_prompt(&self) -> bool {
        self.catalog.downloads.iter().any(|d| {
            matches!(
                d.state,
                anineko_core::DownloadState::Downloading
                    | anineko_core::DownloadState::Queued
                    | anineko_core::DownloadState::ResolvingMetadata
                    | anineko_core::DownloadState::Checking
            )
        }) || self.playback.state == PlaybackState::Playing
    }
}
