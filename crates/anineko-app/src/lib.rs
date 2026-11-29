//! Application state machine, navigation model, action dispatcher, command palette search,
//! toast queue, pluggable Wave 3 service hooks, and atomic settings persistence for Anineko.

pub mod live;
pub mod persistence;
pub mod seed;
pub mod services;

use std::path::Path;
use std::sync::Arc;

use anineko_core::{
    AirDay, AppPaths, AppSettings, BangumiSubject, CollectionStatus, DanmakuComment, DanmakuMode,
    DemoCatalog, DownloadBackendKind, DownloadFileEntry, DownloadId, DownloadState,
    DownloadTaskSnapshot, EpisodeInfo, EpisodeStatus, FilePriority, MediaSourceItem, PieceState,
    ScheduleEntry, SpeedLimitMode, StorageError, StorageIntent, ThemePreference,
    WindowMaterialPreference, format_jellyfin_episode_path,
};
use anineko_danmaku::{DanmakuLayoutConfig, DanmakuLayoutEngine, DanmakuMatchQuery};
use anineko_download::AddDownloadRequest;
use anineko_source::SourceQuery;
use serde::{Deserialize, Serialize};

pub use anineko_danmaku::PositionedDanmaku;
pub use anineko_media::{PlaybackState, VideoBackendKind, VideoFrameSlot};
pub use live::{LiveRuntimeConfig, LiveServiceHooks};
pub use persistence::{SETTINGS_SCHEMA_VERSION, load_settings, save_settings};
pub use seed::{ActivityDay, demo_activity_heatmap, rich_demo_catalog};
pub use services::{AppServiceHooks, NoopServiceHooks};

/// Strongly-typed Bangumi subject identifier.
pub type SubjectId = u64;

/// Top-level application routes matching the Anineko PC information architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    /// Default startup screen: Edge-to-edge Hero spotlight, 16:9 Continue Watching,
    /// flat hairline Today's Airing timeline, and 2:3 Bangumi poster wall.
    #[default]
    Home,
    /// Central anime detail hub for a specific Bangumi subject.
    Detail(SubjectId),
    /// Bangumi 5-state collection with Poster Wall / Animeko Flat List toggle + heatmap.
    Tracking,
    /// Weekly Mon–Sun broadcast schedule & seasonal discovery poster wall.
    Discover,
    /// Immersive cinema player with danmaku overlay, dual buffer bar, and side drawer.
    Player,
    /// Pure-Rust `librqbit` + HTTP/HLS download manager & 4-tab split inspector.
    Downloads,
    /// Local permanent NTFS hardlink library & LRU stream cache management.
    Library,
    /// Appearance, Windows material, Bangumi account, download engine, and player settings.
    Settings,
}

/// Legacy alias retained for M0 compatibility.
pub type NavRoute = Route;

/// View density toggle on the My Tracking screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackingViewMode {
    #[default]
    PosterWall,
    FlatList,
}

/// Sub-tabs on the Anime Detail Hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailTab {
    #[default]
    EpisodesAndSources,
    Overview,
}

/// Download status filter tabs in the Download Manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadFilter {
    #[default]
    All,
    Downloading,
    Seeding,
    StreamCache,
    Completed,
    Paused,
}

impl DownloadFilter {
    #[must_use]
    pub const fn all() -> [Self; 6] {
        [
            Self::All,
            Self::Downloading,
            Self::Seeding,
            Self::StreamCache,
            Self::Completed,
            Self::Paused,
        ]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Downloading => "下载中",
            Self::Seeding => "做种中",
            Self::StreamCache => "流缓存",
            Self::Completed => "已完成",
            Self::Paused => "已暂停",
        }
    }

    #[must_use]
    pub fn matches(self, task: &DownloadTaskSnapshot) -> bool {
        match self {
            Self::All => true,
            Self::Downloading => matches!(
                task.state,
                DownloadState::Downloading
                    | DownloadState::Queued
                    | DownloadState::ResolvingMetadata
                    | DownloadState::Checking
            ),
            Self::Seeding => task.state == DownloadState::Seeding,
            Self::StreamCache => task.intent == StorageIntent::StreamCache,
            Self::Completed => task.state == DownloadState::Completed,
            Self::Paused => task.state == DownloadState::Paused,
        }
    }
}

/// Bottom 4-tab Inspector in the Download Manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadInspectorTab {
    #[default]
    Overview,
    Files,
    Peers,
    Archive,
}

impl DownloadInspectorTab {
    #[must_use]
    pub const fn all() -> [Self; 4] {
        [Self::Overview, Self::Files, Self::Peers, Self::Archive]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Overview => "总览与分片",
            Self::Files => "文件与优先级",
            Self::Peers => "Trackers & Peers",
            Self::Archive => "NTFS 硬链与做种",
        }
    }
}

/// Right hairline side drawer tabs on the Immersive Player view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerSideTab {
    #[default]
    Episodes,
    Sources,
    Danmaku,
    StreamCache,
}

impl PlayerSideTab {
    #[must_use]
    pub const fn all() -> [Self; 4] {
        [
            Self::Episodes,
            Self::Sources,
            Self::Danmaku,
            Self::StreamCache,
        ]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Episodes => "选集",
            Self::Sources => "双源",
            Self::Danmaku => "弹幕",
            Self::StreamCache => "流缓存",
        }
    }
}

/// Severity level for transient toast notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToastSeverity {
    Info,
    Success,
    Warning,
    Error,
}

/// Toast item displayed in the desktop `ToastStack`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToastMessage {
    pub id: u64,
    pub title: String,
    pub detail: Option<String>,
    pub severity: ToastSeverity,
}

/// Category of an entry returned by Command Palette search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandKind {
    Anime,
    Route,
    Action,
}

/// Single searchable item in the `Ctrl+K` Command Palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandEntry {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub category: &'static str,
    pub shortcut: Option<&'static str>,
    pub kind: CommandKind,
}

/// Draft payload for the New Download `Dialog`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewDownloadDraft {
    pub uri: String,
    pub title_hint: String,
    pub subject_id: Option<SubjectId>,
    pub episode_number: Option<u32>,
    pub intent: StorageIntent,
    pub start_paused: bool,
}

impl Default for NewDownloadDraft {
    fn default() -> Self {
        Self {
            uri: String::new(),
            title_hint: String::new(),
            subject_id: Some(400_602),
            episode_number: Some(10),
            intent: StorageIntent::PermanentLibrary,
            start_paused: false,
        }
    }
}

/// Active cinema playback session state shown in the Immersive Player.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaybackSession {
    pub subject_id: SubjectId,
    pub episode_id: u64,
    pub episode_number: f32,
    pub episode_title: String,
    pub source_label: String,
    pub stream_uri: String,
    pub download_id: Option<DownloadId>,
    pub state: PlaybackState,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub buffered_until_secs: f64,
    pub buffer_speed_bps: u64,
    pub volume: f32,
    pub muted: bool,
    pub backend: VideoBackendKind,
    pub danmaku_enabled: bool,
    pub danmaku_opacity: f32,
}

impl PlaybackSession {
    /// Playback completion fraction in `0.0..=1.0`.
    #[must_use]
    pub fn progress_ratio(&self) -> f64 {
        if self.duration_secs <= 0.0 {
            return 0.0;
        }
        (self.position_secs / self.duration_secs).clamp(0.0, 1.0)
    }

    /// Buffered fraction in `0.0..=1.0` for the dual-layer BT buffer bar.
    #[must_use]
    pub fn buffer_ratio(&self) -> f64 {
        if self.duration_secs <= 0.0 {
            return 0.0;
        }
        (self.buffered_until_secs / self.duration_secs).clamp(0.0, 1.0)
    }

    /// Remaining sequential buffer runway ahead of playhead in seconds.
    #[must_use]
    pub fn buffer_ahead_secs(&self) -> u64 {
        (self.buffered_until_secs - self.position_secs)
            .max(0.0)
            .round() as u64
    }
}

/// All user and system actions dispatched through [`AninekoApp::dispatch`].
#[derive(Debug, Clone, PartialEq)]
pub enum AppAction {
    // Navigation & Discovery
    Navigate(Route),
    SelectHero(usize),
    SelectHomeTag(Option<String>),
    SelectScheduleDay(AirDay),

    // Bangumi Tracking & Detail Hub
    SetCollectionTab(CollectionStatus),
    SetTrackingViewMode(TrackingViewMode),
    SetSubjectCollection {
        subject_id: SubjectId,
        status: CollectionStatus,
    },
    SelectDetailTab(DetailTab),
    SelectDetailEpisode(u64),
    SetEpisodeStatus {
        subject_id: SubjectId,
        episode_id: u64,
        status: EpisodeStatus,
    },
    QuickCheckInNext(SubjectId),

    // Immersive Cinema Player & Danmaku
    PlayEpisode {
        subject_id: SubjectId,
        episode_id: Option<u64>,
        source_id: Option<String>,
    },
    TogglePlayback,
    SeekPlayback(f64),
    SetVolume(f32),
    ToggleMute,
    ToggleDanmaku,
    SetDanmakuOpacity(f32),
    SendDanmaku(String),
    SelectPlayerSideTab(PlayerSideTab),
    MarkCurrentEpisodeWatched,
    PromoteActiveStreamToPermanent,

