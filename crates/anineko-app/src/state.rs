use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Instant;

use anineko_core::{
    AppPaths, AppSettings, BangumiAccountConfig, BangumiSubject, DemoCatalog, EpisodeStatus,
    LocalTrackingState, SourceMemoryStore, StorageError, WatchHistoryEntry,
    normalize_home_sections, resolve_system_proxy_url,
};
use anineko_download::available_disk_space_bytes;
use anineko_media::{MediaTrack, PlaybackState, TrackKind, VideoBackendKind, VideoFrameSlot};

use crate::formatters::*;
use crate::persistence::{load_local_bindings, load_settings, save_settings};
use crate::seed::rich_demo_catalog;
use crate::services::{AppServiceHooks, NoopServiceHooks};
use crate::substates::*;
use crate::types::*;

/// Complete UI-independent application state machine for Anineko.
pub struct AninekoApp {
    pub settings: AppSettings,
    pub paths: AppPaths,
    pub catalog: DemoCatalog,
    pub(crate) subject_index: HashMap<SubjectId, usize>,
    pub(crate) catalog_revision: u64,
    /// Day (UTC+8, since 1970-01-01) the aired state of the catalog was last derived for.
    pub(crate) aired_minute: i64,
    /// Last [`Self::episode_state_fingerprint`].
    pub(crate) episode_states: u64,
    /// Weekly broadcast slots by subject, see [`Self::apply_air_times`].
    pub(crate) air_times: BTreeMap<SubjectId, u16>,
    pub(crate) rec_cache: RwLock<Option<RecommendationCache>>,
    pub local_tracking: LocalTrackingState,
    pub watch_history: Vec<WatchHistoryEntry>,
    pub playback: PlaybackSession,
    pub source_memory: SourceMemoryStore,
    pub toasts: Vec<ToastMessage>,
    pub(crate) next_toast_id: u64,
    pub(crate) last_live_tick_at: Option<Instant>,
    pub(crate) services: Arc<dyn AppServiceHooks>,

    pub nav: NavState,
    pub hydration: HydrationState,
    pub account: AccountState,
    pub discover: DiscoverState,
    pub tracking: TrackingState,
    pub player: PlayerState,
    pub danmaku: DanmakuState,
    pub watch: WatchState,
    pub sources: SourcesState,
    pub downloads: DownloadsState,
    pub library: LibraryState,
    pub rss: RssState,
    pub palette: PaletteState,
    pub system: SystemState,
}

/// Legacy alias retained for compatibility.
pub type AppState = AninekoApp;

