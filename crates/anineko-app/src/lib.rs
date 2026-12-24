//! Application state machine, authentic Animeko 4-entry navigation model, unified Watch page
//! state, action dispatcher, command palette search, toast queue, live Bangumi hydration,
//! pluggable service hooks, and atomic settings persistence for Anineko.

pub mod actions;
mod backup;
pub mod dispatch;
mod follow;
pub mod formatters;
pub mod keymap;
pub mod library;
pub mod live;
pub mod modal;
pub mod persistence;
pub mod polling;
pub mod queries;
mod redact;
pub mod runtime_installer;
mod secrets;
pub mod seed;
pub mod services;
pub mod state;
mod substates;
pub mod types;
pub mod updater;

pub use actions::{
    AccountAction, AppAction, DanmakuAction, DiscoverAction, DownloadAction, LibraryAction,
    PlaybackAction, RssAction, SettingsAction, ShellAction, SourceAction, TrackingAction,
};
pub use anineko_core::{
    AspectRatioMode, HdrPreference as CoreHdrPreference, HomeSectionConfig, HomeSectionKind,
    LocalEpisodeFile, LocalLibraryFilter, LocalLibraryGroup, LocalLibraryOrigin,
    LocalLibraryViewMode, LocalMediaItem,
    SuperResolutionPreference as CoreSuperResolutionPreference,
};
pub use anineko_media::{
    PlaybackState, TrackKind, VideoBackendKind, VideoFrameSlot, managed_runtime_dir,
};
pub use anineko_tracker::{
    AnimeSubject, BangumiSort, OAUTH_CALLBACK_PORT, SkipSegment, SkipSegmentKind, SkipSegmentSource,
};
pub use formatters::{
    backend_short_label, compact_display_path, episode_label, format_bytes, format_ep,
    format_episode_compact_label, format_episode_heading, format_eta, format_mm_ss, format_speed,
    format_speed_cap, resolve_task_local_video_path, speed_limit_summary,
};
pub use library::{LocalBindingStore, local_group_binding_key};
pub use live::{LiveRuntimeConfig, LiveServiceHooks};
pub use modal::ModalKind;
pub use persistence::{SETTINGS_SCHEMA_VERSION, load_settings, save_settings};
pub use runtime_installer::LibmpvInstallState;
pub use seed::rich_demo_catalog;
pub use services::{
    AppServiceHooks, BangumiAsyncEvent, BangumiHooks, CachedBangumiStartupState,
    DanmakuFetchRequest, DanmakuFetchResult, DanmakuHooks, DiscoverQueryRequest,
    DiscoverQueryResponse, DiscoverQueryTarget, DownloadAsyncEvent, DownloadHooks, LibraryHooks,
    LocalLibraryScanResult, NetworkHooks, NoopServiceHooks, PendingSystemNotification,
    PlaybackHooks, PlayerRuntimeInfo, ProxyTestResult, RssPollResult, SkipSegmentsResponse,
    SourceHooks, SourcesQueryResponse, SubscriptionAsyncEvent,
};
pub use state::{AninekoApp, AppState};
pub use substates::*;
pub use types::{
    BangumiAuthMethod, BangumiHydrationPayload, CacheViewSection, CommandEntry, CommandKind,
    ContinueWatchingItem, DISCOVER_GENRES, DeleteConfirmTarget, DetailEpisodeMode, DiscoverQuarter,
    DiscoverSeasonYear, DiscoverSort, DiscoverTab, DownloadFilter, DownloadInspectorTab,
    EnhancementTelemetry, EpisodeDisplayMode, FollowTarget, HomeUpdateItem, LibraryKpiSummary,
    LibraryProgress, LocalBangumiMergeSummary, LocalLibrarySort, NavRoute, NewDownloadDraft,
    PLAYBACK_SPEED_PRESETS, PendingUpdateItem, PlaybackSession, PlaybackViewState, Route,
    SYNTHETIC_LOCAL_SUBJECT_ID_BASE, ScheduleViewMode, SettingsSection, SourceDialogTab, SubjectId,
    TickChanges, ToastMessage, ToastSeverity, TrackingViewMode, WatchOverlayPanel, WatchSideTab,
    WatchSourceProtocolFilter, WatchViewportMode, current_year_and_quarter_utc,
    fetch_bangumi_hydration, is_synthetic_local_subject_id,
};
pub use updater::UpdateState;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::formatters::synth_episodes_for_subject;
    use anineko_core::{
        AirDay, Anime4kPreset, AppPaths, AppSettings, BangumiAccountConfig, BangumiSubject,
        CollectionStatus, DanmakuFilterKind, DownloadBackendKind, DownloadFileEntry, DownloadId,
        DownloadState, DownloadTaskSnapshot, EpisodeInfo, EpisodeStatus, FilePriority,
        HdrPreference, MediaSourceItem, PieceState, RssRuleAction, RssRuleKind,
        RssSubscriptionRule, ScheduleDay, ScheduleEntry, SourceProtocol, SpeedLimitMode,
        StorageIntent, StreamingSourceConfig, SubjectImages, SuperResolutionPreference,
        ThemePreference, WatchHistoryEntry, WindowMaterialPreference,
    };
    use anineko_download::{AddDownloadRequest, DownloadManagerSnapshot};
    use anineko_media::MediaPlaybackHeaders;
    use anineko_source::{RssMatchDecision, SourceQuery};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct CountingHooks {
        collection_updates: AtomicUsize,
        episode_updates: AtomicUsize,
        downloads_paused: AtomicUsize,
        downloads_promoted: AtomicUsize,
        last_opened_uri: std::sync::Mutex<Option<String>>,
    }

    impl CountingHooks {
        fn new() -> Self {
            Self {
                collection_updates: AtomicUsize::new(0),
                episode_updates: AtomicUsize::new(0),
                downloads_paused: AtomicUsize::new(0),
                downloads_promoted: AtomicUsize::new(0),
                last_opened_uri: std::sync::Mutex::new(None),
            }
        }
    }

    impl BangumiHooks for CountingHooks {
        fn on_collection_updated(&self, _subject_id: u64, _status: CollectionStatus) {
            self.collection_updates.fetch_add(1, Ordering::SeqCst);
        }

        fn on_episode_status_updated(
            &self,
            _subject_id: u64,
            _episode_id: u64,
            _status: EpisodeStatus,
        ) {
            self.episode_updates.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl DownloadHooks for CountingHooks {
        fn on_download_paused(&self, _id: &DownloadId) {
            self.downloads_paused.fetch_add(1, Ordering::SeqCst);
        }

        fn on_download_promoted(&self, _id: &DownloadId, _target_intent: StorageIntent) {
            self.downloads_promoted.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl PlaybackHooks for CountingHooks {
        fn on_playback_open(&self, uri: &str, _subject_id: u64, _episode_id: u64) {
            if let Ok(mut guard) = self.last_opened_uri.lock() {
                *guard = Some(uri.to_owned());
            }
        }
    }

    impl_noop_services!(CountingHooks: SourceHooks, LibraryHooks, DanmakuHooks, NetworkHooks);

    fn temp_app_paths(label: &str) -> AppPaths {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "anineko-app-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        AppPaths::from_root(root)
    }

    #[test]
    fn default_route_is_tracking_and_watch_navigation_remembers_back() {
        let mut app = AninekoApp::default();
        assert_eq!(app.nav.route, Route::Tracking);
        assert!(app.catalog.subjects.len() >= 8);

        app.dispatch(ShellAction::Navigate(Route::Discover));
        assert_eq!(app.nav.route, Route::Discover);

        app.dispatch(ShellAction::Navigate(Route::Watch(400_602)));
        assert_eq!(app.nav.route, Route::Watch(400_602));
        assert_eq!(app.active_watch_subject().id, 400_602);
        assert_eq!(app.nav.previous_route, Route::Discover);

        app.dispatch(ShellAction::GoBack);
        assert_eq!(app.nav.route, Route::Discover);

        app.dispatch(ShellAction::Navigate(Route::Cache));
        assert_eq!(app.nav.route, Route::Cache);
        assert!(app.selected_download().is_some());
    }

    #[test]
    fn bangumi_collection_and_episode_check_in_mutations() {
        let hooks = Arc::new(CountingHooks::new());
        let mut app = AninekoApp::new(temp_app_paths("checkin"), hooks.clone());

        let frieren_before = app.subject(400_602).unwrap().watched_episodes;
        app.dispatch(TrackingAction::QuickCheckInNext(400_602));
        let frieren_after = app.subject(400_602).unwrap().watched_episodes;
        assert_eq!(frieren_after, frieren_before + 1);
        assert_eq!(hooks.episode_updates.load(Ordering::SeqCst), 1);

        app.dispatch(TrackingAction::SetSubjectCollection {
            subject_id: 467_461,
            status: CollectionStatus::Watching,
        });
        assert_eq!(
            app.subject(467_461).unwrap().collection,
            Some(CollectionStatus::Watching)
        );
        assert_eq!(hooks.collection_updates.load(Ordering::SeqCst), 1);
        assert!(!app.toasts.is_empty());
    }

    #[test]
    fn download_filters_pause_resume_promote_and_enqueue() {
        let hooks = Arc::new(CountingHooks::new());
        let mut app = AninekoApp::new(temp_app_paths("downloads"), hooks.clone());

        let (dl, ul) = app.global_transfer_rates();
        assert!(dl > 0);
        assert!(ul > 0);

        let stream_id = DownloadId::new("dl-frieren-ep09");
        app.dispatch(DownloadAction::SetDownloadFilter(
            DownloadFilter::StreamCache,
        ));
        assert_eq!(app.filtered_downloads().len(), 1);
        assert_eq!(app.filtered_downloads()[0].id, stream_id);

        app.dispatch(DownloadAction::PauseDownload(stream_id.clone()));
        assert_eq!(
            app.catalog
                .downloads
                .iter()
                .find(|d| d.id == stream_id)
                .unwrap()
                .state,
            DownloadState::Paused
        );
        assert_eq!(hooks.downloads_paused.load(Ordering::SeqCst), 1);

        app.dispatch(DownloadAction::ResumeDownload(stream_id.clone()));
        assert_eq!(
            app.catalog
                .downloads
                .iter()
                .find(|d| d.id == stream_id)
                .unwrap()
                .state,
            DownloadState::Downloading
        );

        app.dispatch(AppAction::Download(
            DownloadAction::PromoteDownloadToPermanent(stream_id.clone()),
        ));
        assert_eq!(
            app.catalog
                .downloads
                .iter()
                .find(|d| d.id == stream_id)
                .unwrap()
                .intent,
            StorageIntent::PermanentLibrary
        );
        assert_eq!(hooks.downloads_promoted.load(Ordering::SeqCst), 1);

        app.dispatch(DownloadAction::SetDownloadFilter(DownloadFilter::All));
        let count_before = app.catalog.downloads.len();
        app.dispatch(DownloadAction::EnqueueDownload(NewDownloadDraft {
            uri: "magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            title_hint: "[LoliHouse] 葬送的芙莉莲 - 10 [1080p]".into(),
            subject_id: Some(400_602),
            episode_number: Some(10.0),
            intent: StorageIntent::PermanentLibrary,
            start_paused: false,
        }));
        assert_eq!(app.catalog.downloads.len(), count_before + 1);
    }

    #[test]
    fn settings_atomic_persistence_round_trip() {
        let paths = temp_app_paths("persist");
        let mut app = AninekoApp::new(paths.clone(), Arc::new(NoopServiceHooks));
        app.dispatch(SettingsAction::SetTheme(ThemePreference::Light));
        app.dispatch(SettingsAction::SetWindowMaterial(
            WindowMaterialPreference::Acrylic,
        ));
        app.dispatch(DownloadAction::SetStreamCacheQuota(32));
        app.dispatch(SettingsAction::SaveSettings);

        let reloaded = AninekoApp::load_or_default(paths.clone(), Arc::new(NoopServiceHooks))
            .expect("reload settings");
        assert_eq!(reloaded.settings.theme, ThemePreference::Light);
        assert_eq!(
            reloaded.settings.window_material,
            WindowMaterialPreference::Acrylic
        );
        assert_eq!(reloaded.settings.download.stream_cache_quota_gib, 32);

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn command_palette_searches_anime_routes_and_actions() {
        let mut app = AninekoApp::default();

        let anime_hits = app.search_commands("芙莉莲");
        assert!(anime_hits.iter().any(|c| c.id == "subject:400602"));

        let route_hits = app.search_commands("缓存");
        assert!(route_hits.iter().any(|c| c.id == "route:cache"));

        let action_hits = app.search_commands("暂停全部");
        assert!(action_hits.iter().any(|c| c.id == "action:pause_all"));

        app.dispatch(ShellAction::ExecuteCommand("subject:400602".into()));
        assert_eq!(app.nav.route, Route::Detail(400_602));
    }

    #[test]
    fn discover_search_and_watch_tabs_work() {
        let mut app = AninekoApp::default();
        app.dispatch(DiscoverAction::SearchBangumi("芙莉莲".into()));
        assert_eq!(app.nav.route, Route::Discover);
        assert_eq!(app.discover.tab, DiscoverTab::Index);
        assert!(
            app.filtered_index_subjects()
                .iter()
                .any(|s| s.id == 400_602)
        );
        assert_eq!(
            WatchSideTab::all(),
            [WatchSideTab::Episodes, WatchSideTab::Sources]
        );
    }

    #[test]
    fn episode_display_mode_toggles_between_list_and_grid() {
        let mut app = AninekoApp::default();
        assert_eq!(app.watch.episode_display_mode, EpisodeDisplayMode::List);

        app.dispatch(PlaybackAction::SetEpisodeDisplayMode(
            EpisodeDisplayMode::Grid,
        ));
        assert_eq!(app.watch.episode_display_mode, EpisodeDisplayMode::Grid);

        app.dispatch(PlaybackAction::SetEpisodeDisplayMode(
            EpisodeDisplayMode::List,
        ));
        assert_eq!(app.watch.episode_display_mode, EpisodeDisplayMode::List);
    }

    #[test]
    fn episode_heading_deduplicates_prefix_and_compact_path_stays_readable() {
        assert_eq!(
            format_episode_heading(8.0, "葬送的芙莉莲"),
            "第 8 话 · 葬送的芙莉莲"
        );
        assert_eq!(
            format_episode_heading(8.0, "第 8 话 葬送的芙莉莲"),
            "第 8 话 · 葬送的芙莉莲"
        );
        assert_eq!(format_episode_heading(1.0, "第1话"), "第 1 话");
        assert_eq!(
            format_episode_compact_label(8.0, "葬送的芙莉莲"),
            "08 · 葬送的芙莉莲"
        );
        assert_eq!(
            format_episode_compact_label(8.0, "第 8 话 葬送的芙莉莲"),
            "08 · 葬送的芙莉莲"
        );
        assert_eq!(format_episode_compact_label(1.0, "第1话"), "第 01 话");

        let compact = compact_display_path(r"C:\Users\Demo\AppData\Local\Anineko\stream_cache", 28);
        assert_eq!(compact, "…/Anineko/stream_cache");
        assert!(!compact.ends_with(":\\"));
    }

    #[test]
    fn live_service_hooks_wires_backend_crates_end_to_end() {
        let paths = temp_app_paths("live-wiring");
        let settings = AppSettings::default();
        let hooks = LiveServiceHooks::start(LiveRuntimeConfig::offline_for_tests(
            paths.clone(),
            settings,
        ))
        .expect("start offline live runtime");

        let mut app = AninekoApp::new(paths.clone(), hooks.clone());

        app.dispatch(AccountAction::ConnectBangumiToken {
            access_token: "test-pat-123".into(),
            username: Some("test_user".into()),
        });
        assert!(app.settings.bangumi.connected);
        assert!(hooks.tracker().is_authenticated());
        app.dispatch(TrackingAction::SetSubjectCollection {
            subject_id: 400_602,
            status: CollectionStatus::Watching,
        });
        app.dispatch(TrackingAction::QuickCheckInNext(400_602));

        let found_sources = app.refresh_episode_sources(400_602, Some(8.0));
        assert!(found_sources > 0);
        assert!(!app.catalog.sources.is_empty());

        let dl_snap = hooks.downloads().latest_snapshot();
        assert!(dl_snap.stream_bridge_base_url.is_some());
        app.dispatch(DownloadAction::SetSpeedLimitMode(SpeedLimitMode::Manual));
        app.dispatch(DownloadAction::PauseAllDownloads);
        app.dispatch(DownloadAction::ResumeAllDownloads);
        app.dispatch(DownloadAction::ClearStreamCache);

        app.dispatch(PlaybackAction::PlayEpisode {
            subject_id: 400_602,
            episode_id: Some(1_200_008),
            source_id: None,
        });
        assert_eq!(app.nav.route, Route::Watch(400_602));
        app.dispatch(PlaybackAction::SeekPlayback(12.0));

        let slot = app.video_frame_slot().expect("live VideoFrameSlot exposed");
        // Wait briefly for the dedicated `anineko-player-pump` background thread to process Open/Seek.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
        while slot.generation() == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = app.tick_live_services();
        assert!(
            slot.generation() > 0,
            "live MediaPlayer pump must publish frames into VideoFrameSlot off the UI thread"
        );

        app.dispatch(AccountAction::DisconnectBangumi);
        assert!(!app.settings.bangumi.connected);
        assert!(!hooks.tracker().is_authenticated());

        hooks.shutdown();
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn local_library_populates_default_cached_entries_automatically() {
        let app = AninekoApp::default();

        let all_groups = app.local_library_groups_for_filter(LocalLibraryFilter::All);
        let cached_groups = app.local_library_groups_for_filter(LocalLibraryFilter::Cached);
        let user_groups = app.local_library_groups_for_filter(LocalLibraryFilter::UserAdded);

        assert!(
            cached_groups.len() >= 4,
            "default local library should auto-populate cached anime groups, got {}",
            cached_groups.len()
        );
        assert_eq!(all_groups.len(), cached_groups.len());
        assert!(user_groups.is_empty());
        assert!(
            cached_groups
                .iter()
                .all(|g| g.origin == LocalLibraryOrigin::Cached && g.episode_count > 0)
        );
        assert!(
            cached_groups.iter().any(|g| g.subject_id == Some(400_602)),
            "Frieren should appear in default cached library"
        );

        let cmd_hits = app.search_commands("本地库");
        assert!(cmd_hits.iter().any(|c| c.id == "route:library"));
    }

    #[test]
    fn local_library_scans_user_folder_filters_plays_and_removes_without_deleting_files() {
        let paths = temp_app_paths("local-library");
        let media_dir = paths.cache_dir.join("user_anime_folder");
        let sub_dir = media_dir.join("Nested");
        std::fs::create_dir_all(&sub_dir).expect("create temp anime folder");

        // Use a valid Windows filename with fansub, title, episode, resolution & codec.
        let mkv_file =
            media_dir.join("[LoliHouse] 葬送的芙莉莲 - 11 [WebRip 1080p HEVC-10bit AAC].mkv");
        let mp4_file = sub_dir.join("[ANi] 胆大党 - 05 [1080P][WEB-DL][AAC AVC].mp4");
        let ignored_txt = media_dir.join("readme.txt");

        std::fs::write(&mkv_file, vec![0u8; 4096]).expect("write mkv");
        std::fs::write(&mp4_file, vec![0u8; 8192]).expect("write mp4");
        std::fs::write(&ignored_txt, b"not a video").expect("write txt");

        let hooks = Arc::new(CountingHooks::new());
        let mut app = AninekoApp::new(paths.clone(), hooks.clone());

        // Navigate & open dialog
        app.dispatch(ShellAction::Navigate(Route::Library));
        assert_eq!(app.nav.route, Route::Library);
        app.dispatch(LibraryAction::OpenAddLibraryDialog);
        assert!(app.library.add_dialog_open);

        // Add user directory (with surrounding quotes to test Windows "Copy as path" cleanup)
        let quoted_dir = format!("\"{}\"", media_dir.to_string_lossy());
        app.dispatch(LibraryAction::AddUserLibraryPath(quoted_dir));
        assert!(!app.library.add_dialog_open);
        assert_eq!(app.settings.user_library_dirs.len(), 1);

        // Verify filter counts: UserAdded sees the 2 scanned files (ignoring readme.txt)
        app.dispatch(LibraryAction::SetLibraryFilter(
            LocalLibraryFilter::UserAdded,
        ));
        let user_files = app.filtered_local_media_items();
        assert_eq!(user_files.len(), 2);
        assert!(
            user_files
                .iter()
                .all(|f| f.origin == LocalLibraryOrigin::UserAdded)
        );

        let frieren_user = user_files
            .iter()
            .find(|f| (f.episode_number - 11.0).abs() < 0.05)
            .expect("parsed Frieren ep 11");
        assert_eq!(frieren_user.subject_id, Some(400_602));
        assert_eq!(frieren_user.resolution.as_deref(), Some("1080p"));
        assert_eq!(frieren_user.codec.as_deref(), Some("HEVC"));
        assert_eq!(frieren_user.size_bytes, 4096);

        let dandadan_user = user_files
            .iter()
            .find(|f| (f.episode_number - 5.0).abs() < 0.05)
            .expect("parsed Dandadan ep 5");
        assert_eq!(dandadan_user.subject_id, Some(467_461));
        assert_eq!(dandadan_user.resolution.as_deref(), Some("1080p"));
        assert_eq!(dandadan_user.codec.as_deref(), Some("AVC"));
        assert_eq!(dandadan_user.size_bytes, 8192);
        let user_file_count = user_files.len();

        // Verify Cached filter excludes UserAdded items and All includes both
        app.dispatch(LibraryAction::SetLibraryFilter(LocalLibraryFilter::Cached));
        assert!(
            app.filtered_local_media_items()
                .iter()
                .all(|f| f.origin == LocalLibraryOrigin::Cached)
        );
        app.dispatch(LibraryAction::SetLibraryFilter(LocalLibraryFilter::All));
        assert!(app.filtered_local_media_items().len() > user_file_count);

        // Verify view mode switch
        assert_eq!(app.library.view_mode, LocalLibraryViewMode::PosterGrid);
        app.dispatch(LibraryAction::SetLibraryViewMode(
            LocalLibraryViewMode::FileList,
        ));
        assert_eq!(app.library.view_mode, LocalLibraryViewMode::FileList);

        // Verify settings persistence across reload
        let reloaded = AninekoApp::load_or_default(paths.clone(), Arc::new(NoopServiceHooks))
            .expect("reload settings with user_library_dirs");
        assert_eq!(reloaded.settings.user_library_dirs.len(), 1);
        assert_eq!(
            reloaded
                .local_media_items_for_filter(LocalLibraryFilter::UserAdded)
                .len(),
            2
        );

        // Verify PlayLocalFile opens Route::Watch and forwards exact local path to MediaPlayer
        let mp4_path_str = mp4_file.to_string_lossy().into_owned();
        app.dispatch(LibraryAction::PlayLocalFile {
            subject_id: Some(467_461),
            title: "胆大党".into(),
            episode_number: 5.0,
            path: mp4_path_str.clone(),
        });
        assert_eq!(app.nav.route, Route::Watch(467_461));
        assert_eq!(app.playback.stream_uri, mp4_path_str);
        assert_eq!(
            hooks.last_opened_uri.lock().unwrap().as_deref(),
            Some(mp4_path_str.as_str())
        );

        // Remove user library folder — MUST NOT delete files on disk!
        let dir_str = media_dir.to_string_lossy().into_owned();
        app.dispatch(LibraryAction::RemoveUserLibraryPath(dir_str));
        assert!(app.settings.user_library_dirs.is_empty());
        assert!(
            app.local_media_items_for_filter(LocalLibraryFilter::UserAdded)
                .is_empty()
        );
        assert!(
            mkv_file.exists(),
            "removing library dir must never delete mkv on disk"
        );
        assert!(
            mp4_file.exists(),
            "removing library dir must never delete mp4 on disk"
        );

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    fn test_subject(
        id: SubjectId,
        title: &str,
        air_date: &str,
        score: f32,
        rank: Option<u32>,
        tags: &[&str],
        collection: Option<CollectionStatus>,
    ) -> BangumiSubject {
        BangumiSubject {
            id,
            name: title.into(),
            name_cn: title.into(),
            summary: format!("{title} synopsis"),
            score,
            rank,
            air_date: air_date.into(),
            air_day: None,
            air_time: None,
            total_episodes: 12,
            aired_episodes: 12,
            watched_episodes: 0,
            season_number: 1,
            studio: None,
            tags: tags.iter().map(|t| (*t).to_owned()).collect(),
            images: SubjectImages {
                poster_url: format!("https://lain.bgm.tv/pic/cover/l/{id}.jpg"),
                backdrop_url: None,
                thumbnail_url: None,
            },
            collection,
            user_rate: None,
            user_comment: None,
            user_tags: Vec::new(),
            specials: Vec::new(),
            related: Vec::new(),
            episodes: Vec::new(),
        }
    }

    #[test]
    fn discover_seasonal_filtering_matches_year_and_quarter_accurately() {
        let mut app = AninekoApp::default();
        assert_eq!(app.discover.tab, DiscoverTab::Featured);

        app.catalog.subjects.push(test_subject(
            901_001,
            "秋番测试A",
            "2026-10-03",
            8.8,
            Some(22),
            &["奇幻", "冒险"],
            None,
        ));
        app.catalog.subjects.push(test_subject(
            901_002,
            "夏番测试B",
            "2026-07-05",
            8.1,
            Some(120),
            &["科幻"],
            None,
        ));
        app.catalog.subjects.push(test_subject(
            901_003,
            "经典老番C",
            "2019-04-07",
            9.1,
            Some(5),
            &["奇幻", "治愈"],
            None,
        ));

        let autumn_2026 = app.seasonal_subjects(DiscoverSeasonYear::Y2026, DiscoverQuarter::Autumn);
        assert!(autumn_2026.iter().any(|s| s.id == 901_001));
        assert!(!autumn_2026.iter().any(|s| s.id == 901_002));
        assert!(!autumn_2026.iter().any(|s| s.id == 901_003));

        let all_2026 = app.seasonal_subjects(DiscoverSeasonYear::Y2026, DiscoverQuarter::All);
        assert!(all_2026.iter().any(|s| s.id == 901_001));
        assert!(all_2026.iter().any(|s| s.id == 901_002));
        assert!(!all_2026.iter().any(|s| s.id == 901_003));

        let earlier = app.seasonal_subjects(DiscoverSeasonYear::Earlier, DiscoverQuarter::All);
        assert!(earlier.iter().any(|s| s.id == 901_003));
        assert!(!earlier.iter().any(|s| s.id == 901_001));
    }

    #[test]
    fn same_type_recommendations_rank_unwatched_by_shared_tag_overlap_and_score() {
        let mut app = AninekoApp::default();
        // Reset catalog to a controlled fixture: Frieren (Watching) + 3 unwatched candidates.
        app.catalog.subjects = vec![
            test_subject(
                400_602,
                "葬送的芙莉莲",
                "2023-09-29",
                8.9,
                Some(12),
                &["TV", "2023年10月", "奇幻", "冒险", "治愈"],
                Some(CollectionStatus::Watching),
            ),
            test_subject(
                902_001,
                "迷宫饭",
                "2024-01-04",
                8.5,
                Some(42),
                &["奇幻", "冒险", "美食"],
                None,
            ),
            test_subject(
                902_002,
                "虫师",
                "2005-10-22",
                8.8,
                Some(15),
                &["奇幻", "治愈", "冒险"],
                None,
            ),
            test_subject(
                902_003,
                "纯机战番",
                "2024-04-01",
                8.7,
                Some(30),
                &["机战", "硬核"],
                None,
            ),
        ];

        let (reason, tags, recs) = app.same_type_recommendations_detailed();
        assert!(
            reason.contains("葬送的芙莉莲"),
            "expected anchor title in reason: {reason}"
        );
        assert_eq!(tags, vec!["奇幻", "冒险", "治愈"]);
        // Unwatched candidate with 3 matching tags (虫师) ranks #1, 2 matching tags (迷宫饭) #2, 0 tags last!
        assert!(!recs.iter().any(|s| s.id == 400_602));
        assert_eq!(recs[0].id, 902_002);
        assert_eq!(recs[1].id, 902_001);
        assert_eq!(recs[2].id, 902_003);
    }

    #[test]
    fn multi_faceted_index_filtering_combines_genre_year_quarter_and_sort() {
        let mut app = AninekoApp::default();
        app.catalog.subjects = vec![
            test_subject(
                903_001,
                "奇幻秋番高分",
                "2025-10-04",
                8.9,
                Some(18),
                &["奇幻", "治愈"],
                None,
            ),
            test_subject(
                903_002,
                "奇幻秋番新番",
                "2025-10-18",
                7.8,
                Some(240),
                &["奇幻", "冒险"],
                None,
            ),
            test_subject(
                903_003,
                "科幻秋番",
                "2025-10-06",
                8.4,
                Some(60),
                &["科幻"],
                None,
            ),
            test_subject(
                903_004,
                "奇幻春番",
                "2025-04-02",
                8.2,
                Some(90),
                &["奇幻"],
                None,
            ),
        ];

        app.dispatch(DiscoverAction::SetDiscoverTab(DiscoverTab::Index));
        app.dispatch(DiscoverAction::SetDiscoverGenre(Some("奇幻".into())));
        app.dispatch(DiscoverAction::SetDiscoverIndexYear(
            DiscoverSeasonYear::Y2025,
        ));
        app.dispatch(AppAction::Discover(
            DiscoverAction::SetDiscoverIndexQuarter(DiscoverQuarter::Autumn),
        ));

        // Sort by Score -> 903_001 (8.9) before 903_002 (7.8).
        app.dispatch(DiscoverAction::SetDiscoverSort(DiscoverSort::Score));
        let by_score = app.filtered_index_subjects();
        assert_eq!(by_score.len(), 2);
        assert_eq!(by_score[0].id, 903_001);
        assert_eq!(by_score[1].id, 903_002);

        // Sort by Newest -> 2025-10-18 (903_002) before 2025-10-04 (903_001).
        app.dispatch(DiscoverAction::SetDiscoverSort(DiscoverSort::Newest));
        let by_newest = app.filtered_index_subjects();
        assert_eq!(by_newest.len(), 2);
        assert_eq!(by_newest[0].id, 903_002);
        assert_eq!(by_newest[1].id, 903_001);
    }

    #[test]
    fn async_discover_query_merges_live_results_and_ignores_stale_responses() {
        struct AsyncDiscoverMock {
            pending: std::sync::Mutex<Vec<DiscoverQueryRequest>>,
            ready: std::sync::Mutex<Vec<DiscoverQueryResponse>>,
        }

        impl BangumiHooks for AsyncDiscoverMock {
            fn submit_discover_query(&self, query: DiscoverQueryRequest) -> bool {
                self.pending.lock().unwrap().push(query);
                true
            }

            fn poll_discover_responses(&self) -> Vec<DiscoverQueryResponse> {
                std::mem::take(&mut *self.ready.lock().unwrap())
            }
        }

        impl_noop_services!(AsyncDiscoverMock: SourceHooks, DownloadHooks, LibraryHooks, PlaybackHooks, DanmakuHooks, NetworkHooks);

        let hooks = Arc::new(AsyncDiscoverMock {
            pending: std::sync::Mutex::new(Vec::new()),
            ready: std::sync::Mutex::new(Vec::new()),
        });
        let mut app = AninekoApp::new(temp_app_paths("async-discover"), hooks.clone());

        app.dispatch(DiscoverAction::BrowseDiscoverSeason {
            year: DiscoverSeasonYear::Y2025,
            quarter: DiscoverQuarter::Winter,
        });
        app.dispatch(DiscoverAction::SetDiscoverQuarter(DiscoverQuarter::Spring));

        let submitted = hooks.pending.lock().unwrap().clone();
        assert_eq!(submitted.len(), 2);
        let stale_req_id = submitted[0].request_id;
        let fresh_req_id = submitted[1].request_id;
        assert!(app.has_pending_discover_queries());

        // Deliver stale response first, then fresh response.
        hooks.ready.lock().unwrap().push(DiscoverQueryResponse {
            request_id: stale_req_id,
            target: DiscoverQueryTarget::Season,
            offset: 0,
            items: vec![test_subject(
                904_001,
                "旧冬番",
                "2025-01-12",
                7.5,
                Some(300),
                &["日常"],
                None,
            )],
            has_more: false,
            error: None,
        });
        hooks.ready.lock().unwrap().push(DiscoverQueryResponse {
            request_id: fresh_req_id,
            target: DiscoverQueryTarget::Season,
            offset: 0,
            items: vec![test_subject(
                904_002,
                "新春季热番",
                "2025-04-06",
                8.7,
                Some(25),
                &["奇幻"],
                None,
            )],
            has_more: false,
            error: None,
        });

        assert!(app.tick_live_services());
        assert!(!app.has_pending_discover_queries());
        let spring = app.seasonal_subjects(DiscoverSeasonYear::Y2025, DiscoverQuarter::Spring);
        assert!(spring.iter().any(|s| s.id == 904_002));
        assert!(!spring.iter().any(|s| s.id == 904_001));
    }

    #[test]
    fn watch_viewport_modes_toggle_and_reset_on_route_exit() {
        let mut app = AninekoApp::new(temp_app_paths("viewport-modes"), Arc::new(NoopServiceHooks));
        assert_eq!(app.watch.viewport_mode, WatchViewportMode::Normal);

        // Outside Route::Watch, viewport mode stays Normal.
        app.dispatch(PlaybackAction::TogglePageFullscreen);
        assert_eq!(app.watch.viewport_mode, WatchViewportMode::Normal);

        // Inside Route::Watch, all viewport modes transition cleanly.
        app.dispatch(ShellAction::Navigate(Route::Watch(400_602)));
        app.dispatch(PlaybackAction::TogglePageFullscreen);
        assert_eq!(app.watch.viewport_mode, WatchViewportMode::PageFullscreen);
        assert!(app.is_special_watch_viewport());

        app.dispatch(PlaybackAction::ToggleMonitorFullscreen);
        assert_eq!(
            app.watch.viewport_mode,
            WatchViewportMode::MonitorFullscreen
        );

        app.dispatch(PlaybackAction::TogglePip);
        assert_eq!(app.watch.viewport_mode, WatchViewportMode::Pip);

        app.dispatch(PlaybackAction::TogglePip);
        assert_eq!(app.watch.viewport_mode, WatchViewportMode::Normal);

        app.dispatch(PlaybackAction::SetWatchViewportMode(
            WatchViewportMode::MonitorFullscreen,
        ));
        app.dispatch(PlaybackAction::ExitSpecialViewportMode);
        assert_eq!(app.watch.viewport_mode, WatchViewportMode::Normal);

        // Navigating away from Watch restores Normal automatically.
        app.dispatch(PlaybackAction::TogglePip);
        assert_eq!(app.watch.viewport_mode, WatchViewportMode::Pip);
        app.dispatch(ShellAction::Navigate(Route::Tracking));
        assert_eq!(app.watch.viewport_mode, WatchViewportMode::Normal);

        // GoBack also restores Normal automatically.
        app.dispatch(ShellAction::Navigate(Route::Watch(400_602)));
        app.dispatch(PlaybackAction::TogglePageFullscreen);
        assert_eq!(app.watch.viewport_mode, WatchViewportMode::PageFullscreen);
        app.dispatch(ShellAction::GoBack);
        assert_eq!(app.watch.viewport_mode, WatchViewportMode::Normal);
    }

    #[test]
    fn video_enhancement_actions_clamp_and_update_telemetry() {
        let mut app = AninekoApp::new(
            temp_app_paths("video-enhancement"),
            Arc::new(NoopServiceHooks),
        );
        assert_eq!(
            app.settings.player.super_resolution,
            SuperResolutionPreference::Off
        );
        assert_eq!(app.settings.player.vsr_quality, 2);
        assert_eq!(app.settings.player.hdr_mode, HdrPreference::Auto);

        app.dispatch(PlaybackAction::SetSuperResolution(
            SuperResolutionPreference::NvidiaVsr,
        ));
        app.dispatch(PlaybackAction::SetVsrQuality(9));
        assert_eq!(app.settings.player.vsr_quality, 4);
        assert_eq!(app.playback.enhancement.vsr_effective_label, "RTX VSR L4");

        app.dispatch(PlaybackAction::SetVsrQuality(0));
        assert_eq!(app.settings.player.vsr_quality, 1);
        assert_eq!(app.playback.enhancement.vsr_effective_label, "RTX VSR L1");

        app.dispatch(PlaybackAction::SetHdrMode(HdrPreference::SdrToneMap));
        assert_eq!(app.settings.player.hdr_mode, HdrPreference::SdrToneMap);
        assert_eq!(app.playback.enhancement.hdr_effective_label, "色调映射");

        app.dispatch(PlaybackAction::CycleSuperResolution);
        assert_eq!(
            app.settings.player.super_resolution,
            SuperResolutionPreference::QualityScaler
        );
        app.dispatch(PlaybackAction::CycleHdrMode);
        assert_eq!(app.settings.player.hdr_mode, HdrPreference::Off);
    }

    #[test]
    fn watch_overlay_hides_while_playing_until_hovered() {
        let mut app = AninekoApp::new(temp_app_paths("watch-hover"), Arc::new(NoopServiceHooks));
        app.dispatch(ShellAction::Navigate(Route::Watch(400_602)));
        assert_eq!(app.playback.state, PlaybackState::Playing);
        assert!(!app.watch.stage_hovered);
        assert!(!app.should_show_watch_overlay());

        app.dispatch(PlaybackAction::SetWatchStageHovered(true));
        assert!(app.should_show_watch_overlay());

        app.dispatch(PlaybackAction::SetWatchStageHovered(false));
        assert!(!app.should_show_watch_overlay());

        // Pausing reveals the overlay even when unhovered.
        app.dispatch(PlaybackAction::TogglePlayback);
        assert_eq!(app.playback.state, PlaybackState::Paused);
        assert!(app.should_show_watch_overlay());

        // Resuming hides it again; viewport/route changes clear stale hover.
        app.dispatch(PlaybackAction::TogglePlayback);
        app.dispatch(PlaybackAction::SetWatchStageHovered(true));
        assert!(app.should_show_watch_overlay());
        app.dispatch(PlaybackAction::TogglePageFullscreen);
        assert!(!app.watch.stage_hovered);
        assert!(!app.should_show_watch_overlay());

        app.dispatch(PlaybackAction::SetWatchStageHovered(true));
        app.dispatch(ShellAction::Navigate(Route::Tracking));
        assert!(!app.watch.stage_hovered);
    }

    #[test]
    fn watch_playback_controls_and_episode_stepping_work() {
        let mut app = AninekoApp::new(temp_app_paths("watch-controls"), Arc::new(NoopServiceHooks));
        let subject_id = app
            .catalog
            .subjects
            .iter()
            .find(|s| s.episodes.len() >= 3)
            .expect("subject with >= 3 episodes")
            .id;
        let ep_ids: Vec<u64> = app
            .subject(subject_id)
            .unwrap()
            .episodes
            .iter()
            .map(|e| e.id)
            .collect();

        app.dispatch(PlaybackAction::PlayEpisode {
            subject_id,
            episode_id: Some(ep_ids[0]),
            source_id: None,
        });
        assert_eq!(app.playback.state, PlaybackState::Playing);
        assert!(!app.can_step_episode(-1));
        assert!(app.can_step_episode(1));

        // Idempotent SetPlaybackPlaying + StopPlayback.
        app.dispatch(PlaybackAction::SetPlaybackPlaying(false));
        assert_eq!(app.playback.state, PlaybackState::Paused);
        app.dispatch(PlaybackAction::SetPlaybackPlaying(false));
        assert_eq!(app.playback.state, PlaybackState::Paused);
        app.dispatch(PlaybackAction::SetPlaybackPlaying(true));
        assert_eq!(app.playback.state, PlaybackState::Playing);

        app.dispatch(PlaybackAction::SeekPlayback(42.0));
        assert!((app.playback.position_secs - 42.0).abs() < 1e-6);
        app.dispatch(PlaybackAction::SeekRelative(5.0));
        assert!((app.playback.position_secs - 47.0).abs() < 1e-6);
        app.dispatch(PlaybackAction::SeekRelative(-100.0));
        assert!((app.playback.position_secs - 0.0).abs() < 1e-6);

        app.dispatch(PlaybackAction::SeekPlayback(25.0));
        app.dispatch(PlaybackAction::StopPlayback);
        assert_eq!(app.playback.state, PlaybackState::Paused);
        assert!((app.playback.position_secs - 0.0).abs() < 1e-6);

        // AdjustVolume unmutes on positive delta and clamps cleanly.
        app.dispatch(PlaybackAction::SetVolume(0.4));
        app.dispatch(PlaybackAction::ToggleMute);
        assert!(app.playback.muted);
        app.dispatch(PlaybackAction::AdjustVolume(0.05));
        assert!(!app.playback.muted);
        assert!((app.playback.volume - 0.05).abs() < 1e-5);
        app.dispatch(PlaybackAction::AdjustVolume(0.10));
        assert!((app.playback.volume - 0.15).abs() < 1e-5);
        app.dispatch(PlaybackAction::AdjustVolume(-0.50));
        assert!(app.playback.muted);
        assert!((app.playback.volume - 0.0).abs() < 1e-5);

        // Next / Previous episode stepping.
        app.dispatch(PlaybackAction::PlayNextEpisode);
        assert_eq!(app.playback.episode_id, ep_ids[1]);
        assert!(app.can_step_episode(-1));
        app.dispatch(PlaybackAction::PlayPreviousEpisode);
        assert_eq!(app.playback.episode_id, ep_ids[0]);

        // ClosePipAndPause exits PiP and pauses playback.
        app.dispatch(PlaybackAction::SetPlaybackPlaying(true));
        app.dispatch(PlaybackAction::SetWatchViewportMode(WatchViewportMode::Pip));
        assert_eq!(app.watch.viewport_mode, WatchViewportMode::Pip);
        app.dispatch(PlaybackAction::ClosePipAndPause);
        assert_eq!(app.watch.viewport_mode, WatchViewportMode::Normal);
        assert_eq!(app.playback.state, PlaybackState::Paused);
    }

    #[test]
    fn default_account_is_disconnected_and_live_mode_clears_synthetic_collections() {
        let app = AninekoApp::default();
        assert!(!app.settings.bangumi.connected);
        assert!(app.settings.bangumi.username.is_none());
        assert!(app.settings.bangumi.nickname.is_none());

        struct LiveStub {
            events: std::sync::Mutex<Vec<BangumiAsyncEvent>>,
            cancelled: AtomicUsize,
            detail_requests: std::sync::Mutex<Vec<u64>>,
        }

        impl BangumiHooks for LiveStub {
            fn is_live_bangumi_service(&self) -> bool {
                true
            }

            fn submit_bangumi_token_login(&self, _access_token: &str) -> bool {
                true
            }

            fn start_bangumi_oauth_login(&self, _client_id: &str, _client_secret: &str) -> bool {
                true
            }

            fn cancel_bangumi_oauth_login(&self) {
                self.cancelled.fetch_add(1, Ordering::SeqCst);
            }

            fn request_sync_bangumi_collections(&self) -> bool {
                true
            }

            fn request_refresh_subject_detail(&self, subject_id: u64) -> bool {
                self.detail_requests.lock().unwrap().push(subject_id);
                true
            }

            fn poll_bangumi_events(&self) -> Vec<BangumiAsyncEvent> {
                std::mem::take(&mut *self.events.lock().unwrap())
            }
        }

        impl_noop_services!(LiveStub: SourceHooks, DownloadHooks, LibraryHooks, PlaybackHooks, DanmakuHooks, NetworkHooks);

        let stub = Arc::new(LiveStub {
            events: std::sync::Mutex::new(Vec::new()),
            cancelled: AtomicUsize::new(0),
            detail_requests: std::sync::Mutex::new(Vec::new()),
        });
        let paths = temp_app_paths("bangumi-account-flow");
        let mut live_app = AninekoApp::new(paths.clone(), stub.clone());

        // Live unauthenticated startup MUST NOT show synthetic collections!
        assert!(!live_app.settings.bangumi.connected);
        assert_eq!(live_app.total_bangumi_collection_count(), 0);
        assert!(
            live_app
                .subjects_in_collection(CollectionStatus::Watching)
                .is_empty()
        );

        // Live hydration while unauthenticated still loads subjects for Discover, but keeps tracking empty.
        let hydrated = live_app.apply_bangumi_hydration(BangumiHydrationPayload {
            trending_subjects: vec![test_subject(
                880_001,
                "公开热门番",
                "2026-10-01",
                8.5,
                Some(20),
                &["奇幻"],
                None,
            )],
            ..Default::default()
        });
        assert!(hydrated);
        assert!(live_app.subject(880_001).is_some());
        assert_eq!(live_app.total_bangumi_collection_count(), 0);

        // Open dialog and test empty token validation.
        live_app.dispatch(AccountAction::OpenBangumiAccountDialog);
        assert!(live_app.account.dialog_open);
        live_app.dispatch(AccountAction::SubmitBangumiTokenLogin);
        assert!(live_app.account.auth_error.is_some());
        assert!(!live_app.account.auth_busy);

        // Submit non-empty token -> enters busy state and clears secret from memory immediately.
        live_app.dispatch(AccountAction::SetBangumiTokenInput(
            "pat-secret-value".into(),
        ));
        live_app.dispatch(AccountAction::SubmitBangumiTokenLogin);
        assert!(live_app.account.auth_busy);
        assert!(live_app.account.token_input.is_empty());

        // Auth failure surfaces error inline.
        stub.events
            .lock()
            .unwrap()
            .push(BangumiAsyncEvent::AuthFailed(
                "Token 无效或已过期 (HTTP 401)".into(),
            ));
        assert!(live_app.tick_live_services());
        assert!(!live_app.account.auth_busy);
        assert!(!live_app.settings.bangumi.connected);
        assert!(
            live_app
                .account
                .auth_error
                .as_deref()
                .is_some_and(|e| e.contains("401"))
        );

        // OAuth2 flow queues browser URL and cancels cleanly.
        live_app.dispatch(AccountAction::SetBangumiAuthMethod(
            BangumiAuthMethod::OAuth2,
        ));
        live_app.dispatch(AccountAction::SetBangumiOAuthClientId("bgm12345".into()));
        live_app.dispatch(AppAction::Account(
            AccountAction::SetBangumiOAuthClientSecret("sec999".into()),
        ));
        live_app.dispatch(AccountAction::StartBangumiOAuthLogin);
        assert!(live_app.account.oauth_waiting);
        assert!(live_app.account.oauth_client_secret.is_empty());
        assert_eq!(
            live_app.settings.bangumi_oauth_client_id.as_deref(),
            Some("bgm12345")
        );
        stub.events
            .lock()
            .unwrap()
            .push(BangumiAsyncEvent::OAuthAuthorizeReady {
                authorize_url: "https://bgm.tv/oauth/authorize?client_id=bgm12345".into(),
            });
        assert!(live_app.tick_live_services());
        assert_eq!(
            live_app.take_pending_external_urls(),
            vec!["https://bgm.tv/oauth/authorize?client_id=bgm12345".to_owned()]
        );
        live_app.dispatch(AccountAction::CancelBangumiOAuthLogin);
        assert!(!live_app.account.oauth_waiting);
        assert_eq!(stub.cancelled.load(Ordering::SeqCst), 1);

        // A build with its own Bangumi app needs no typed credentials and keeps them out of settings.
        live_app.account.builtin_client = Some(substates::BuiltinOauthClient {
            id: "builtin-id",
            secret: "builtin-secret",
        });
        assert!(live_app.account.one_click_available());
        live_app.dispatch(AccountAction::SetBangumiAuthMethod(
            BangumiAuthMethod::OneClick,
        ));
        live_app.dispatch(AccountAction::StartBangumiOAuthLogin);
        assert!(live_app.account.oauth_waiting);
        assert_eq!(
            live_app.settings.bangumi_oauth_client_id.as_deref(),
            Some("bgm12345")
        );
        live_app.dispatch(AccountAction::CancelBangumiOAuthLogin);

        // Real AuthSucceeded populates account & collections and closes dialog.
        stub.events
            .lock()
            .unwrap()
            .push(BangumiAsyncEvent::AuthSucceeded {
                account: BangumiAccountConfig {
                    user_id: Some(777_888),
                    username: Some("real_bgm_user".into()),
                    nickname: Some("真实昵称".into()),
                    avatar_url: None,
                    connected: true,
                },
                collections: vec![test_subject(
                    880_001,
                    "公开热门番",
                    "2026-10-01",
                    8.5,
                    Some(20),
                    &["奇幻"],
                    Some(CollectionStatus::Watching),
                )],
                synced_at_unix: 1_800_000_000,
                silent: false,
            });
        assert!(live_app.tick_live_services());
        assert!(live_app.settings.bangumi.connected);
        assert_eq!(
            live_app.settings.bangumi.nickname.as_deref(),
            Some("真实昵称")
        );
        assert!(!live_app.account.dialog_open);
        assert_eq!(
            live_app
                .subjects_in_collection(CollectionStatus::Watching)
                .len(),
            1
        );

        // Navigating to Watch while logged in requests async subject detail refresh.
        live_app.dispatch(ShellAction::Navigate(Route::Watch(880_001)));
        assert_eq!(*stub.detail_requests.lock().unwrap(), vec![880_001]);

        // Disconnect clears account & collection flags.
        live_app.dispatch(AccountAction::DisconnectBangumi);
        assert!(!live_app.settings.bangumi.connected);
        assert_eq!(live_app.total_bangumi_collection_count(), 0);

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn tick_changes_separates_playback_time_only_from_structural_and_controls_remount() {
        let time_only = TickChanges {
            playback_time_only: true,
            ..Default::default()
        };
        assert!(time_only.any());
        assert!(!time_only.needs_page_remount(Route::Watch(400_602)));
        assert!(!time_only.needs_page_remount(Route::Tracking));
        assert!(!time_only.needs_chrome_remount());

        let structural = TickChanges {
            playback_structural: true,
            ..Default::default()
        };
        assert!(structural.any());
        assert!(structural.needs_page_remount(Route::Watch(400_602)));
        assert!(structural.needs_page_remount(Route::Settings));
        assert!(structural.needs_chrome_remount());

        let dl_only = TickChanges {
            downloads_changed: true,
            ..Default::default()
        };
        assert!(!dl_only.needs_page_remount(Route::Watch(400_602)));
        assert!(dl_only.needs_page_remount(Route::Cache));
        assert!(dl_only.needs_chrome_remount());

        struct PlaybackSnapStub {
            snap: std::sync::Mutex<Option<anineko_media::PlaybackSnapshot>>,
        }
        impl PlaybackHooks for PlaybackSnapStub {
            fn poll_playback_snapshot(&self) -> Option<anineko_media::PlaybackSnapshot> {
                self.snap.lock().unwrap().clone()
            }
        }

        impl_noop_services!(PlaybackSnapStub: BangumiHooks, SourceHooks, DownloadHooks, LibraryHooks, DanmakuHooks, NetworkHooks);

        let stub = Arc::new(PlaybackSnapStub {
            snap: std::sync::Mutex::new(None),
        });
        let mut app = AninekoApp::new(temp_app_paths("tick-changes"), stub.clone());
        app.dispatch(ShellAction::Navigate(Route::Watch(400_602)));

        // Advance only position -> playback_time_only = true, playback_structural = false.
        *stub.snap.lock().unwrap() = Some(anineko_media::PlaybackSnapshot {
            source: Some("http://127.0.0.1:18920/stream/dl-frieren-ep09/0".into()),
            state: PlaybackState::Playing,
            playing: true,
            position_secs: app.playback.position_secs + 1.5,
            duration_secs: app.playback.duration_secs,
            buffered_until_secs: app.playback.buffered_until_secs,
            backend: Some(app.playback.backend),
            ..Default::default()
        });
        let changes = app.tick_live_services_detailed();
        assert!(changes.playback_time_only);
        assert!(!changes.playback_structural);
        assert!(!changes.needs_page_remount(app.nav.route));

        // Change backend -> playback_structural = true, needs_page_remount = true.
        *stub.snap.lock().unwrap() = Some(anineko_media::PlaybackSnapshot {
            source: Some("http://127.0.0.1:18920/stream/dl-frieren-ep09/0".into()),
            state: PlaybackState::Playing,
            playing: true,
            position_secs: app.playback.position_secs + 2.0,
            duration_secs: app.playback.duration_secs,
            buffered_until_secs: app.playback.buffered_until_secs,
            backend: Some(VideoBackendKind::CpuFallback),
            ..Default::default()
        });
        let changes2 = app.tick_live_services_detailed();
        assert!(changes2.playback_structural);
        assert!(!changes2.playback_time_only);
        assert!(changes2.needs_page_remount(app.nav.route));
    }

    #[test]
    fn has_active_background_work_tracks_idle_vs_active_state() {
        let mut app = AninekoApp::new(temp_app_paths("idle-check"), Arc::new(NoopServiceHooks));
        // Pause all seeded downloads -> Tracking screen should be completely idle.
        app.dispatch(DownloadAction::PauseAllDownloads);
        assert!(!app.has_active_background_work());

        // Entering Watch while playing -> active background work.
        app.dispatch(ShellAction::Navigate(Route::Watch(400_602)));
        assert!(app.has_active_background_work());

        // Pausing playback on Watch -> idle again.
        app.dispatch(PlaybackAction::TogglePlayback);
        assert!(!app.has_active_background_work());

        // Resuming downloads -> active background work.
        app.dispatch(ShellAction::Navigate(Route::Tracking));
        app.dispatch(DownloadAction::ResumeAllDownloads);
        assert!(app.has_active_background_work());
    }

    #[test]
    fn async_sources_download_streaming_and_local_scan_round_trip() {
        struct AsyncIoStub {
            watch_active_log: std::sync::Mutex<Vec<bool>>,
            opened_uris: std::sync::Mutex<Vec<String>>,
            sources_out: std::sync::Mutex<Vec<SourcesQueryResponse>>,
            dl_events: std::sync::Mutex<Vec<DownloadAsyncEvent>>,
            scans_out: std::sync::Mutex<Vec<Vec<LocalMediaItem>>>,
        }

        impl SourceHooks for AsyncIoStub {
            fn submit_sources_query(
                &self,
                _subject_id: SubjectId,
                _episode_number: f32,
                _query: SourceQuery,
            ) -> bool {
                true
            }

            fn poll_sources_responses(&self) -> Vec<SourcesQueryResponse> {
                std::mem::take(&mut *self.sources_out.lock().unwrap())
            }
        }

        impl DownloadHooks for AsyncIoStub {
            fn submit_download_enqueue(&self, _request: &AddDownloadRequest) -> bool {
                true
            }

            fn submit_start_streaming(
                &self,
                _id: &DownloadId,
                _file_index: usize,
                _subject_id: SubjectId,
                _episode_id: u64,
            ) -> bool {
                true
            }

            fn poll_download_events(&self) -> Vec<DownloadAsyncEvent> {
                std::mem::take(&mut *self.dl_events.lock().unwrap())
            }
        }

        impl LibraryHooks for AsyncIoStub {
            fn submit_local_library_scan(&self, _user_dirs: Vec<String>) -> bool {
                true
            }

            fn poll_local_library_scans(&self) -> Vec<Vec<LocalMediaItem>> {
                std::mem::take(&mut *self.scans_out.lock().unwrap())
            }
        }

        impl PlaybackHooks for AsyncIoStub {
            fn set_watch_surface_active(&self, active: bool) {
                self.watch_active_log.lock().unwrap().push(active);
            }

            fn on_playback_open(&self, uri: &str, _subject_id: u64, _episode_id: u64) {
                self.opened_uris.lock().unwrap().push(uri.to_owned());
            }
        }

        impl_noop_services!(AsyncIoStub: BangumiHooks, DanmakuHooks, NetworkHooks);

        let stub = Arc::new(AsyncIoStub {
            watch_active_log: std::sync::Mutex::new(Vec::new()),
            opened_uris: std::sync::Mutex::new(Vec::new()),
            sources_out: std::sync::Mutex::new(Vec::new()),
            dl_events: std::sync::Mutex::new(Vec::new()),
            scans_out: std::sync::Mutex::new(Vec::new()),
        });
        let paths = temp_app_paths("async-io-roundtrip");
        let mut app = AninekoApp::new(paths.clone(), stub.clone());

        // 1. Entering Watch activates watch surface and submits async start_streaming.
        app.dispatch(PlaybackAction::PlayEpisode {
            subject_id: 400_602,
            episode_id: Some(1_200_009),
            source_id: None,
        });
        assert_eq!(*stub.watch_active_log.lock().unwrap(), vec![true]);
        let active_ep = app.playback.episode_id;
        let dl_id = app.playback.download_id.clone().expect("matching dl");
        stub.dl_events
            .lock()
            .unwrap()
            .push(DownloadAsyncEvent::StreamingReady {
                download_id: dl_id,
                subject_id: 400_602,
                episode_id: active_ep,
                stream_uri: "http://127.0.0.1:41234/stream/dl-frieren-ep09/0".into(),
            });
        let ch = app.tick_live_services_detailed();
        assert!(ch.playback_structural);
        assert_eq!(
            app.playback.stream_uri,
            "http://127.0.0.1:41234/stream/dl-frieren-ep09/0"
        );
        assert!(
            stub.opened_uris
                .lock()
                .unwrap()
                .iter()
                .any(|u| u == "http://127.0.0.1:41234/stream/dl-frieren-ep09/0")
        );

        // 2. Switching to Sources tab submits async source query.
        app.dispatch(PlaybackAction::SelectWatchSideTab(WatchSideTab::Sources));
        assert!(app.has_pending_sources_queries());
        let mut fake_src = app.catalog.sources[0].clone();
        fake_src.id = "async-src-1".into();
        fake_src.episode = Some(app.playback.episode_number);
        fake_src.quality_score = 99;
        stub.sources_out.lock().unwrap().push(SourcesQueryResponse {
            subject_id: 400_602,
            episode_number: app.playback.episode_number,
            items: vec![fake_src],
            failures: Vec::new(),
        });
        let ch_src = app.tick_live_services_detailed();
        assert!(ch_src.sources_changed);
        assert!(!app.has_pending_sources_queries());
        assert_eq!(app.catalog.sources[0].id, "async-src-1");

        // 3. Async download enqueue.
        app.dispatch(DownloadAction::EnqueueDownload(NewDownloadDraft {
            uri: "magnet:?xt=urn:btih:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
            title_hint: "异步下载测试".into(),
            subject_id: Some(400_602),
            episode_number: Some(12.0),
            intent: StorageIntent::PermanentLibrary,
            start_paused: false,
        }));
        let mut fake_snap = app.catalog.downloads[0].clone();
        fake_snap.id = DownloadId::new("dl-async-live-1");
        fake_snap.name = "异步下载测试".into();
        stub.dl_events
            .lock()
            .unwrap()
            .push(DownloadAsyncEvent::Enqueued(Box::new(fake_snap)));
        let ch_dl = app.tick_live_services_detailed();
        assert!(ch_dl.downloads_changed);
        assert!(
            app.catalog
                .downloads
                .iter()
                .any(|d| d.id == DownloadId::new("dl-async-live-1"))
        );

        // 4. Async local library scan resolves Bangumi subject match in memory.
        app.dispatch(LibraryAction::RescanLocalLibrary);
        assert!(app.has_pending_local_library_scan());
        stub.scans_out.lock().unwrap().push(vec![LocalMediaItem {
            id: "local-async-1".into(),
            subject_id: None,
            title: "葬送的芙莉莲".into(),
            origin: LocalLibraryOrigin::UserAdded,
            path: r"D:\Anime\[LoliHouse] 葬送的芙莉莲 - 12 [1080p HEVC].mkv".into(),
            directory: r"D:\Anime".into(),
            episode_number: 12.0,
            resolution: Some("1080p".into()),
            codec: Some("HEVC".into()),
            fansub_group: Some("LoliHouse".into()),
            size_bytes: 123_456,
        }]);
        let ch_lib = app.tick_live_services_detailed();
        assert!(ch_lib.library_changed);
        assert!(!app.has_pending_local_library_scan());
        assert!(
            app.library
                .items
                .iter()
                .any(|i| i.id == "local-async-1" && i.subject_id == Some(400_602))
        );

        // 5. Leaving Watch deactivates watch surface.
        app.dispatch(ShellAction::Navigate(Route::Tracking));
        assert_eq!(*stub.watch_active_log.lock().unwrap(), vec![true, false]);

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn subject_index_o1_lookup_and_recommendation_cache_consistency() {
        let mut app = AninekoApp::default();
        assert!(app.subject(400_602).is_some());
        assert!(app.subject(999_999_999).is_none());

        // Cached watching profile tags match shared_tags_with_watching.
        let profile = app.watching_profile_tags();
        assert!(!profile.is_empty());
        let frieren = app.subject(400_602).unwrap().clone();
        assert_eq!(
            app.shared_tags_with_watching(&frieren),
            AninekoApp::shared_tags_from_profile(&frieren, &profile)
        );

        // Hydration replaces subjects and rebuilds subject_index cleanly.
        let hydrated = app.apply_bangumi_hydration(BangumiHydrationPayload {
            trending_subjects: vec![test_subject(
                777_001,
                "索引测试新番",
                "2026-10-01",
                8.6,
                Some(33),
                &["科幻", "悬疑"],
                None,
            )],
            ..Default::default()
        });
        assert!(hydrated);
        assert!(app.subject(777_001).is_some());
        assert!(app.subject(999_999_999).is_none());

        // Mutating collection invalidates recommendation cache.
        app.dispatch(TrackingAction::SetSubjectCollection {
            subject_id: 777_001,
            status: CollectionStatus::Watching,
        });
        let updated_profile = app.watching_profile_tags();
        assert!(updated_profile.contains("科幻"));
    }

    #[test]
    fn live_player_pump_parks_when_inactive_and_ticks_on_watch() {
        let paths = temp_app_paths("player-pump");
        let hooks = LiveServiceHooks::start(LiveRuntimeConfig::offline_for_tests(
            paths.clone(),
            AppSettings::default(),
        ))
        .expect("start offline live runtime");

        let slot = hooks.video_frame_slot().expect("frame slot");
        // Download snapshot revision polling skips redundant clones when idle.
        assert!(hooks.poll_download_manager_snapshot().is_some());
        assert!(
            hooks.poll_download_manager_snapshot().is_none(),
            "unchanged idle download snapshot must be skipped in O(1)"
        );

        hooks.on_playback_open("http://127.0.0.1:18920/stream/test/0", 400_602, 1);

        // Wait for the initial Open frame to publish while watch_active is still false.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
        while slot.generation() == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let gen_idle_start = slot.generation();
        assert!(gen_idle_start > 0);
        // Pump must remain parked while watch_active is false.
        std::thread::sleep(std::time::Duration::from_millis(120));
        assert_eq!(
            slot.generation(),
            gen_idle_start,
            "player pump should park with zero ticks when Watch surface is inactive"
        );

        // Activating Watch surface resumes background 30 FPS pumping.
        hooks.set_watch_surface_active(true);
        let active_deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
        while slot.generation() <= gen_idle_start && std::time::Instant::now() < active_deadline {
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        assert!(
            slot.generation() > gen_idle_start,
            "player pump should advance frames once Watch surface is active"
        );
        let snap = hooks
            .poll_playback_snapshot()
            .expect("published snapshot available without locking player");
        assert!(snap.source.is_some());

        // Deactivating Watch surface parks the pump again and shutdown exits cleanly.
        hooks.set_watch_surface_active(false);
        hooks.shutdown();
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn live_runtime_starts_without_mock_data_and_never_fabricates_magnets() {
        type CacheReq = (SubjectId, String, Vec<(u64, f32)>);

        struct LiveVerifyStub {
            snapshots: std::sync::Mutex<Vec<DownloadManagerSnapshot>>,
            cache_requests: std::sync::Mutex<Vec<CacheReq>>,
            enqueued_uris: std::sync::Mutex<Vec<String>>,
        }

        impl BangumiHooks for LiveVerifyStub {
            fn is_live_bangumi_service(&self) -> bool {
                true
            }
        }

        impl DownloadHooks for LiveVerifyStub {
            fn poll_download_manager_snapshot(&self) -> Option<DownloadManagerSnapshot> {
                let mut guard = self.snapshots.lock().unwrap();
                if guard.is_empty() {
                    None
                } else {
                    Some(guard.remove(0))
                }
            }

            fn submit_cache_episodes(
                &self,
                query: SourceQuery,
                episodes: Vec<(u64, f32)>,
                _intent: StorageIntent,
                _save_dir: PathBuf,
            ) -> bool {
                self.cache_requests.lock().unwrap().push((
                    query.subject_id.unwrap_or(0),
                    query.keyword,
                    episodes,
                ));
                true
            }

            fn submit_download_enqueue(&self, request: &AddDownloadRequest) -> bool {
                self.enqueued_uris.lock().unwrap().push(request.uri.clone());
                true
            }
        }

        impl_noop_services!(LiveVerifyStub: SourceHooks, LibraryHooks, PlaybackHooks, DanmakuHooks, NetworkHooks);

        let paths = temp_app_paths("live-no-mock");
        let stub = Arc::new(LiveVerifyStub {
            snapshots: std::sync::Mutex::new(Vec::new()),
            cache_requests: std::sync::Mutex::new(Vec::new()),
            enqueued_uris: std::sync::Mutex::new(Vec::new()),
        });
        let mut app = AninekoApp::new(paths.clone(), stub.clone());

        // 1. Live mode starts completely clean: no mock downloads, library, local items, or sources.
        assert!(app.catalog.subjects.is_empty());
        assert!(app.catalog.downloads.is_empty());
        assert!(app.catalog.library.is_empty());
        assert!(app.catalog.sources.is_empty());
        assert!(app.library.items.is_empty());
        assert_eq!(app.downloads.dht_nodes, 0);
        assert_eq!(app.playback.state, PlaybackState::Idle);
        assert!(app.playback.stream_uri.is_empty());
        assert!(!app.settings.download.stream_cache_dir.contains('%'));
        assert!(!app.settings.download.permanent_library_dir.contains('%'));

        // active_watch_subject() must not panic when catalog.subjects is empty.
        assert_eq!(app.active_watch_subject().id, 0);
        assert!(app.active_watch_subject_opt().is_none());

        // 2. Authoritative DownloadManager snapshot replaces tasks (and clears them on empty snapshot).
        let live_task = DownloadTaskSnapshot {
            id: DownloadId::new("real-dl-1"),
            name: "[VCB-Studio] Real Anime - 01.mkv".into(),
            backend: DownloadBackendKind::Librqbit,
            intent: StorageIntent::StreamCache,
            state: DownloadState::Downloading,
            subject_id: Some(901_001),
            episode_number: Some(1.0),
            info_hash: Some("1234567890abcdef1234567890abcdef12345678".into()),
            source_uri: "magnet:?xt=urn:btih:1234567890abcdef1234567890abcdef12345678".into(),
            save_dir: paths.stream_cache_dir().to_string_lossy().into_owned(),
            hardlink_target: None,
            total_bytes: 1_000_000,
            downloaded_bytes: 500_000,
            uploaded_bytes: 0,
            download_bps: 100_000,
            upload_bps: 0,
            progress: 0.5,
            eta_secs: Some(5),
            ratio: 0.0,
            connected_peers: 4,
            connected_seeds: 2,
            total_pieces: 10,
            piece_length: 100_000,
            piece_states: vec![PieceState::Downloaded; 5],
            files: Vec::new(),
            trackers: Vec::new(),
            peers: Vec::new(),
            speed_history: Vec::new(),
            stream_url: None,
            error_message: None,
            created_at_unix: 1_800_000_000,
        };
        stub.snapshots
            .lock()
            .unwrap()
            .push(DownloadManagerSnapshot {
                revision: 1,
                tasks: vec![live_task],
                dht_nodes: 42,
                stream_cache_used_bytes: 500_000,
                permanent_library_used_bytes: 2_000_000,
                free_disk_bytes: 10_737_418_240,
                ..Default::default()
            });
        assert!(app.tick_live_services());
        assert_eq!(app.catalog.downloads.len(), 1);
        assert_eq!(app.downloads.dht_nodes, 42);
        assert_eq!(app.library_storage_usage(), (2_000_000, 500_000));

        // Empty snapshot clears tasks & updates dht_nodes back to 0.
        stub.snapshots
            .lock()
            .unwrap()
            .push(DownloadManagerSnapshot {
                revision: 2,
                tasks: Vec::new(),
                dht_nodes: 0,
                stream_cache_used_bytes: 0,
                permanent_library_used_bytes: 0,
                free_disk_bytes: 10_737_418_240,
                ..Default::default()
            });
        assert!(app.tick_live_services());
        assert!(app.catalog.downloads.is_empty());
        assert_eq!(app.downloads.dht_nodes, 0);

        // 3. CacheSingleEpisode & BatchCacheUnwatched delegate to submit_cache_episodes (never fake magnets).
        let mut sub = test_subject(
            901_001,
            "真实测试番剧",
            "2026-10-01",
            8.4,
            Some(50),
            &["奇幻"],
            None,
        );
        sub.episodes = synth_episodes_for_subject(&sub, 2);
        let ep1_id = sub.episodes[0].id;
        app.push_subject(sub);

        app.dispatch(DownloadAction::CacheSingleEpisode {
            subject_id: 901_001,
            episode_id: ep1_id,
        });
        app.dispatch(DownloadAction::BatchCacheUnwatched(901_001));
        assert_eq!(stub.cache_requests.lock().unwrap().len(), 2);
        assert!(
            stub.enqueued_uris.lock().unwrap().is_empty(),
            "must never fabricate fake magnet URIs when no real source exists"
        );

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn live_watch_auto_searches_and_autoplays_best_source() {
        struct AutoPlayStub {
            source_queries: std::sync::Mutex<Vec<(SubjectId, f32, SourceQuery)>>,
            sources_out: std::sync::Mutex<Vec<SourcesQueryResponse>>,
            bangumi_events: std::sync::Mutex<Vec<BangumiAsyncEvent>>,
            enqueued: std::sync::Mutex<Vec<AddDownloadRequest>>,
            stream_starts: std::sync::Mutex<Vec<(DownloadId, usize, SubjectId, u64)>>,
            dl_events: std::sync::Mutex<Vec<DownloadAsyncEvent>>,
            opened: std::sync::Mutex<Vec<(String, SubjectId, u64)>>,
        }

        impl BangumiHooks for AutoPlayStub {
            fn is_live_bangumi_service(&self) -> bool {
                true
            }

            fn poll_bangumi_events(&self) -> Vec<BangumiAsyncEvent> {
                std::mem::take(&mut *self.bangumi_events.lock().unwrap())
            }
        }

        impl SourceHooks for AutoPlayStub {
            fn submit_sources_query(
                &self,
                subject_id: SubjectId,
                episode_number: f32,
                query: SourceQuery,
            ) -> bool {
                self.source_queries
                    .lock()
                    .unwrap()
                    .push((subject_id, episode_number, query));
                true
            }

            fn poll_sources_responses(&self) -> Vec<SourcesQueryResponse> {
                std::mem::take(&mut *self.sources_out.lock().unwrap())
            }
        }

        impl DownloadHooks for AutoPlayStub {
            fn submit_download_enqueue(&self, request: &AddDownloadRequest) -> bool {
                self.enqueued.lock().unwrap().push(request.clone());
                true
            }

            fn submit_start_streaming(
                &self,
                id: &DownloadId,
                file_index: usize,
                subject_id: SubjectId,
                episode_id: u64,
            ) -> bool {
                self.stream_starts.lock().unwrap().push((
                    id.clone(),
                    file_index,
                    subject_id,
                    episode_id,
                ));
                true
            }

            fn poll_download_events(&self) -> Vec<DownloadAsyncEvent> {
                std::mem::take(&mut *self.dl_events.lock().unwrap())
            }
        }

        impl PlaybackHooks for AutoPlayStub {
            fn on_playback_open(&self, uri: &str, subject_id: SubjectId, episode_id: u64) {
                self.opened
                    .lock()
                    .unwrap()
                    .push((uri.to_owned(), subject_id, episode_id));
            }
        }

        impl_noop_services!(AutoPlayStub: LibraryHooks, DanmakuHooks, NetworkHooks);

        let paths = temp_app_paths("live-autoplay");
        let stub = Arc::new(AutoPlayStub {
            source_queries: std::sync::Mutex::new(Vec::new()),
            sources_out: std::sync::Mutex::new(Vec::new()),
            bangumi_events: std::sync::Mutex::new(Vec::new()),
            enqueued: std::sync::Mutex::new(Vec::new()),
            stream_starts: std::sync::Mutex::new(Vec::new()),
            dl_events: std::sync::Mutex::new(Vec::new()),
            opened: std::sync::Mutex::new(Vec::new()),
        });
        let mut app = AninekoApp::new(paths.clone(), stub.clone());

        let mut subject = test_subject(
            910_001,
            "自动播放测试番",
            "2026-10-01",
            8.7,
            Some(12),
            &["奇幻"],
            None,
        );
        subject.name = "AutoPlay Test Anime".into();
        app.push_subject(subject);

        // 1. Navigating to Watch in live mode starts auto source search in Buffering state.
        app.dispatch(ShellAction::Navigate(Route::Watch(910_001)));
        assert_eq!(app.playback.subject_id, 910_001);
        assert_eq!(app.playback.state, PlaybackState::Buffering);
        assert!(app.has_pending_sources_queries());
        {
            let queries = stub.source_queries.lock().unwrap();
            assert_eq!(queries.len(), 1);
            assert!(
                queries[0]
                    .2
                    .fallback_keywords
                    .iter()
                    .any(|k| k == "AutoPlay Test Anime")
            );
        }

        // 2. Bangumi detail refresh updates synthetic episode_id before sources arrive.
        let mut refreshed = app.subject(910_001).unwrap().clone();
        refreshed.episodes = vec![EpisodeInfo {
            id: 7_777_001,
            subject_id: 910_001,
            number: 1.0,
            sort_order: 1,
            name: "Ep 1".into(),
            name_cn: "第一话".into(),
            air_date: Some("2026-10-01".into()),
            duration_secs: Some(1440),
            thumbnail_url: None,
            status: EpisodeStatus::Unwatched,
            download_progress: None,
            local_path: None,
            resume_position_secs: None,
        }];
        stub.bangumi_events
            .lock()
            .unwrap()
            .push(BangumiAsyncEvent::SubjectDetailRefreshed(refreshed));
        let _ = app.tick_live_services_detailed();
        assert_eq!(app.playback.episode_id, 7_777_001);

        // 3. Sources arrive: highest-scored BT source is auto-selected and enqueued.
        stub.sources_out.lock().unwrap().push(SourcesQueryResponse {
            subject_id: 910_001,
            episode_number: 1.0,
            items: vec![
                MediaSourceItem {
                    id: "low-score".into(),
                    provider: "dmhy".into(),
                    title: "[SubA] AutoPlay - 01 [720p].mp4".into(),
                    protocol: SourceProtocol::BitTorrent,
                    uri: "magnet:?xt=urn:btih:1111111111111111111111111111111111111111".into(),
                    info_hash: Some("1111111111111111111111111111111111111111".into()),
                    fansub_group: Some("SubA".into()),
                    episode: Some(1.0),
                    resolution: Some("720p".into()),
                    video_codec: Some("AVC".into()),
                    subtitle_tags: vec![],
                    file_size_bytes: None,
                    seeders: Some(2),
                    leechers: None,
                    published_at: None,
                    quality_score: 40,
                    score_reasons: vec![],
                    referer: None,
                    user_agent: None,
                    http_headers: Vec::new(),
                    tier: None,
                    tags: Vec::new(),
                },
                MediaSourceItem {
                    id: "best-bt".into(),
                    provider: "mikan".into(),
                    title: "[LoliHouse] AutoPlay - 01 [1080p HEVC].mkv".into(),
                    protocol: SourceProtocol::BitTorrent,
                    uri: "https://mikanani.me/Download/test/best.torrent".into(),
                    info_hash: Some("2222222222222222222222222222222222222222".into()),
                    fansub_group: Some("LoliHouse".into()),
                    episode: Some(1.0),
                    resolution: Some("1080p".into()),
                    video_codec: Some("HEVC".into()),
                    subtitle_tags: vec![],
                    file_size_bytes: None,
                    seeders: Some(50),
                    leechers: None,
                    published_at: None,
                    quality_score: 96,
                    score_reasons: vec![],
                    referer: None,
                    user_agent: None,
                    http_headers: Vec::new(),
                    tier: None,
                    tags: Vec::new(),
                },
            ],
            failures: Vec::new(),
        });
        let ch = app.tick_live_services_detailed();
        assert!(ch.sources_changed);
        assert!(ch.playback_structural);
        assert_eq!(stub.enqueued.lock().unwrap().len(), 1);
        assert_eq!(
            stub.enqueued.lock().unwrap()[0].uri,
            "https://mikanani.me/Download/test/best.torrent"
        );
        assert_eq!(app.playback.state, PlaybackState::Buffering);

        // 4. Download enqueued with multi-file torrent picks largest video file & starts streaming.
        let dl_id = DownloadId::new("bt-autoplay-1");
        stub.dl_events
            .lock()
            .unwrap()
            .push(DownloadAsyncEvent::Enqueued(Box::new(
                DownloadTaskSnapshot {
                    id: dl_id.clone(),
                    name: "AutoPlay".into(),
                    backend: DownloadBackendKind::Librqbit,
                    intent: StorageIntent::StreamCache,
                    state: DownloadState::Downloading,
                    subject_id: Some(910_001),
                    episode_number: Some(1.0),
                    info_hash: Some("2222222222222222222222222222222222222222".into()),
                    source_uri: "https://mikanani.me/Download/test/best.torrent".into(),
                    save_dir: paths.stream_cache_dir().to_string_lossy().into_owned(),
                    hardlink_target: None,
                    total_bytes: 500_000_000,
                    downloaded_bytes: 0,
                    uploaded_bytes: 0,
                    download_bps: 0,
                    upload_bps: 0,
                    progress: 0.0,
                    eta_secs: None,
                    ratio: 0.0,
                    connected_peers: 1,
                    connected_seeds: 1,
                    total_pieces: 100,
                    piece_length: 5_000_000,
                    piece_states: vec![PieceState::Missing; 100],
                    files: vec![
                        DownloadFileEntry {
                            index: 0,
                            relative_path: "readme.txt".into(),
                            size_bytes: 1024,
                            downloaded_bytes: 0,
                            priority: FilePriority::Normal,
                            is_video: false,
                            parsed_episode: None,
                        },
                        DownloadFileEntry {
                            index: 1,
                            relative_path: "[LoliHouse] AutoPlay - 01.mkv".into(),
                            size_bytes: 499_998_976,
                            downloaded_bytes: 0,
                            priority: FilePriority::Normal,
                            is_video: true,
                            parsed_episode: Some(1.0),
                        },
                    ],
                    trackers: vec![],
                    peers: vec![],
                    speed_history: vec![],
                    stream_url: None,
                    error_message: None,
                    created_at_unix: 1_800_000_000,
                },
            )));
        let _ = app.tick_live_services_detailed();
        assert_eq!(
            *stub.stream_starts.lock().unwrap(),
            vec![(dl_id.clone(), 1, 910_001, 7_777_001)]
        );

        // 5. StreamingReady transitions to Playing and calls on_playback_open.
        stub.dl_events
            .lock()
            .unwrap()
            .push(DownloadAsyncEvent::StreamingReady {
                download_id: dl_id,
                subject_id: 910_001,
                episode_id: 7_777_001,
                stream_uri: "http://127.0.0.1:18920/stream/bt-autoplay-1/1".into(),
            });
        let ch_ready = app.tick_live_services_detailed();
        assert!(ch_ready.playback_structural);
        assert_eq!(app.playback.state, PlaybackState::Playing);
        assert_eq!(
            stub.opened.lock().unwrap().as_slice(),
            &[(
                "http://127.0.0.1:18920/stream/bt-autoplay-1/1".to_owned(),
                910_001,
                7_777_001
            )]
        );

        // 6. Manual source refresh while already Playing must not interrupt playback.
        app.dispatch(PlaybackAction::SelectWatchSideTab(WatchSideTab::Sources));
        stub.sources_out.lock().unwrap().push(SourcesQueryResponse {
            subject_id: 910_001,
            episode_number: 1.0,
            items: vec![MediaSourceItem {
                id: "http-alt".into(),
                provider: "online".into(),
                title: "Alt".into(),
                protocol: SourceProtocol::Http,
                uri: "https://example.com/alt.mp4".into(),
                info_hash: None,
                fansub_group: None,
                episode: Some(1.0),
                resolution: Some("1080p".into()),
                video_codec: Some("AVC".into()),
                subtitle_tags: vec![],
                file_size_bytes: None,
                seeders: None,
                leechers: None,
                published_at: None,
                quality_score: 99,
                score_reasons: vec![],
                referer: None,
                user_agent: None,
                http_headers: Vec::new(),
                tier: None,
                tags: Vec::new(),
            }],
            failures: Vec::new(),
        });
        let _ = app.tick_live_services_detailed();
        assert_eq!(app.playback.state, PlaybackState::Playing);
        assert_eq!(
            app.playback.stream_uri,
            "http://127.0.0.1:18920/stream/bt-autoplay-1/1"
        );

        // 7. Empty sources response transitions cleanly back to Idle.
        let mut empty_sub = test_subject(
            910_002,
            "无源番剧",
            "2026-10-01",
            7.5,
            None,
            &["日常"],
            None,
        );
        empty_sub.episodes = synth_episodes_for_subject(&empty_sub, 1);
        app.push_subject(empty_sub);
        app.dispatch(ShellAction::Navigate(Route::Watch(910_002)));
        assert_eq!(app.playback.state, PlaybackState::Buffering);
        stub.sources_out.lock().unwrap().push(SourcesQueryResponse {
            subject_id: 910_002,
            episode_number: 1.0,
            items: Vec::new(),
            failures: Vec::new(),
        });
        let ch_empty = app.tick_live_services_detailed();
        assert!(ch_empty.playback_structural);
        assert_eq!(app.playback.state, PlaybackState::Idle);

        // 8. Direct HTTP/HLS auto-play opens immediately when sources arrive.
        app.dispatch(PlaybackAction::TogglePlayback);
        assert_eq!(app.playback.state, PlaybackState::Buffering);
        stub.sources_out.lock().unwrap().push(SourcesQueryResponse {
            subject_id: 910_002,
            episode_number: 1.0,
            items: vec![MediaSourceItem {
                id: "hls-1".into(),
                provider: "online".into(),
                title: "Stream".into(),
                protocol: SourceProtocol::Hls,
                uri: "https://cdn.example/master.m3u8".into(),
                info_hash: None,
                fansub_group: Some("Online".into()),
                episode: Some(1.0),
                resolution: Some("1080p".into()),
                video_codec: Some("AVC".into()),
                subtitle_tags: vec![],
                file_size_bytes: None,
                seeders: None,
                leechers: None,
                published_at: None,
                quality_score: 90,
                score_reasons: vec![],
                referer: None,
                user_agent: None,
                http_headers: Vec::new(),
                tier: None,
                tags: Vec::new(),
            }],
            failures: Vec::new(),
        });
        let _ = app.tick_live_services_detailed();
        assert_eq!(app.playback.state, PlaybackState::Playing);
        assert_eq!(app.playback.stream_uri, "https://cdn.example/master.m3u8");

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn startup_bangumi_session_check_assumes_logged_in_and_opens_login_on_missing_or_expired() {
        struct RestoreStub {
            events: std::sync::Mutex<Vec<BangumiAsyncEvent>>,
            restore_calls: AtomicUsize,
        }

        impl BangumiHooks for RestoreStub {
            fn is_live_bangumi_service(&self) -> bool {
                true
            }

            fn request_restore_bangumi_session(&self) -> bool {
                self.restore_calls.fetch_add(1, Ordering::SeqCst);
                true
            }

            fn poll_bangumi_events(&self) -> Vec<BangumiAsyncEvent> {
                std::mem::take(&mut *self.events.lock().unwrap())
            }
        }

        impl_noop_services!(RestoreStub: SourceHooks, DownloadHooks, LibraryHooks, PlaybackHooks, DanmakuHooks, NetworkHooks);

        let stub = Arc::new(RestoreStub {
            events: std::sync::Mutex::new(Vec::new()),
            restore_calls: AtomicUsize::new(0),
        });
        let paths = temp_app_paths("bangumi-startup-restore");
        let mut app = AninekoApp::new(paths.clone(), stub.clone());
        app.settings.bangumi_oauth_client_id = Some("saved-oauth-id".into());

        // Starting session restore assumes logged-in state immediately without opening login dialog yet.
        assert!(app.request_bangumi_session_restore());
        assert!(!app.request_bangumi_session_restore());
        assert_eq!(stub.restore_calls.load(Ordering::SeqCst), 1);
        assert!(app.account.session_checking);
        assert!(app.account.sync_busy);
        assert!(app.is_bangumi_assumed_logged_in());
        assert!(app.has_pending_bangumi_activity());
        assert!(!app.account.dialog_open);

        // Clicking Sync while checking is a silent no-op (no unauthenticated warning toast).
        let toasts_before = app.toasts.len();
        app.dispatch(AccountAction::SyncBangumiCollections);
        assert_eq!(app.toasts.len(), toasts_before);

        // Missing credentials for a fresh logged-out user -> stop checking quietly (no cold-start modal popup).
        stub.events
            .lock()
            .unwrap()
            .push(BangumiAsyncEvent::SessionMissing);
        assert!(app.tick_live_services());
        assert!(!app.account.session_checking);
        assert!(!app.account.sync_busy);
        assert!(!app.is_bangumi_assumed_logged_in());
        assert!(!app.account.dialog_open);
        assert_eq!(app.account.oauth_client_id, "saved-oauth-id");
        assert!(app.account.auth_error.is_none());

        // Close dialog, re-run check, and receive SessionExpired -> pops up dialog with expiry reason.
        app.dispatch(AccountAction::CloseBangumiAccountDialog);
        assert!(!app.account.dialog_open);
        assert!(app.request_bangumi_session_restore());
        assert!(app.account.session_checking);
        stub.events
            .lock()
            .unwrap()
            .push(BangumiAsyncEvent::SessionExpired(
                "保存的 Bangumi 令牌已失效 (HTTP 401)，请重新登录".into(),
            ));
        assert!(app.tick_live_services());
        assert!(!app.account.session_checking);
        assert!(!app.account.sync_busy);
        assert!(app.account.dialog_open);
        assert!(
            app.account
                .auth_error
                .as_deref()
                .is_some_and(|e| e.contains("401"))
        );

        // Close dialog, re-run check, and receive silent AuthSucceeded -> connected without dialog.
        app.dispatch(AccountAction::CloseBangumiAccountDialog);
        assert!(app.request_bangumi_session_restore());
        stub.events
            .lock()
            .unwrap()
            .push(BangumiAsyncEvent::AuthSucceeded {
                account: BangumiAccountConfig {
                    user_id: Some(123),
                    username: Some("bgm_user".into()),
                    nickname: Some("测试用户".into()),
                    avatar_url: None,
                    connected: true,
                },
                collections: Vec::new(),
                synced_at_unix: 1_800_000_000,
                silent: true,
            });
        assert!(app.tick_live_services());
        assert!(!app.account.session_checking);
        assert!(!app.account.sync_busy);
        assert!(app.settings.bangumi.connected);
        assert!(app.is_bangumi_assumed_logged_in());
        assert!(!app.account.dialog_open);

        // SyncError during startup check must clear bangumi_session_checking so UI never gets stuck.
        app.settings.bangumi = BangumiAccountConfig::default();
        assert!(app.request_bangumi_session_restore());
        assert!(app.account.session_checking);
        stub.events
            .lock()
            .unwrap()
            .push(BangumiAsyncEvent::SyncError {
                operation: "会话恢复".into(),
                message: "网络超时".into(),
            });
        assert!(app.tick_live_services());
        assert!(!app.account.session_checking);
        assert!(!app.account.sync_busy);

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn load_or_default_hydrates_cached_bangumi_state_immediately_and_syncs_in_background() {
        struct CachedStub {
            restore_calls: AtomicUsize,
            cached_subject: BangumiSubject,
        }

        impl BangumiHooks for CachedStub {
            fn is_live_bangumi_service(&self) -> bool {
                true
            }

            fn load_cached_bangumi_state(&self) -> Option<CachedBangumiStartupState> {
                Some(CachedBangumiStartupState {
                    account: BangumiAccountConfig {
                        user_id: Some(777),
                        username: Some("cached_user".into()),
                        nickname: Some("缓存用户".into()),
                        avatar_url: None,
                        connected: true,
                    },
                    subjects: vec![self.cached_subject.clone()],
                    schedule: vec![ScheduleDay {
                        day: AirDay::Friday,
                        items: vec![ScheduleEntry {
                            subject_id: self.cached_subject.id,
                            title: self.cached_subject.name.clone(),
                            title_cn: self.cached_subject.name_cn.clone(),
                            poster_url: self.cached_subject.images.poster_url.clone(),
                            air_time: "23:00".into(),
                            latest_episode: 1,
                            score: 8.5,
                            has_source: false,
                            best_fansub: None,
                        }],
                    }],
                })
            }

            fn request_restore_bangumi_session(&self) -> bool {
                self.restore_calls.fetch_add(1, Ordering::SeqCst);
                true
            }
        }

        impl_noop_services!(CachedStub: SourceHooks, DownloadHooks, LibraryHooks, PlaybackHooks, DanmakuHooks, NetworkHooks);

        let mut subject = rich_demo_catalog().subjects.into_iter().next().unwrap();
        subject.collection = Some(CollectionStatus::Watching);

        let stub = Arc::new(CachedStub {
            restore_calls: AtomicUsize::new(0),
            cached_subject: subject.clone(),
        });
        let paths = temp_app_paths("bangumi-cached-startup");
        let mut app = AninekoApp::load_or_default(paths.clone(), stub.clone())
            .expect("load_or_default succeeds");

        // Cached account, watching list, and schedule are immediately available before network sync.
        assert!(app.settings.bangumi.connected);
        assert_eq!(
            app.subjects_in_collection(CollectionStatus::Watching).len(),
            1
        );
        assert!(app.hydration.done);
        assert!(!app.account.session_checking);

        // Background restore runs once without replacing the cached list with a loading skeleton.
        assert!(app.request_bangumi_session_restore());
        assert!(!app.request_bangumi_session_restore());
        assert_eq!(stub.restore_calls.load(Ordering::SeqCst), 1);
        assert!(!app.account.session_checking);
        assert!(app.account.sync_busy);

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn delete_confirm_dialog_and_library_removal_respect_delete_files_flag() {
        let root = std::env::temp_dir().join(format!(
            "anineko-app-delete-confirm-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let paths = AppPaths::from_root(root.clone());
        paths.ensure_dirs().expect("ensure dirs");

        #[derive(Default)]
        struct DeleteHook {
            removed: std::sync::Mutex<Vec<(DownloadId, bool)>>,
        }
        impl DownloadHooks for DeleteHook {
            fn on_download_removed(&self, id: &DownloadId, delete_files: bool) {
                self.removed
                    .lock()
                    .unwrap()
                    .push((id.clone(), delete_files));
            }
        }

        impl_noop_services!(DeleteHook: BangumiHooks, SourceHooks, LibraryHooks, PlaybackHooks, DanmakuHooks, NetworkHooks);

        let hook = Arc::new(DeleteHook::default());
        let mut app = AninekoApp::new(paths.clone(), hook.clone());
        let first_id = app.catalog.downloads[0].id.clone();
        let second_id = app.catalog.downloads[1].id.clone();

        // Default is keep local files (false).
        app.dispatch(AppAction::Download(
            DownloadAction::OpenDeleteDownloadDialog(first_id.clone()),
        ));
        assert!(matches!(
            app.downloads.delete_confirm_target,
            Some(DeleteConfirmTarget::Download { .. })
        ));
        assert!(!app.downloads.delete_confirm_remove_files);

        app.dispatch(DownloadAction::ConfirmDeleteDialog);
        assert!(app.downloads.delete_confirm_target.is_none());
        assert!(!app.catalog.downloads.iter().any(|t| t.id == first_id));
        assert_eq!(*hook.removed.lock().unwrap(), vec![(first_id, false)]);

        // Explicit toggle true deletes local files too.
        app.dispatch(AppAction::Download(
            DownloadAction::OpenDeleteDownloadDialog(second_id.clone()),
        ));
        app.dispatch(AppAction::Download(
            DownloadAction::SetDeleteConfirmRemoveFiles(true),
        ));
        app.dispatch(DownloadAction::ConfirmDeleteDialog);
        assert!(!app.catalog.downloads.iter().any(|t| t.id == second_id));
        assert_eq!(
            hook.removed.lock().unwrap().last(),
            Some(&(second_id, true))
        );

        // Archived library entry deletion: keep file vs delete real file on disk.
        let kept_file = root.join("kept.mkv");
        let deleted_file = root.join("deleted.mkv");
        std::fs::write(&kept_file, b"keep").unwrap();
        std::fs::write(&deleted_file, b"delete").unwrap();

        app.catalog.library.push(anineko_core::LibraryEntry {
            id: "lib-kept".into(),
            subject_id: None,
            subject_title: "Kept".into(),
            season: 1,
            episode: Some(1.0),
            fansub_group: None,
            file_path: kept_file.to_string_lossy().into_owned(),
            source_seed_path: None,
            size_bytes: 4,
            is_hardlinked: false,
            intent: StorageIntent::PermanentLibrary,
            added_at_unix: 0,
            last_accessed_unix: 0,
        });
        app.catalog.library.push(anineko_core::LibraryEntry {
            id: "lib-del".into(),
            subject_id: None,
            subject_title: "Del".into(),
            season: 1,
            episode: Some(2.0),
            fansub_group: None,
            file_path: deleted_file.to_string_lossy().into_owned(),
            source_seed_path: None,
            size_bytes: 6,
            is_hardlinked: false,
            intent: StorageIntent::StreamCache,
            added_at_unix: 0,
            last_accessed_unix: 0,
        });

        app.dispatch(AppAction::Download(
            DownloadAction::OpenDeleteLibraryEntryDialog(kept_file.to_string_lossy().into_owned()),
        ));
        app.dispatch(DownloadAction::ConfirmDeleteDialog);
        assert!(kept_file.exists(), "kept file must stay on disk");
        assert!(!app.catalog.library.iter().any(|e| e.id == "lib-kept"));

        app.dispatch(AppAction::Download(
            DownloadAction::OpenDeleteLibraryEntryDialog(
                deleted_file.to_string_lossy().into_owned(),
            ),
        ));
        app.dispatch(AppAction::Download(
            DownloadAction::SetDeleteConfirmRemoveFiles(true),
        ));
        app.dispatch(DownloadAction::ConfirmDeleteDialog);
        assert!(
            !deleted_file.exists(),
            "deleted file must be removed from disk"
        );
        assert!(!app.catalog.library.iter().any(|e| e.id == "lib-del"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn storage_folder_actions_create_dirs_notify_hook_and_save_settings() {
        let root = std::env::temp_dir().join(format!(
            "anineko-app-storage-dirs-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let paths = AppPaths::from_root(root.clone());
        paths.ensure_dirs().expect("ensure dirs");

        #[derive(Default)]
        struct StorageHook {
            updates: std::sync::Mutex<Vec<(String, String, u32)>>,
        }
        impl DownloadHooks for StorageHook {
            fn on_storage_domains_changed(
                &self,
                stream_cache_dir: &str,
                permanent_library_dir: &str,
                stream_cache_quota_gib: u32,
            ) {
                self.updates.lock().unwrap().push((
                    stream_cache_dir.to_owned(),
                    permanent_library_dir.to_owned(),
                    stream_cache_quota_gib,
                ));
            }
        }

        impl_noop_services!(StorageHook: BangumiHooks, SourceHooks, LibraryHooks, PlaybackHooks, DanmakuHooks, NetworkHooks);

        let hook = Arc::new(StorageHook::default());
        let mut app = AninekoApp::new(paths.clone(), hook.clone());

        let new_cache = root.join("my_cache");
        let new_perm = root.join("my_library");
        app.dispatch(DownloadAction::SetStreamCacheDir(
            new_cache.to_string_lossy().into_owned(),
        ));
        assert!(new_cache.is_dir());
        assert_eq!(
            app.settings.download.stream_cache_dir,
            new_cache.to_string_lossy().as_ref()
        );

        app.dispatch(DownloadAction::SetPermanentLibraryDir(
            new_perm.to_string_lossy().into_owned(),
        ));
        assert!(new_perm.is_dir());
        assert_eq!(
            app.settings.download.permanent_library_dir,
            new_perm.to_string_lossy().as_ref()
        );

        app.dispatch(DownloadAction::SetStreamCacheQuota(50));
        assert_eq!(app.settings.download.stream_cache_quota_gib, 50);

        // Settings must have been persisted automatically.
        let reloaded = load_settings(&paths).expect("reload persisted settings");
        assert_eq!(
            reloaded.download.stream_cache_dir,
            new_cache.to_string_lossy().as_ref()
        );
        assert_eq!(
            reloaded.download.permanent_library_dir,
            new_perm.to_string_lossy().as_ref()
        );
        assert_eq!(reloaded.download.stream_cache_quota_gib, 50);
        assert_eq!(hook.updates.lock().unwrap().len(), 3);

        // Reset restores default AppPaths folders.
        app.dispatch(AppAction::Download(
            DownloadAction::ResetDownloadDirsToDefault,
        ));
        assert_eq!(
            app.settings.download.stream_cache_dir,
            paths.stream_cache_dir().to_string_lossy().as_ref()
        );
        assert_eq!(
            app.settings.download.permanent_library_dir,
            paths
                .default_permanent_library_dir()
                .to_string_lossy()
                .as_ref()
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn play_download_task_and_resume_clear_error() {
        let root = std::env::temp_dir().join(format!(
            "anineko-app-play-task-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let paths = AppPaths::from_root(root.clone());
        paths.ensure_dirs().expect("ensure dirs");

        let mut app = AninekoApp::new(paths.clone(), Arc::new(NoopServiceHooks));
        let video_file = root.join("ep07.mkv");
        std::fs::write(&video_file, b"video").unwrap();

        let task_id = DownloadId::new("dl-err-test");
        app.catalog.downloads.push(DownloadTaskSnapshot {
            id: task_id.clone(),
            name: "[LoliHouse] Frieren - 07 [1080p].mkv".into(),
            backend: DownloadBackendKind::HttpSegmented,
            intent: StorageIntent::StreamCache,
            state: DownloadState::Error,
            subject_id: Some(400_602),
            episode_number: Some(7.0),
            info_hash: None,
            source_uri: "https://example.invalid/ep07.mkv".into(),
            save_dir: root.to_string_lossy().into_owned(),
            hardlink_target: None,
            total_bytes: 1000,
            downloaded_bytes: 1000,
            uploaded_bytes: 0,
            download_bps: 0,
            upload_bps: 0,
            progress: 1.0,
            eta_secs: None,
            ratio: 0.0,
            connected_peers: 0,
            connected_seeds: 0,
            total_pieces: 0,
            piece_length: 0,
            piece_states: Vec::new(),
            files: vec![DownloadFileEntry {
                index: 0,
                relative_path: "ep07.mkv".into(),
                size_bytes: 1000,
                downloaded_bytes: 1000,
                priority: FilePriority::Normal,
                is_video: true,
                parsed_episode: Some(7.0),
            }],
            trackers: Vec::new(),
            peers: Vec::new(),
            speed_history: Vec::new(),
            stream_url: None,
            error_message: Some("HTTP 503".into()),
            created_at_unix: 0,
        });

        app.dispatch(DownloadAction::ResumeDownload(task_id.clone()));
        let resumed = app
            .catalog
            .downloads
            .iter()
            .find(|t| t.id == task_id)
            .unwrap();
        assert!(resumed.error_message.is_none());
        assert_ne!(resumed.state, DownloadState::Error);

        app.dispatch(DownloadAction::PlayDownloadTask(task_id));
        assert_eq!(app.nav.route, Route::Watch(400_602));
        assert!((app.playback.episode_number - 7.0).abs() < 0.05);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn streaming_source_json_import_subscription_sync_and_legacy_settings_compat() {
        #[derive(Default)]
        struct SourceStub {
            reloaded_counts: std::sync::Mutex<Vec<usize>>,
            sub_requests: std::sync::Mutex<Vec<(String, String)>>,
            sub_events: std::sync::Mutex<Vec<SubscriptionAsyncEvent>>,
            opened_headers: std::sync::Mutex<Vec<(String, MediaPlaybackHeaders)>>,
            sources_out: std::sync::Mutex<Vec<SourcesQueryResponse>>,
        }

        impl BangumiHooks for SourceStub {
            fn is_live_bangumi_service(&self) -> bool {
                true
            }
        }

        impl SourceHooks for SourceStub {
            fn on_streaming_sources_changed(&self, configs: &[StreamingSourceConfig]) {
                self.reloaded_counts
                    .lock()
                    .unwrap()
                    .push(configs.iter().filter(|c| c.enabled).count());
            }

            fn submit_fetch_source_subscription(
                &self,
                subscription_id: String,
                url: String,
            ) -> bool {
                self.sub_requests
                    .lock()
                    .unwrap()
                    .push((subscription_id, url));
                true
            }

            fn poll_subscription_events(&self) -> Vec<SubscriptionAsyncEvent> {
                std::mem::take(&mut *self.sub_events.lock().unwrap())
            }

            fn submit_sources_query(
                &self,
                _subject_id: SubjectId,
                _episode_number: f32,
                _query: SourceQuery,
            ) -> bool {
                true
            }

            fn poll_sources_responses(&self) -> Vec<SourcesQueryResponse> {
                std::mem::take(&mut *self.sources_out.lock().unwrap())
            }
        }

        impl PlaybackHooks for SourceStub {
            fn on_playback_open_with_headers(
                &self,
                uri: &str,
                headers: &MediaPlaybackHeaders,
                _subject_id: u64,
                _episode_id: u64,
            ) {
                self.opened_headers
                    .lock()
                    .unwrap()
                    .push((uri.to_owned(), headers.clone()));
            }
        }

        impl_noop_services!(SourceStub: DownloadHooks, LibraryHooks, DanmakuHooks, NetworkHooks);

        let paths = temp_app_paths("streaming-sources-app");
        let stub = Arc::new(SourceStub::default());
        let mut app = AninekoApp::new(paths.clone(), stub.clone());

        // 1. Legacy settings.json with removed extra fields deserializes cleanly.
        let legacy_json = r#"{
            "theme": "dark",
            "colorful_domains": true,
            "window_material": "mica",
            "window_width": 1280.0,
            "window_height": 820.0,
            "preferred_fansub_groups": ["LoliHouse"],
            "preferred_subtitle_langs": ["CHS"],
            "download": {
                "permanent_library_dir": "D:\\Anime\\Library",
                "stream_cache_dir": "D:\\Anime\\Cache",
                "stream_cache_quota_gib": 20,
                "max_active_downloads": 4,
                "enable_dht": true,
                "enable_upnp": true,
                "auto_hardlink_on_complete": true,
                "speed_limit_mode": "unlimited",
                "manual_max_download_kib_s": 0,
                "manual_max_upload_kib_s": 0,
                "schedule": {
                    "enabled": false,
                    "start_hour": 19,
                    "end_hour": 23,
                    "max_download_kib_s": 4096,
                    "max_upload_kib_s": 512,
                    "active_days": ["monday"]
                }
            },
            "player": {
                "prefer_dx12_zero_copy": true,
                "enable_anime4k_wgsl": false,
                "auto_mark_watched_threshold": 0.85,
                "volume": 0.8
            },
            "bangumi": { "user_id": null, "username": null, "nickname": null, "avatar_url": null, "connected": false }
        }"#;
        let legacy_parsed: AppSettings = serde_json::from_str(legacy_json)
            .expect("deserialize legacy settings without streaming_sources");
        assert_eq!(
            legacy_parsed.streaming_sources.len(),
            anineko_core::default_streaming_sources().len()
        );

        // 2. Import Animeko v2 JSON updates settings and hot-reloads sources.
        let import_json = r#"{
            "schemaVersion": 2,
            "mediaSources": [{
                "id": "anm-test",
                "factoryId": "json-api",
                "version": 2,
                "arguments": {
                    "name": "测试JSON API源",
                    "tier": 0,
                    "searchConfig": { "searchUrl": "https://example.com/api/search?q={keyword}" }
                }
            }]
        }"#;
        app.dispatch(SourceAction::ImportSourcesFromJson(import_json.into()));
        assert!(
            app.settings
                .streaming_sources
                .iter()
                .any(|s| s.id == "anm-test" && s.tier == 0)
        );
        assert!(!stub.reloaded_counts.lock().unwrap().is_empty());

        // 3. Add subscription -> queues fetch; Synced event replaces subscription sources and Toggle disables batch.
        app.dispatch(SourceAction::AddSourceSubscription {
            name: "测试订阅".into(),
            url: "https://sub.example/animeko.json".into(),
        });
        assert_eq!(stub.sub_requests.lock().unwrap().len(), 1);
        let sub_id = app.settings.source_subscriptions[0].id.clone();

        stub.sub_events
            .lock()
            .unwrap()
            .push(SubscriptionAsyncEvent::Synced {
                subscription_id: sub_id.clone(),
                sources: vec![StreamingSourceConfig {
                    id: "sub-src-1".into(),
                    name: "订阅源1".into(),
                    enabled: true,
                    tier: 0,
                    tags: Vec::new(),
                    subscription_url: None,
                    kind: anineko_core::StreamingSourceKind::GenericRss {
                        feed_url: "https://sub.example/rss?q={keyword}".into(),
                    },
                }],
                synced_at_unix: 1_800_000_000,
            });
        let ch_sub = app.tick_live_services_detailed();
        assert!(ch_sub.sources_changed);
        assert!(
            app.settings
                .streaming_sources
                .iter()
                .any(|s| s.id == "sub-src-1" && s.enabled)
        );

        app.dispatch(SourceAction::ToggleSourceSubscription {
            id: sub_id.clone(),
            enabled: false,
        });
        assert!(
            !app.settings
                .streaming_sources
                .iter()
                .find(|s| s.id == "sub-src-1")
                .unwrap()
                .enabled
        );

        // 4. Playback header passthrough + source failure propagation on Watch.
        let mut sub = test_subject(999_001, "测试番", "2026-10-01", 8.0, None, &["奇幻"], None);
        sub.episodes = synth_episodes_for_subject(&sub, 1);
        app.push_subject(sub);
        app.dispatch(ShellAction::Navigate(Route::Watch(999_001)));

        stub.sources_out.lock().unwrap().push(SourcesQueryResponse {
            subject_id: 999_001,
            episode_number: 1.0,
            items: vec![MediaSourceItem {
                id: "hls-hdr".into(),
                provider: "测试Web源".into(),
                title: "[测试Web源] 测试番 - 01".into(),
                protocol: SourceProtocol::Hls,
                uri: "https://cdn.example/play.m3u8".into(),
                info_hash: None,
                fansub_group: Some("直连线".into()),
                episode: Some(1.0),
                resolution: Some("1080p".into()),
                video_codec: Some("AVC".into()),
                subtitle_tags: vec!["CHS".into()],
                file_size_bytes: None,
                seeders: None,
                leechers: None,
                published_at: None,
                quality_score: 95,
                score_reasons: vec![],
                referer: Some("https://example.com/play/1".into()),
                user_agent: Some("CustomUA/1.0".into()),
                http_headers: vec![("Origin".into(), "https://example.com".into())],
                tier: Some(0),
                tags: vec![],
            }],
            failures: vec![("dmhy".into(), "timeout".into())],
        });
        app.dispatch(PlaybackAction::PlayEpisode {
            subject_id: 999_001,
            episode_id: None,
            source_id: None,
        });
        let _ = app.tick_live_services_detailed();
        assert_eq!(
            app.sources.last_failures,
            vec![("dmhy".into(), "timeout".into())]
        );
        let opened = stub.opened_headers.lock().unwrap();
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0].0, "https://cdn.example/play.m3u8");
        assert_eq!(
            opened[0].1.referer.as_deref(),
            Some("https://example.com/play/1")
        );
        assert_eq!(opened[0].1.user_agent.as_deref(), Some("CustomUA/1.0"));

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn stage1_playback_speed_tracks_resume_auto_watched_and_auto_next_work() {
        let paths = temp_app_paths("stage1-playback");
        let mut app =
            AninekoApp::load_or_default(paths.clone(), Arc::new(NoopServiceHooks)).unwrap();
        app.dispatch(ShellAction::Navigate(Route::Watch(400_602)));

        // Speed presets & cycle
        app.dispatch(PlaybackAction::SetPlaybackSpeed(1.5));
        assert!((app.playback.speed - 1.5).abs() < 1e-6);
        app.dispatch(PlaybackAction::CyclePlaybackSpeed(1));
        assert!((app.playback.speed - 2.0).abs() < 1e-6);
        app.dispatch(PlaybackAction::CycleAudioTrack);
        app.dispatch(PlaybackAction::CycleSubtitleTrack);
        app.dispatch(PlaybackAction::AddExternalSubtitle(
            "C:\\subs\\ep01.ass".into(),
        ));
        assert!(app.playback.tracks.iter().any(|t| t.external));

        // Seek & save resume -> reload restores resume & history
        let ep_id = app.playback.episode_id;
        app.playback.duration_secs = 1400.0;
        app.dispatch(PlaybackAction::SeekPlayback(600.0));
        assert_eq!(app.local_tracking.get_resume(400_602, ep_id), Some(600.0));
        assert!(!app.continue_watching_entries(5).is_empty());

        // Switching source on same episode preserves live position seamlessly
        app.dispatch(PlaybackAction::PlayEpisode {
            subject_id: 400_602,
            episode_id: Some(ep_id),
            source_id: Some("alt-source".into()),
        });
        assert!((app.playback.position_secs - 600.0).abs() < 1e-6);

        // Threshold auto-mark watched (85% default)
        app.playback.duration_secs = 1000.0;
        app.playback.auto_marked_current_ep = false;
        app.dispatch(PlaybackAction::SeekPlayback(860.0));
        assert!(app.playback.auto_marked_current_ep);
        assert_eq!(
            app.subject(400_602)
                .unwrap()
                .episodes
                .iter()
                .find(|e| e.id == ep_id)
                .unwrap()
                .status,
            EpisodeStatus::Watched
        );

        // Auto-next 5s countdown cancel and immediate trigger
        app.playback.auto_next_countdown_secs = Some(5.0);
        app.dispatch(PlaybackAction::CancelAutoNext);
        assert_eq!(app.playback.auto_next_countdown_secs, None);

        app.playback.auto_next_countdown_secs = Some(3.0);
        let prev_ep_id = app.playback.episode_id;
        app.dispatch(PlaybackAction::TriggerAutoNextNow);
        assert_ne!(app.playback.episode_id, prev_ep_id);
        assert_eq!(app.playback.auto_next_countdown_secs, None);

        // Reopen from disk preserves resume and watch history
        let reopened =
            AninekoApp::load_or_default(paths.clone(), Arc::new(NoopServiceHooks)).unwrap();
        assert_eq!(
            reopened.local_tracking.get_resume(400_602, ep_id),
            Some(860.0)
        );
        assert!(!reopened.watch_history.is_empty());

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn stage1_unauthenticated_local_tracking_and_post_login_merge_work() {
        let hooks = Arc::new(CountingHooks::new());
        let paths = temp_app_paths("stage1-local-merge");
        let mut app = AninekoApp::load_or_default(paths.clone(), hooks.clone()).unwrap();
        assert!(!app.settings.bangumi.connected);

        // Collect a subject and mark an episode while logged out
        app.dispatch(TrackingAction::SetSubjectCollection {
            subject_id: 467_461,
            status: CollectionStatus::Watching,
        });
        let ep1_id = app.subject(467_461).unwrap().episodes[0].id;
        app.dispatch(TrackingAction::SetEpisodeStatus {
            subject_id: 467_461,
            episode_id: ep1_id,
            status: EpisodeStatus::Watched,
        });
        assert_eq!(
            app.local_tracking.collections.get(&467_461),
            Some(&CollectionStatus::Watching)
        );

        // Reload without Bangumi login retains local tracking
        let mut reopened = AninekoApp::load_or_default(paths.clone(), hooks.clone()).unwrap();
        assert_eq!(
            reopened.subject(467_461).unwrap().collection,
            Some(CollectionStatus::Watching)
        );

        // Simulate Bangumi AuthSucceeded with empty cloud collection -> sets pending merge banner
        reopened.apply_bangumi_event(BangumiAsyncEvent::AuthSucceeded {
            account: BangumiAccountConfig {
                user_id: Some(42),
                username: Some("tester".into()),
                nickname: Some("Tester".into()),
                avatar_url: None,
                connected: true,
            },
            collections: Vec::new(),
            synced_at_unix: 1_700_000_000,
            silent: false,
        });
        assert!(reopened.account.pending_local_merge.is_some());

        reopened.dispatch(AppAction::Tracking(
            TrackingAction::ConfirmMergeLocalToBangumi,
        ));
        assert!(reopened.account.pending_local_merge.is_none());
        assert!(hooks.collection_updates.load(Ordering::SeqCst) >= 1);
        assert!(hooks.episode_updates.load(Ordering::SeqCst) >= 1);

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn stage2_rss_quick_follow_rule_crud_and_poll_results_work() {
        let paths = temp_app_paths("stage2-rss");
        let mut app =
            AninekoApp::load_or_default(paths.clone(), Arc::new(NoopServiceHooks)).unwrap();
        app.dispatch(ShellAction::Navigate(Route::Watch(400_602)));

        // 1. Quick-follow creates SingleAnime rule persisted to rss_subscriptions.json
        assert!(!app.follow_rule(400_602).is_some());
        app.dispatch(TrackingAction::SetSubjectFollowMode {
            subject_id: 400_602,
            mode: Some(RssRuleAction::AutoDownload),
        });
        assert!(app.follow_rule(400_602).is_some());
        assert_eq!(app.rss.store.rules.len(), 1);
        let rule_id = app.rss.store.rules[0].id.clone();

        // Reload restores RSS store from disk
        let reopened =
            AninekoApp::load_or_default(paths.clone(), Arc::new(NoopServiceHooks)).unwrap();
        assert!(reopened.follow_rule(400_602).is_some());

        // 2. Applying poll results queues AutoDownload + PendingSystemNotification
        let dl_before = app.catalog.downloads.len();
        let item = MediaSourceItem {
            id: "rss-hit-1".into(),
            provider: "Mikan".into(),
            title: "[LoliHouse] Sousou no Frieren - 15 [WebRip 1080p HEVC-10bit AAC].mkv".into(),
            protocol: SourceProtocol::BitTorrent,
            uri: "magnet:?xt=urn:btih:deadbeefdeadbeefdeadbeefdeadbeefdeadbeef".into(),
            info_hash: Some("deadbeefdeadbeefdeadbeefdeadbeefdeadbeef".into()),
            fansub_group: Some("LoliHouse".into()),
            episode: Some(15.0),
            resolution: Some("1080p".into()),
            video_codec: Some("HEVC".into()),
            subtitle_tags: vec!["CHS".into()],
            file_size_bytes: Some(700_000_000),
            seeders: Some(80),
            leechers: Some(4),
            published_at: None,
            quality_score: 90,
            score_reasons: Vec::new(),
            referer: None,
            user_agent: None,
            http_headers: Vec::new(),
            tier: Some(2),
            tags: Vec::new(),
        };
        let poll = RssPollResult {
            rule_id: rule_id.clone(),
            checked_at_unix: 1_700_000_123,
            matched: vec![anineko_source::RssMatchedCandidate {
                rule_id: rule_id.clone(),
                subject_id: Some(400_602),
                episode_key: "bg:400602:ep:15.0".into(),
                episode_number: Some(15.0),
                revision: 1,
                score: 90,
                decision: RssMatchDecision::NewEpisode,
                item,
            }],
            error: None,
        };
        assert!(app.apply_rss_poll_results(vec![poll]));
        assert_eq!(app.rss.store.seen_episodes.len(), 1);
        assert_eq!(app.catalog.downloads.len(), dl_before + 1);
        // Nothing to watch yet: the notification comes when the file is complete.
        assert!(app.take_pending_system_notifications().is_empty());
        app.catalog.downloads[0].state = DownloadState::Completed;
        app.notify_completed_rss_downloads();
        app.notify_completed_rss_downloads();
        assert_eq!(app.take_pending_system_notifications().len(), 1);

        // 3. Rule CRUD & toggle/poll settings
        app.dispatch(RssAction::ToggleRssRuleEnabled(rule_id.clone()));
        assert!(!app.rss.store.rules[0].enabled);
        app.dispatch(RssAction::SetRssPollIntervalMins(30));
        assert_eq!(app.rss.store.poll_interval_mins, 30);
        app.dispatch(RssAction::SetRssWindowsNotifications(false));
        assert!(!app.rss.store.windows_notifications_enabled);

        let custom_rule = RssSubscriptionRule {
            id: String::new(),
            name: "Global Custom RSS".into(),
            enabled: true,
            kind: RssRuleKind::GlobalFeed,
            rss_url: Some("https://mikanani.me/RSS/Bangumi?bangumiId=1".into()),
            include_regex: "1080p".into(),
            exclude_regex: "720p".into(),
            preferred_fansub: Some("LoliHouse".into()),
            preferred_resolution: Some("1080p".into()),
            action: RssRuleAction::NotifyOnly,
            created_at_unix: 0,
            last_checked_unix: None,
            paused_by_collection: false,
            season: Default::default(),
        };
        app.dispatch(RssAction::SaveRssRule(Box::new(custom_rule)));
        assert_eq!(app.rss.store.rules.len(), 2);

        app.dispatch(RssAction::DeleteRssRule(rule_id));
        assert_eq!(app.rss.store.rules.len(), 1);

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn stage3_source_memory_alias_and_watch_filters_persist() {
        let paths = temp_app_paths("stage3-source-memory");
        let _ = std::fs::remove_dir_all(&paths.config_dir);
        let mut app =
            AninekoApp::load_or_default(paths.clone(), Arc::new(NoopServiceHooks)).unwrap();
        app.dispatch(ShellAction::Navigate(Route::Watch(400_602)));
        let sid = 400_602_u64;

        // Global preferences parsing (supports ASCII and full-width comma)
        app.dispatch(SourceAction::SetPreferredFansubGroups(
            "LoliHouse，ANi".into(),
        ));
        app.dispatch(SourceAction::SetPreferredSubtitleLangs("CHS, CHT".into()));
        assert_eq!(
            app.settings.preferred_fansub_groups,
            vec!["LoliHouse", "ANi"]
        );
        assert_eq!(app.settings.preferred_subtitle_langs, vec!["CHS", "CHT"]);

        // Record remembered source & save alias
        let chosen = MediaSourceItem {
            id: "mem-chosen".into(),
            provider: "mikan".into(),
            title: "[桜都字幕组] Frieren - 09 [1080p][CHS]".into(),
            protocol: SourceProtocol::BitTorrent,
            uri: "magnet:?xt=urn:btih:cccccccccccccccccccccccccccccccccccccccc".into(),
            info_hash: Some("cccccccccccccccccccccccccccccccccccccccc".into()),
            fansub_group: Some("桜都字幕组".into()),
            episode: Some(9.0),
            resolution: Some("1080p".into()),
            video_codec: Some("HEVC".into()),
            subtitle_tags: vec!["CHS".into()],
            file_size_bytes: None,
            seeders: Some(25),
            leechers: None,
            published_at: None,
            quality_score: 50,
            score_reasons: Vec::new(),
            referer: None,
            user_agent: None,
            http_headers: Vec::new(),
            tier: None,
            tags: Vec::new(),
        };
        app.record_subject_source_memory(sid, &chosen);
        app.dispatch(SourceAction::SetWatchSourceSearchQuery(
            "葬送的芙莉莲".into(),
        ));
        app.dispatch(SourceAction::SaveWatchSourceAlias);

        // Reload from disk and verify source_memory.json persisted
        let reloaded =
            AninekoApp::load_or_default(paths.clone(), Arc::new(NoopServiceHooks)).unwrap();
        let mem = reloaded
            .source_memory
            .subjects
            .get(&sid)
            .expect("source_memory saved for subject");
        assert_eq!(mem.preferred_provider_id.as_deref(), Some("mikan"));
        assert_eq!(mem.preferred_fansub.as_deref(), Some("桜都字幕组"));
        assert_eq!(mem.custom_search_aliases, vec!["葬送的芙莉莲"]);

        // Ranking boost applies for matching source over otherwise identical unremembered item
        let other = MediaSourceItem {
            id: "mem-other".into(),
            provider: "dmhy".into(),
            title: "[OtherGroup] Frieren - 09 [1080p][CHT]".into(),
            protocol: SourceProtocol::Http,
            uri: "https://example.com/ep09.mp4".into(),
            info_hash: None,
            fansub_group: Some("OtherGroup".into()),
            episode: Some(9.0),
            resolution: Some("2160p".into()),
            video_codec: Some("HEVC".into()),
            subtitle_tags: vec!["CHT".into()],
            file_size_bytes: None,
            seeders: Some(25),
            leechers: None,
            published_at: None,
            quality_score: 50,
            score_reasons: Vec::new(),
            referer: None,
            user_agent: None,
            http_headers: Vec::new(),
            tier: None,
            tags: Vec::new(),
        };
        let mut items = vec![other.clone(), chosen.clone()];
        app.apply_source_memory_bonus(sid, &mut items);
        assert_eq!(items[0].id, "mem-chosen");
        assert!(items[0].quality_score > items[1].quality_score);

        // Watch source filters narrow items deterministically
        app.sources.subject_id = Some(sid);
        app.sources.episode = Some(9.0);
        app.catalog.sources = items;
        app.dispatch(AppAction::Source(
            SourceAction::SetWatchSourceProtocolFilter(Some(WatchSourceProtocolFilter::Http)),
        ));
        let http_only = app.filtered_sources_for_episode(sid, Some(9.0));
        assert_eq!(http_only.len(), 1);
        assert_eq!(http_only[0].id, "mem-other");

        app.dispatch(AppAction::Source(
            SourceAction::SetWatchSourceProtocolFilter(Some(WatchSourceProtocolFilter::Online)),
        ));
        let online_only = app.filtered_sources_for_episode(sid, Some(9.0));
        assert_eq!(online_only.len(), 1);
        assert_eq!(online_only[0].id, "mem-other");
        assert!(
            online_only
                .iter()
                .all(|s| matches!(s.protocol, SourceProtocol::Http | SourceProtocol::Hls))
        );

        app.dispatch(SourceAction::ClearWatchSourceFilters);
        app.dispatch(SourceAction::SetWatchSourceFansubFilter(Some(
            "桜都字幕组".into(),
        )));
        let fansub_only = app.filtered_sources_for_episode(sid, Some(9.0));
        assert_eq!(fansub_only.len(), 1);
        assert_eq!(fansub_only[0].id, "mem-chosen");

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn stage3_skip_op_ed_tiers_auto_skip_and_boundary_only_structural() {
        struct SkipStubHooks {
            snap: std::sync::Mutex<Option<anineko_media::PlaybackSnapshot>>,
        }
        impl PlaybackHooks for SkipStubHooks {
            fn poll_playback_snapshot(&self) -> Option<anineko_media::PlaybackSnapshot> {
                self.snap.lock().unwrap().clone()
            }
        }

        impl_noop_services!(SkipStubHooks: BangumiHooks, SourceHooks, DownloadHooks, LibraryHooks, DanmakuHooks, NetworkHooks);

        let stub = Arc::new(SkipStubHooks {
            snap: std::sync::Mutex::new(None),
        });
        let paths = temp_app_paths("stage3-skip-oped");
        let _ = std::fs::remove_dir_all(&paths.config_dir);
        let mut app = AninekoApp::new(paths.clone(), stub.clone());
        app.dispatch(ShellAction::Navigate(Route::Watch(400_602)));

        // Tier 3: fixed fallback when neither chapters nor AniSkip exist
        app.playback.duration_secs = 1440.0;
        app.playback.chapters.clear();
        app.playback.aniskip_segments.clear();
        app.dispatch(PlaybackAction::SetFixedSkipSecs(85));
        assert_eq!(app.playback.skip_segments.len(), 1);
        assert_eq!(
            app.playback.skip_segments[0].source,
            SkipSegmentSource::FixedFallback
        );
        assert!((app.playback.skip_segments[0].end_secs - 85.0).abs() < 0.01);

        // Tier 2: AniSkip OP + ED replaces fixed fallback
        app.playback.aniskip_segments = vec![
            SkipSegment {
                kind: SkipSegmentKind::Op,
                start_secs: 60.0,
                end_secs: 150.0,
                source: SkipSegmentSource::AniSkip,
            },
            SkipSegment {
                kind: SkipSegmentKind::Ed,
                start_secs: 1280.0,
                end_secs: 1370.0,
                source: SkipSegmentSource::AniSkip,
            },
        ];
        app.recompute_skip_segments();
        assert_eq!(app.playback.skip_segments.len(), 2);
        assert_eq!(
            app.playback.skip_segments[0].source,
            SkipSegmentSource::AniSkip
        );

        // Tier 1: Chapter OP overrides AniSkip OP, while AniSkip ED stays
        app.playback.chapters = vec![
            anineko_media::MediaChapter {
                title: "Prologue".into(),
                start_secs: 0.0,
                end_secs: Some(45.0),
            },
            anineko_media::MediaChapter {
                title: "OP".into(),
                start_secs: 45.0,
                end_secs: Some(135.0),
            },
            anineko_media::MediaChapter {
                title: "Main".into(),
                start_secs: 135.0,
                end_secs: None,
            },
        ];
        app.recompute_skip_segments();
        assert_eq!(
            app.playback.skip_segments[0].source,
            SkipSegmentSource::Chapter
        );
        assert!((app.playback.skip_segments[0].end_secs - 135.0).abs() < 0.01);
        assert_eq!(app.playback.skip_segments[1].kind, SkipSegmentKind::Ed);
        assert_eq!(
            app.playback.skip_segments[1].source,
            SkipSegmentSource::AniSkip
        );

        // Boundary-only playback_structural: enter OP -> true; stay inside OP -> false; leave OP -> true
        let base_uri = app.playback.stream_uri.clone();
        let backend = app.playback.backend;
        let make_snap =
            |pos: f64, ch: Vec<anineko_media::MediaChapter>| anineko_media::PlaybackSnapshot {
                source: Some(base_uri.clone()),
                state: PlaybackState::Playing,
                playing: true,
                position_secs: pos,
                duration_secs: 1440.0,
                buffered_until_secs: 1440.0,
                chapters: ch,
                backend: Some(backend),
                ..Default::default()
            };
        let ch_copy = app.playback.chapters.clone();
        *stub.snap.lock().unwrap() = Some(make_snap(60.0, ch_copy.clone()));
        let ch_enter = app.tick_live_services_detailed();
        assert!(ch_enter.playback_structural);
        assert_eq!(
            app.playback.active_skip_segment.as_ref().map(|s| s.kind),
            Some(SkipSegmentKind::Op)
        );

        *stub.snap.lock().unwrap() = Some(make_snap(75.0, ch_copy.clone()));
        let ch_inside = app.tick_live_services_detailed();
        assert!(!ch_inside.playback_structural);
        assert!(ch_inside.playback_time_only);

        // Manual SkipOpEd jumps to segment end (135.0)
        app.dispatch(PlaybackAction::SkipOpEd);
        assert!((app.playback.position_secs - 135.0).abs() < 0.01);
        assert!(app.playback.active_skip_segment.is_none());

        // Auto-skip OP/ED triggers once when entering ED window
        app.dispatch(PlaybackAction::SetAutoSkipOpEd(true));
        *stub.snap.lock().unwrap() = Some(make_snap(1290.0, ch_copy));
        let _ = app.tick_live_services_detailed();
        assert!((app.playback.position_secs - 1370.0).abs() < 0.01);
        assert!(!app.playback.auto_skipped_keys.is_empty());

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn stage3_anime4k_preset_and_super_resolution_persist() {
        let paths = temp_app_paths("stage3-anime4k");
        let _ = std::fs::remove_dir_all(&paths.config_dir);
        let mut app =
            AninekoApp::load_or_default(paths.clone(), Arc::new(NoopServiceHooks)).unwrap();
        assert_eq!(app.settings.player.anime4k_preset, Anime4kPreset::ModeB);

        // Cycle Off -> NvidiaVsr -> QualityScaler -> Anime4k
        app.dispatch(PlaybackAction::SetSuperResolution(
            SuperResolutionPreference::QualityScaler,
        ));
        app.dispatch(PlaybackAction::CycleSuperResolution);
        assert_eq!(
            app.settings.player.super_resolution,
            SuperResolutionPreference::Anime4k
        );
        assert_eq!(
            app.playback.enhancement.vsr_effective_label,
            format!("Anime4K {}", Anime4kPreset::ModeB.label_zh())
        );

        app.dispatch(PlaybackAction::SetAnime4kPreset(Anime4kPreset::ModeAA));
        assert_eq!(app.settings.player.anime4k_preset, Anime4kPreset::ModeAA);
        assert_eq!(
            app.playback.enhancement.vsr_effective_label,
            format!("Anime4K {}", Anime4kPreset::ModeAA.label_zh())
        );

        let reloaded =
            AninekoApp::load_or_default(paths.clone(), Arc::new(NoopServiceHooks)).unwrap();
        assert_eq!(
            reloaded.settings.player.super_resolution,
            SuperResolutionPreference::Anime4k
        );
        assert_eq!(
            reloaded.settings.player.anime4k_preset,
            Anime4kPreset::ModeAA
        );

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn seanime_detail_watch_schedule_and_home_sections_work() {
        let paths = temp_app_paths("seanime-ia");
        let _ = std::fs::remove_dir_all(&paths.config_dir);
        let mut app = AninekoApp::new(paths.clone(), Arc::new(NoopServiceHooks));

        // 1. Origin -> Detail(sid) -> Watch(sid) -> GoBack -> Detail(sid) -> GoBack -> Origin
        app.dispatch(ShellAction::Navigate(Route::Schedule));
        assert_eq!(app.nav.route, Route::Schedule);

        app.dispatch(ShellAction::OpenAnimeDetail(400_602));
        assert_eq!(app.nav.route, Route::Detail(400_602));
        assert_eq!(app.active_detail_subject().id, 400_602);
        assert_eq!(app.nav.detail_return_route, Route::Schedule);

        app.dispatch(PlaybackAction::PlayEpisode {
            subject_id: 400_602,
            episode_id: None,
            source_id: None,
        });
        assert_eq!(app.nav.route, Route::Watch(400_602));
        assert_eq!(app.nav.previous_route, Route::Detail(400_602));

        app.dispatch(ShellAction::GoBack);
        assert_eq!(app.nav.route, Route::Detail(400_602));

        app.dispatch(ShellAction::GoBack);
        assert_eq!(app.nav.route, Route::Schedule);

        // 2. DiscoverTab only exposes Featured / Seasonal / Index; navigation history works across Back/Forward
        app.dispatch(ShellAction::Navigate(Route::Discover));
        assert_eq!(DiscoverTab::all().len(), 3);
        app.dispatch(ShellAction::Navigate(Route::Settings));
        assert_eq!(app.nav.route, Route::Settings);
        assert!(app.can_go_back());
        app.dispatch(ShellAction::GoBack);
        assert_eq!(app.nav.route, Route::Discover);
        assert!(app.can_go_forward());
        app.dispatch(ShellAction::GoForward);
        assert_eq!(app.nav.route, Route::Settings);

        // 3. Home sections toggle & reorder & reset
        assert_eq!(app.settings.home_sections[0].kind, HomeSectionKind::Hero);
        app.dispatch(ShellAction::MoveHomeSection {
            kind: HomeSectionKind::WeekUpdates,
            delta: -1,
        });
        assert_eq!(
            app.settings.home_sections[0].kind,
            HomeSectionKind::WeekUpdates
        );
        app.dispatch(ShellAction::ToggleHomeSection(HomeSectionKind::Hero));
        let hero_cfg = app
            .settings
            .home_sections
            .iter()
            .find(|s| s.kind == HomeSectionKind::Hero)
            .unwrap();
        assert!(!hero_cfg.visible);
        app.dispatch(ShellAction::ResetHomeSections);
        assert_eq!(app.settings.home_sections[0].kind, HomeSectionKind::Hero);
        assert!(app.settings.home_sections[0].visible);

        // 4. Sidebar collapse toggle & WatchOverlayPanel Episodes/Sources
        assert!(app.settings.sidebar_expanded);
        app.dispatch(ShellAction::ToggleSidebarExpanded);
        assert!(!app.settings.sidebar_expanded);

        app.dispatch(AppAction::Playback(
            PlaybackAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Episodes),
        ));
        assert_eq!(app.watch.overlay_panel, WatchOverlayPanel::Episodes);
        app.dispatch(AppAction::Playback(
            PlaybackAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Sources),
        ));
        assert_eq!(app.watch.overlay_panel, WatchOverlayPanel::Sources);
        app.dispatch(AppAction::Playback(
            PlaybackAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Sources),
        ));
        assert_eq!(app.watch.overlay_panel, WatchOverlayPanel::None);

        // 5. Library KPI summary & Home helpers
        let kpi = app.library_kpi_summary();
        assert_eq!(
            kpi.anime_count,
            app.local_library_group_count(LocalLibraryFilter::All)
        );
        assert!(app.home_focus_item().is_some());

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn pending_updates_list_unwatched_aired_episodes_smallest_backlog_first() {
        let mut app = AninekoApp::default();
        let items = app.pending_update_items();
        assert!(!items.is_empty());
        assert!(items.windows(2).all(|w| w[0].backlog <= w[1].backlog));
        let frieren = items.iter().find(|i| i.subject_id == 400_602).unwrap();
        assert_eq!(frieren.episode_id, Some(1_200_008));
        assert_eq!(frieren.backlog, 3);

        // Checking an episode in advances the entry instead of leaving it stale.
        app.dispatch(TrackingAction::QuickCheckInNext(400_602));
        let items = app.pending_update_items();
        let frieren = items.iter().find(|i| i.subject_id == 400_602).unwrap();
        assert_eq!((frieren.episode_id, frieren.backlog), (Some(1_200_009), 2));

        // Without a loaded episode list the aggregate counters still surface the backlog.
        let sub = app.subject_mut(400_602).unwrap();
        sub.episodes.clear();
        sub.watched_episodes = 8;
        sub.aired_episodes = 10;
        let items = app.pending_update_items();
        let frieren = items.iter().find(|i| i.subject_id == 400_602).unwrap();
        assert_eq!((frieren.episode_id, frieren.backlog), (None, 2));
        assert_eq!(frieren.episode_number, 9.0);
    }

    #[test]
    fn home_focus_skips_finished_history_entries() {
        let mut app = AninekoApp::default();
        app.watch_history.clear();
        let entry = |id: &str, sid: u64, position_secs: f64| WatchHistoryEntry {
            id: id.into(),
            subject_id: Some(sid),
            episode_id: Some(1),
            title: id.into(),
            poster_url: String::new(),
            episode_number: 1.0,
            episode_title: String::new(),
            duration_secs: 1000.0,
            position_secs,
            source_label: String::new(),
            local_path: None,
            last_watched_unix: 0,
        };
        app.watch_history.push(entry("finished", 1, 1000.0));
        app.watch_history.push(entry("halfway", 2, 500.0));
        assert_eq!(app.home_focus_item().unwrap().title, "halfway");
    }

    #[test]
    fn speed_limit_modes_always_produce_an_effective_limit() {
        let mut app = AninekoApp::default();
        assert_eq!(app.settings.download.manual_max_download_kib_s, 0);
        app.dispatch(DownloadAction::SetSpeedLimitMode(SpeedLimitMode::Manual));
        assert_eq!(app.settings.download.manual_max_download_kib_s, 4096);
        assert_eq!(speed_limit_summary(&app.settings.download), "↓ 4 MB/s");

        app.dispatch(DownloadAction::SetSpeedCaps {
            download_kib_s: 1536,
            upload_kib_s: 0,
        });
        // Re-selecting the mode keeps the user's own numbers.
        app.dispatch(DownloadAction::SetSpeedLimitMode(SpeedLimitMode::Manual));
        assert_eq!(speed_limit_summary(&app.settings.download), "↓ 1.5 MB/s");
        assert_eq!(app.settings.download.manual_max_upload_kib_s, 0);

        app.dispatch(DownloadAction::SetSpeedLimitMode(SpeedLimitMode::Scheduled));
        app.dispatch(DownloadAction::SetSpeedScheduleHours {
            start_hour: 22,
            end_hour: 40,
        });
        let schedule = &app.settings.download.schedule;
        assert!(schedule.enabled);
        assert_eq!((schedule.start_hour, schedule.end_hour), (22, 23));
        app.dispatch(DownloadAction::SetSpeedLimitMode(SpeedLimitMode::Unlimited));
        assert!(!app.settings.download.schedule.enabled);
    }

    #[test]
    fn logged_out_startup_hydrates_cached_public_catalog_and_local_tracking() {
        struct PublicCacheStub {
            cached_subject: BangumiSubject,
        }

        impl BangumiHooks for PublicCacheStub {
            fn is_live_bangumi_service(&self) -> bool {
                true
            }

            fn load_cached_bangumi_state(&self) -> Option<CachedBangumiStartupState> {
                Some(CachedBangumiStartupState {
                    account: BangumiAccountConfig::default(),
                    subjects: vec![self.cached_subject.clone()],
                    schedule: vec![ScheduleDay {
                        day: AirDay::Friday,
                        items: vec![ScheduleEntry {
                            subject_id: self.cached_subject.id,
                            title: self.cached_subject.name.clone(),
                            title_cn: self.cached_subject.name_cn.clone(),
                            poster_url: self.cached_subject.images.poster_url.clone(),
                            air_time: "23:00".into(),
                            latest_episode: 1,
                            score: 8.8,
                            has_source: false,
                            best_fansub: None,
                        }],
                    }],
                })
            }
        }

        impl_noop_services!(PublicCacheStub: SourceHooks, DownloadHooks, LibraryHooks, PlaybackHooks, DanmakuHooks, NetworkHooks);

        let mut cached_subject = rich_demo_catalog().subjects.into_iter().next().unwrap();
        cached_subject.collection = Some(CollectionStatus::Done);
        let sid = cached_subject.id;

        let paths = temp_app_paths("logged-out-public-cache");
        let stub = Arc::new(PublicCacheStub { cached_subject });
        let app = AninekoApp::load_or_default(paths.clone(), stub).expect("load succeeds");

        assert!(!app.settings.bangumi.connected);
        assert!(app.hydration.done);
        assert_eq!(app.catalog.schedule.len(), 1);
        let loaded = app.subject(sid).expect("cached subject available offline");
        assert_eq!(
            loaded.collection, None,
            "logged-out cached catalog must strip stale cloud collection flags"
        );

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn play_episode_with_local_file_skips_online_source_search_until_tab_selected() {
        struct LocalFileLiveStub {
            source_queries: AtomicUsize,
        }

        impl BangumiHooks for LocalFileLiveStub {
            fn is_live_runtime(&self) -> bool {
                true
            }
        }

        impl SourceHooks for LocalFileLiveStub {
            fn submit_sources_query(
                &self,
                _subject_id: SubjectId,
                _episode_number: f32,
                _query: SourceQuery,
            ) -> bool {
                self.source_queries.fetch_add(1, Ordering::SeqCst);
                true
            }
        }

        impl_noop_services!(LocalFileLiveStub: DownloadHooks, LibraryHooks, PlaybackHooks, DanmakuHooks, NetworkHooks);

        let dir = std::env::temp_dir().join(format!(
            "anineko-app-local-play-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let video_path = dir.join("ep01.mkv");
        std::fs::write(&video_path, b"dummy").unwrap();

        let stub = Arc::new(LocalFileLiveStub {
            source_queries: AtomicUsize::new(0),
        });
        let mut app = AninekoApp::new(temp_app_paths("local-play-skip-search"), stub.clone());
        let mut sub = rich_demo_catalog().subjects.into_iter().next().unwrap();
        let sid = sub.id;
        let ep_id = sub.episodes[0].id;
        sub.episodes[0].local_path = Some(video_path.to_string_lossy().into_owned());
        app.push_subject(sub);

        app.dispatch(PlaybackAction::PlayEpisode {
            subject_id: sid,
            episode_id: Some(ep_id),
            source_id: None,
        });
        assert_eq!(app.playback.state, PlaybackState::Playing);
        assert_eq!(
            stub.source_queries.load(Ordering::SeqCst),
            0,
            "playing local file must not trigger online source search"
        );

        app.dispatch(PlaybackAction::SelectWatchSideTab(WatchSideTab::Sources));
        assert_eq!(
            stub.source_queries.load(Ordering::SeqCst),
            1,
            "explicitly opening Sources tab should query sources on demand"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn background_rss_poll_error_is_quiet_while_manual_rss_poll_notifies() {
        let mut app = AninekoApp::new(
            temp_app_paths("rss-quiet-error"),
            Arc::new(NoopServiceHooks),
        );
        app.dispatch(ShellAction::Navigate(Route::Watch(400_602)));
        app.dispatch(TrackingAction::SetSubjectFollowMode {
            subject_id: 400_602,
            mode: Some(RssRuleAction::AutoDownload),
        });
        let rule_id = app.rss.store.rules[0].id.clone();

        let err_res = RssPollResult {
            rule_id,
            checked_at_unix: 100,
            matched: Vec::new(),
            error: Some("network unreachable".into()),
        };
        app.apply_rss_poll_results_with_mode(vec![err_res.clone()], false);
        assert!(
            !app.toasts
                .iter()
                .any(|t| t.title.starts_with("RSS 检查失败")),
            "background RSS failure must not spam Warning toast"
        );

        app.apply_rss_poll_results_with_mode(vec![err_res], true);
        assert!(
            app.toasts
                .iter()
                .any(|t| t.title.starts_with("RSS 检查失败")),
            "manual RSS check failure should still notify the user"
        );
    }

    #[test]
    fn session_missing_and_expired_preserve_local_tracking_and_skip_popup_for_local_users() {
        let paths = temp_app_paths("session-missing-preserves-local");
        let mut app = AninekoApp::new(paths.clone(), Arc::new(NoopServiceHooks));
        let sid = app.catalog.subjects[0].id;
        let ep_id = app.catalog.subjects[0].episodes[1].id;

        // Clear any default collection flags and simulate logged-out local tracking activity.
        app.clear_all_collection_flags();
        app.local_tracking
            .collections
            .insert(sid, CollectionStatus::Watching);
        app.local_tracking.watched_episodes.insert(sid, vec![ep_id]);
        app.apply_local_tracking_to_catalog();
        assert_eq!(
            app.subject(sid).and_then(|s| s.collection),
            Some(CollectionStatus::Watching)
        );

        // SessionMissing for a logged-out local user must keep local_tracking flags and NOT pop up login dialog.
        app.apply_bangumi_event(BangumiAsyncEvent::SessionMissing);
        assert!(!app.account.dialog_open);
        assert_eq!(
            app.subject(sid).and_then(|s| s.collection),
            Some(CollectionStatus::Watching),
            "SessionMissing must preserve local_tracking collection status"
        );
        assert_eq!(
            app.subject(sid)
                .and_then(|s| s.episodes.iter().find(|e| e.id == ep_id))
                .map(|e| e.status),
            Some(EpisodeStatus::Watched)
        );

        // SessionExpired also preserves local_tracking flags after clearing cloud flags, while opening login dialog.
        app.settings.bangumi.connected = true;
        app.apply_bangumi_event(BangumiAsyncEvent::SessionExpired("HTTP 401".into()));
        assert!(app.account.dialog_open);
        assert_eq!(
            app.subject(sid).and_then(|s| s.collection),
            Some(CollectionStatus::Watching),
            "SessionExpired must fall back to preserved local_tracking collection status"
        );

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn apply_bangumi_collections_preserves_non_sequential_episode_statuses() {
        let paths = temp_app_paths("collections-non-seq-episodes");
        let mut app = AninekoApp::new(paths.clone(), Arc::new(NoopServiceHooks));
        let mut incoming = app.catalog.subjects[0].clone();
        let sid = incoming.id;
        assert!(incoming.episodes.len() >= 3);
        for ep in &mut incoming.episodes {
            ep.status = EpisodeStatus::Unwatched;
        }
        // Only Ep 1 and Ep 3 watched (watched_episodes == 2, non-sequential!).
        incoming.episodes[0].status = EpisodeStatus::Watched;
        incoming.episodes[2].status = EpisodeStatus::Watched;
        incoming.watched_episodes = 2;
        incoming.collection = Some(CollectionStatus::Watching);

        app.apply_bangumi_collections(vec![incoming], 1_700_000_000);
        let updated = app.subject(sid).expect("subject present");
        assert_eq!(updated.episodes[0].status, EpisodeStatus::Watched);
        assert_eq!(updated.episodes[1].status, EpisodeStatus::Unwatched);
        assert_eq!(
            updated.episodes[2].status,
            EpisodeStatus::Watched,
            "Ep 3 watched status must not be overwritten by ep_num <= watched prefix"
        );

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn resume_watch_history_prefers_existing_entry_local_path_when_catalog_lacks_file() {
        struct QueryCountingStub {
            source_queries: AtomicUsize,
        }

        impl BangumiHooks for QueryCountingStub {
            fn is_live_runtime(&self) -> bool {
                true
            }
        }

        impl SourceHooks for QueryCountingStub {
            fn submit_sources_query(
                &self,
                _subject_id: SubjectId,
                _episode_number: f32,
                _query: SourceQuery,
            ) -> bool {
                self.source_queries.fetch_add(1, Ordering::SeqCst);
                true
            }
        }

        impl_noop_services!(QueryCountingStub: DownloadHooks, LibraryHooks, PlaybackHooks, DanmakuHooks, NetworkHooks);

        let dir = std::env::temp_dir().join(format!(
            "anineko-app-resume-local-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let standalone_file = dir.join("standalone_ep01.mkv");
        std::fs::write(&standalone_file, b"video").unwrap();

        let stub = Arc::new(QueryCountingStub {
            source_queries: AtomicUsize::new(0),
        });
        let paths = temp_app_paths("resume-prefers-entry-local");
        let mut app = AninekoApp::new(paths.clone(), stub.clone());
        let mut sub = rich_demo_catalog().subjects.into_iter().next().unwrap();
        let sid = sub.id;
        let ep_id = sub.episodes[0].id;
        let ep_num = sub.episodes[0].number;
        sub.episodes[0].local_path = None;
        app.push_subject(sub);

        let entry = WatchHistoryEntry {
            id: "hist-local-1".into(),
            subject_id: Some(sid),
            title: app.subject(sid).unwrap().display_title().to_owned(),
            episode_id: Some(ep_id),
            episode_number: ep_num,
            episode_title: "Ep 1".into(),
            position_secs: 120.0,
            duration_secs: 1440.0,
            last_watched_unix: 1_700_000_000,
            source_label: "本地文件".into(),
            local_path: Some(standalone_file.to_string_lossy().into_owned()),
            poster_url: String::new(),
        };
        app.watch_history.push(entry);

        app.dispatch(TrackingAction::ResumeWatchHistory("hist-local-1".into()));
        assert_eq!(app.playback.state, PlaybackState::Playing);
        assert_eq!(app.playback.stream_uri, standalone_file.to_string_lossy());
        assert_eq!(
            stub.source_queries.load(Ordering::SeqCst),
            0,
            "resuming a watch history entry with a valid local_path must play locally without querying online sources"
        );

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn open_anime_detail_skips_source_search_when_target_episode_has_local_file() {
        struct DetailLiveStub {
            source_queries: AtomicUsize,
            detail_refreshes: AtomicUsize,
        }

        impl BangumiHooks for DetailLiveStub {
            fn is_live_runtime(&self) -> bool {
                true
            }

            fn request_refresh_subject_detail(&self, _subject_id: SubjectId) -> bool {
                self.detail_refreshes.fetch_add(1, Ordering::SeqCst);
                true
            }
        }

        impl SourceHooks for DetailLiveStub {
            fn submit_sources_query(
                &self,
                _subject_id: SubjectId,
                _episode_number: f32,
                _query: SourceQuery,
            ) -> bool {
                self.source_queries.fetch_add(1, Ordering::SeqCst);
                true
            }
        }

        impl_noop_services!(DetailLiveStub: DownloadHooks, LibraryHooks, PlaybackHooks, DanmakuHooks, NetworkHooks);

        let dir = std::env::temp_dir().join(format!(
            "anineko-app-detail-local-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let video_path = dir.join("ep01.mkv");
        std::fs::write(&video_path, b"video").unwrap();

        let stub = Arc::new(DetailLiveStub {
            source_queries: AtomicUsize::new(0),
            detail_refreshes: AtomicUsize::new(0),
        });
        let paths = temp_app_paths("detail-local-skip-sources");
        let mut app = AninekoApp::new(paths.clone(), stub.clone());
        app.settings.bangumi.connected = false;
        let mut sub = rich_demo_catalog().subjects.into_iter().next().unwrap();
        let sid = sub.id;
        sub.summary = "已缓存简介".into();
        for ep in &mut sub.episodes {
            ep.status = EpisodeStatus::Unwatched;
        }
        sub.episodes[0].local_path = Some(video_path.to_string_lossy().into_owned());
        app.push_subject(sub);

        app.dispatch(ShellAction::OpenAnimeDetail(sid));
        assert_eq!(app.nav.route, Route::Detail(sid));
        assert_eq!(
            stub.source_queries.load(Ordering::SeqCst),
            0,
            "detail page for locally available target episode must not auto-query online sources"
        );
        assert_eq!(
            stub.detail_refreshes.load(Ordering::SeqCst),
            0,
            "logged-out cached subject with summary and episodes must not trigger detail refresh"
        );

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn stage5a_danmaku_toggle_import_and_overlay_hook_work() {
        struct DanmakuHookStub {
            set_calls: AtomicUsize,
            clear_calls: AtomicUsize,
        }

        impl BangumiHooks for DanmakuHookStub {
            fn is_live_runtime(&self) -> bool {
                true
            }
        }

        impl DanmakuHooks for DanmakuHookStub {
            fn on_playback_set_danmaku_overlay(
                &self,
                _res_x: u32,
                _res_y: u32,
                ass_events: String,
            ) {
                assert!(ass_events.contains("本地弹幕测试"));
                self.set_calls.fetch_add(1, Ordering::SeqCst);
            }

            fn on_playback_clear_danmaku_overlay(&self) {
                self.clear_calls.fetch_add(1, Ordering::SeqCst);
            }
        }

        impl_noop_services!(DanmakuHookStub: SourceHooks, DownloadHooks, LibraryHooks, PlaybackHooks, NetworkHooks);

        let dir = std::env::temp_dir().join(format!(
            "anineko-app-danmaku-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let xml_path = dir.join("sample.xml");
        std::fs::write(
            &xml_path,
            r#"<i><d p="12.5,1,25,16777215,1700000000,0,abcd,1">本地弹幕测试</d></i>"#,
        )
        .unwrap();

        let stub = Arc::new(DanmakuHookStub {
            set_calls: AtomicUsize::new(0),
            clear_calls: AtomicUsize::new(0),
        });
        let paths = temp_app_paths("stage5a-danmaku");
        let mut app = AninekoApp::new(paths.clone(), stub.clone());
        app.nav.route = Route::Watch(513322);
        app.playback.episode_id = 1;
        app.playback.state = PlaybackState::Playing;
        app.playback.position_secs = 12.5;
        app.dispatch(DanmakuAction::SetDanmakuEnabled(true));
        app.dispatch(DanmakuAction::ImportLocalDanmakuFile(
            xml_path.to_string_lossy().into_owned(),
        ));
        assert!(!app.danmaku.comments.is_empty());
        assert!(stub.set_calls.load(Ordering::SeqCst) >= 1);

        app.dispatch(DanmakuAction::ToggleDanmaku);
        assert!(!app.settings.danmaku.enabled);
        assert!(stub.clear_calls.load(Ordering::SeqCst) >= 1);

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn stage5b_review_update_and_retry_actions_work() {
        struct ReviewRetryStub {
            review_calls: AtomicUsize,
            discover_calls: AtomicUsize,
            detail_calls: AtomicUsize,
        }

        impl BangumiHooks for ReviewRetryStub {
            fn is_live_runtime(&self) -> bool {
                true
            }

            fn on_subject_review_updated(
                &self,
                subject_id: u64,
                status: CollectionStatus,
                rate: Option<u8>,
                comment: Option<String>,
                tags: Vec<String>,
            ) {
                assert!(subject_id > 0);
                assert_eq!(status, CollectionStatus::Watching);
                assert_eq!(rate, Some(9));
                assert_eq!(comment.as_deref(), Some("作画极佳"));
                assert_eq!(tags, vec!["百合".to_owned(), "原创".to_owned()]);
                self.review_calls.fetch_add(1, Ordering::SeqCst);
            }

            fn submit_discover_query(&self, _query: DiscoverQueryRequest) -> bool {
                self.discover_calls.fetch_add(1, Ordering::SeqCst);
                true
            }

            fn request_refresh_subject_detail(&self, _subject_id: u64) -> bool {
                self.detail_calls.fetch_add(1, Ordering::SeqCst);
                true
            }
        }

        impl_noop_services!(ReviewRetryStub: SourceHooks, DownloadHooks, LibraryHooks, PlaybackHooks, DanmakuHooks, NetworkHooks);

        let stub = Arc::new(ReviewRetryStub {
            review_calls: AtomicUsize::new(0),
            discover_calls: AtomicUsize::new(0),
            detail_calls: AtomicUsize::new(0),
        });
        let paths = temp_app_paths("stage5b-review-retry");
        let mut app = AninekoApp::new(paths.clone(), stub.clone());
        let mut sub = rich_demo_catalog().subjects.into_iter().next().unwrap();
        sub.collection = Some(CollectionStatus::Watching);
        let sid = sub.id;
        app.push_subject(sub);

        app.dispatch(TrackingAction::UpdateSubjectReview {
            subject_id: sid,
            rate: Some(9),
            comment: Some("作画极佳".into()),
            tags: vec!["百合".into(), "原创".into()],
        });
        let updated = app.subject(sid).unwrap();
        assert_eq!(updated.user_rate, Some(9));
        assert_eq!(updated.user_comment.as_deref(), Some("作画极佳"));
        assert_eq!(
            updated.user_tags,
            vec!["百合".to_owned(), "原创".to_owned()]
        );
        assert_eq!(stub.review_calls.load(Ordering::SeqCst), 1);

        app.discover.tab = DiscoverTab::Seasonal;
        app.discover.season_error = Some("网络超时".into());
        app.dispatch(DiscoverAction::RetryDiscoverQuery);
        assert!(app.discover.season_error.is_none());
        assert_eq!(stub.discover_calls.load(Ordering::SeqCst), 1);

        app.hydration.detail_error = Some((sid, "请求失败".into()));
        app.dispatch(DiscoverAction::RetrySubjectDetail(sid));
        assert!(app.hydration.detail_error.is_none());
        assert_eq!(stub.detail_calls.load(Ordering::SeqCst), 1);

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn stage5c_synthetic_local_ids_skip_bangumi_and_aniskip_and_bindings_persist() {
        use crate::persistence::{load_local_bindings, save_local_bindings};

        struct GuardStub {
            bangumi_syncs: AtomicUsize,
            aniskip_queries: AtomicUsize,
            collection_updates: AtomicUsize,
        }

        impl BangumiHooks for GuardStub {
            fn is_live_runtime(&self) -> bool {
                true
            }

            fn request_refresh_subject_detail(&self, _subject_id: u64) -> bool {
                self.bangumi_syncs.fetch_add(1, Ordering::SeqCst);
                true
            }

            fn on_collection_updated(&self, _subject_id: u64, _status: CollectionStatus) {
                self.collection_updates.fetch_add(1, Ordering::SeqCst);
            }
        }

        impl PlaybackHooks for GuardStub {
            fn submit_aniskip_query(&self, _subject_id: SubjectId, _episode_number: f32) -> bool {
                self.aniskip_queries.fetch_add(1, Ordering::SeqCst);
                true
            }
        }

        impl_noop_services!(GuardStub: SourceHooks, DownloadHooks, LibraryHooks, DanmakuHooks, NetworkHooks);

        let dir = std::env::temp_dir().join(format!(
            "anineko-app-stage5c-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("[Sub] My Local Anime - 02.mkv");
        std::fs::write(&file, b"video").unwrap();

        let stub = Arc::new(GuardStub {
            bangumi_syncs: AtomicUsize::new(0),
            aniskip_queries: AtomicUsize::new(0),
            collection_updates: AtomicUsize::new(0),
        });
        let paths = temp_app_paths("stage5c-guards-bindings");
        let mut app = AninekoApp::new(paths.clone(), stub.clone());

        let synth_id = SYNTHETIC_LOCAL_SUBJECT_ID_BASE + 7;
        assert!(is_synthetic_local_subject_id(synth_id));
        assert!(!is_synthetic_local_subject_id(513322));

        app.dispatch(LibraryAction::PlayLocalFile {
            subject_id: None,
            title: "My Local Anime".into(),
            episode_number: 2.0,
            path: file.to_string_lossy().into_owned(),
        });
        assert!(matches!(app.nav.route, Route::Watch(id) if is_synthetic_local_subject_id(id)));
        assert_eq!(stub.aniskip_queries.load(Ordering::SeqCst), 0);
        assert_eq!(stub.bangumi_syncs.load(Ordering::SeqCst), 0);

        app.dispatch(TrackingAction::SetSubjectCollection {
            subject_id: synth_id,
            status: CollectionStatus::Watching,
        });
        assert_eq!(stub.collection_updates.load(Ordering::SeqCst), 0);

        // Redirect ArchivedLibrary filter to Route::Library
        app.dispatch(DownloadAction::SetDownloadFilter(
            DownloadFilter::ArchivedLibrary,
        ));
        assert_eq!(app.nav.route, Route::Library);
        assert_eq!(app.library.filter, LocalLibraryFilter::Cached);

        // Binding persistence + explicit precedence over heuristic title match
        let sub_a = rich_demo_catalog().subjects.into_iter().next().unwrap();
        let mut sub_b = sub_a.clone();
        sub_b.id = 999001;
        sub_b.name = "Manual Target".into();
        sub_b.name_cn = "手动绑定番剧".into();
        app.push_subject(sub_a.clone());
        app.push_subject(sub_b.clone());

        let mut items = vec![LocalMediaItem {
            id: "local:1".into(),
            origin: LocalLibraryOrigin::UserAdded,
            path: file.to_string_lossy().into_owned(),
            directory: dir.to_string_lossy().into_owned(),
            title: sub_a.name_cn.clone(),
            episode_number: 2.0,
            size_bytes: 5,
            resolution: None,
            codec: None,
            fansub_group: None,
            subject_id: None,
        }];
        let mut bindings = LocalBindingStore::default();
        let dir_key = library::local_group_binding_key(&items[0].title, &items[0].directory);
        bindings.bindings.insert(dir_key, sub_b.id);
        save_local_bindings(&paths, &bindings).unwrap();
        let reloaded = load_local_bindings(&paths);
        library::resolve_subject_matches_with_bindings(
            &mut items,
            &app.catalog.subjects,
            &reloaded,
        );
        assert_eq!(items[0].subject_id, Some(sub_b.id));

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn phase3_onboarding_nav_history_settings_section_and_delete_targets() {
        let paths = temp_app_paths("phase3-onboarding-nav-delete");
        let mut app = AninekoApp::new(paths.clone(), Arc::new(NoopServiceHooks));
        assert!(!app.settings.onboarding_completed);
        assert!(app.settings.sidebar_expanded);
        assert_eq!(app.nav.route, Route::Tracking);
        assert!(!app.can_go_back());
        assert!(!app.can_go_forward());

        app.dispatch(ShellAction::DismissOnboarding);
        assert!(app.settings.onboarding_completed);

        app.dispatch(ShellAction::Navigate(Route::Discover));
        app.dispatch(ShellAction::Navigate(Route::Settings));
        assert_eq!(app.nav.route, Route::Settings);
        assert!(app.can_go_back());
        assert!(!app.can_go_forward());

        app.dispatch(ShellAction::GoBack);
        assert_eq!(app.nav.route, Route::Discover);
        assert!(app.can_go_forward());

        app.dispatch(ShellAction::GoForward);
        assert_eq!(app.nav.route, Route::Settings);

        app.dispatch(ShellAction::SetSettingsSection(SettingsSection::Playback));
        assert_eq!(app.system.settings_section, SettingsSection::Playback);

        let initial_theme = app.settings.theme;
        app.dispatch(SettingsAction::CycleTheme);
        assert_ne!(app.settings.theme, initial_theme);

        app.settings.user_library_dirs.push("D:/Anime".into());
        app.dispatch(AppAction::Download(
            DownloadAction::OpenDeleteUserLibraryDirDialog("D:/Anime".into()),
        ));
        assert_eq!(
            app.downloads.delete_confirm_target,
            Some(DeleteConfirmTarget::UserLibraryDir {
                path: "D:/Anime".into(),
            })
        );
        app.dispatch(DownloadAction::ConfirmDeleteDialog);
        assert!(!app.settings.user_library_dirs.contains(&"D:/Anime".into()));

        app.rss.store.rules.push(anineko_core::RssSubscriptionRule {
            id: "r1".into(),
            name: "测试订阅".into(),
            enabled: true,
            kind: anineko_core::RssRuleKind::GlobalFeed,
            rss_url: Some("https://example.com/rss".into()),
            include_regex: String::new(),
            exclude_regex: String::new(),
            preferred_fansub: None,
            preferred_resolution: None,
            action: anineko_core::RssRuleAction::NotifyOnly,
            created_at_unix: 0,
            last_checked_unix: None,
            paused_by_collection: false,
            season: Default::default(),
        });
        app.dispatch(AppAction::Download(
            DownloadAction::OpenDeleteRssRuleDialog("r1".into()),
        ));
        assert_eq!(
            app.downloads.delete_confirm_target,
            Some(DeleteConfirmTarget::RssRule {
                id: "r1".into(),
                name: "测试订阅".into(),
            })
        );
        app.dispatch(DownloadAction::ConfirmDeleteDialog);
        assert!(!app.rss.store.rules.iter().any(|r| r.id == "r1"));

        app.settings.streaming_sources.push(StreamingSourceConfig {
            id: "src1".into(),
            name: "自建源".into(),
            enabled: true,
            tier: 1,
            tags: Vec::new(),
            subscription_url: None,
            kind: anineko_core::StreamingSourceKind::Mikan {
                base_url: "https://example.com".into(),
            },
        });
        app.dispatch(AppAction::Download(
            DownloadAction::OpenDeleteStreamingSourceDialog("src1".into()),
        ));
        assert_eq!(
            app.downloads.delete_confirm_target,
            Some(DeleteConfirmTarget::StreamingSource {
                id: "src1".into(),
                name: "自建源".into(),
            })
        );
        app.dispatch(DownloadAction::ConfirmDeleteDialog);
        assert!(
            !app.settings
                .streaming_sources
                .iter()
                .any(|s| s.id == "src1")
        );

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn phase4_close_behavior_autostart_window_bounds_and_onboarding_reset_persist() {
        let paths = temp_app_paths("phase4-close-autostart");
        let mut app = AninekoApp::new(paths.clone(), Arc::new(NoopServiceHooks));
        assert_eq!(
            app.settings.close_behavior,
            anineko_core::CloseBehavior::AskWhenActive
        );
        // Seeded demo catalog includes an active download/playback; clearing enters idle state.
        assert!(app.has_active_tasks_for_close_prompt());
        app.catalog.downloads.clear();
        app.playback.state = PlaybackState::Idle;
        assert!(!app.has_active_tasks_for_close_prompt());

        // Active playback triggers prompt
        app.playback.state = PlaybackState::Playing;
        assert!(app.has_active_tasks_for_close_prompt());
        app.dispatch(ShellAction::OpenCloseConfirmDialog);
        assert!(app.system.close_confirm_dialog_open);

        // Remember MinimizeToTray persists across reload
        app.dispatch(ShellAction::ConfirmMinimizeToTray { remember: true });
        assert!(!app.system.close_confirm_dialog_open);
        assert_eq!(
            app.settings.close_behavior,
            anineko_core::CloseBehavior::MinimizeToTray
        );

        app.dispatch(SettingsAction::SetAutoStart(true));
        app.dispatch(SettingsAction::SetStartMinimized(true));
        app.settings.window_x = Some(140.0);
        app.settings.window_y = Some(90.0);
        app.settings.window_maximized = true;
        app.dispatch(ShellAction::DismissOnboarding);
        assert!(app.settings.onboarding_completed);
        app.dispatch(ShellAction::ResetOnboarding);
        assert!(!app.settings.onboarding_completed);
        save_settings(&paths, &app.settings).expect("save phase4 settings");

        let reloaded = AninekoApp::load_or_default(paths.clone(), Arc::new(NoopServiceHooks))
            .expect("reload settings");
        assert_eq!(
            reloaded.settings.close_behavior,
            anineko_core::CloseBehavior::MinimizeToTray
        );
        assert!(reloaded.settings.auto_start);
        assert!(reloaded.settings.start_minimized);
        assert_eq!(reloaded.settings.window_x, Some(140.0));
        assert_eq!(reloaded.settings.window_y, Some(90.0));
        assert!(reloaded.settings.window_maximized);
        assert!(!reloaded.settings.onboarding_completed);

        // ConfirmExitApp { remember: true } updates CloseBehavior
        let mut app2 = reloaded;
        app2.dispatch(ShellAction::OpenCloseConfirmDialog);
        app2.dispatch(ShellAction::ConfirmExitApp { remember: true });
        assert!(!app2.system.close_confirm_dialog_open);
        assert_eq!(
            app2.settings.close_behavior,
            anineko_core::CloseBehavior::ExitImmediately
        );

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn home_focus_moves_on_to_the_next_episode_once_one_is_finished() {
        let mut app = AninekoApp::default();
        let subject = app
            .catalog
            .subjects
            .iter()
            .find(|s| {
                s.episodes
                    .iter()
                    .filter(|e| {
                        !matches!(e.status, EpisodeStatus::Watched | EpisodeStatus::Unaired)
                    })
                    .count()
                    >= 2
            })
            .expect("seeded show with a backlog")
            .clone();
        let pending: Vec<_> = subject
            .episodes
            .iter()
            .filter(|e| !matches!(e.status, EpisodeStatus::Watched | EpisodeStatus::Unaired))
            .collect();
        let entry = WatchHistoryEntry {
            id: "recent".into(),
            subject_id: Some(subject.id),
            title: subject.display_title().to_owned(),
            poster_url: String::new(),
            episode_id: Some(pending[0].id),
            episode_number: pending[0].number,
            episode_title: String::new(),
            position_secs: 600.0,
            duration_secs: 1440.0,
            source_label: String::new(),
            local_path: None,
            last_watched_unix: 0,
        };
        app.watch_history = vec![entry];
        let focus = app.home_focus_item().expect("resume");
        assert_eq!(focus.episode_number, pending[0].number);

        app.watch_history[0].position_secs = 1430.0;
        let focus = app.home_focus_item().expect("next episode");
        assert_eq!(focus.episode_number, pending[1].number);
        assert!(focus.position_secs < 1.0);
    }

    #[test]
    fn speed_caps_edit_the_limit_of_the_active_mode() {
        let mut app = AninekoApp::default();
        let manual = app.settings.download.manual_max_download_kib_s;
        app.dispatch(DownloadAction::SetSpeedLimitMode(SpeedLimitMode::Scheduled));
        app.dispatch(DownloadAction::SetSpeedCaps {
            download_kib_s: 2048,
            upload_kib_s: 128,
        });
        assert_eq!(app.settings.download.schedule.max_download_kib_s, 2048);
        assert_eq!(app.settings.download.manual_max_download_kib_s, manual);
    }

    #[test]
    fn selecting_a_download_toggles_its_inspector() {
        let mut app = AninekoApp::default();
        let first = app.catalog.downloads[0].id.clone();
        let second = app.catalog.downloads[1].id.clone();
        app.downloads.inspector_open = false;
        app.dispatch(DownloadAction::SelectDownload(first.clone()));
        assert!(app.downloads.inspector_open);
        app.dispatch(DownloadAction::SelectDownload(second.clone()));
        assert!(app.downloads.inspector_open);
        app.dispatch(DownloadAction::SelectDownload(second));
        assert!(!app.downloads.inspector_open);
    }

    #[test]
    fn backup_round_trip_restores_preferences_and_merges_records() {
        let root = std::env::temp_dir().join(format!("anineko-backup-{}", std::process::id()));
        let entry = |id: &str, position_secs: f64, last_watched_unix: u64| WatchHistoryEntry {
            id: id.into(),
            subject_id: None,
            title: id.into(),
            poster_url: String::new(),
            episode_id: None,
            episode_number: 1.0,
            episode_title: String::new(),
            position_secs,
            duration_secs: 1440.0,
            source_label: String::new(),
            local_path: None,
            last_watched_unix,
        };
        let file = root.join("backup.json").to_string_lossy().into_owned();

        let mut old = AninekoApp::new(
            AppPaths::from_root(root.join("old")),
            Arc::new(NoopServiceHooks),
        );
        old.settings.danmaku.opacity = 0.4;
        old.settings.proxy.password = "proxy-pass".into();
        old.settings.download.permanent_library_dir = "old-library".into();
        let feed = "https://mikanani.me/RSS/MyBangumi?token=feed-token";
        old.settings.streaming_sources.push(StreamingSourceConfig {
            id: "private-feed".into(),
            name: "private".into(),
            enabled: true,
            tier: 0,
            tags: Vec::new(),
            subscription_url: None,
            kind: anineko_core::StreamingSourceKind::GenericRss {
                feed_url: feed.into(),
            },
        });
        old.watch_history = vec![entry("shared", 100.0, 10), entry("only-old", 5.0, 5)];
        old.dispatch(SettingsAction::ExportBackup(file.clone()));
        let raw = std::fs::read_to_string(&file).expect("backup written");
        assert!(!raw.contains("proxy-pass"));
        assert!(!raw.contains("feed-token"));

        // The machine that wrote the backup keeps its tokens; any other is told what is missing.
        let expected = old.settings.clone();
        old.dispatch(SettingsAction::ImportBackup(file.clone()));
        assert_eq!(old.settings, expected);

        let mut new = AninekoApp::new(
            AppPaths::from_root(root.join("new")),
            Arc::new(NoopServiceHooks),
        );
        new.settings.download.permanent_library_dir = "new-library".into();
        new.watch_history = vec![entry("shared", 200.0, 20)];
        new.dispatch(SettingsAction::ImportBackup(file.clone()));
        let toast = new.toasts.last().unwrap();
        assert!(toast.detail.as_deref().unwrap().contains("1 处令牌"));
        assert_eq!(new.settings.danmaku.opacity, 0.4);
        assert_eq!(new.settings.download.permanent_library_dir, "new-library");
        let positions: Vec<_> = new
            .watch_history
            .iter()
            .map(|e| (e.id.as_str(), e.position_secs))
            .collect();
        assert_eq!(positions, [("shared", 200.0), ("only-old", 5.0)]);

        // A file that is not a backup changes nothing and stays where it is.
        std::fs::write(&file, "{}").unwrap();
        new.dispatch(SettingsAction::ImportBackup(file.clone()));
        assert_eq!(new.settings.danmaku.opacity, 0.4);
        assert!(std::path::Path::new(&file).is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn danmaku_rules_are_validated_deduplicated_and_removable() {
        let mut app = AninekoApp::default();
        app.settings.danmaku.filter_rules.clear();
        let mut add = |kind, pattern: &str| {
            app.dispatch(DanmakuAction::SetDanmakuRuleDraftKind(kind));
            app.dispatch(DanmakuAction::SetDanmakuRuleDraftPattern(pattern.into()));
            app.dispatch(DanmakuAction::AddDanmakuRule);
            (
                app.settings.danmaku.filter_rules.len(),
                app.danmaku.rule_error.is_some(),
            )
        };
        assert_eq!(add(DanmakuFilterKind::Keyword, " 剧透 "), (1, false));
        assert_eq!(add(DanmakuFilterKind::Keyword, "剧透"), (1, true));
        assert_eq!(add(DanmakuFilterKind::Regex, "(未闭合"), (1, true));
        assert_eq!(add(DanmakuFilterKind::Regex, r"^\d+$"), (2, false));
        let id = app.settings.danmaku.filter_rules[0].id.clone();
        app.dispatch(DanmakuAction::RemoveDanmakuRule(id));
        assert_eq!(app.settings.danmaku.filter_rules[0].pattern, r"^\d+$");
    }

    #[test]
    fn batch_operations_only_touch_selected_tasks() {
        let mut app = AninekoApp::default();
        let ids: Vec<_> = app.catalog.downloads.iter().map(|t| t.id.clone()).collect();
        assert!(ids.len() >= 3);
        for task in &mut app.catalog.downloads {
            task.state = DownloadState::Downloading;
        }
        app.dispatch(DownloadAction::SetDownloadSelecting(true));
        app.dispatch(DownloadAction::ToggleDownloadSelected(ids[0].clone()));
        app.dispatch(DownloadAction::ToggleDownloadSelected(ids[1].clone()));
        app.dispatch(DownloadAction::PauseSelectedDownloads);
        let paused = |app: &AninekoApp| {
            let is_paused = |t: &&DownloadTaskSnapshot| t.state == DownloadState::Paused;
            app.catalog.downloads.iter().filter(is_paused).count()
        };
        assert_eq!(paused(&app), 2);
        app.dispatch(DownloadAction::ResumeSelectedDownloads);
        assert_eq!(paused(&app), 0);

        app.dispatch(DownloadAction::OpenDeleteSelectedDownloadsDialog);
        app.dispatch(DownloadAction::ConfirmDeleteDialog);
        let left: Vec<_> = app.catalog.downloads.iter().map(|t| t.id.clone()).collect();
        assert_eq!(left, ids[2..]);
        assert!(app.downloads.selection.is_none());
    }

    #[test]
    fn local_files_match_the_right_season_and_episode() {
        let mut first = test_subject(1, "葬送的芙莉莲", "2023-09-29", 8.4, None, &[], None);
        first.episodes = synth_episodes_for_subject(&first, 28);
        let mut second = test_subject(2, "葬送的芙莉莲 第二季", "2026-01-16", 8.4, None, &[], None);
        second.episodes = synth_episodes_for_subject(&second, 10);
        for ep in &mut second.episodes {
            ep.sort_order += 28;
        }
        let subjects = [first, second];
        let matched = |file: &str| {
            let parsed = anineko_core::parse_anime_title(file);
            library::match_release_subject(&parsed.title, &parsed, &subjects).map(|s| s.id)
        };
        assert_eq!(
            matched("[LoliHouse] 葬送的芙莉莲 - 05 [1080p].mkv"),
            Some(1)
        );
        assert_eq!(
            matched("[LoliHouse] 葬送的芙莉莲 - 29 [1080p].mkv"),
            Some(2)
        );
        assert_eq!(matched("葬送的芙莉莲 - S02E01.mkv"), Some(2));
    }

    #[test]
    fn unaired_episodes_are_never_offered_for_watching() {
        struct LiveStub;
        impl BangumiHooks for LiveStub {
            fn is_live_runtime(&self) -> bool {
                true
            }
        }
        impl_noop_services!(LiveStub: SourceHooks, DownloadHooks, LibraryHooks, PlaybackHooks, DanmakuHooks, NetworkHooks);

        let paths = temp_app_paths("unaired");
        let mut app = AninekoApp::new(paths.clone(), Arc::new(LiveStub));
        let mut sub = test_subject(77, "连载中的番", "2020-01-01", 8.0, None, &[], None);
        sub.collection = Some(CollectionStatus::Watching);
        sub.episodes = synth_episodes_for_subject(&sub, 3);
        for (ep, date) in sub
            .episodes
            .iter_mut()
            .zip(["2020-01-01", "2020-01-08", "2999-01-01"])
        {
            ep.status = EpisodeStatus::Unwatched;
            ep.air_date = Some(date.into());
        }
        let ids: Vec<u64> = sub.episodes.iter().map(|ep| ep.id).collect();
        app.push_subject(sub);

        let backlog = |app: &AninekoApp| {
            app.pending_update_items()
                .iter()
                .find(|item| item.subject_id == 77)
                .map(|item| item.backlog)
        };
        assert_eq!(backlog(&app), Some(2));

        app.playback.subject_id = 77;
        app.playback.episode_id = ids[0];
        assert_eq!(app.adjacent_episode_target(1), Some((77, ids[1])));
        app.playback.episode_id = ids[1];
        assert_eq!(app.adjacent_episode_target(1), None);

        for id in &ids[..2] {
            app.mutate_episode_status(77, *id, EpisodeStatus::Watched);
        }
        assert_eq!(backlog(&app), None);

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }
}