    // Pure-Rust Download Manager
    SelectDownload(DownloadId),
    SetDownloadFilter(DownloadFilter),
    SetDownloadSearch(String),
    SelectDownloadInspectorTab(DownloadInspectorTab),
    PauseDownload(DownloadId),
    ResumeDownload(DownloadId),
    PauseAllDownloads,
    ResumeAllDownloads,
    RemoveDownload {
        id: DownloadId,
        delete_files: bool,
    },
    PromoteDownloadToPermanent(DownloadId),
    SetFilePriority {
        id: DownloadId,
        file_index: usize,
        priority: FilePriority,
    },
    SetSpeedLimitMode(SpeedLimitMode),
    EnqueueDownload(NewDownloadDraft),
    BatchCacheUnwatched(SubjectId),

    // Local Media Library
    ClearStreamCache,
    HardlinkDownload(DownloadId),

    // Bangumi Account
    ConnectBangumiToken {
        access_token: String,
        username: Option<String>,
    },
    DisconnectBangumi,

    // Overlays, Command Palette & Toasts
    ToggleCommandPalette,
    CloseCommandPalette,
    SetCommandQuery(String),
    ExecuteCommand(String),
    OpenNewDownloadDialog(Option<String>),
    CloseNewDownloadDialog,
    ToggleDownloadPopover,
    DismissToast(u64),

    // Settings & Persistence
    SetTheme(ThemePreference),
    SetWindowMaterial(WindowMaterialPreference),
    SetAutoHardlink(bool),
    SetDx12ZeroCopy(bool),
    SetDhtEnabled(bool),
    SetStreamCacheQuota(u32),
    SaveSettings,
    ReloadSettings,
}

/// Complete UI-independent application state machine for Anineko.
pub struct AninekoApp {
    pub route: Route,
    pub settings: AppSettings,
    pub paths: AppPaths,
    pub catalog: DemoCatalog,
    pub activity_heatmap: Vec<ActivityDay>,

    // Home & Discover state
    pub hero_index: usize,
    pub home_selected_tag: Option<String>,
    pub discover_day: AirDay,

    // Detail Hub state
    pub detail_tab: DetailTab,
    pub selected_detail_episode_id: Option<u64>,

    // My Tracking state
    pub selected_collection_tab: CollectionStatus,
    pub tracking_view_mode: TrackingViewMode,

    // Player state
    pub playback: PlaybackSession,
    pub player_side_tab: PlayerSideTab,

    // Download Manager state
    pub selected_download_id: Option<DownloadId>,
    pub download_filter: DownloadFilter,
    pub download_search: String,
    pub download_inspector_tab: DownloadInspectorTab,
    pub dht_nodes: u32,
    pub free_disk_gib: f32,

    // Overlays & Toasts
    pub command_palette_open: bool,
    pub command_query: String,
    pub new_download_dialog_open: bool,
    pub new_download_draft: NewDownloadDraft,
    pub download_popover_open: bool,
    pub toasts: Vec<ToastMessage>,
    next_toast_id: u64,
    next_task_seq: u64,

    // Pluggable Wave 3 service integration hooks
    services: Arc<dyn AppServiceHooks>,
}

/// Legacy alias retained for M0 compatibility.
pub type AppState = AninekoApp;

impl std::fmt::Debug for AninekoApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AninekoApp")
            .field("route", &self.route)
            .field("subjects", &self.catalog.subjects.len())
            .field("downloads", &self.catalog.downloads.len())
            .field("toasts", &self.toasts.len())
            .finish()
    }
}

impl Default for AninekoApp {
    fn default() -> Self {
        Self::new(AppPaths::resolve(), Arc::new(NoopServiceHooks))
    }
}

impl AninekoApp {
    /// Constructs a new `AninekoApp` with deterministic offline fixtures and pluggable service hooks.
    #[must_use]
    pub fn new(paths: AppPaths, services: Arc<dyn AppServiceHooks>) -> Self {
        let mut settings = AppSettings::default();
        if settings.download.permanent_library_dir.is_empty() {
            settings.download.permanent_library_dir = r"D:\Anime\Library".into();
        }
        if settings.download.stream_cache_dir.is_empty() {
            settings.download.stream_cache_dir = r"%LOCALAPPDATA%\Anineko\stream_cache".into();
        }
        settings.bangumi.connected = true;
        settings.bangumi.username = Some("sena".into());
        settings.bangumi.nickname = Some("Sena".into());

        let catalog = rich_demo_catalog();
        let selected_download_id = catalog.downloads.first().map(|d| d.id.clone());
        let first_subject = &catalog.subjects[0];
        let default_ep = first_subject
            .episodes
            .iter()
            .find(|ep| {
                ep.status == EpisodeStatus::Downloading || ep.status == EpisodeStatus::Cached
            })
            .or_else(|| first_subject.episodes.first());
        let selected_detail_episode_id = default_ep.map(|ep| ep.id);

        let playback = PlaybackSession {
            subject_id: first_subject.id,
            episode_id: default_ep.map_or(1_200_009, |e| e.id),
            episode_number: default_ep.map_or(9.0, |e| e.number),
            episode_title: default_ep.map_or_else(
                || "第 9 话 旅途的彼端".into(),
                |e| e.display_title().to_owned(),
            ),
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
            backend: VideoBackendKind::Dx12ZeroCopy,
            danmaku_enabled: settings.player.danmaku_enabled,
            danmaku_opacity: settings.player.danmaku_opacity,
        };

        Self {
            route: Route::Home,
            settings,
            paths,
            catalog,
            activity_heatmap: demo_activity_heatmap(),
            hero_index: 0,
            home_selected_tag: None,
            discover_day: AirDay::Friday,
            detail_tab: DetailTab::EpisodesAndSources,
            selected_detail_episode_id,
            selected_collection_tab: CollectionStatus::Watching,
            tracking_view_mode: TrackingViewMode::PosterWall,
            playback,
            player_side_tab: PlayerSideTab::Episodes,
            selected_download_id,
            download_filter: DownloadFilter::All,
            download_search: String::new(),
            download_inspector_tab: DownloadInspectorTab::Overview,
            dht_nodes: 342,
            free_disk_gib: 412.6,
            command_palette_open: false,
            command_query: String::new(),
            new_download_dialog_open: false,
            new_download_draft: NewDownloadDraft::default(),
            download_popover_open: false,
            toasts: Vec::new(),
            next_toast_id: 1,
            next_task_seq: 100,
            services,
        }
    }

    /// Constructs an `AninekoApp` and loads persisted `AppSettings` from `paths` if present.
    pub fn load_or_default(
        paths: AppPaths,
        services: Arc<dyn AppServiceHooks>,
    ) -> Result<Self, StorageError> {
        let mut app = Self::new(paths.clone(), services);
        if paths.settings_file().exists() {
            app.settings = load_settings(&paths)?;
            app.playback.volume = app.settings.player.volume;
            app.playback.danmaku_enabled = app.settings.player.danmaku_enabled;
            app.playback.danmaku_opacity = app.settings.player.danmaku_opacity;
        }
        Ok(app)
    }

    /// Replaces the service hooks implementation (used during Wave 3 wiring).
    pub fn set_services(&mut self, services: Arc<dyn AppServiceHooks>) {
        self.services = services;
    }

    /// Exposes the lock-free [`VideoFrameSlot`] from the active media player backend when available.
    #[must_use]
    pub fn video_frame_slot(&self) -> Option<Arc<VideoFrameSlot>> {
        self.services.video_frame_slot()
    }

    /// Polls live backend snapshots (`DownloadManager` + `MediaPlayer`) on a throttled cadence
    /// and merges updates into UI state without blocking the UI thread.
    ///
    /// Returns `true` if any visible application state changed and warrants a redraw.
    pub fn tick_live_services(&mut self) -> bool {
        let mut changed = false;

        if let Some(dl_snap) = self.services.poll_download_manager_snapshot() {
            if dl_snap.dht_nodes > 0 && self.dht_nodes != dl_snap.dht_nodes {
                self.dht_nodes = dl_snap.dht_nodes;
                changed = true;
            }
            if !dl_snap.tasks.is_empty() {
                for live_task in dl_snap.tasks {
                    if let Some(existing) = self
                        .catalog
                        .downloads
                        .iter_mut()
                        .find(|t| t.id == live_task.id)
                    {
                        if *existing != live_task {
                            *existing = live_task;
                            changed = true;
                        }
                    } else {
                        self.catalog.downloads.insert(0, live_task);
                        changed = true;
                    }
                }
            }
        }

        if self.playback.state == PlaybackState::Playing
            && let Some(pb_snap) = self.services.poll_playback_snapshot()
            && pb_snap.source.is_some()
        {
            if (self.playback.position_secs - pb_snap.position_secs).abs() > 0.05 {
                self.playback.position_secs = pb_snap.position_secs;
                changed = true;
            }
            if pb_snap.duration_secs > 0.0
                && (self.playback.duration_secs - pb_snap.duration_secs).abs() > 0.5
            {
                self.playback.duration_secs = pb_snap.duration_secs;
                changed = true;
            }
            if pb_snap.buffered_until_secs > 0.0 {
                self.playback.buffered_until_secs = pb_snap.buffered_until_secs;
            }
            if let Some(backend) = pb_snap.backend
                && self.playback.backend != backend
            {
                self.playback.backend = backend;
                changed = true;
            }
        }

        changed
    }