impl std::fmt::Debug for AninekoApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AninekoApp")
            .field("route", &self.nav.route)
            .field("subjects", &self.catalog.subjects.len())
            .field("downloads", &self.catalog.downloads.len())
            .field("bangumi_hydrated", &self.hydration.done)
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
            settings,
            paths,
            catalog,
            subject_index,
            catalog_revision: 1,
            aired_minute: 0,
            episode_states: 0,
            air_times: BTreeMap::new(),
            rec_cache: RwLock::new(None),
            local_tracking: LocalTrackingState::default(),
            watch_history: Vec::new(),
            playback,
            source_memory: SourceMemoryStore::default(),
            toasts: Vec::new(),
            next_toast_id: 1,
            last_live_tick_at: None,
            services,
            nav: NavState {
                detail_subject_id: default_detail_id,
                ..Default::default()
            },
            hydration: HydrationState::default(),
            account: AccountState::default(),
            discover: DiscoverState {
                season_year: DiscoverSeasonYear::Year(cur_year),
                quarter: cur_quarter,
                trending_ids: trending_subject_ids,
                top_ranked_ids: top_ranked_subject_ids,
                ..Default::default()
            },
            tracking: TrackingState {
                schedule_selected_day: Self::today_air_day(),
                ..Default::default()
            },
            player: PlayerState {
                unavailable_reason: player_unavailable_reason,
                runtime_info: player_runtime_info,
                ..Default::default()
            },
            danmaku: DanmakuState::default(),
            watch: WatchState::default(),
            sources: SourcesState::default(),
            downloads: DownloadsState {
                selected_id: selected_download_id,
                dht_nodes,
                free_disk_gib,
                free_disk_bytes,
                ..Default::default()
            },
            library: LibraryState::default(),
            rss: RssState::default(),
            palette: PaletteState::default(),
            system: SystemState {
                detected_system_proxy: resolve_system_proxy_url(),
                ..Default::default()
            },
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
                app.account.oauth_client_id = client_id;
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
                app.player.unavailable_reason = Some(reason);
            }
            if app.services.is_live_runtime()
                && let Some(free) = available_disk_space_bytes(Path::new(
                    &app.settings.download.permanent_library_dir,
                ))
                .or_else(|| {
                    available_disk_space_bytes(Path::new(&app.settings.download.stream_cache_dir))
                })
            {
                app.downloads.free_disk_bytes = free;
                app.downloads.free_disk_gib = free as f32 / (1024.0 * 1024.0 * 1024.0);
            }
        }
        if app.services.is_live_bangumi_service() {
            app.hydrate_from_cached_bangumi_state();
        }
        app.library.bindings = load_local_bindings(&paths);
        app.load_local_tracking_and_history();
        app.load_rss_store();
        app.load_source_memory();
        app.request_local_library_rescan(false);
        if app.settings.check_updates_on_start && app.services.is_live_runtime() {
            app.system.update_rx = Some(crate::updater::spawn_check(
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
            self.account.cached_session_unverified = true;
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
            self.discover.trending_ids = trending_ids;
            self.discover.top_ranked_ids = top_ranked_ids;
        }

        if !cached.schedule.is_empty() {
            self.catalog.schedule = cached.schedule;
            self.place_schedule_by_air_time();
            if self.schedule_for_day(self.discover.day).is_empty()
                && let Some(first_non_empty) =
                    self.catalog.schedule.iter().find(|d| !d.items.is_empty())
            {
                self.discover.day = first_non_empty.day;
            }
            self.hydration.done = true;
        }
    }

    /// Returns `true` when Bangumi is connected or startup session verification is still in flight,
    /// allowing the UI to optimistically present the logged-in layout until proven unauthenticated.
    #[must_use]
    pub const fn is_bangumi_assumed_logged_in(&self) -> bool {
        self.settings.bangumi.connected || self.account.session_checking
    }

    /// Triggers asynchronous startup restoration of any saved Bangumi credential from the OS keyring.
    ///
    /// Returns `true` when a new background check was started. Idempotent while connected or checking.
    pub fn request_bangumi_session_restore(&mut self) -> bool {
        if (self.settings.bangumi.connected && !self.account.cached_session_unverified)
            || self.account.session_checking
        {
            return false;
        }
        if self.services.request_restore_bangumi_session() {
            let had_cached_session = self.settings.bangumi.connected;
            self.account.cached_session_unverified = false;
            self.account.sync_busy = true;
            if !had_cached_session {
                self.account.session_checking = true;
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
                incoming.keep_extras_of(prev);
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
                incoming.keep_extras_of(existing);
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
            self.discover.trending_ids = trending_ids;
        }
        if !top_ranked_ids.is_empty() {
            self.discover.top_ranked_ids = top_ranked_ids;
        } else {
            let mut ranked: Vec<&BangumiSubject> = self.catalog.subjects.iter().collect();
            ranked.sort_by_key(|s| s.rank.unwrap_or(u32::MAX));
            self.discover.top_ranked_ids = ranked.into_iter().map(|s| s.id).collect();
        }
        if !payload.schedule.is_empty() {
            // Select the busiest day or keep Friday if it has entries.
            self.catalog.schedule = payload.schedule;
            self.place_schedule_by_air_time();
            if self.schedule_for_day(self.discover.day).is_empty()
                && let Some(first_non_empty) =
                    self.catalog.schedule.iter().find(|d| !d.items.is_empty())
            {
                self.discover.day = first_non_empty.day;
            }
        }

        // Ensure the default featured season starts on a rich populated 2026 quarter.
        if self
            .seasonal_subjects(self.discover.season_year, self.discover.quarter)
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
                    self.discover.season_year = DiscoverSeasonYear::Year(cur_year);
                    self.discover.quarter = q;
                    break;
                }
            }
        }

        self.hydration.done = true;

        // Re-sync active playback episode metadata with hydrated live Bangumi episodes.
        if let Some(sub) = self.subject(self.playback.subject_id).cloned()
            && let Some(ep) = sub
                .episode_by_number(self.playback.episode_number)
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