    /// Queries the live multi-source aggregator for a subject/episode and refreshes `catalog.sources`
    /// if live ranked candidates are returned.
    pub fn refresh_episode_sources(
        &mut self,
        subject_id: SubjectId,
        episode: Option<f32>,
    ) -> usize {
        let Some(subject) = self.subject(subject_id) else {
            return 0;
        };
        let mut query = SourceQuery::new(subject.display_title()).with_subject(subject_id);
        if let Some(ep) = episode {
            query = query.with_episode(ep);
        }
        if let Some(items) = self.services.query_sources(&query) {
            let count = items.len();
            self.catalog.sources = items;
            count
        } else {
            0
        }
    }

    /// Computes collision-free positioned danmaku items at the current playback timestamp using
    /// the live [`DanmakuLayoutEngine`] when attached, or a deterministic engine pass over the
    /// loaded comment pool in offline / `--visual-capture` mode.
    #[must_use]
    pub fn positioned_danmaku(&self) -> Vec<PositionedDanmaku> {
        if !self.playback.danmaku_enabled {
            return Vec::new();
        }
        if let Some(live) = self.services.layout_danmaku_at(self.playback.position_secs)
            && !live.is_empty()
        {
            return live;
        }
        let mut engine = DanmakuLayoutEngine::new(DanmakuLayoutConfig {
            opacity: self.playback.danmaku_opacity,
            density: self.settings.player.danmaku_density,
            lane_height_norm: 0.085,
            horizontal_gap_norm: 0.12,
            reference_viewport_width_px: 760.0,
            ..DanmakuLayoutConfig::default()
        });
        engine.load_comments(self.catalog.danmaku.clone());
        let target = self.playback.position_secs;
        engine.seek((target - 5.0).max(0.0));
        let mut items = Vec::new();
        for step in 0..=10 {
            let t = ((target - 5.0).max(0.0)) + f64::from(step) * 0.5;
            if t <= target + 0.01 {
                items = engine.layout_at(t);
            }
        }
        items
    }

    /// Convenience helper for direct navigation.
    pub fn navigate(&mut self, route: Route) {
        self.dispatch(AppAction::Navigate(route));
    }

    /// Dispatches a UI or system [`AppAction`] and updates application state deterministically.
    pub fn dispatch(&mut self, action: AppAction) {
        match action {
            AppAction::Navigate(route) => {
                self.route = route;
                self.download_popover_open = false;
                if let Route::Detail(subject_id) = route {
                    self.detail_tab = DetailTab::EpisodesAndSources;
                    if let Some(subject) = self.subject(subject_id) {
                        self.selected_detail_episode_id = subject
                            .episodes
                            .iter()
                            .find(|ep| {
                                matches!(
                                    ep.status,
                                    EpisodeStatus::Cached
                                        | EpisodeStatus::Downloading
                                        | EpisodeStatus::Unwatched
                                )
                            })
                            .or_else(|| subject.episodes.first())
                            .map(|ep| ep.id);
                    }
                }
            }
            AppAction::SelectHero(idx) => {
                let count = self.hero_subjects().len();
                if count > 0 {
                    self.hero_index = idx % count;
                }
            }
            AppAction::SelectHomeTag(tag) => {
                self.home_selected_tag = tag;
            }
            AppAction::SelectScheduleDay(day) => {
                self.discover_day = day;
            }
            AppAction::SetCollectionTab(status) => {
                self.selected_collection_tab = status;
            }
            AppAction::SetTrackingViewMode(mode) => {
                self.tracking_view_mode = mode;
            }
            AppAction::SetSubjectCollection { subject_id, status } => {
                let title = if let Some(subject) = self.subject_mut(subject_id) {
                    subject.collection = Some(status);
                    Some(subject.display_title().to_owned())
                } else {
                    None
                };
                if let Some(title) = title {
                    self.services.on_collection_updated(subject_id, status);
                    self.push_toast(
                        format!("已将《{title}》标记为「{}」", status.label_zh()),
                        Some("已同步至 Bangumi 收藏".into()),
                        ToastSeverity::Success,
                    );
                }
            }
            AppAction::SelectDetailTab(tab) => {
                self.detail_tab = tab;
            }
            AppAction::SelectDetailEpisode(ep_id) => {
                self.selected_detail_episode_id = Some(ep_id);
            }
            AppAction::SetEpisodeStatus {
                subject_id,
                episode_id,
                status,
            } => {
                let updated = self.mutate_episode_status(subject_id, episode_id, status);
                if let Some((title, ep_num)) = updated {
                    self.services
                        .on_episode_status_updated(subject_id, episode_id, status);
                    self.push_toast(
                        format!(
                            "《{title}》第 {} 话 → {}",
                            format_ep(ep_num),
                            status.label_zh()
                        ),
                        Some("Bangumi 点格子状态已更新".into()),
                        ToastSeverity::Success,
                    );
                }
            }
            AppAction::QuickCheckInNext(subject_id) => {
                let next_ep = self.subject(subject_id).and_then(|s| {
                    s.episodes
                        .iter()
                        .find(|ep| {
                            ep.status != EpisodeStatus::Watched
                                && ep.status != EpisodeStatus::Unaired
                        })
                        .map(|ep| ep.id)
                });
                if let Some(episode_id) = next_ep {
                    self.dispatch(AppAction::SetEpisodeStatus {
                        subject_id,
                        episode_id,
                        status: EpisodeStatus::Watched,
                    });
                } else {
                    self.push_toast("已放送集数全部看过", None, ToastSeverity::Info);
                }
            }
            AppAction::PlayEpisode {
                subject_id,
                episode_id,
                source_id,
            } => {
                self.start_playback(subject_id, episode_id, source_id.as_deref());
            }
            AppAction::TogglePlayback => {
                self.playback.state = match self.playback.state {
                    PlaybackState::Playing => PlaybackState::Paused,
                    _ => PlaybackState::Playing,
                };
                self.services
                    .on_playback_set_playing(self.playback.state == PlaybackState::Playing);
            }
            AppAction::SeekPlayback(pos) => {
                let clamped = pos.clamp(0.0, self.playback.duration_secs.max(1.0));
                self.playback.position_secs = clamped;
                if self.playback.buffered_until_secs < clamped + 60.0 {
                    self.playback.buffered_until_secs =
                        (clamped + 180.0).min(self.playback.duration_secs);
                }
                self.services.on_playback_seek(clamped);
            }
            AppAction::SetVolume(vol) => {
                let clamped = vol.clamp(0.0, 1.0);
                self.playback.volume = clamped;
                self.settings.player.volume = clamped;
                self.playback.muted = clamped <= 0.001;
                self.services.on_playback_volume(clamped);
            }
            AppAction::ToggleMute => {
                self.playback.muted = !self.playback.muted;
                let effective = if self.playback.muted {
                    0.0
                } else {
                    self.playback.volume
                };
                self.services.on_playback_volume(effective);
            }
            AppAction::ToggleDanmaku => {
                self.playback.danmaku_enabled = !self.playback.danmaku_enabled;
                self.settings.player.danmaku_enabled = self.playback.danmaku_enabled;
            }
            AppAction::SetDanmakuOpacity(opacity) => {
                let clamped = opacity.clamp(0.15, 1.0);
                self.playback.danmaku_opacity = clamped;
                self.settings.player.danmaku_opacity = clamped;
            }
            AppAction::SendDanmaku(text) => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    let comment = DanmakuComment {
                        id: format!("dmk-user-{}", self.catalog.danmaku.len() + 1),
                        time_secs: self.playback.position_secs,
                        mode: DanmakuMode::Scroll,
                        color_rgb: 0xFF_FF_FF,
                        font_size: 25,
                        text: trimmed.to_owned(),
                        sender_hash: Some("local".into()),
                        source: "Anineko".into(),
                    };
                    self.services.on_danmaku_posted(
                        self.playback.subject_id,
                        self.playback.episode_id,
                        &comment,
                    );
                    self.catalog.danmaku.push(comment);
                    self.push_toast("弹幕已发送", Some(trimmed.to_owned()), ToastSeverity::Info);
                }
            }
            AppAction::SelectPlayerSideTab(tab) => {
                self.player_side_tab = tab;
            }
            AppAction::MarkCurrentEpisodeWatched => {
                let subject_id = self.playback.subject_id;
                let episode_id = self.playback.episode_id;
                self.dispatch(AppAction::SetEpisodeStatus {
                    subject_id,
                    episode_id,
                    status: EpisodeStatus::Watched,
                });
            }
            AppAction::PromoteActiveStreamToPermanent => {
                if let Some(id) = self.playback.download_id.clone() {
                    self.dispatch(AppAction::PromoteDownloadToPermanent(id));
                } else {
                    self.push_toast("当前播放已是本地永久媒体库文件", None, ToastSeverity::Info);
                }
            }
            AppAction::SelectDownload(id) => {
                if self.catalog.downloads.iter().any(|d| d.id == id) {
                    self.selected_download_id = Some(id);
                }
            }
            AppAction::SetDownloadFilter(filter) => {
                self.download_filter = filter;
                // Keep selection valid within filtered view when possible.
                let visible_ids: Vec<DownloadId> = self
                    .filtered_downloads()
                    .into_iter()
                    .map(|t| t.id.clone())
                    .collect();
                if let Some(selected) = &self.selected_download_id {
                    if !visible_ids.contains(selected) {
                        self.selected_download_id = visible_ids.into_iter().next();
                    }
                } else {
                    self.selected_download_id = visible_ids.into_iter().next();
                }
            }
            AppAction::SetDownloadSearch(query) => {
                self.download_search = query;
            }
            AppAction::SelectDownloadInspectorTab(tab) => {
                self.download_inspector_tab = tab;
            }
            AppAction::PauseDownload(id) => {
                if let Some(task) = self.catalog.downloads.iter_mut().find(|t| t.id == id) {
                    task.state = DownloadState::Paused;
                    task.download_bps = 0;
                    task.upload_bps = 0;
                    task.eta_secs = None;
                    let name = task.name.clone();
                    self.services.on_download_paused(&id);
                    self.push_toast("已暂停任务", Some(name), ToastSeverity::Info);
                }
            }
            AppAction::ResumeDownload(id) => {
                if let Some(task) = self.catalog.downloads.iter_mut().find(|t| t.id == id) {
                    let was_done = task.progress >= 0.999;
                    task.state = if was_done {
                        DownloadState::Seeding
                    } else {
                        DownloadState::Downloading
                    };
                    if !was_done && task.download_bps == 0 {
                        task.download_bps = 5_200_000;
                        task.upload_bps = 420_000;
                        let rem = task.total_bytes.saturating_sub(task.downloaded_bytes);
                        task.eta_secs = Some(rem / task.download_bps.max(1));
                    }
                    let name = task.name.clone();
                    self.services.on_download_resumed(&id);
                    self.push_toast("已恢复任务", Some(name), ToastSeverity::Success);
                }
            }
            AppAction::PauseAllDownloads => {
                self.services.on_pause_all_downloads();
                for task in &mut self.catalog.downloads {
                    if matches!(
                        task.state,
                        DownloadState::Downloading | DownloadState::Seeding
                    ) {
                        task.state = DownloadState::Paused;
                        task.download_bps = 0;
                        task.upload_bps = 0;
                        task.eta_secs = None;
                    }
                }
                self.push_toast("已暂停全部活跃任务", None, ToastSeverity::Info);
            }
            AppAction::ResumeAllDownloads => {
                self.services.on_resume_all_downloads();
                for task in &mut self.catalog.downloads {
                    if task.state == DownloadState::Paused {
                        let done = task.progress >= 0.999;
                        task.state = if done {
                            DownloadState::Seeding
                        } else {
                            DownloadState::Downloading
                        };
                        if !done {
                            task.download_bps = 4_800_000;
                            task.upload_bps = 350_000;
                        }
                    }
                }
                self.push_toast("已恢复全部已暂停任务", None, ToastSeverity::Success);
            }
            AppAction::RemoveDownload { id, delete_files } => {
                if let Some(pos) = self.catalog.downloads.iter().position(|t| t.id == id) {
                    let removed = self.catalog.downloads.remove(pos);
                    self.services.on_download_removed(&id, delete_files);
                    if self.selected_download_id.as_ref() == Some(&id) {
                        self.selected_download_id =
                            self.catalog.downloads.first().map(|t| t.id.clone());
                    }
                    self.push_toast("已移除下载任务", Some(removed.name), ToastSeverity::Info);
                }
            }
            AppAction::PromoteDownloadToPermanent(id) => {
                let mut promoted_entry = None;
                if let Some(task) = self.catalog.downloads.iter_mut().find(|t| t.id == id) {
                    task.intent = StorageIntent::PermanentLibrary;
                    if task.hardlink_target.is_none() {
                        let lib_root = Path::new(&self.settings.download.permanent_library_dir);
                        let series = task
                            .subject_id
                            .and_then(|sid| self.catalog.subjects.iter().find(|s| s.id == sid))
                            .map_or("Anime", BangumiSubject::display_title);
                        let path = format_jellyfin_episode_path(
                            lib_root,
                            series,
                            1,
                            task.episode_number.unwrap_or(1.0),
                            Some("LoliHouse"),
                            "mkv",
                        );
                        task.hardlink_target = Some(path.to_string_lossy().into_owned());
                    }
                    promoted_entry = Some((
                        task.name.clone(),
                        task.hardlink_target.clone().unwrap_or_default(),
                    ));
                }
                if let Some((name, target)) = promoted_entry {
                    self.services
                        .on_download_promoted(&id, StorageIntent::PermanentLibrary);
                    self.push_toast(
                        "已转为永久媒体库保留（NTFS 硬链接）",
                        Some(format!("{name} → {target}")),
                        ToastSeverity::Success,
                    );
                }
            }
            AppAction::SetFilePriority {
                id,
                file_index,
                priority,
            } => {
                if let Some(task) = self.catalog.downloads.iter_mut().find(|t| t.id == id)
                    && let Some(file) = task.files.iter_mut().find(|f| f.index == file_index)
                {
                    file.priority = priority;
                    self.services
                        .on_file_priority_changed(&id, file_index, priority);
                }
            }
            AppAction::SetSpeedLimitMode(mode) => {
                self.settings.download.speed_limit_mode = mode;
                self.services.on_speed_limit_changed(mode);
                let label = match mode {
                    SpeedLimitMode::Unlimited => "全速不限速",
                    SpeedLimitMode::Manual => "手动限速 (4 MB/s)",
                    SpeedLimitMode::Scheduled => "定时限速计划",
                };
                self.push_toast(format!("下载限速模式：{label}"), None, ToastSeverity::Info);
            }
            AppAction::EnqueueDownload(draft) => {
                self.enqueue_download(draft);
            }
            AppAction::BatchCacheUnwatched(subject_id) => {
                self.batch_cache_unwatched(subject_id);
            }
            AppAction::ClearStreamCache => {
                self.services.on_evict_stream_cache();
                let before = self.catalog.library.len();
                self.catalog
                    .library
                    .retain(|entry| entry.intent != StorageIntent::StreamCache);
                let removed = before.saturating_sub(self.catalog.library.len());
                self.push_toast(
                    format!("已清理 {removed} 项边下边播临时缓存"),
                    Some("永久媒体库硬链接文件不受影响".into()),
                    ToastSeverity::Success,
                );
            }
            AppAction::HardlinkDownload(id) => {
                if let Some(task) = self.catalog.downloads.iter().find(|d| d.id == id).cloned() {
                    let (title, season) = task
                        .subject_id
                        .and_then(|sid| self.subject(sid))
                        .map_or((task.name.clone(), 1), |s| {
                            (s.display_title().to_owned(), s.season_number.max(1))
                        });
                    self.services.on_hardlink_to_library(
                        &id,
                        0,
                        &title,
                        season,
                        task.episode_number.unwrap_or(1.0),
                        Some("LoliHouse"),
                    );
                    self.push_toast(
                        "已触发 Windows NTFS 硬链接归档",
                        Some(title),
                        ToastSeverity::Success,
                    );
                }
            }
            AppAction::ConnectBangumiToken {
                access_token,
                username,
            } => {
                if let Some(account) = self
                    .services
                    .on_bangumi_connect(&access_token, username.as_deref())
                {
                    self.settings.bangumi = account;
                    self.push_toast("已连接 Bangumi 账号", None, ToastSeverity::Success);
                } else {
                    self.settings.bangumi.connected = true;
                    if username.is_some() {
                        self.settings.bangumi.username = username;
                    }
                    self.push_toast("Bangumi 令牌已配置", None, ToastSeverity::Info);
                }
            }
            AppAction::DisconnectBangumi => {
                self.services.on_bangumi_disconnect();
                self.settings.bangumi = Default::default();
                self.push_toast("已断开 Bangumi 账号连接", None, ToastSeverity::Info);
            }
            AppAction::ToggleCommandPalette => {
                self.command_palette_open = !self.command_palette_open;
                if self.command_palette_open {
                    self.command_query.clear();
                    self.download_popover_open = false;
                }
            }
            AppAction::CloseCommandPalette => {
                self.command_palette_open = false;
            }
            AppAction::SetCommandQuery(q) => {
                self.command_query = q;
            }
            AppAction::ExecuteCommand(cmd_id) => {
                self.command_palette_open = false;
                self.execute_command(&cmd_id);
            }
            AppAction::OpenNewDownloadDialog(uri) => {
                self.new_download_dialog_open = true;
                self.download_popover_open = false;
                if let Some(u) = uri {
                    self.new_download_draft.uri = u;
                }
            }
            AppAction::CloseNewDownloadDialog => {
                self.new_download_dialog_open = false;
            }
            AppAction::ToggleDownloadPopover => {
                self.download_popover_open = !self.download_popover_open;
            }
            AppAction::DismissToast(id) => {
                self.toasts.retain(|t| t.id != id);
            }
            AppAction::SetTheme(theme) => {
                self.settings.theme = theme;
            }
            AppAction::SetWindowMaterial(material) => {
                self.settings.window_material = material;
            }
            AppAction::SetAutoHardlink(enabled) => {
                self.settings.download.auto_hardlink_on_complete = enabled;
            }
            AppAction::SetDx12ZeroCopy(enabled) => {
                self.settings.player.prefer_dx12_zero_copy = enabled;
                self.playback.backend = if enabled {
                    VideoBackendKind::Dx12ZeroCopy
                } else {
                    VideoBackendKind::CpuFallback
                };
            }
            AppAction::SetDhtEnabled(enabled) => {
                self.settings.download.enable_dht = enabled;
            }
            AppAction::SetStreamCacheQuota(gib) => {
                self.settings.download.stream_cache_quota_gib = gib.clamp(4, 200);
            }
            AppAction::SaveSettings => match save_settings(&self.paths, &self.settings) {
                Ok(()) => self.push_toast(
                    "设置已原子保存",
                    Some(self.paths.settings_file().to_string_lossy().into_owned()),
                    ToastSeverity::Success,
                ),
                Err(err) => {
                    self.push_toast("保存设置失败", Some(err.to_string()), ToastSeverity::Error)
                }
            },
            AppAction::ReloadSettings => match load_settings(&self.paths) {
                Ok(loaded) => {
                    self.settings = loaded;
                    self.push_toast("已重新载入本地设置", None, ToastSeverity::Info);
                }
                Err(err) => self.push_toast(
                    "读取本地设置失败",
                    Some(err.to_string()),
                    ToastSeverity::Error,
                ),
            },
        }
    }

    // -------------------------------------------------------------------------
    // Queries & Derived View Models
    // -------------------------------------------------------------------------

    #[must_use]
    pub fn subject(&self, subject_id: SubjectId) -> Option<&BangumiSubject> {
        self.catalog.subjects.iter().find(|s| s.id == subject_id)
    }

    fn subject_mut(&mut self, subject_id: SubjectId) -> Option<&mut BangumiSubject> {
        self.catalog
            .subjects
            .iter_mut()
            .find(|s| s.id == subject_id)
    }

    /// Top featured subjects for the full-bleed Home Hero spotlight.
    #[must_use]
    pub fn hero_subjects(&self) -> Vec<&BangumiSubject> {
        self.catalog.subjects.iter().take(4).collect()
    }

    /// Currently active Hero spotlight subject.
    #[must_use]
    pub fn active_hero(&self) -> &BangumiSubject {
        let heroes = self.hero_subjects();
        let idx = self.hero_index.min(heroes.len().saturating_sub(1));
        heroes[idx]
    }

    /// Subjects currently in the user's Bangumi "Watching" list for Continue Watching strip.
    #[must_use]
    pub fn continue_watching_subjects(&self) -> Vec<&BangumiSubject> {
        self.catalog
            .subjects
            .iter()
            .filter(|s| s.collection == Some(CollectionStatus::Watching))
            .collect()
    }

    /// Today's airing timeline entries (defaults to Friday in offline fixtures).
    #[must_use]
    pub fn today_airing_entries(&self) -> &[ScheduleEntry] {
        self.schedule_for_day(AirDay::Friday)
    }

    /// Broadcast schedule entries for a specific weekday.
    #[must_use]
    pub fn schedule_for_day(&self, day: AirDay) -> &[ScheduleEntry] {
        self.catalog
            .schedule
            .iter()
            .find(|d| d.day == day)
            .map_or(&[], |d| d.items.as_slice())
    }

    /// All distinct tags available for filtering the Home seasonal 2:3 poster wall.
    #[must_use]
    pub fn available_home_tags(&self) -> Vec<String> {
        let mut tags = Vec::new();
        for subject in &self.catalog.subjects {
            for tag in &subject.tags {
                if !tags.contains(tag) {
                    tags.push(tag.clone());
                }
            }
        }
        tags.truncate(7);
        tags
    }

    /// Seasonal subjects filtered by `home_selected_tag`.
    #[must_use]
    pub fn filtered_home_subjects(&self) -> Vec<&BangumiSubject> {
        match &self.home_selected_tag {
            None => self.catalog.subjects.iter().collect(),
            Some(tag) => self
                .catalog
                .subjects
                .iter()
                .filter(|s| s.tags.iter().any(|t| t == tag))
                .collect(),
        }
    }

    /// Subjects matching a specific Bangumi 5-state collection bucket.
    #[must_use]
    pub fn subjects_in_collection(&self, status: CollectionStatus) -> Vec<&BangumiSubject> {
        self.catalog
            .subjects
            .iter()
            .filter(|s| s.collection == Some(status))
            .collect()
    }

    /// Active detail subject (falls back to the first subject if not on `Route::Detail`).
    #[must_use]
    pub fn active_detail_subject(&self) -> &BangumiSubject {
        let id = match self.route {
            Route::Detail(id) => id,
            _ => self.catalog.subjects[0].id,
        };
        self.subject(id).unwrap_or(&self.catalog.subjects[0])
    }

    /// Selected episode inside the Anime Detail Hub.
    #[must_use]
    pub fn active_detail_episode(&self) -> Option<&EpisodeInfo> {
        let subject = self.active_detail_subject();
        self.selected_detail_episode_id
            .and_then(|id| subject.episodes.iter().find(|e| e.id == id))
            .or_else(|| subject.episodes.first())
    }

    /// Ranked media sources for a given subject & optional episode number.
    #[must_use]
    pub fn sources_for_episode(
        &self,
        _subject_id: SubjectId,
        episode_number: Option<f32>,
    ) -> Vec<&MediaSourceItem> {
        let mut items: Vec<&MediaSourceItem> = self
            .catalog
            .sources
            .iter()
            .filter(|src| {
                episode_number.is_none()
                    || src.episode.is_none()
                    || src
                        .episode
                        .is_some_and(|e| (e - episode_number.unwrap_or(e)).abs() < 0.05)
            })
            .collect();
        if items.is_empty() {
            items = self.catalog.sources.iter().collect();
        }
        items.sort_by_key(|a| std::cmp::Reverse(a.quality_score));
        items
    }

    /// Selected download task snapshot for the 4-tab Inspector.
    #[must_use]
    pub fn selected_download(&self) -> Option<&DownloadTaskSnapshot> {
        let id = self.selected_download_id.as_ref()?;
        self.catalog.downloads.iter().find(|d| &d.id == id)
    }

    /// Download tasks filtered by `download_filter` and `download_search`.
    #[must_use]
    pub fn filtered_downloads(&self) -> Vec<&DownloadTaskSnapshot> {
        let needle = self.download_search.trim().to_lowercase();
        self.catalog
            .downloads
            .iter()
            .filter(|task| self.download_filter.matches(task))
            .filter(|task| {
                needle.is_empty()
                    || task.name.to_lowercase().contains(&needle)
                    || task.save_dir.to_lowercase().contains(&needle)
            })
            .collect()
    }

    /// Count of tasks matching a given `DownloadFilter`.
    #[must_use]
    pub fn download_count(&self, filter: DownloadFilter) -> usize {
        self.catalog
            .downloads
            .iter()
            .filter(|t| filter.matches(t))
            .count()
    }

    /// Number of currently active (downloading / seeding) tasks.
    #[must_use]
    pub fn active_download_count(&self) -> usize {
        self.catalog
            .downloads
            .iter()
            .filter(|t| matches!(t.state, DownloadState::Downloading | DownloadState::Seeding))
            .count()
    }

    /// Aggregate global `(download_bps, upload_bps)` across all download tasks.
    #[must_use]
    pub fn global_transfer_rates(&self) -> (u64, u64) {
        self.catalog
            .downloads
            .iter()
            .fold((0, 0), |(dl, ul), task| {
                (
                    dl.saturating_add(task.download_bps),
                    ul.saturating_add(task.upload_bps),
                )
            })
    }

    /// Storage summary `(permanent_bytes, stream_cache_bytes)` for the Local Media Library.
    #[must_use]
    pub fn library_storage_usage(&self) -> (u64, u64) {
        self.catalog
            .library
            .iter()
            .fold((0, 0), |(perm, cache), e| match e.intent {
                StorageIntent::PermanentLibrary => (perm.saturating_add(e.size_bytes), cache),
                StorageIntent::StreamCache => (perm, cache.saturating_add(e.size_bytes)),
            })
    }

    /// Searches anime titles, navigation routes, and quick actions for `Ctrl+K` Command Palette.
    #[must_use]
    pub fn search_commands(&self, query: &str) -> Vec<CommandEntry> {
        let mut all = Vec::new();

        // 1. Anime subjects
        for subject in &self.catalog.subjects {
            all.push(CommandEntry {
                id: format!("subject:{}", subject.id),
                title: subject.display_title().to_owned(),
                subtitle: format!(
                    "{} · ★ {:.1} · {}/{} 话",
                    subject.name, subject.score, subject.watched_episodes, subject.total_episodes
                ),
                category: "番剧详情",
                shortcut: None,
                kind: CommandKind::Anime,
            });
        }

        // 2. Views / Routes
        let routes = [
            (
                "route:home",
                "前往 首页推荐",
                "Hero 焦点、继续追番、今日放送与海报墙",
                Some("Alt+1"),
            ),
            (
                "route:tracking",
                "前往 我的追番",
                "Bangumi 五态收藏、点格子热力图与清单",
                Some("Alt+2"),
            ),
            (
                "route:discover",
                "前往 放送表",
                "周一至周日新番更新与高分发现",
                Some("Alt+3"),
            ),
            (
                "route:player",
                "前往 正在播放",
                "边下边播影院视口与多源弹幕",
                Some("Alt+4"),
            ),
            (
                "route:downloads",
                "前往 下载管理中心",
                "纯 Rust librqbit 任务表与 Piece Map",
                Some("Alt+5"),
            ),
            (
                "route:library",
                "前往 本地媒体库",
                "NTFS 硬链接归档与流缓存 LRU 配额",
                Some("Alt+6"),
            ),
            (
                "route:settings",
                "前往 设置",
                "Windows Mica 材质、Bangumi 与引擎配置",
                Some("Ctrl+,"),
            ),
        ];
        for (id, title, sub, shortcut) in routes {
            all.push(CommandEntry {
                id: id.into(),
                title: title.into(),
                subtitle: sub.into(),
                category: "页面跳转",
                shortcut,
                kind: CommandKind::Route,
            });
        }

        // 3. Quick actions
        let actions = [
            (
                "action:new_download",
                "新建下载任务",
                "粘贴磁力链 / HTTP / HLS 并预解析",
                Some("Ctrl+N"),
            ),
            (
                "action:pause_all",
                "暂停全部下载任务",
                "立即暂停所有活跃 BT/HTTP 任务",
                None,
            ),
            (
                "action:resume_all",
                "恢复全部下载任务",
                "恢复所有已暂停的下载队列",
                None,
            ),
            (
                "action:toggle_theme",
                "切换深色 / 浅色主题",
                "立即切换 NanaUI 主题外观",
                Some("Ctrl+T"),
            ),
            (
                "action:mark_watched",
                "标记当前播放话为已看过",
                "同步 Bangumi 点格子进度",
                None,
            ),
        ];
        for (id, title, sub, shortcut) in actions {
            all.push(CommandEntry {
                id: id.into(),
                title: title.into(),
                subtitle: sub.into(),
                category: "快捷命令",
                shortcut,
                kind: CommandKind::Action,
            });
        }

        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return all;
        }
        all.into_iter()
            .filter(|item| {
                item.title.to_lowercase().contains(&needle)
                    || item.subtitle.to_lowercase().contains(&needle)
                    || item.category.to_lowercase().contains(&needle)
            })
            .collect()
    }

    /// Returns danmaku comments visible near the current playback timestamp (for overlay rendering).
    #[must_use]
    pub fn visible_danmaku(&self) -> Vec<&DanmakuComment> {
        if !self.playback.danmaku_enabled {
            return Vec::new();
        }
        let now = self.playback.position_secs;
        let near: Vec<&DanmakuComment> = self
            .catalog
            .danmaku
            .iter()
            .filter(|c| (c.time_secs - now).abs() <= 20.0)
            .collect();
        if near.is_empty() {
            self.catalog.danmaku.iter().take(5).collect()
        } else {
            near
        }
    }

    // -------------------------------------------------------------------------
    // Internal Mutation Helpers
    // -------------------------------------------------------------------------

    fn mutate_episode_status(
        &mut self,
        subject_id: SubjectId,
        episode_id: u64,
        status: EpisodeStatus,
    ) -> Option<(String, f32)> {
        let subject = self.subject_mut(subject_id)?;
        let ep = subject.episodes.iter_mut().find(|e| e.id == episode_id)?;
        ep.status = status;
        let ep_num = ep.number;
        subject.watched_episodes = subject
            .episodes
            .iter()
            .filter(|e| e.status == EpisodeStatus::Watched)
            .count() as u32;
        if subject.total_episodes > 0 && subject.watched_episodes >= subject.total_episodes {
            subject.collection = Some(CollectionStatus::Done);
        } else if subject.watched_episodes > 0 && subject.collection == Some(CollectionStatus::Wish)
        {
            subject.collection = Some(CollectionStatus::Watching);
        }
        Some((subject.display_title().to_owned(), ep_num))
    }

    fn start_playback(
        &mut self,
        subject_id: SubjectId,
        episode_id: Option<u64>,
        source_id: Option<&str>,
    ) {
        let Some(subject) = self.subject(subject_id).cloned() else {
            return;
        };
        let target_ep = episode_id
            .and_then(|eid| subject.episodes.iter().find(|e| e.id == eid).cloned())
            .or_else(|| {
                subject
                    .episodes
                    .iter()
                    .find(|e| {
                        matches!(
                            e.status,
                            EpisodeStatus::Cached
                                | EpisodeStatus::Downloading
                                | EpisodeStatus::Unwatched
                        )
                    })
                    .cloned()
            })
            .or_else(|| subject.episodes.first().cloned());

        let (ep_id, ep_num, ep_title, resume_pos) = match target_ep {
            Some(ep) => (
                ep.id,
                ep.number,
                ep.display_title().to_owned(),
                ep.resume_position_secs.unwrap_or(142.0),
            ),
            None => (subject_id * 100 + 1, 1.0, "第 1 话".into(), 0.0),
        };

        let source = source_id
            .and_then(|sid| self.catalog.sources.iter().find(|s| s.id == sid))
            .or_else(|| self.catalog.sources.first())
            .cloned();

        let (source_label, stream_uri) = match source {
            Some(src) => (
                format!(
                    "{} · {} {} · {}",
                    src.fansub_group.as_deref().unwrap_or(&src.provider),
                    src.resolution.as_deref().unwrap_or("1080p"),
                    src.video_codec.as_deref().unwrap_or("HEVC"),
                    src.provider
                ),
                src.uri,
            ),
            None => (
                "本地缓存 · 1080p HEVC".into(),
                format!("http://127.0.0.1:18920/stream/{subject_id}/{ep_id}"),
            ),
        };

        let matching_dl = self
            .catalog
            .downloads
            .iter()
            .find(|d| d.subject_id == Some(subject_id))
            .map(|d| d.id.clone());

        let effective_uri = matching_dl
            .as_ref()
            .and_then(|dl_id| self.services.on_start_streaming(dl_id, 0))
            .unwrap_or(stream_uri);

        self.playback = PlaybackSession {
            subject_id,
            episode_id: ep_id,
            episode_number: ep_num,
            episode_title: ep_title,
            source_label,
            stream_uri: effective_uri.clone(),
            download_id: matching_dl,
            state: PlaybackState::Playing,
            position_secs: resume_pos,
            duration_secs: 1440.0,
            buffered_until_secs: (resume_pos + 560.0).min(1440.0),
            buffer_speed_bps: 8_420_000,
            volume: self.settings.player.volume,
            muted: false,
            backend: if self.settings.player.prefer_dx12_zero_copy {
                VideoBackendKind::Dx12ZeroCopy
            } else {
                VideoBackendKind::CpuFallback
            },
            danmaku_enabled: self.settings.player.danmaku_enabled,
            danmaku_opacity: self.settings.player.danmaku_opacity,
        };
        self.route = Route::Player;
        self.services
            .on_playback_open(&effective_uri, subject_id, ep_id);
        if let Some(comments) = self.services.query_danmaku(&DanmakuMatchQuery {
            file_name: effective_uri.clone(),
            file_size_bytes: None,
            head_16mb_md5: None,
            subject_id: Some(subject_id),
            episode: Some(ep_num),
        }) && !comments.is_empty()
        {
            self.catalog.danmaku = comments;
        }
        self.push_toast(
            format!(
                "正在播放《{}》第 {} 话",
                subject.display_title(),
                format_ep(ep_num)
            ),
            Some("librqbit 顺序滑窗边下边播已就绪".into()),
            ToastSeverity::Info,
        );
    }

    fn enqueue_download(&mut self, draft: NewDownloadDraft) {
        let uri = draft.uri.trim();
        if uri.is_empty() {
            self.push_toast(
                "请输入磁力链接、HTTP 或 HLS 地址",
                None,
                ToastSeverity::Warning,
            );
            return;
        }
        let save_dir = match draft.intent {
            StorageIntent::StreamCache => self.settings.download.stream_cache_dir.clone(),
            StorageIntent::PermanentLibrary => self.settings.download.permanent_library_dir.clone(),
        };
        let req = AddDownloadRequest {
            uri: uri.to_owned(),
            save_dir: save_dir.clone().into(),
            intent: draft.intent,
            subject_id: draft.subject_id,
            episode_number: draft.episode_number.map(|n| n as f32),
            start_paused: draft.start_paused,
        };

        let snapshot = if let Some(live) = self.services.on_download_enqueued(&req) {
            live
        } else {
            self.next_task_seq += 1;
            let seq = self.next_task_seq;
            let backend = if uri.starts_with("magnet:") || uri.ends_with(".torrent") {
                DownloadBackendKind::Librqbit
            } else if uri.contains(".m3u8") {
                DownloadBackendKind::Hls
            } else {
                DownloadBackendKind::HttpSegmented
            };
            let title = if !draft.title_hint.trim().is_empty() {
                draft.title_hint.trim().to_owned()
            } else if let Some(sid) = draft.subject_id
                && let Some(sub) = self.subject(sid)
            {
                let ep = draft.episode_number.unwrap_or(1);
                format!(
                    "[LoliHouse] {} - {:02} [1080p HEVC]",
                    sub.display_title(),
                    ep
                )
            } else {
                format!("下载任务 #{seq}")
            };
            let hardlink_target = draft.subject_id.and_then(|sid| {
                let sub = self.subject(sid)?;
                Some(
                    format_jellyfin_episode_path(
                        Path::new(&self.settings.download.permanent_library_dir),
                        sub.display_title(),
                        sub.season_number,
                        draft.episode_number.unwrap_or(1) as f32,
                        Some("LoliHouse"),
                        "mkv",
                    )
                    .to_string_lossy()
                    .into_owned(),
                )
            });
            let state = if draft.start_paused {
                DownloadState::Paused
            } else {
                DownloadState::Downloading
            };
            let dl_bps = if draft.start_paused { 0 } else { 6_400_000 };
            let ul_bps = if draft.start_paused { 0 } else { 320_000 };
            DownloadTaskSnapshot {
                id: DownloadId::new(format!("dl-user-{seq}")),
                name: title.clone(),
                backend,
                intent: draft.intent,
                state,
                subject_id: draft.subject_id,
                episode_number: draft.episode_number.map(|n| n as f32),
                info_hash: (backend == DownloadBackendKind::Librqbit)
                    .then(|| format!("{seq:040x}")),
                source_uri: uri.to_owned(),
                save_dir,
                hardlink_target,
                total_bytes: 524_288_000,
                downloaded_bytes: 26_214_400,
                uploaded_bytes: 0,
                download_bps: dl_bps,
                upload_bps: ul_bps,
                progress: 0.05,
                eta_secs: (!draft.start_paused).then_some(78),
                ratio: 0.0,
                connected_peers: if draft.start_paused { 0 } else { 18 },
                connected_seeds: if draft.start_paused { 0 } else { 11 },
                total_pieces: 500,
                piece_length: 1_048_576,
                piece_states: vec![PieceState::Requested; 160],
                files: vec![DownloadFileEntry {
                    index: 0,
                    relative_path: format!("{title}.mkv"),
                    size_bytes: 524_288_000,
                    downloaded_bytes: 26_214_400,
                    priority: FilePriority::High,
                    is_video: true,
                    parsed_episode: draft.episode_number.map(|n| n as f32),
                }],
                trackers: Vec::new(),
                peers: Vec::new(),
                speed_history: Vec::new(),
                stream_url: None,
                error_message: None,
                created_at_unix: 1_760_900_000 + seq,
            }
        };

        let task_id = snapshot.id.clone();
        let task_name = snapshot.name.clone();
        self.catalog.downloads.insert(0, snapshot);
        self.selected_download_id = Some(task_id);
        self.new_download_dialog_open = false;
        self.new_download_draft.uri.clear();
        self.new_download_draft.title_hint.clear();
        self.push_toast(
            "已加入纯 Rust 下载队列",
            Some(task_name),
            ToastSeverity::Success,
        );
    }

    fn batch_cache_unwatched(&mut self, subject_id: SubjectId) {
        let Some(subject) = self.subject(subject_id).cloned() else {
            return;
        };
        let unwatched: Vec<EpisodeInfo> = subject
            .episodes
            .iter()
            .filter(|e| e.status == EpisodeStatus::Unwatched)
            .cloned()
            .collect();
        if unwatched.is_empty() {
            self.push_toast(
                format!("《{}》没有待缓存的未看集", subject.display_title()),
                None,
                ToastSeverity::Info,
            );
            return;
        }
        let count = unwatched.len();
        for ep in &unwatched {
            let ep_num = ep.number.round() as u32;
            self.enqueue_download(NewDownloadDraft {
                uri: format!("magnet:?xt=urn:btih:{:016x}{:024x}", subject.id, ep.id),
                title_hint: format!(
                    "[LoliHouse] {} - {:02} [1080p HEVC]",
                    subject.display_title(),
                    ep_num
                ),
                subject_id: Some(subject.id),
                episode_number: Some(ep_num),
                intent: StorageIntent::PermanentLibrary,
                start_paused: false,
            });
            let _ = self.mutate_episode_status(subject_id, ep.id, EpisodeStatus::Downloading);
        }
        self.push_toast(
            format!(
                "已为《{}》批量加入 {count} 集缓存任务",
                subject.display_title()
            ),
            Some("完成后将自动创建 Windows NTFS 硬链接".into()),
            ToastSeverity::Success,
        );
    }

    fn execute_command(&mut self, cmd_id: &str) {
        if let Some(id_str) = cmd_id.strip_prefix("subject:")
            && let Ok(subject_id) = id_str.parse::<SubjectId>()
        {
            self.dispatch(AppAction::Navigate(Route::Detail(subject_id)));
            return;
        }
        match cmd_id {
            "route:home" => self.dispatch(AppAction::Navigate(Route::Home)),
            "route:tracking" => self.dispatch(AppAction::Navigate(Route::Tracking)),
            "route:discover" => self.dispatch(AppAction::Navigate(Route::Discover)),
            "route:player" => self.dispatch(AppAction::Navigate(Route::Player)),
            "route:downloads" => self.dispatch(AppAction::Navigate(Route::Downloads)),
            "route:library" => self.dispatch(AppAction::Navigate(Route::Library)),
            "route:settings" => self.dispatch(AppAction::Navigate(Route::Settings)),
            "action:new_download" => self.dispatch(AppAction::OpenNewDownloadDialog(None)),
            "action:pause_all" => self.dispatch(AppAction::PauseAllDownloads),
            "action:resume_all" => self.dispatch(AppAction::ResumeAllDownloads),
            "action:toggle_theme" => {
                let next = match self.settings.theme {
                    ThemePreference::Light => ThemePreference::Dark,
                    ThemePreference::Dark | ThemePreference::System => ThemePreference::Light,
                };
                self.dispatch(AppAction::SetTheme(next));
            }
            "action:mark_watched" => self.dispatch(AppAction::MarkCurrentEpisodeWatched),
            _ => {}
        }
    }

    /// Appends a transient toast notification (retaining the latest 6 entries).
    pub fn push_toast(
        &mut self,
        title: impl Into<String>,
        detail: Option<String>,
        severity: ToastSeverity,
    ) {
        let id = self.next_toast_id;
        self.next_toast_id += 1;
        self.toasts.push(ToastMessage {
            id,
            title: title.into(),
            detail,
            severity,
        });
        if self.toasts.len() > 6 {
            let overflow = self.toasts.len() - 6;
            self.toasts.drain(0..overflow);
        }
    }
}

// -----------------------------------------------------------------------------
// Formatting Helpers (shared between app logic & NanaUI desktop views)
// -----------------------------------------------------------------------------

#[must_use]
pub fn format_ep(ep: f32) -> String {
    if (ep - ep.round()).abs() < 0.01 {
        format!("{}", ep.round() as u32)
    } else {
        format!("{ep:.1}")
    }
}

#[must_use]
pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.0} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

#[must_use]
pub fn format_speed(bps: u64) -> String {
    const MB: f64 = 1_000_000.0;
    const KB: f64 = 1_000.0;
    if bps == 0 {
        return "0 B/s".into();
    }
    let v = bps as f64;
    if v >= MB {
        format!("{:.1} MB/s", v / MB)
    } else if v >= KB {
        format!("{:.0} KB/s", v / KB)
    } else {
        format!("{bps} B/s")
    }
}

#[must_use]
pub fn format_eta(eta_secs: Option<u64>) -> String {
    match eta_secs {
        None => "—".into(),
        Some(0) => "已完成".into(),
        Some(secs) if secs < 60 => format!("{secs}s"),
        Some(secs) if secs < 3600 => format!("{}m {:02}s", secs / 60, secs % 60),
        Some(secs) => format!("{}h {:02}m", secs / 3600, (secs % 3600) / 60),
    }
}

#[must_use]
pub fn format_clock(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[must_use]
pub fn backend_short_label(kind: DownloadBackendKind) -> &'static str {
    match kind {
        DownloadBackendKind::Librqbit => "BT",
        DownloadBackendKind::HttpSegmented => "HTTP",
        DownloadBackendKind::Hls => "HLS",
        DownloadBackendKind::ExternalQbittorrent => "qB",
        DownloadBackendKind::ExternalAria2 => "aria2",
    }
}

#[must_use]
pub fn file_priority_label(priority: FilePriority) -> &'static str {
    match priority {
        FilePriority::Skip => "跳过",
        FilePriority::Low => "低",
        FilePriority::Normal => "正常",
        FilePriority::High => "高",
        FilePriority::StreamCritical => "边下边播高优",
    }
}

/// Formats an episode heading (`第 8 话 · 葬送的芙莉莲`) while stripping any redundant
/// leading `第 N 话` / `第 N 集` prefix that may arrive from external APIs.
#[must_use]
pub fn format_episode_heading(episode_number: f32, raw_title: &str) -> String {
    let ep_str = format_ep(episode_number);
    let cleaned = strip_leading_episode_prefix(raw_title);
    if cleaned.is_empty() {
        format!("第 {ep_str} 话")
    } else {
        format!("第 {ep_str} 话 · {cleaned}")
    }
}

fn strip_leading_episode_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(after_di) = trimmed.strip_prefix('第') {
        let rest = after_di.trim_start();
        let num_end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        if num_end > 0 {
            let after_num = rest[num_end..].trim_start();
            for suffix in ['话', '話', '集'] {
                if let Some(tail) = after_num.strip_prefix(suffix) {
                    return tail.trim_start_matches([' ', '·', '-', ':', '：']);
                }
            }
        }
    }
    trimmed
}

/// Shortens long Windows or POSIX paths into a crisp tail-preserving display string
/// (using forward slashes so single-line `PropertyGrid` cells never break at `C:\`).
#[must_use]
pub fn compact_display_path(path: &str, max_chars: usize) -> String {
    let normalized = path.trim().replace('\\', "/");
    if normalized.chars().count() <= max_chars {
        return normalized;
    }
    let parts: Vec<&str> = normalized.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() >= 2 {
        let tail2 = format!("…/{}/{}", parts[parts.len() - 2], parts[parts.len() - 1]);
        if tail2.chars().count() <= max_chars {
            return tail2;
        }
    }
    if let Some(last) = parts.last() {
        let tail1 = format!("…/{last}");
        if tail1.chars().count() <= max_chars {
            return tail1;
        }
    }
    let keep = max_chars.saturating_sub(1);
    let chars: Vec<char> = normalized.chars().collect();
    let start = chars.len().saturating_sub(keep);
    format!("…{}", chars[start..].iter().collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct CountingHooks {
        collection_updates: AtomicUsize,
        episode_updates: AtomicUsize,
        downloads_paused: AtomicUsize,
        downloads_promoted: AtomicUsize,
    }

    impl CountingHooks {
        fn new() -> Self {
            Self {
                collection_updates: AtomicUsize::new(0),
                episode_updates: AtomicUsize::new(0),
                downloads_paused: AtomicUsize::new(0),
                downloads_promoted: AtomicUsize::new(0),
            }
        }
    }

    impl AppServiceHooks for CountingHooks {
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
        fn on_download_paused(&self, _id: &DownloadId) {
            self.downloads_paused.fetch_add(1, Ordering::SeqCst);
        }
        fn on_download_promoted(&self, _id: &DownloadId, _target_intent: StorageIntent) {
            self.downloads_promoted.fetch_add(1, Ordering::SeqCst);
        }
    }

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
    fn routing_and_detail_selection_work() {
        let mut app = AninekoApp::default();
        assert_eq!(app.route, Route::Home);
        assert!(app.catalog.subjects.len() >= 8);

        app.dispatch(AppAction::Navigate(Route::Detail(400_602)));
        assert_eq!(app.route, Route::Detail(400_602));
        assert_eq!(app.active_detail_subject().id, 400_602);
        assert!(app.active_detail_episode().is_some());

        app.dispatch(AppAction::Navigate(Route::Downloads));
        assert_eq!(app.route, Route::Downloads);
        assert!(app.selected_download().is_some());
    }

    #[test]
    fn bangumi_collection_and_episode_check_in_mutations() {
        let hooks = Arc::new(CountingHooks::new());
        let mut app = AninekoApp::new(temp_app_paths("checkin"), hooks.clone());

        let frieren_before = app.subject(400_602).unwrap().watched_episodes;
        app.dispatch(AppAction::QuickCheckInNext(400_602));
        let frieren_after = app.subject(400_602).unwrap().watched_episodes;
        assert_eq!(frieren_after, frieren_before + 1);
        assert_eq!(hooks.episode_updates.load(Ordering::SeqCst), 1);

        app.dispatch(AppAction::SetSubjectCollection {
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
        app.dispatch(AppAction::SetDownloadFilter(DownloadFilter::StreamCache));
        assert_eq!(app.filtered_downloads().len(), 1);
        assert_eq!(app.filtered_downloads()[0].id, stream_id);

        app.dispatch(AppAction::PauseDownload(stream_id.clone()));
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

        app.dispatch(AppAction::ResumeDownload(stream_id.clone()));
        assert_eq!(
            app.catalog
                .downloads
                .iter()
                .find(|d| d.id == stream_id)
                .unwrap()
                .state,
            DownloadState::Downloading
        );

        app.dispatch(AppAction::PromoteDownloadToPermanent(stream_id.clone()));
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

        app.dispatch(AppAction::SetDownloadFilter(DownloadFilter::All));
        let count_before = app.catalog.downloads.len();
        app.dispatch(AppAction::EnqueueDownload(NewDownloadDraft {
            uri: "magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            title_hint: "[LoliHouse] 葬送的芙莉莲 - 10 [1080p]".into(),
            subject_id: Some(400_602),
            episode_number: Some(10),
            intent: StorageIntent::PermanentLibrary,
            start_paused: false,
        }));
        assert_eq!(app.catalog.downloads.len(), count_before + 1);
    }

    #[test]
    fn settings_atomic_persistence_round_trip() {
        let paths = temp_app_paths("persist");
        let mut app = AninekoApp::new(paths.clone(), Arc::new(NoopServiceHooks));
        app.dispatch(AppAction::SetTheme(ThemePreference::Light));
        app.dispatch(AppAction::SetWindowMaterial(
            WindowMaterialPreference::Acrylic,
        ));
        app.dispatch(AppAction::SetStreamCacheQuota(32));
        app.dispatch(AppAction::SaveSettings);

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

        let route_hits = app.search_commands("下载管理");
        assert!(route_hits.iter().any(|c| c.id == "route:downloads"));

        let action_hits = app.search_commands("暂停全部");
        assert!(action_hits.iter().any(|c| c.id == "action:pause_all"));

        app.dispatch(AppAction::ExecuteCommand("subject:395490".into()));
        assert_eq!(app.route, Route::Detail(395_490));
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

        let compact = compact_display_path(r"C:\Users\Demo\AppData\Local\Anineko\stream_cache", 28);
        assert_eq!(compact, "…/Anineko/stream_cache");
        assert!(!compact.ends_with(":\\"));
    }

    #[test]
    fn live_service_hooks_wires_all_five_backend_crates_end_to_end() {
        let paths = temp_app_paths("live-wiring");
        let settings = AppSettings::default();
        let hooks = LiveServiceHooks::start(LiveRuntimeConfig::offline_for_tests(
            paths.clone(),
            settings,
        ))
        .expect("start offline live runtime");

        let mut app = AninekoApp::new(paths.clone(), hooks.clone());

        // 1. Bangumi TrackerService: connect token, update collection & episode check-in.
        app.dispatch(AppAction::ConnectBangumiToken {
            access_token: "test-pat-123".into(),
            username: Some("sena".into()),
        });
        assert!(app.settings.bangumi.connected);
        assert!(hooks.tracker().is_authenticated());
        app.dispatch(AppAction::SetSubjectCollection {
            subject_id: 400_602,
            status: CollectionStatus::Watching,
        });
        app.dispatch(AppAction::QuickCheckInNext(400_602));

        // 2. SourceAggregator: query and rank sources via MockHlsAdapter.
        let found_sources = app.refresh_episode_sources(400_602, Some(8.0));
        assert!(found_sources > 0);
        assert!(!app.catalog.sources.is_empty());

        // 3. DownloadManager: poll snapshot & forward speed limit / pause / resume / evict commands.
        let dl_snap = hooks.downloads().latest_snapshot();
        assert!(dl_snap.stream_bridge_base_url.is_some());
        app.dispatch(AppAction::SetSpeedLimitMode(SpeedLimitMode::Manual));
        app.dispatch(AppAction::PauseAllDownloads);
        app.dispatch(AppAction::ResumeAllDownloads);
        app.dispatch(AppAction::ClearStreamCache);

        // 4. MediaPlayer + VideoFrameSlot + 5. DanmakuLayoutEngine: open playback, seek, send live comment, render frame.
        app.dispatch(AppAction::PlayEpisode {
            subject_id: 400_602,
            episode_id: Some(1_200_008),
            source_id: None,
        });
        app.dispatch(AppAction::SeekPlayback(12.0));
        app.dispatch(AppAction::SendDanmaku("实时弹幕测试！".into()));

        let slot = app.video_frame_slot().expect("live VideoFrameSlot exposed");
        let _ = app.tick_live_services();
        assert!(
            slot.generation() > 0,
            "live MediaPlayer must publish frames into VideoFrameSlot"
        );
        let positioned = app.positioned_danmaku();
        assert!(
            positioned.iter().any(|d| d.text == "实时弹幕测试！"),
            "live DanmakuLayoutEngine must emit user-posted live comment"
        );

        app.dispatch(AppAction::DisconnectBangumi);
        assert!(!app.settings.bangumi.connected);
        assert!(!hooks.tracker().is_authenticated());

        hooks.shutdown();
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }
}
