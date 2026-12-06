//! Application state machine, authentic Animeko 4-entry navigation model, unified Watch page
//! state, action dispatcher, command palette search, toast queue, live Bangumi hydration,
//! pluggable service hooks, and atomic settings persistence for Anineko.

pub mod library;
pub mod live;
pub mod persistence;
pub mod seed;
pub mod services;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anineko_core::storage::{load_json_versioned, save_json_atomic};
use anineko_core::{
    AirDay, Anime4kPreset, AppPaths, AppSettings, BangumiAccountConfig, BangumiSubject,
    CollectionStatus, DemoCatalog, DownloadBackendKind, DownloadFileEntry, DownloadId,
    DownloadState, DownloadTaskSnapshot, EpisodeInfo, EpisodeStatus, FilePriority, HdrPreference,
    LocalTrackingState, MediaSourceItem, PieceState, PlayerSettings, ProxyMode, ProxyProtocol,
    RssRuleAction, RssRuleKind, RssSeenEpisodeRecord, RssSubscriptionRule, RssSubscriptionStore,
    ScheduleDay, ScheduleEntry, SourceMemoryStore, SourceProtocol, SourceSubscriptionConfig,
    SpeedLimitMode, StorageError, StorageIntent, StreamingSourceConfig, SubjectImages,
    SubjectSourceMemory, SuperResolutionPreference, ThemePreference, WatchHistoryEntry,
    WindowMaterialPreference, default_streaming_sources, format_jellyfin_episode_path,
    normalize_home_sections, parse_anime_title, resolve_system_proxy_url,
};
use anineko_download::{AddDownloadRequest, DownloadManagerSnapshot, available_disk_space_bytes};
use anineko_media::{MediaChapter, MediaPlaybackHeaders, MediaTrack};
use anineko_source::{
    RssMatchDecision, SourcePreference, SourceQuery, parse_animeko_sources_json,
    score_source_item_with_memory,
};
use anineko_tracker::{
    SearchSort, SearchSubjectsRequest, extract_skip_segments_from_chapters, season_air_date_bounds,
    year_air_date_bounds,
};
use serde::{Deserialize, Serialize};

pub use anineko_core::{
    HdrPreference as CoreHdrPreference, HomeSectionConfig, HomeSectionKind, LocalEpisodeFile,
    LocalLibraryFilter, LocalLibraryGroup, LocalLibraryOrigin, LocalLibraryViewMode,
    LocalMediaItem, RECOMMENDED_ONLINE_SUBSCRIPTIONS, RecommendedSourceSubscription,
    SuperResolutionPreference as CoreSuperResolutionPreference,
};
pub use anineko_media::{PlaybackState, TrackKind, VideoBackendKind, VideoFrameSlot};
pub use anineko_tracker::{
    AnimeSubject, BangumiSort, SkipSegment, SkipSegmentKind, SkipSegmentSource,
};
pub use live::{LiveRuntimeConfig, LiveServiceHooks};
pub use persistence::{SETTINGS_SCHEMA_VERSION, load_settings, save_settings};
pub use seed::{ActivityDay, demo_activity_heatmap, rich_demo_catalog};
pub use services::{
    AppServiceHooks, BangumiAsyncEvent, CachedBangumiStartupState, DiscoverQueryRequest,
    DiscoverQueryResponse, DiscoverQueryTarget, DownloadAsyncEvent, LocalLibraryScanResult,
    NoopServiceHooks, PendingSystemNotification, ProxyTestResult, RssPollResult,
    SkipSegmentsResponse, SourcesQueryResponse, SubscriptionAsyncEvent,
};

const LOCAL_TRACKING_SCHEMA_VERSION: u32 = 1;
const WATCH_HISTORY_SCHEMA_VERSION: u32 = 1;
const RSS_STORE_SCHEMA_VERSION: u32 = 1;
const MAX_WATCH_HISTORY_ITEMS: usize = 200;
const MAX_RSS_SEEN_ITEMS: usize = 500;
pub const PLAYBACK_SPEED_PRESETS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

/// Strongly-typed Bangumi subject identifier.
pub type SubjectId = u64;

/// Top-level application routes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    /// Default landing screen: Seanime-style Home Dashboard & 我的追番.
    #[default]
    Tracking,
    /// Standalone 7-column weekly broadcast calendar (放送日历).
    Schedule,
    /// 找番 (Featured Spotlight + Seasonal + Index poster wall).
    Discover,
    /// Standalone Seanime-style anime detail page (Hero backdrop, metadata, episodes, sources).
    Detail(SubjectId),
    /// Pure cinema video player stage with floating overlay menus.
    Watch(SubjectId),
    /// 缓存 (Pro PC Download Manager, Piece Map, Speed Chart & Local NTFS Hardlink Library).
    Cache,
    /// 本地库 (KPI strip + Cached Anime + User-Added Local Folders & Direct Local Video Playback).
    Library,
    /// 设置 (Appearance, Windows material, Bangumi account, download engine, and player settings).
    Settings,
}

/// Legacy alias retained for compatibility.
pub type NavRoute = Route;

/// Authentication tab selected inside the Bangumi Account modal dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BangumiAuthMethod {
    /// Bangumi Personal Access Token (`https://next.bgm.tv/demo/access-token`, recommended).
    #[default]
    AccessToken,
    /// Browser OAuth2 Authorization Code flow with local loopback callback.
    OAuth2,
}

impl BangumiAuthMethod {
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::AccessToken => "访问令牌 (推荐)",
            Self::OAuth2 => "OAuth2 授权",
        }
    }
}

/// View density toggle on `我的追番`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackingViewMode {
    #[default]
    PosterGrid,
    TrackingRows,
}

/// Curated genre pills offered on `精选推荐 -> 题材探索` and `分类索引`.
pub const DISCOVER_GENRES: [&str; 8] = [
    "奇幻", "科幻", "日常", "恋爱", "治愈", "音乐", "搞笑", "悬疑",
];

/// Sub-tabs on `找番` (streaming-platform discovery modes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoverTab {
    /// 精选推荐 (curated streaming shelves: seasonal, same-type, genre, top-ranked).
    #[default]
    Featured,
    /// 按季度 (Year × Quarter seasonal archive).
    Seasonal,
    /// 每日放送 (Mon–Sun broadcast schedule).
    Schedule,
    /// 分类索引 (multi-faceted streaming filter catalog).
    Index,
}

impl DiscoverTab {
    #[must_use]
    pub const fn all() -> [Self; 3] {
        [Self::Featured, Self::Seasonal, Self::Index]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Featured => "精选推荐",
            Self::Seasonal => "按季度",
            Self::Schedule => "每日放送",
            Self::Index => "分类索引",
        }
    }
}

/// Year filter for `找番 -> 按季度` and `分类索引`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoverSeasonYear {
    #[default]
    All,
    Y2026,
    Y2025,
    Y2024,
    Y2023,
    Y2022,
    Earlier,
}

impl DiscoverSeasonYear {
    #[must_use]
    pub const fn all() -> [Self; 7] {
        [
            Self::All,
            Self::Y2026,
            Self::Y2025,
            Self::Y2024,
            Self::Y2023,
            Self::Y2022,
            Self::Earlier,
        ]
    }

    #[must_use]
    pub const fn seasonal_choices() -> [Self; 6] {
        [
            Self::Y2026,
            Self::Y2025,
            Self::Y2024,
            Self::Y2023,
            Self::Y2022,
            Self::Earlier,
        ]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Y2026 => "2026",
            Self::Y2025 => "2025",
            Self::Y2024 => "2024",
            Self::Y2023 => "2023",
            Self::Y2022 => "2022",
            Self::Earlier => "更早",
        }
    }

    #[must_use]
    pub const fn numeric_year(self) -> Option<u16> {
        match self {
            Self::Y2026 => Some(2026),
            Self::Y2025 => Some(2025),
            Self::Y2024 => Some(2024),
            Self::Y2023 => Some(2023),
            Self::Y2022 => Some(2022),
            Self::All | Self::Earlier => None,
        }
    }

    #[must_use]
    pub fn matches_air_date(self, air_date: &str) -> bool {
        if self == Self::All {
            return true;
        }
        let Some(year) = parse_air_year(air_date) else {
            return false;
        };
        match self {
            Self::All => true,
            Self::Y2026 => year == 2026,
            Self::Y2025 => year == 2025,
            Self::Y2024 => year == 2024,
            Self::Y2023 => year == 2023,
            Self::Y2022 => year == 2022,
            Self::Earlier => year <= 2021,
        }
    }
}

/// Broadcast quarter filter for `找番 -> 按季度` and `分类索引`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoverQuarter {
    #[default]
    All,
    Winter,
    Spring,
    Summer,
    Autumn,
}

impl DiscoverQuarter {
    #[must_use]
    pub const fn all() -> [Self; 5] {
        [
            Self::All,
            Self::Winter,
            Self::Spring,
            Self::Summer,
            Self::Autumn,
        ]
    }

    #[must_use]
    pub const fn seasonal_choices() -> [Self; 5] {
        [
            Self::Autumn,
            Self::Summer,
            Self::Spring,
            Self::Winter,
            Self::All,
        ]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Winter => "1月冬",
            Self::Spring => "4月春",
            Self::Summer => "7月夏",
            Self::Autumn => "10月秋",
        }
    }

    #[must_use]
    pub const fn seasonal_label_zh(self) -> &'static str {
        match self {
            Self::All => "全年",
            Self::Winter => "1月冬",
            Self::Spring => "4月春",
            Self::Summer => "7月夏",
            Self::Autumn => "10月秋",
        }
    }

    #[must_use]
    pub const fn short_zh(self) -> &'static str {
        match self {
            Self::All => "全年",
            Self::Winter => "冬",
            Self::Spring => "春",
            Self::Summer => "夏",
            Self::Autumn => "秋",
        }
    }

    #[must_use]
    pub const fn quarter_num(self) -> Option<u8> {
        match self {
            Self::Winter => Some(1),
            Self::Spring => Some(2),
            Self::Summer => Some(3),
            Self::Autumn => Some(4),
            Self::All => None,
        }
    }

    #[must_use]
    pub fn matches_air_date(self, air_date: &str) -> bool {
        if self == Self::All {
            return true;
        }
        let Some(month) = parse_air_month(air_date) else {
            return false;
        };
        match self {
            Self::All => true,
            Self::Winter => (1..=3).contains(&month),
            Self::Spring => (4..=6).contains(&month),
            Self::Summer => (7..=9).contains(&month),
            Self::Autumn => (10..=12).contains(&month),
        }
    }
}

/// Sort ordering for `找番 -> 按季度` & `分类索引`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoverSort {
    #[default]
    Recommended,
    Score,
    Rank,
    Newest,
}

impl DiscoverSort {
    #[must_use]
    pub const fn all() -> [Self; 4] {
        [Self::Recommended, Self::Score, Self::Rank, Self::Newest]
    }

    #[must_use]
    pub const fn seasonal_choices() -> [Self; 3] {
        [Self::Recommended, Self::Score, Self::Rank]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Recommended => "综合推荐",
            Self::Score => "最高评分",
            Self::Rank => "Bangumi 排名",
            Self::Newest => "最新开播",
        }
    }

    #[must_use]
    pub const fn seasonal_label_zh(self) -> &'static str {
        match self {
            Self::Recommended => "热度",
            Self::Score => "评分",
            Self::Rank => "排名",
            Self::Newest => "最新",
        }
    }

    #[must_use]
    pub const fn to_search_sort(self) -> SearchSort {
        match self {
            Self::Recommended | Self::Newest => SearchSort::Heat,
            Self::Score => SearchSort::Score,
            Self::Rank => SearchSort::Rank,
        }
    }
}

fn parse_air_year(air_date: &str) -> Option<u16> {
    air_date.trim().get(0..4)?.parse::<u16>().ok()
}

fn parse_air_month(air_date: &str) -> Option<u8> {
    air_date.trim().get(5..7)?.parse::<u8>().ok()
}

fn air_date_bounds_for_filter(year: DiscoverSeasonYear, quarter: DiscoverQuarter) -> Vec<String> {
    match (year, quarter.quarter_num()) {
        (DiscoverSeasonYear::Earlier, _) => vec!["<2022-01-01".to_owned()],
        (y, Some(q)) if y.numeric_year().is_some() => {
            season_air_date_bounds(y.numeric_year().unwrap_or(2026), q).unwrap_or_default()
        }
        (y, None) if y.numeric_year().is_some() => {
            year_air_date_bounds(y.numeric_year().unwrap_or(2026))
        }
        _ => Vec::new(),
    }
}

/// Right 2-tab panel on the unified Watch page (`Route::Watch`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchSideTab {
    #[default]
    Episodes,
    Sources,
}

impl WatchSideTab {
    #[must_use]
    pub const fn all() -> [Self; 2] {
        [Self::Episodes, Self::Sources]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Episodes => "选集",
            Self::Sources => "数据源",
        }
    }
}

/// Display mode for the `选集` panel on the unified Watch page (`Route::Watch`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpisodeDisplayMode {
    /// Compact single-line episode list with leading watch/download status icons.
    #[default]
    List,
    /// Compact 5-state pill episode number grid (`01..N`).
    Grid,
}

impl EpisodeDisplayMode {
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::List => "列表",
            Self::Grid => "格子",
        }
    }
}

/// Display mode for the episode section on the standalone Detail page (`Route::Detail`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailEpisodeMode {
    /// Seanime-style 3-column compact episode cards.
    #[default]
    Cards,
    /// Single-line episode list rows.
    List,
    /// Compact 5-state pill grid.
    Grid,
}

impl DetailEpisodeMode {
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Cards => "卡片",
            Self::List => "列表",
            Self::Grid => "格子",
        }
    }
}

/// Watch viewport presentation mode on `Route::Watch(_)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchViewportMode {
    /// Standard desktop Watch layout (sidebar + titlebar + cinema viewport + right episode panel).
    #[default]
    Normal,
    /// Full-bleed cinema viewport filling 100% of the app window without changing OS window state.
    PageFullscreen,
    /// Full-bleed cinema viewport paired with true OS borderless monitor fullscreen.
    MonitorFullscreen,
    /// Compact always-on-top floating 16:9 mini-player window (`480×270`).
    Pip,
}

impl WatchViewportMode {
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Normal => "标准视图",
            Self::PageFullscreen => "页面全屏",
            Self::MonitorFullscreen => "显示器全屏",
            Self::Pip => "画中画",
        }
    }

    #[must_use]
    pub const fn is_special(self) -> bool {
        !matches!(self, Self::Normal)
    }

    #[must_use]
    pub const fn is_fullscreen(self) -> bool {
        matches!(self, Self::PageFullscreen | Self::MonitorFullscreen)
    }

    #[must_use]
    pub const fn is_pip(self) -> bool {
        matches!(self, Self::Pip)
    }
}

/// Live hardware capability and active status telemetry for VSR super-resolution and Auto HDR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnhancementTelemetry {
    pub gpu_name: String,
    pub nvidia_gpu_detected: bool,
    pub vsr_supported: bool,
    pub display_hdr_supported: bool,
    pub display_max_luminance_nits: u32,
    pub vsr_active: bool,
    pub vsr_effective_label: String,
    pub hdr_active: bool,
    pub hdr_effective_label: String,
    pub fallback_reason: Option<String>,
}

impl EnhancementTelemetry {
    /// Builds deterministic default/offline enhancement telemetry reflecting `settings`.
    #[must_use]
    pub fn from_settings(settings: &PlayerSettings) -> Self {
        let quality = settings.vsr_quality.clamp(1, 4);
        let (vsr_active, vsr_effective_label) = match settings.super_resolution {
            SuperResolutionPreference::Off => (false, "VSR 关".to_owned()),
            SuperResolutionPreference::NvidiaVsr => (true, format!("RTX VSR L{quality}")),
            SuperResolutionPreference::QualityScaler => (true, "高质量缩放".to_owned()),
            SuperResolutionPreference::Anime4k => (
                true,
                format!("Anime4K {}", settings.anime4k_preset.label_zh()),
            ),
        };
        let (hdr_active, hdr_effective_label) = match settings.hdr_mode {
            HdrPreference::Auto => (true, "Auto HDR".to_owned()),
            HdrPreference::Passthrough => (true, "HDR 直通".to_owned()),
            HdrPreference::SdrToneMap => (true, "SDR 色调映射".to_owned()),
            HdrPreference::Off => (false, "HDR 关".to_owned()),
        };
        Self {
            gpu_name: "DX12 硬件渲染器".to_owned(),
            nvidia_gpu_detected: false,
            vsr_supported: false,
            display_hdr_supported: false,
            display_max_luminance_nits: 0,
            vsr_active,
            vsr_effective_label,
            hdr_active,
            hdr_effective_label,
            fallback_reason: None,
        }
    }

    /// Updates the requested VSR/HDR labels immediately while retaining probed GPU/display flags.
    pub fn sync_from_settings(&mut self, settings: &PlayerSettings) {
        let quality = settings.vsr_quality.clamp(1, 4);
        match settings.super_resolution {
            SuperResolutionPreference::Off => {
                self.vsr_active = false;
                self.vsr_effective_label = "VSR 关".to_owned();
                self.fallback_reason = None;
            }
            SuperResolutionPreference::NvidiaVsr => {
                if self.nvidia_gpu_detected && self.vsr_supported {
                    self.vsr_active = true;
                    self.vsr_effective_label = format!("RTX VSR L{quality}");
                    self.fallback_reason = None;
                } else if self.gpu_name != "DX12 硬件渲染器" {
                    self.vsr_active = false;
                    self.vsr_effective_label = "高质量回退".to_owned();
                    self.fallback_reason =
                        Some("当前显卡不支持 RTX VSR，已自动回退高质量缩放".to_owned());
                } else {
                    self.vsr_active = true;
                    self.vsr_effective_label = format!("RTX VSR L{quality}");
                    self.fallback_reason = None;
                }
            }
            SuperResolutionPreference::QualityScaler => {
                self.vsr_active = true;
                self.vsr_effective_label = "高质量缩放".to_owned();
                self.fallback_reason = None;
            }
            SuperResolutionPreference::Anime4k => {
                self.vsr_active = true;
                self.vsr_effective_label =
                    format!("Anime4K {}", settings.anime4k_preset.label_zh());
                self.fallback_reason = None;
            }
        }
        match settings.hdr_mode {
            HdrPreference::Auto => {
                self.hdr_active = true;
                self.hdr_effective_label = if self.display_hdr_supported {
                    "HDR 直通".to_owned()
                } else {
                    "Auto HDR".to_owned()
                };
            }
            HdrPreference::Passthrough => {
                self.hdr_active = self.display_hdr_supported || self.gpu_name == "DX12 硬件渲染器";
                self.hdr_effective_label = if self.hdr_active {
                    "HDR 直通".to_owned()
                } else {
                    "SDR 回退".to_owned()
                };
            }
            HdrPreference::SdrToneMap => {
                self.hdr_active = true;
                self.hdr_effective_label = "色调映射".to_owned();
            }
            HdrPreference::Off => {
                self.hdr_active = false;
                self.hdr_effective_label = "HDR 关".to_owned();
            }
        }
    }
}

/// Download & local library status tabs inside `缓存`.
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
    ArchivedLibrary,
    RssSubscriptions,
}

impl DownloadFilter {
    #[must_use]
    pub const fn all() -> [Self; 8] {
        [
            Self::All,
            Self::Downloading,
            Self::Seeding,
            Self::StreamCache,
            Self::Completed,
            Self::Paused,
            Self::ArchivedLibrary,
            Self::RssSubscriptions,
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
            Self::ArchivedLibrary => "已归档媒体库",
            Self::RssSubscriptions => "RSS 追新",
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
            Self::ArchivedLibrary => task.hardlink_target.is_some(),
            Self::RssSubscriptions => false,
        }
    }
}

/// Bottom 4-tab Inspector in `缓存`.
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

/// Payload fetched asynchronously from live Bangumi APIs for catalog hydration.
#[derive(Debug, Clone, Default)]
pub struct BangumiHydrationPayload {
    pub schedule: Vec<ScheduleDay>,
    pub calendar_subjects: Vec<BangumiSubject>,
    pub trending_subjects: Vec<BangumiSubject>,
    pub seasonal_subjects: Vec<BangumiSubject>,
    pub top_ranked_subjects: Vec<BangumiSubject>,
    pub genre_subjects: Vec<BangumiSubject>,
    pub detailed_subjects: Vec<BangumiSubject>,
}

impl BangumiHydrationPayload {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.schedule.is_empty()
            && self.calendar_subjects.is_empty()
            && self.trending_subjects.is_empty()
            && self.seasonal_subjects.is_empty()
            && self.top_ranked_subjects.is_empty()
            && self.genre_subjects.is_empty()
            && self.detailed_subjects.is_empty()
    }
}

/// Fetches live Bangumi calendar, trending subjects, seasonal anime, top-ranked masterpieces,
/// default genre showcase, and optional subject details through a bounded 3-worker pool.
#[must_use]
pub fn fetch_bangumi_hydration(
    services: &dyn AppServiceHooks,
    detail_ids: &[SubjectId],
) -> BangumiHydrationPayload {
    const HYDRATION_WORKERS: usize = 3;

    enum HydrationTask {
        Calendar,
        Trending,
        Season(usize, u16, u8, usize),
        TopRanked,
        Genre,
        Detail(SubjectId),
    }

    let mut queue = VecDeque::from([
        HydrationTask::Calendar,
        HydrationTask::Trending,
        HydrationTask::Season(0, 2026, 4, 20),
        HydrationTask::Season(1, 2026, 3, 15),
        HydrationTask::Season(2, 2026, 2, 15),
        HydrationTask::Season(3, 2026, 1, 15),
        HydrationTask::TopRanked,
        HydrationTask::Genre,
    ]);
    for &id in detail_ids {
        queue.push_back(HydrationTask::Detail(id));
    }

    let jobs = Mutex::new(queue);
    let calendar_res: Mutex<Option<(Vec<ScheduleDay>, Vec<BangumiSubject>)>> = Mutex::new(None);
    let trending_res: Mutex<Vec<BangumiSubject>> = Mutex::new(Vec::new());
    let seasonal_res: [Mutex<Vec<BangumiSubject>>; 4] = Default::default();
    let rank_res: Mutex<Vec<BangumiSubject>> = Mutex::new(Vec::new());
    let genre_res: Mutex<Vec<BangumiSubject>> = Mutex::new(Vec::new());
    let details_res: Mutex<Vec<BangumiSubject>> = Mutex::new(Vec::new());

    std::thread::scope(|s| {
        for _ in 0..HYDRATION_WORKERS {
            s.spawn(|| {
                loop {
                    let next = jobs.lock().ok().and_then(|mut q| q.pop_front());
                    let Some(task) = next else {
                        break;
                    };
                    match task {
                        HydrationTask::Calendar => {
                            if let Some(cal) = services.fetch_live_calendar()
                                && let Ok(mut guard) = calendar_res.lock()
                            {
                                *guard = Some(cal);
                            }
                        }
                        HydrationTask::Trending => {
                            if let Some(items) = services.fetch_live_trending(25)
                                && let Ok(mut guard) = trending_res.lock()
                            {
                                *guard = items;
                            }
                        }
                        HydrationTask::Season(slot, year, quarter, limit) => {
                            if let Some(items) =
                                services.fetch_live_season(year, quarter, BangumiSort::Heat, limit)
                                && let Ok(mut guard) = seasonal_res[slot].lock()
                            {
                                *guard = items;
                            }
                        }
                        HydrationTask::TopRanked => {
                            let req = SearchSubjectsRequest::anime("").with_sort(BangumiSort::Rank);
                            if let Some(items) = services.search_bangumi_request(&req, 20)
                                && let Ok(mut guard) = rank_res.lock()
                            {
                                *guard = items;
                            }
                        }
                        HydrationTask::Genre => {
                            let req = SearchSubjectsRequest::anime("")
                                .with_sort(BangumiSort::Heat)
                                .with_tag("奇幻");
                            if let Some(items) = services.search_bangumi_request(&req, 15)
                                && let Ok(mut guard) = genre_res.lock()
                            {
                                *guard = items;
                            }
                        }
                        HydrationTask::Detail(id) => {
                            if let Some(sub) = services.fetch_subject_detail(id)
                                && let Ok(mut guard) = details_res.lock()
                            {
                                guard.push(sub);
                            }
                        }
                    }
                }
            });
        }
    });

    let (schedule, calendar_subjects) = calendar_res
        .into_inner()
        .ok()
        .flatten()
        .unwrap_or_else(|| (Vec::new(), Vec::new()));
    let trending_subjects = trending_res.into_inner().unwrap_or_default();
    let mut seasonal_subjects = Vec::new();
    for slot in seasonal_res {
        seasonal_subjects.extend(slot.into_inner().unwrap_or_default());
    }
    let top_ranked_subjects = rank_res.into_inner().unwrap_or_default();
    let genre_subjects = genre_res.into_inner().unwrap_or_default();
    let detailed_subjects = details_res.into_inner().unwrap_or_default();

    BangumiHydrationPayload {
        schedule,
        calendar_subjects,
        trending_subjects,
        seasonal_subjects,
        top_ranked_subjects,
        genre_subjects,
        detailed_subjects,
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
            subject_id: None,
            episode_number: None,
            intent: StorageIntent::PermanentLibrary,
            start_paused: false,
        }
    }
}

/// Active playback session state rendered inside the unified Watch page (`Route::Watch`).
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
    pub speed: f64,
    pub tracks: Vec<MediaTrack>,
    pub active_audio_track: Option<i64>,
    pub active_subtitle_track: Option<i64>,
    pub chapters: Vec<MediaChapter>,
    pub aniskip_segments: Vec<SkipSegment>,
    pub skip_segments: Vec<SkipSegment>,
    pub active_skip_segment: Option<SkipSegment>,
    pub auto_skipped_keys: HashSet<String>,
    pub auto_marked_current_ep: bool,
    pub auto_next_countdown_secs: Option<f32>,
    pub last_resume_saved_at_secs: f64,
    pub backend: VideoBackendKind,
    pub enhancement: EnhancementTelemetry,
}

/// Active compact overlay popover opened from the Watch transport bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WatchOverlayPanel {
    #[default]
    None,
    Episodes,
    Sources,
    Speed,
    Tracks,
    Enhancement,
}

/// Resumable episode entry surfaced in the Home Dashboard's `继续观看` row.
#[derive(Debug, Clone, PartialEq)]
pub struct ContinueWatchingItem {
    pub subject_id: SubjectId,
    pub title: String,
    pub episode_id: u64,
    pub episode_number: f32,
    pub episode_title: String,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub progress_ratio: f32,
    pub source_label: String,
}

/// 6-column KPI summary displayed at the top of `本地库`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LibraryKpiSummary {
    pub total_bytes: u64,
    pub file_count: usize,
    pub anime_count: usize,
    pub cached_count: usize,
    pub user_added_count: usize,
    pub watched_dirs_count: usize,
}

/// Summary of unauthenticated local tracking progress available to merge after Bangumi login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalBangumiMergeSummary {
    pub collection_count: usize,
    pub watched_episode_count: usize,
}

/// Alias matching UI view-model terminology for active playback + enhancement telemetry.
pub type PlaybackViewState = PlaybackSession;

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

/// Active tab inside the Settings streaming source configuration dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceDialogTab {
    #[default]
    AnimekoSubscription,
    RuleJson,
    CustomServer,
}

impl SourceDialogTab {
    #[must_use]
    pub const fn all() -> [Self; 3] {
        [
            Self::AnimekoSubscription,
            Self::RuleJson,
            Self::CustomServer,
        ]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::AnimekoSubscription => "Animeko 订阅",
            Self::RuleJson => "规则 JSON",
            Self::CustomServer => "自建库 / API",
        }
    }
}

/// Protocol filter chips in the Watch / Detail `数据源` panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchSourceProtocolFilter {
    Online,
    BitTorrent,
    Http,
    Hls,
}

/// Target queued for the delete confirmation dialog in `缓存`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteConfirmTarget {
    Download {
        id: DownloadId,
        name: String,
        intent: StorageIntent,
        save_dir: String,
    },
    ArchivedFile {
        title: String,
        file_path: String,
        intent: StorageIntent,
    },
}

/// All user and system actions dispatched through [`AninekoApp::dispatch`].
#[derive(Debug, Clone, PartialEq)]
pub enum AppAction {
    // Navigation & Seanime Layout Shell
    Navigate(Route),
    GoBack,
    OpenAnimeDetail(SubjectId),
    ToggleSidebarExpanded,
    OpenHomeLayoutDialog,
    CloseHomeLayoutDialog,
    ToggleHomeSection(HomeSectionKind),
    MoveHomeSection {
        kind: HomeSectionKind,
        delta: i32,
    },
    ReorderHomeSection {
        kind: HomeSectionKind,
        before: Option<HomeSectionKind>,
    },
    ResetHomeSections,
    SetHeroCarouselIndex(usize),
    SetDiscoverHeroIndex(usize),
    SetScheduleWatchingOnly(bool),

    // 找番 (Discover: Featured / Seasonal / Schedule / Index)
    SetDiscoverTab(DiscoverTab),
    SelectScheduleDay(AirDay),
    SearchBangumi(String),
    SetDiscoverSeasonYear(DiscoverSeasonYear),
    SetDiscoverQuarter(DiscoverQuarter),
    SelectFeaturedSeason {
        year: DiscoverSeasonYear,
        quarter: DiscoverQuarter,
    },
    BrowseDiscoverSeason {
        year: DiscoverSeasonYear,
        quarter: DiscoverQuarter,
    },
    SetFeaturedGenre(String),
    BrowseDiscoverGenre(String),
    BrowseDiscoverTopRanked,
    SetDiscoverGenre(Option<String>),
    SetDiscoverIndexYear(DiscoverSeasonYear),
    SetDiscoverIndexQuarter(DiscoverQuarter),
    SetDiscoverSort(DiscoverSort),

    // 我的追番 (Tracking)
    SetCollectionTab(CollectionStatus),
    OpenTrackingHistoryTab,
    SetTrackingViewMode(TrackingViewMode),
    SetSubjectCollection {
        subject_id: SubjectId,
        status: CollectionStatus,
    },
    SetEpisodeStatus {
        subject_id: SubjectId,
        episode_id: u64,
        status: EpisodeStatus,
    },
    QuickCheckInNext(SubjectId),
    ResumeWatchHistory(String),
    RemoveWatchHistoryEntry(String),
    ClearWatchHistory,
    ConfirmMergeLocalToBangumi,
    DismissLocalBangumiMerge,

    // Unified Watch Page
    PlayEpisode {
        subject_id: SubjectId,
        episode_id: Option<u64>,
        source_id: Option<String>,
    },
    TogglePlayback,
    SetPlaybackPlaying(bool),
    StopPlayback,
    SeekPlayback(f64),
    SeekRelative(f64),
    SetVolume(f32),
    AdjustVolume(f32),
    ToggleMute,
    SetPlaybackSpeed(f64),
    CyclePlaybackSpeed(isize),
    SelectAudioTrack(Option<i64>),
    SelectSubtitleTrack(Option<i64>),
    CycleAudioTrack,
    CycleSubtitleTrack,
    AddExternalSubtitle(String),
    ToggleWatchOverlayPanel(WatchOverlayPanel),
    CloseWatchOverlayPanel,
    CancelAutoNext,
    TriggerAutoNextNow,
    PlayNextEpisode,
    PlayPreviousEpisode,
    SelectWatchSideTab(WatchSideTab),
    SetEpisodeDisplayMode(EpisodeDisplayMode),
    SetDetailEpisodeMode(DetailEpisodeMode),
    SetWatchViewportMode(WatchViewportMode),
    TogglePageFullscreen,
    ToggleMonitorFullscreen,
    TogglePip,
    ExitSpecialViewportMode,
    ClosePipAndPause,
    SetWatchStageHovered(bool),
    MarkCurrentEpisodeWatched,
    PromoteActiveStreamToPermanent,
    CacheSingleEpisode {
        subject_id: SubjectId,
        episode_id: u64,
    },

    // 缓存 (Pro PC Download Manager & Local Media Library)
    SelectDownload(DownloadId),
    SetDownloadFilter(DownloadFilter),
    SetDownloadSearch(String),
    SelectDownloadInspectorTab(DownloadInspectorTab),
    ToggleCacheInspector,
    PauseDownload(DownloadId),
    ResumeDownload(DownloadId),
    PauseAllDownloads,
    ResumeAllDownloads,
    RemoveDownload {
        id: DownloadId,
        delete_files: bool,
    },
    PlayDownloadTask(DownloadId),
    OpenDeleteDownloadDialog(DownloadId),
    OpenDeleteLibraryEntryDialog(String),
    SetDeleteConfirmRemoveFiles(bool),
    CloseDeleteConfirmDialog,
    ConfirmDeleteDialog,
    RemoveLibraryEntry {
        file_path: String,
        delete_file: bool,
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
    ClearStreamCache,
    HardlinkDownload(DownloadId),
    SetSequentialDownload(bool),

    // 本地库 (Local Library: Cached Anime + User-Added Local Folders)
    SetLibraryFilter(LocalLibraryFilter),
    SetLibraryViewMode(LocalLibraryViewMode),
    OpenAddLibraryDialog,
    CloseAddLibraryDialog,
    AddUserLibraryPath(String),
    RemoveUserLibraryPath(String),
    RescanLocalLibrary,
    PlayLocalFile {
        subject_id: Option<SubjectId>,
        title: String,
        episode_number: f32,
        path: String,
    },

    // Bangumi Account
    OpenBangumiAccountDialog,
    CloseBangumiAccountDialog,
    SetBangumiAuthMethod(BangumiAuthMethod),
    SetBangumiTokenInput(String),
    SetBangumiOAuthClientId(String),
    SetBangumiOAuthClientSecret(String),
    SubmitBangumiTokenLogin,
    StartBangumiOAuthLogin,
    CancelBangumiOAuthLogin,
    SyncBangumiCollections,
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
    DismissToast(u64),

    // Streaming Sources & Animeko Subscriptions
    OpenSourceDialog(SourceDialogTab),
    CloseSourceDialog,
    SetSourceDialogTab(SourceDialogTab),
    ToggleStreamingSource {
        id: String,
        enabled: bool,
    },
    RemoveStreamingSource(String),
    UpsertStreamingSource(StreamingSourceConfig),
    ResetDefaultStreamingSources,
    ImportSourcesFromJson(String),
    AddSourceSubscription {
        name: String,
        url: String,
    },
    ToggleSourceSubscription {
        id: String,
        enabled: bool,
    },
    RefreshSourceSubscription(String),
    RefreshAllSourceSubscriptions,
    RemoveSourceSubscription(String),

    // Settings & Persistence
    SetTheme(ThemePreference),
    SetColorfulDomains(bool),
    SetWindowMaterial(WindowMaterialPreference),
    SetAutoHardlink(bool),
    SetDx12ZeroCopy(bool),
    SetSuperResolution(SuperResolutionPreference),
    SetVsrQuality(u8),
    SetAnime4kPreset(Anime4kPreset),
    SetHdrMode(HdrPreference),
    CycleSuperResolution,
    CycleHdrMode,
    SetDefaultPlaybackSpeed(f64),
    SetAutoPlayNext(bool),
    SetAutoMarkWatched(bool),
    SetAutoMarkThreshold(f32),
    SetProxyMode(ProxyMode),
    SetProxyProtocol(ProxyProtocol),
    SetProxyHost(String),
    SetProxyPort(String),
    SetProxyUsername(String),
    SetProxyPassword(String),
    SetProxyBtSocks5(bool),
    TestProxyConnectivity,
    SetDhtEnabled(bool),
    SetStreamCacheQuota(u32),
    SetStreamCacheDir(String),
    SetPermanentLibraryDir(String),
    ResetDownloadDirsToDefault,
    SaveSettings,
    ReloadSettings,

    // RSS Auto-Follow Subscriptions
    QuickFollowCurrentAnimeRss,
    OpenRssRuleDialog(Option<String>),
    CloseRssRuleDialog,
    SaveRssRule(Box<RssSubscriptionRule>),
    DeleteRssRule(String),
    ToggleRssRuleEnabled(String),
    TriggerRssCheckNow,
    SetRssPollIntervalMins(u32),
    SetRssWindowsNotifications(bool),

    // Source Memory, Filters & Preferences
    SetWatchSourceSearchQuery(String),
    TriggerWatchSourceCustomSearch,
    SaveWatchSourceAlias,
    SetWatchSourceProtocolFilter(Option<WatchSourceProtocolFilter>),
    SetWatchSourceResolutionFilter(Option<String>),
    SetWatchSourceSubtitleFilter(Option<String>),
    SetWatchSourceFansubFilter(Option<String>),
    ClearWatchSourceFilters,
    SetPreferredFansubGroups(String),
    SetPreferredSubtitleLangs(String),

    // 3-Tier Skip OP/ED
    SkipOpEd,
    SetAutoSkipOpEd(bool),
    SetFixedSkipSecs(u32),

    // Progressive View Pagination / Expansion
    LoadMoreTracking,
    LoadMoreDetailEpisodes,
    ToggleSettingsShowAllSources,
}

/// Granular change flags returned by [`AninekoApp::tick_live_services_detailed`].
///
/// Enables the desktop shell to update playback progress in-place with zero page
/// remounts when only `playback_time_only` changed on `Route::Watch(_)`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TickChanges {
    /// Only playback position / duration / buffered runway advanced (no structural Watch change).
    pub playback_time_only: bool,
    /// Playback state, backend, stream URI, or VSR/HDR enhancement telemetry changed.
    pub playback_structural: bool,
    /// Download task snapshots or DHT node count changed.
    pub downloads_changed: bool,
    /// Asynchronous Bangumi Discover query responses arrived.
    pub discover_changed: bool,
    /// Asynchronous Bangumi account auth, collection sync, or subject detail events arrived.
    pub bangumi_changed: bool,
    /// Asynchronous media source query responses arrived.
    pub sources_changed: bool,
    /// Asynchronous local library folder scan results arrived.
    pub library_changed: bool,
}

impl TickChanges {
    /// Returns `true` if any live backend state changed on this tick.
    #[must_use]
    pub const fn any(&self) -> bool {
        self.playback_time_only
            || self.playback_structural
            || self.downloads_changed
            || self.discover_changed
            || self.bangumi_changed
            || self.sources_changed
            || self.library_changed
    }

    /// Returns `true` when the active page for `route` must be remounted.
    ///
    /// Crucially returns `false` on `Route::Watch(_)` when ONLY `playback_time_only`
    /// changed so 30–60 FPS video playback never unmounts the video surface or transport bar.
    #[must_use]
    pub const fn needs_page_remount(&self, route: Route) -> bool {
        match route {
            Route::Watch(_) => {
                self.playback_structural || self.sources_changed || self.bangumi_changed
            }
            Route::Detail(_) => {
                self.bangumi_changed || self.sources_changed || self.downloads_changed
            }
            Route::Schedule => self.bangumi_changed || self.discover_changed,
            Route::Cache => self.downloads_changed,
            Route::Discover => self.discover_changed || self.bangumi_changed,
            Route::Tracking => self.bangumi_changed,
            Route::Library => {
                self.library_changed || self.downloads_changed || self.bangumi_changed
            }
            Route::Settings => {
                self.bangumi_changed || self.playback_structural || self.sources_changed
            }
        }
    }

    /// Returns `true` when shell chrome (sidebar download badge, account pill, or Watch header)
    /// needs a remount. Returns `false` for pure playback time ticks.
    #[must_use]
    pub const fn needs_chrome_remount(&self) -> bool {
        self.downloads_changed || self.bangumi_changed || self.playback_structural
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RecommendationCacheKey {
    catalog_revision: u64,
    subject_count: usize,
    first_sig: Option<(SubjectId, Option<CollectionStatus>)>,
    last_sig: Option<(SubjectId, Option<CollectionStatus>)>,
    active_subject_id: SubjectId,
}

#[derive(Debug, Clone)]
struct RecommendationCache {
    key: RecommendationCacheKey,
    profile_tags: HashSet<String>,
    reason: String,
    anchor_tags: Vec<String>,
    ranked_ids: Vec<SubjectId>,
}

/// Complete UI-independent application state machine for Anineko.
pub struct AninekoApp {
    pub route: Route,
    pub previous_route: Route,
    pub detail_return_route: Route,
    pub detail_subject_id: SubjectId,
    pub hero_carousel_index: usize,
    pub discover_hero_index: usize,
    pub home_layout_dialog_open: bool,
    pub schedule_watching_only: bool,
    pub settings: AppSettings,
    pub paths: AppPaths,
    pub catalog: DemoCatalog,
    subject_index: HashMap<SubjectId, usize>,
    catalog_revision: u64,
    rec_cache: RwLock<Option<RecommendationCache>>,
    pub activity_heatmap: Vec<ActivityDay>,

    // Live Bangumi state
    pub bangumi_hydrated: bool,
    pub bangumi_hydrating: bool,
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
    bangumi_cached_session_unverified: bool,
    pending_external_urls: Vec<String>,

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
    discover_query_seq: u64,
    pending_season_query_id: Option<u64>,
    pending_index_query_id: Option<u64>,
    pending_genre_query_id: Option<u64>,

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

    // 缓存 (Downloads & Local Library) state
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
    pending_local_library_scan: bool,
    notify_local_scan_complete: bool,

    // Async background tracking for sources & download enqueue/stream-start
    pending_sources_queries: usize,
    pending_sources_target: Option<(SubjectId, f32)>,
    pending_autoplay_target: Option<(SubjectId, f32)>,
    pub sources_subject_id: Option<SubjectId>,
    pub sources_episode: Option<f32>,
    pub last_source_failures: Vec<(String, String)>,
    pending_subscription_syncs: usize,
    pub source_dialog_open: bool,
    pub source_dialog_tab: SourceDialogTab,
    pending_download_ops: usize,
    pending_stream_target: Option<(SubjectId, u64)>,

    // Overlays & Toasts
    pub command_palette_open: bool,
    pub command_query: String,
    pub new_download_dialog_open: bool,
    pub new_download_draft: NewDownloadDraft,
    pub rss_store: RssSubscriptionStore,
    pub rss_rule_dialog_open: bool,
    pub rss_editing_rule: Option<RssSubscriptionRule>,
    pub rss_poll_busy: bool,
    rss_poll_manual: bool,
    last_rss_poll_at: Option<Instant>,
    notified_rss_complete_uris: HashSet<String>,
    pending_system_notifications: Vec<PendingSystemNotification>,
    pub proxy_test_busy: bool,
    pub proxy_test_result: Option<ProxyTestResult>,
    pub detected_system_proxy: Option<String>,
    pub settings_show_all_sources: bool,
    pub toasts: Vec<ToastMessage>,
    next_toast_id: u64,
    next_task_seq: u64,
    last_live_tick_at: Option<Instant>,

    // Pluggable live service integration hooks
    services: Arc<dyn AppServiceHooks>,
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
        Self::new(AppPaths::resolve(), Arc::new(NoopServiceHooks))
    }
}

impl AninekoApp {
    /// Constructs a new `AninekoApp` defaulting to `Route::Tracking` (`我的追番`).
    #[must_use]
    pub fn new(paths: AppPaths, services: Arc<dyn AppServiceHooks>) -> Self {
        Self::new_inner(paths, services, true)
    }

    #[must_use]
    fn new_inner(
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

        let (mut catalog, activity_heatmap) = if is_live {
            (
                DemoCatalog {
                    subjects: Vec::new(),
                    schedule: Vec::new(),
                    sources: Vec::new(),
                    downloads: Vec::new(),
                    library: Vec::new(),
                },
                Vec::new(),
            )
        } else {
            (rich_demo_catalog(), demo_activity_heatmap())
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
        let player_unavailable_reason = services.query_player_unavailable_reason();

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
            detail_subject_id: default_detail_id,
            hero_carousel_index: 0,
            discover_hero_index: 0,
            home_layout_dialog_open: false,
            schedule_watching_only: false,
            settings,
            paths,
            catalog,
            subject_index,
            catalog_revision: 1,
            rec_cache: RwLock::new(None),
            activity_heatmap,
            bangumi_hydrated: false,
            bangumi_hydrating: false,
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
            discover_season_year: DiscoverSeasonYear::Y2026,
            discover_quarter: DiscoverQuarter::Autumn,
            discover_index_year: DiscoverSeasonYear::All,
            discover_index_quarter: DiscoverQuarter::All,
            featured_genre: "奇幻".to_owned(),
            discover_genre: None,
            discover_sort: DiscoverSort::Recommended,
            discover_search_results: None,
            discover_season_results: None,
            discover_featured_genre_results: None,
            discover_query_seq: 0,
            pending_season_query_id: None,
            pending_index_query_id: None,
            pending_genre_query_id: None,
            selected_collection_tab: CollectionStatus::Watching,
            tracking_show_history: false,
            tracking_view_mode: TrackingViewMode::PosterGrid,
            tracking_visible_limit: 36,
            local_tracking: LocalTrackingState::default(),
            watch_history: Vec::new(),
            pending_local_bangumi_merge: None,
            playback,
            player_unavailable_reason,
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
            selected_download_id,
            download_filter: DownloadFilter::All,
            download_search: String::new(),
            download_inspector_tab: DownloadInspectorTab::Overview,
            cache_inspector_open: true,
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
            source_dialog_tab: SourceDialogTab::AnimekoSubscription,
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
            proxy_test_busy: false,
            proxy_test_result: None,
            detected_system_proxy: resolve_system_proxy_url(),
            settings_show_all_sources: false,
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
        app.load_local_tracking_and_history();
        app.load_rss_store();
        app.load_source_memory();
        app.request_local_library_rescan(false);
        Ok(app)
    }

    fn hydrate_from_cached_bangumi_state(&mut self) {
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

    /// Replaces the service hooks implementation.
    pub fn set_services(&mut self, services: Arc<dyn AppServiceHooks>) {
        self.services = services;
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
            for q in [
                DiscoverQuarter::Autumn,
                DiscoverQuarter::Summer,
                DiscoverQuarter::Spring,
                DiscoverQuarter::Winter,
            ] {
                if self.seasonal_subjects(DiscoverSeasonYear::Y2026, q).len() >= 5 {
                    self.discover_season_year = DiscoverSeasonYear::Y2026;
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

    /// Notifies the media playback pump thread whether `Route::Watch(_)` is currently visible.
    /// When `false`, the background playback pump parks on its condition variable with zero CPU.
    pub fn set_watch_surface_active(&self, active: bool) {
        self.services.set_watch_surface_active(active);
    }

    fn apply_download_manager_snapshot(&mut self, dl_snap: DownloadManagerSnapshot) -> TickChanges {
        let mut changes = TickChanges::default();

        if self.dht_nodes != dl_snap.dht_nodes {
            self.dht_nodes = dl_snap.dht_nodes;
            changes.downloads_changed = true;
        }
        if self.stream_cache_used_bytes != dl_snap.stream_cache_used_bytes {
            self.stream_cache_used_bytes = dl_snap.stream_cache_used_bytes;
            changes.downloads_changed = true;
        }
        if self.permanent_library_used_bytes != dl_snap.permanent_library_used_bytes {
            self.permanent_library_used_bytes = dl_snap.permanent_library_used_bytes;
            changes.downloads_changed = true;
        }
        if dl_snap.free_disk_bytes > 0 && self.free_disk_bytes != dl_snap.free_disk_bytes {
            self.free_disk_bytes = dl_snap.free_disk_bytes;
            self.free_disk_gib = dl_snap.free_disk_bytes as f32 / (1024.0 * 1024.0 * 1024.0);
            changes.downloads_changed = true;
        }

        if self.services.is_live_runtime() {
            let had_completed_count = self
                .catalog
                .downloads
                .iter()
                .filter(|t| matches!(t.state, DownloadState::Completed | DownloadState::Seeding))
                .count();
            if self.catalog.downloads != dl_snap.tasks {
                self.catalog.downloads = dl_snap.tasks;
                changes.downloads_changed = true;
                if let Some(selected) = &self.selected_download_id
                    && !self.catalog.downloads.iter().any(|t| &t.id == selected)
                {
                    self.selected_download_id =
                        self.catalog.downloads.first().map(|t| t.id.clone());
                } else if self.selected_download_id.is_none() {
                    self.selected_download_id =
                        self.catalog.downloads.first().map(|t| t.id.clone());
                }
                let now_completed_count = self
                    .catalog
                    .downloads
                    .iter()
                    .filter(|t| {
                        matches!(t.state, DownloadState::Completed | DownloadState::Seeding)
                    })
                    .count();
                if now_completed_count != had_completed_count {
                    self.request_local_library_rescan(false);
                }
            }
        } else if !dl_snap.tasks.is_empty() {
            for live_task in dl_snap.tasks {
                if let Some(existing) = self
                    .catalog
                    .downloads
                    .iter_mut()
                    .find(|t| t.id == live_task.id)
                {
                    if *existing != live_task {
                        *existing = live_task;
                        changes.downloads_changed = true;
                    }
                } else {
                    self.catalog.downloads.insert(0, live_task);
                    changes.downloads_changed = true;
                }
            }
        }

        if changes.downloads_changed {
            self.notify_completed_rss_downloads();
        }

        changes
    }

    /// Polls live backend snapshots (`DownloadManager` + `MediaPlayer` + async queries) on a
    /// throttled cadence and merges updates into UI state without blocking the UI thread.
    pub fn tick_live_services(&mut self) -> bool {
        self.tick_live_services_detailed().any()
    }

    /// Granular variant of [`Self::tick_live_services`] returning [`TickChanges`] so the desktop
    /// shell can perform zero-remount in-place progress updates when only playback time advanced.
    pub fn tick_live_services_detailed(&mut self) -> TickChanges {
        let mut changes = TickChanges::default();

        if let Some(dl_snap) = self.services.poll_download_manager_snapshot() {
            let dl_changes = self.apply_download_manager_snapshot(dl_snap);
            changes.downloads_changed |= dl_changes.downloads_changed;
        }

        // Poll completed asynchronous download enqueue & HTTP Range stream-start events.
        let dl_events = self.services.poll_download_events();
        for ev in dl_events {
            match ev {
                DownloadAsyncEvent::Enqueued(snapshot) => {
                    let snapshot = *snapshot;
                    self.pending_download_ops = self.pending_download_ops.saturating_sub(1);
                    let task_id = snapshot.id.clone();
                    let task_name = snapshot.name.clone();
                    let task_subject = snapshot.subject_id;
                    let video_file_idx = preferred_video_file_index(&snapshot.files);
                    if let Some(existing) =
                        self.catalog.downloads.iter_mut().find(|t| t.id == task_id)
                    {
                        *existing = snapshot;
                    } else {
                        self.catalog.downloads.insert(0, snapshot);
                    }
                    self.selected_download_id = Some(task_id.clone());
                    if let Some((target_sid, target_ep)) = self.pending_stream_target
                        && self.playback.subject_id == target_sid
                        && self.playback.episode_id == target_ep
                        && task_subject == Some(target_sid)
                    {
                        self.pending_stream_target = None;
                        self.playback.download_id = Some(task_id.clone());
                        if self.services.submit_start_streaming(
                            &task_id,
                            video_file_idx,
                            target_sid,
                            target_ep,
                        ) {
                            self.pending_download_ops = self.pending_download_ops.saturating_add(1);
                        }
                        changes.playback_structural = true;
                    } else {
                        self.push_toast(
                            "已加入纯 Rust 缓存队列",
                            Some(task_name),
                            ToastSeverity::Success,
                        );
                    }
                    changes.downloads_changed = true;
                }
                DownloadAsyncEvent::EnqueueFailed(msg) => {
                    self.pending_download_ops = self.pending_download_ops.saturating_sub(1);
                    if let Some((target_sid, target_ep)) = self.pending_stream_target.take()
                        && self.playback.subject_id == target_sid
                        && self.playback.episode_id == target_ep
                    {
                        self.playback.state = PlaybackState::Idle;
                        self.playback.source_label =
                            "连接数据源失败 · 请在右侧「数据源」切换其他源".into();
                        changes.playback_structural = true;
                    }
                    self.push_toast("加入缓存队列失败", Some(msg), ToastSeverity::Error);
                    changes.downloads_changed = true;
                }
                DownloadAsyncEvent::StreamingReady {
                    download_id,
                    subject_id,
                    episode_id,
                    stream_uri,
                } => {
                    self.pending_download_ops = self.pending_download_ops.saturating_sub(1);
                    if self.playback.subject_id == subject_id
                        && (self.playback.episode_id == episode_id
                            || self.playback.download_id.as_ref() == Some(&download_id))
                        && self.playback.stream_uri != stream_uri
                    {
                        self.playback.stream_uri = stream_uri.clone();
                        self.playback.download_id = Some(download_id);
                        self.playback.state = PlaybackState::Playing;
                        let resume_at = (self.playback.position_secs > 5.0)
                            .then_some(self.playback.position_secs);
                        self.services.on_playback_open_at(
                            &stream_uri,
                            &MediaPlaybackHeaders::default(),
                            subject_id,
                            episode_id,
                            resume_at,
                        );
                        self.services.on_playback_set_speed(self.playback.speed);
                        self.record_watch_history_entry();
                        changes.playback_structural = true;
                    }
                }
                DownloadAsyncEvent::StreamingFailed {
                    download_id,
                    subject_id,
                    episode_id,
                } => {
                    self.pending_download_ops = self.pending_download_ops.saturating_sub(1);
                    if self.playback.subject_id == subject_id
                        && (self.playback.episode_id == episode_id
                            || self.playback.download_id.as_ref() == Some(&download_id))
                    {
                        self.playback.state = PlaybackState::Idle;
                        self.playback.source_label =
                            "边下边播准备失败 · 请在右侧「数据源」切换其他源".into();
                        changes.playback_structural = true;
                        self.push_toast(
                            "边下边播准备失败",
                            Some("请尝试在右侧「数据源」切换其他播放源".into()),
                            ToastSeverity::Error,
                        );
                    }
                }
            }
        }

        let now = Instant::now();
        let tick_dt_secs = self.last_live_tick_at.map_or(0.033, |prev| {
            now.duration_since(prev).as_secs_f64().clamp(0.0, 1.0)
        });
        self.last_live_tick_at = Some(now);

        if matches!(
            self.playback.state,
            PlaybackState::Playing | PlaybackState::Buffering
        ) && let Some(pb_snap) = self.services.poll_playback_snapshot()
            && pb_snap.source.is_some()
        {
            let mut time_changed = false;
            if (self.playback.position_secs - pb_snap.position_secs).abs() > 0.05 {
                self.playback.position_secs = pb_snap.position_secs;
                time_changed = true;
            }
            if pb_snap.duration_secs > 0.0
                && (self.playback.duration_secs - pb_snap.duration_secs).abs() > 0.5
            {
                self.playback.duration_secs = pb_snap.duration_secs;
                time_changed = true;
            }
            if pb_snap.buffered_until_secs > 0.0
                && (self.playback.buffered_until_secs - pb_snap.buffered_until_secs).abs() > 0.25
            {
                self.playback.buffered_until_secs = pb_snap.buffered_until_secs;
                time_changed = true;
            }
            if let Some(backend) = pb_snap.backend
                && self.playback.backend != backend
            {
                self.playback.backend = backend;
                changes.playback_structural = true;
            }
            if !pb_snap.tracks.is_empty() {
                if self.playback.tracks != pb_snap.tracks {
                    self.playback.tracks = pb_snap.tracks.clone();
                    changes.playback_structural = true;
                }
                if self.playback.active_audio_track != pb_snap.active_audio_track {
                    self.playback.active_audio_track = pb_snap.active_audio_track;
                    changes.playback_structural = true;
                }
                if self.playback.active_subtitle_track != pb_snap.active_subtitle_track {
                    self.playback.active_subtitle_track = pb_snap.active_subtitle_track;
                    changes.playback_structural = true;
                }
            }
            if !pb_snap.chapters.is_empty() && self.playback.chapters != pb_snap.chapters {
                self.playback.chapters = pb_snap.chapters.clone();
                self.recompute_skip_segments();
                changes.playback_structural = true;
            }
            if self.playback.state == PlaybackState::Buffering
                && pb_snap.state == PlaybackState::Playing
            {
                self.playback.state = PlaybackState::Playing;
                self.recompute_skip_segments();
                changes.playback_structural = true;
            }
            if pb_snap.state == PlaybackState::Ended && self.playback.state != PlaybackState::Ended
            {
                self.playback.state = PlaybackState::Ended;
                self.save_current_playback_resume(true);
                if self.settings.player.auto_play_next && self.can_step_episode(1) {
                    self.playback.auto_next_countdown_secs = Some(f32::from(
                        self.settings.player.auto_next_countdown_secs.max(1),
                    ));
                }
                changes.playback_structural = true;
            }

            if self.playback.state == PlaybackState::Playing {
                if (self.playback.position_secs - self.playback.last_resume_saved_at_secs).abs()
                    >= 5.0
                {
                    self.save_current_playback_resume(true);
                }
                self.maybe_auto_mark_current_episode_watched();
                if self.update_active_skip_segment() {
                    changes.playback_structural = true;
                }
            }

            if time_changed && !changes.playback_structural {
                changes.playback_time_only = true;
            }
        }

        let aniskip_responses = self.services.poll_aniskip_responses();
        if !aniskip_responses.is_empty() {
            for resp in aniskip_responses {
                if resp.subject_id == self.playback.subject_id
                    && (resp.episode_number - self.playback.episode_number).abs() < 0.05
                {
                    self.playback.aniskip_segments = resp.segments;
                    self.recompute_skip_segments();
                    if self.update_active_skip_segment() {
                        changes.playback_structural = true;
                    }
                }
            }
        }

        if let Some(remaining) = self.playback.auto_next_countdown_secs {
            let prev_ceil = remaining.ceil() as i32;
            let next = remaining - tick_dt_secs as f32;
            if next <= 0.0 {
                self.playback.auto_next_countdown_secs = None;
                self.dispatch(AppAction::PlayNextEpisode);
                changes.playback_structural = true;
            } else {
                self.playback.auto_next_countdown_secs = Some(next);
                if (next.ceil() as i32) != prev_ceil {
                    changes.playback_structural = true;
                }
            }
        }

        if let Some(proxy_res) = self.services.poll_proxy_test_result() {
            self.proxy_test_busy = false;
            let severity = if proxy_res.success {
                ToastSeverity::Success
            } else {
                ToastSeverity::Error
            };
            self.push_toast(
                if proxy_res.success {
                    "网络代理连通性测试通过"
                } else {
                    "网络代理连通性测试失败"
                },
                Some(proxy_res.message.clone()),
                severity,
            );
            self.proxy_test_result = Some(proxy_res);
            changes.bangumi_changed = true;
        }

        let rss_results = self.services.poll_rss_results();
        if !rss_results.is_empty() {
            self.rss_poll_busy = false;
            let manual = std::mem::take(&mut self.rss_poll_manual);
            if self.apply_rss_poll_results_with_mode(rss_results, manual) {
                changes.downloads_changed = true;
            }
        }
        if self.services.is_live_runtime()
            && !self.rss_poll_busy
            && self.rss_store.rules.iter().any(|r| r.enabled)
        {
            let interval = std::time::Duration::from_secs(
                u64::from(self.rss_store.poll_interval_mins.max(1)) * 60,
            );
            if self
                .last_rss_poll_at
                .is_none_or(|last| last.elapsed() >= interval)
            {
                self.trigger_rss_poll_now(false);
            }
        }

        if let Some(telemetry) = self.services.query_enhancement_telemetry()
            && self.playback.enhancement != telemetry
        {
            self.playback.enhancement = telemetry;
            changes.playback_structural = true;
            changes.playback_time_only = false;
        }

        // Poll completed asynchronous Bangumi Discover queries (seasonal / genre / index search).
        let discover_responses = self.services.poll_discover_responses();
        if !discover_responses.is_empty() {
            for resp in discover_responses {
                self.apply_discover_query_response(resp);
            }
            changes.discover_changed = true;
        }

        // Poll completed asynchronous Bangumi Account & Collection Sync events.
        let bangumi_events = self.services.poll_bangumi_events();
        if !bangumi_events.is_empty() {
            for ev in bangumi_events {
                self.apply_bangumi_event(ev);
            }
            changes.bangumi_changed = true;
        }

        // Poll completed asynchronous RSS/online media source queries.
        let source_responses = self.services.poll_sources_responses();
        if !source_responses.is_empty() {
            let is_live = self.services.is_live_runtime();
            for resp in source_responses {
                self.pending_sources_queries = self.pending_sources_queries.saturating_sub(1);
                let matches_target = self.pending_sources_target.is_none_or(|(sid, ep)| {
                    sid == resp.subject_id && (ep - resp.episode_number).abs() < 0.05
                });
                if matches_target && (is_live || !resp.items.is_empty()) {
                    let mut items = resp.items;
                    self.apply_source_memory_bonus(resp.subject_id, &mut items);
                    self.sources_subject_id = Some(resp.subject_id);
                    self.sources_episode = Some(resp.episode_number);
                    self.last_source_failures = resp.failures;
                    self.catalog.sources = items;
                    changes.sources_changed = true;

                    if is_live
                        && let Some((auto_sid, auto_ep)) = self.pending_autoplay_target
                        && auto_sid == resp.subject_id
                        && (auto_ep - resp.episode_number).abs() < 0.05
                        && self.playback.subject_id == resp.subject_id
                        && (self.playback.episode_number - resp.episode_number).abs() < 0.05
                        && matches!(self.route, Route::Watch(_))
                    {
                        self.pending_autoplay_target = None;
                        let _ = self
                            .try_autoplay_from_loaded_sources(resp.subject_id, resp.episode_number);
                        changes.playback_structural = true;
                    }
                }
            }
            if self.pending_sources_queries == 0 {
                self.pending_sources_target = None;
            }
        }

        // Poll completed asynchronous Animeko source subscription sync events.
        let sub_events = self.services.poll_subscription_events();
        if !sub_events.is_empty() {
            for ev in sub_events {
                self.pending_subscription_syncs = self.pending_subscription_syncs.saturating_sub(1);
                match ev {
                    SubscriptionAsyncEvent::Synced {
                        subscription_id,
                        sources,
                        synced_at_unix,
                    } => {
                        self.apply_subscription_sync_success(
                            &subscription_id,
                            sources,
                            synced_at_unix,
                        );
                    }
                    SubscriptionAsyncEvent::Failed {
                        subscription_id,
                        error,
                    } => {
                        if let Some(sub) = self
                            .settings
                            .source_subscriptions
                            .iter_mut()
                            .find(|s| s.id == subscription_id)
                        {
                            sub.last_error = Some(error.clone());
                        }
                        self.push_toast("刷新订阅源失败", Some(error), ToastSeverity::Error);
                    }
                }
            }
            changes.sources_changed = true;
        }

        // Poll completed asynchronous full local library & archived disk scans.
        let full_scans = self.services.poll_local_library_scan_results();
        if let Some(mut result) = full_scans.into_iter().last() {
            library::resolve_subject_matches(&mut result.user_items, &self.catalog.subjects);
            library::resolve_subject_matches(&mut result.cached_disk_items, &self.catalog.subjects);
            library::resolve_library_entry_matches(
                &mut result.archived_entries,
                &self.catalog.subjects,
            );
            if self.services.is_live_runtime() && self.catalog.library != result.archived_entries {
                self.catalog.library = result.archived_entries;
                changes.downloads_changed = true;
            }
            self.merge_local_library_items_with_disk(result.cached_disk_items, result.user_items);
            self.pending_local_library_scan = false;
            changes.library_changed = true;
            if std::mem::take(&mut self.notify_local_scan_complete) {
                let groups = self.local_library_group_count(LocalLibraryFilter::All);
                let files = self.local_media_items.len();
                self.push_toast(
                    "本地库重新扫描完成",
                    Some(format!("共索引 {groups} 部番剧 · {files} 个视频文件")),
                    ToastSeverity::Success,
                );
            }
        }

        // Poll completed asynchronous local library directory scans (legacy hook fallback).
        let scan_batches = self.services.poll_local_library_scans();
        if let Some(mut user_items) = scan_batches.into_iter().last() {
            library::resolve_subject_matches(&mut user_items, &self.catalog.subjects);
            self.merge_local_library_items(user_items);
            self.pending_local_library_scan = false;
            changes.library_changed = true;
            if std::mem::take(&mut self.notify_local_scan_complete) {
                let groups = self.local_library_group_count(LocalLibraryFilter::All);
                let files = self.local_media_items.len();
                self.push_toast(
                    "本地库重新扫描完成",
                    Some(format!("共索引 {groups} 部番剧 · {files} 个视频文件")),
                    ToastSeverity::Success,
                );
            }
        }

        changes
    }

    /// Alias for [`Self::tick_live_services`].
    pub fn poll_live_updates(&mut self) -> bool {
        self.tick_live_services()
    }

    /// Returns true while any asynchronous Bangumi Discover query is still in flight.
    #[must_use]
    pub fn has_pending_discover_queries(&self) -> bool {
        self.pending_season_query_id.is_some()
            || self.pending_index_query_id.is_some()
            || self.pending_genre_query_id.is_some()
    }

    /// Returns true while any Bangumi authentication, OAuth2 callback wait, or collection sync is active.
    #[must_use]
    pub fn has_pending_bangumi_activity(&self) -> bool {
        self.bangumi_session_checking
            || self.bangumi_auth_busy
            || self.bangumi_oauth_waiting
            || self.bangumi_sync_busy
    }

    /// Returns true while any asynchronous RSS/online media source query is still in flight.
    #[must_use]
    pub fn has_pending_sources_queries(&self) -> bool {
        self.pending_sources_queries > 0
    }

    /// Returns true while an asynchronous local library directory scan is running in the background.
    #[must_use]
    pub fn has_pending_local_library_scan(&self) -> bool {
        self.pending_local_library_scan
    }

    /// Returns `true` when any live background activity needs active UI polling
    /// (active video playback on Watch, downloading/seeding tasks, or in-flight async
    /// Discover, Bangumi, source, download, or local-library work).
    ///
    /// When `false`, the desktop shell can back off idle wakeups to `1500ms`.
    #[must_use]
    pub fn has_active_background_work(&self) -> bool {
        let playing_on_watch =
            matches!(self.route, Route::Watch(_)) && self.playback.state == PlaybackState::Playing;
        let has_active_downloads = self.catalog.downloads.iter().any(|t| {
            matches!(
                t.state,
                DownloadState::Downloading
                    | DownloadState::Seeding
                    | DownloadState::Queued
                    | DownloadState::ResolvingMetadata
                    | DownloadState::Checking
            )
        });
        playing_on_watch
            || has_active_downloads
            || self.pending_download_ops > 0
            || self.has_pending_discover_queries()
            || self.has_pending_bangumi_activity()
            || self.has_pending_sources_queries()
            || self.pending_subscription_syncs > 0
            || self.has_pending_local_library_scan()
    }

    /// Drains any external HTTPS URLs queued by async flows (e.g. OAuth2 browser authorization).
    pub fn take_pending_external_urls(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_external_urls)
    }

    /// Total number of anime subjects currently tracked across all 5 Bangumi collection buckets.
    #[must_use]
    pub fn total_bangumi_collection_count(&self) -> usize {
        self.catalog
            .subjects
            .iter()
            .filter(|s| s.collection.is_some())
            .count()
    }

    /// Human-readable relative/formatted Chinese label for the last successful Bangumi sync time.
    #[must_use]
    pub fn format_last_sync_zh(&self) -> String {
        let Some(ts) = self.settings.bangumi_last_sync_unix else {
            return "尚未同步".into();
        };
        let now = now_unix_secs();
        let diff = now.saturating_sub(ts);
        if diff < 60 {
            "刚刚同步".into()
        } else if diff < 3600 {
            format!("{} 分钟前", diff / 60)
        } else if diff < 86_400 {
            format!("{} 小时前", diff / 3600)
        } else {
            format!("{} 天前", diff / 86_400)
        }
    }

    /// Queries the live multi-source aggregator synchronously for a subject/episode and refreshes
    /// `catalog.sources`. Prefer [`Self::request_episode_sources`] on UI interactions so HTTP RSS
    /// fetches never block the UI thread.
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

    /// Submits a non-blocking background RSS/online media source query for a subject/episode
    /// (falling back to synchronous [`AppServiceHooks::query_sources`] only when the active
    /// hooks do not support async source queries). Returns `true` if queued asynchronously.
    pub fn request_episode_sources(&mut self, subject_id: SubjectId, episode: Option<f32>) -> bool {
        let Some((title, orig_name, total_episodes)) = self.subject(subject_id).map(|s| {
            (
                s.display_title().to_owned(),
                s.name.clone(),
                s.total_episodes,
            )
        }) else {
            return false;
        };
        let ep_num = episode.unwrap_or(self.playback.episode_number);
        if self.services.is_live_runtime()
            && (self.sources_subject_id != Some(subject_id)
                || self
                    .sources_episode
                    .is_some_and(|prev| (prev - ep_num).abs() >= 0.05))
        {
            self.catalog.sources.clear();
            self.sources_subject_id = Some(subject_id);
            self.sources_episode = Some(ep_num);
        }
        let mut query = SourceQuery::new(&title)
            .with_subject(subject_id)
            .with_allow_unnumbered_episode(total_episodes == 1 && ep_num <= 1.0);
        if !orig_name.trim().is_empty() && orig_name.trim() != title.trim() {
            query = query.with_fallback_keyword(orig_name);
        }
        if let Some(mem) = self.source_memory.subjects.get(&subject_id) {
            for alias in &mem.custom_search_aliases {
                let trimmed = alias.trim();
                if !trimmed.is_empty() {
                    query = query.with_fallback_keyword(trimmed.to_owned());
                }
            }
        }
        if let Some(ep) = episode {
            query = query.with_episode(ep);
        }
        if self
            .services
            .submit_sources_query(subject_id, ep_num, query.clone())
        {
            self.pending_sources_queries = self.pending_sources_queries.saturating_add(1);
            self.pending_sources_target = Some((subject_id, ep_num));
            return true;
        }
        if let Some(mut items) = self.services.query_sources(&query) {
            self.apply_source_memory_bonus(subject_id, &mut items);
            self.sources_subject_id = Some(subject_id);
            self.sources_episode = Some(ep_num);
            self.catalog.sources = items;
            if self.services.is_live_runtime()
                && let Some((auto_sid, auto_ep)) = self.pending_autoplay_target
                && auto_sid == subject_id
                && (auto_ep - ep_num).abs() < 0.05
            {
                self.pending_autoplay_target = None;
                let _ = self.try_autoplay_from_loaded_sources(subject_id, ep_num);
            }
        } else if self.services.is_live_runtime()
            && let Some((auto_sid, auto_ep)) = self.pending_autoplay_target
            && auto_sid == subject_id
            && (auto_ep - ep_num).abs() < 0.05
        {
            self.pending_autoplay_target = None;
            let _ = self.try_autoplay_from_loaded_sources(subject_id, ep_num);
        }
        false
    }

    /// Convenience helper for direct navigation.
    pub fn navigate(&mut self, route: Route) {
        self.dispatch(AppAction::Navigate(route));
    }

    /// Dispatches a UI or system [`AppAction`] and updates application state deterministically.
    pub fn dispatch(&mut self, action: AppAction) {
        let was_on_watch = matches!(self.route, Route::Watch(_));
        match action {
            AppAction::Navigate(route) => {
                match route {
                    Route::Detail(subject_id) => {
                        self.open_anime_detail(subject_id);
                    }
                    Route::Watch(subject_id) => {
                        if !matches!(self.route, Route::Watch(_)) {
                            self.previous_route = self.route;
                        }
                        self.route = Route::Watch(subject_id);
                        let opened_local_file = if self.playback.subject_id != subject_id
                            || (self.services.is_live_runtime()
                                && self.playback.state == PlaybackState::Idle)
                        {
                            self.activate_watch_subject(subject_id, None, None, false)
                        } else {
                            false
                        };
                        if self.services.is_live_runtime() {
                            if self
                                .subject(subject_id)
                                .is_some_and(|s| s.episodes.is_empty())
                                || (self.settings.bangumi.connected && !opened_local_file)
                            {
                                let _ = self.services.request_refresh_subject_detail(subject_id);
                            }
                            if !opened_local_file {
                                let ep = self.playback.episode_number;
                                let _ = self.request_episode_sources(
                                    subject_id,
                                    (ep > 0.0).then_some(ep),
                                );
                            }
                        }
                    }
                    other => {
                        self.route = other;
                    }
                }
            }
            AppAction::OpenAnimeDetail(subject_id) => {
                self.open_anime_detail(subject_id);
            }
            AppAction::GoBack => {
                let target = match self.route {
                    Route::Watch(_) => match self.previous_route {
                        Route::Watch(_) => Route::Tracking,
                        other => other,
                    },
                    Route::Detail(_) => match self.detail_return_route {
                        Route::Detail(_) | Route::Watch(_) => Route::Tracking,
                        other => other,
                    },
                    _ => match self.previous_route {
                        Route::Watch(_) | Route::Detail(_) => Route::Tracking,
                        other => other,
                    },
                };
                self.route = target;
            }
            AppAction::ToggleSidebarExpanded => {
                self.settings.sidebar_expanded = !self.settings.sidebar_expanded;
                let _ = save_settings(&self.paths, &self.settings);
            }
            AppAction::OpenHomeLayoutDialog => {
                self.settings.home_sections =
                    normalize_home_sections(std::mem::take(&mut self.settings.home_sections));
                self.home_layout_dialog_open = true;
            }
            AppAction::CloseHomeLayoutDialog => {
                self.home_layout_dialog_open = false;
            }
            AppAction::ToggleHomeSection(kind) => {
                self.settings.home_sections =
                    normalize_home_sections(std::mem::take(&mut self.settings.home_sections));
                if let Some(sec) = self
                    .settings
                    .home_sections
                    .iter_mut()
                    .find(|s| s.kind == kind)
                {
                    sec.visible = !sec.visible;
                    let _ = save_settings(&self.paths, &self.settings);
                }
            }
            AppAction::MoveHomeSection { kind, delta } => {
                self.settings.home_sections =
                    normalize_home_sections(std::mem::take(&mut self.settings.home_sections));
                if let Some(idx) = self
                    .settings
                    .home_sections
                    .iter()
                    .position(|s| s.kind == kind)
                {
                    let len = self.settings.home_sections.len();
                    let next_idx = (idx as isize + delta as isize)
                        .clamp(0, len.saturating_sub(1) as isize) as usize;
                    if next_idx != idx {
                        self.settings.home_sections.swap(idx, next_idx);
                        let _ = save_settings(&self.paths, &self.settings);
                    }
                }
            }
            AppAction::ReorderHomeSection { kind, before } => {
                self.settings.home_sections =
                    normalize_home_sections(std::mem::take(&mut self.settings.home_sections));
                if before != Some(kind)
                    && let Some(src_idx) = self
                        .settings
                        .home_sections
                        .iter()
                        .position(|s| s.kind == kind)
                {
                    let item = self.settings.home_sections.remove(src_idx);
                    let dst_idx = before
                        .and_then(|b| {
                            self.settings
                                .home_sections
                                .iter()
                                .position(|s| s.kind == b)
                        })
                        .unwrap_or(self.settings.home_sections.len());
                    self.settings.home_sections.insert(dst_idx, item);
                    let _ = save_settings(&self.paths, &self.settings);
                }
            }
            AppAction::ResetHomeSections => {
                self.settings.home_sections = anineko_core::default_home_sections();
                let _ = save_settings(&self.paths, &self.settings);
            }
            AppAction::SetHeroCarouselIndex(idx) => {
                self.hero_carousel_index = idx;
            }
            AppAction::SetDiscoverHeroIndex(idx) => {
                self.discover_hero_index = idx;
            }
            AppAction::SetScheduleWatchingOnly(only) => {
                self.schedule_watching_only = only;
            }
            AppAction::SetDiscoverTab(tab) => {
                if tab == DiscoverTab::Schedule {
                    self.route = Route::Schedule;
                } else {
                    self.discover_tab = tab;
                }
                match tab {
                    DiscoverTab::Seasonal => {
                        if self.discover_season_year == DiscoverSeasonYear::All {
                            self.discover_season_year = DiscoverSeasonYear::Y2026;
                        }
                        if self.discover_season_results.is_none()
                            && self
                                .seasonal_subjects(self.discover_season_year, self.discover_quarter)
                                .len()
                                < 10
                        {
                            self.trigger_season_query();
                        }
                    }
                    DiscoverTab::Index => {
                        if self.discover_search_results.is_none()
                            && (!self.discover_search_query.is_empty()
                                || self.discover_genre.is_some()
                                || self.discover_index_year != DiscoverSeasonYear::All)
                        {
                            self.trigger_index_query();
                        }
                    }
                    DiscoverTab::Featured | DiscoverTab::Schedule => {}
                }
            }
            AppAction::SelectScheduleDay(day) => {
                self.discover_day = day;
            }
            AppAction::SearchBangumi(query) => {
                let trimmed = query.trim().to_owned();
                self.discover_search_query = trimmed;
                self.route = Route::Discover;
                self.discover_tab = DiscoverTab::Index;
                self.trigger_index_query();
            }
            AppAction::SetDiscoverSeasonYear(year) => {
                self.discover_season_year = year;
                self.discover_season_results = None;
                self.trigger_season_query();
            }
            AppAction::SetDiscoverQuarter(quarter) => {
                self.discover_quarter = quarter;
                self.discover_season_results = None;
                self.trigger_season_query();
            }
            AppAction::SelectFeaturedSeason { year, quarter } => {
                self.discover_season_year = year;
                self.discover_quarter = quarter;
                self.discover_season_results = None;
                self.trigger_season_query();
            }
            AppAction::BrowseDiscoverSeason { year, quarter } => {
                self.discover_season_year = year;
                self.discover_quarter = quarter;
                self.discover_season_results = None;
                self.route = Route::Discover;
                self.discover_tab = DiscoverTab::Seasonal;
                self.trigger_season_query();
            }
            AppAction::SetFeaturedGenre(genre) => {
                let cleaned = genre.trim().to_owned();
                if !cleaned.is_empty() {
                    self.featured_genre = cleaned;
                    self.discover_featured_genre_results = None;
                    self.trigger_featured_genre_query();
                }
            }
            AppAction::BrowseDiscoverGenre(genre) => {
                let cleaned = genre.trim().to_owned();
                self.discover_search_query.clear();
                self.discover_genre = (!cleaned.is_empty()).then_some(cleaned);
                self.discover_index_year = DiscoverSeasonYear::All;
                self.discover_index_quarter = DiscoverQuarter::All;
                self.discover_sort = DiscoverSort::Recommended;
                self.discover_search_results = None;
                self.route = Route::Discover;
                self.discover_tab = DiscoverTab::Index;
                self.trigger_index_query();
            }
            AppAction::BrowseDiscoverTopRanked => {
                self.discover_search_query.clear();
                self.discover_genre = None;
                self.discover_index_year = DiscoverSeasonYear::All;
                self.discover_index_quarter = DiscoverQuarter::All;
                self.discover_sort = DiscoverSort::Rank;
                self.discover_search_results = None;
                self.route = Route::Discover;
                self.discover_tab = DiscoverTab::Index;
                self.trigger_index_query();
            }
            AppAction::SetDiscoverGenre(genre) => {
                self.discover_genre = genre.and_then(|g| {
                    let trimmed = g.trim().to_owned();
                    (!trimmed.is_empty()).then_some(trimmed)
                });
                self.discover_search_results = None;
                self.trigger_index_query();
            }
            AppAction::SetDiscoverIndexYear(year) => {
                self.discover_index_year = year;
                self.discover_search_results = None;
                self.trigger_index_query();
            }
            AppAction::SetDiscoverIndexQuarter(quarter) => {
                self.discover_index_quarter = quarter;
                self.discover_search_results = None;
                self.trigger_index_query();
            }
            AppAction::SetDiscoverSort(sort) => {
                self.discover_sort = sort;
                match self.discover_tab {
                    DiscoverTab::Seasonal => {
                        self.discover_season_results = None;
                        self.trigger_season_query();
                    }
                    DiscoverTab::Index => {
                        self.discover_search_results = None;
                        self.trigger_index_query();
                    }
                    DiscoverTab::Featured | DiscoverTab::Schedule => {}
                }
            }
            AppAction::SetCollectionTab(status) => {
                self.selected_collection_tab = status;
                self.tracking_show_history = false;
                self.tracking_visible_limit = 36;
            }
            AppAction::OpenTrackingHistoryTab => {
                self.tracking_show_history = true;
            }
            AppAction::SetTrackingViewMode(mode) => {
                self.tracking_view_mode = mode;
            }
            AppAction::SetSubjectCollection { subject_id, status } => {
                let is_cloud = self.settings.bangumi.connected;
                let subject_clone = if let Some(subject) = self.subject_mut(subject_id) {
                    subject.collection = Some(status);
                    Some(subject.clone())
                } else {
                    None
                };
                if let Some(subject) = subject_clone {
                    let title = subject.display_title().to_owned();
                    self.bump_catalog_revision();
                    if is_cloud || !self.services.is_live_bangumi_service() {
                        self.services.ensure_cached_subject(&subject);
                        self.services.on_collection_updated(subject_id, status);
                    }
                    if !is_cloud {
                        self.local_tracking.collections.insert(subject_id, status);
                        self.local_tracking
                            .cached_subjects
                            .insert(subject_id, subject);
                        self.save_local_tracking();
                    }
                    let detail = if is_cloud {
                        Some("已保存本地，正在同步至 Bangumi".into())
                    } else if self.services.is_live_bangumi_service() {
                        Some("已保存至本地追番（登录 Bangumi 后可云同步）".into())
                    } else {
                        Some("离线预览模式：仅更新本地状态".into())
                    };
                    self.push_toast(
                        format!("已将《{title}》标记为「{}」", status.label_zh()),
                        detail,
                        ToastSeverity::Success,
                    );
                }
            }
            AppAction::SetEpisodeStatus {
                subject_id,
                episode_id,
                status,
            } => {
                let is_cloud = self.settings.bangumi.connected;
                let updated = self.mutate_episode_status(subject_id, episode_id, status);
                if let Some((title, ep_num)) = updated {
                    if let Some(sub) = self.subject(subject_id).cloned()
                        && (is_cloud || !self.services.is_live_bangumi_service())
                    {
                        self.services.ensure_cached_subject(&sub);
                    }
                    if is_cloud || !self.services.is_live_bangumi_service() {
                        self.services
                            .on_episode_status_updated(subject_id, episode_id, status);
                    }
                    if !is_cloud {
                        self.local_tracking.set_episode_watched(
                            subject_id,
                            episode_id,
                            status == EpisodeStatus::Watched,
                        );
                        if let Some(sub) = self.subject(subject_id).cloned() {
                            if let Some(col) = sub.collection {
                                self.local_tracking.collections.insert(subject_id, col);
                            }
                            self.local_tracking.cached_subjects.insert(subject_id, sub);
                        }
                        self.save_local_tracking();
                    }
                    let detail = if is_cloud {
                        Some("已保存本地，正在同步至 Bangumi".into())
                    } else if self.services.is_live_bangumi_service() {
                        Some("已保存至本地追番进度".into())
                    } else {
                        Some("离线预览模式：仅更新本地进度".into())
                    };
                    self.push_toast(
                        format!(
                            "《{title}》第 {} 话 → {}",
                            format_ep(ep_num),
                            status.label_zh()
                        ),
                        detail,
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
            AppAction::ResumeWatchHistory(entry_id) => {
                if let Some(entry) = self
                    .watch_history
                    .iter()
                    .find(|e| e.id == entry_id)
                    .cloned()
                {
                    let entry_local_exists = entry
                        .local_path
                        .as_deref()
                        .filter(|p| Path::new(p).is_file());
                    if let Some(sid) = entry.subject_id {
                        if let Some(ep_id) = entry.episode_id {
                            self.local_tracking
                                .set_resume(sid, ep_id, entry.position_secs);
                        }
                        if let Some(sub) = self.subject(sid) {
                            let catalog_ep_has_local_file = sub
                                .episodes
                                .iter()
                                .find(|ep| {
                                    entry.episode_id == Some(ep.id)
                                        || (ep.number - entry.episode_number).abs() < 0.05
                                })
                                .and_then(|ep| ep.local_path.as_deref())
                                .is_some_and(|p| Path::new(p).is_file());
                            if !catalog_ep_has_local_file
                                && let Some(path) = entry_local_exists
                            {
                                self.play_local_file(
                                    Some(sid),
                                    &entry.title,
                                    entry.episode_number,
                                    path,
                                );
                                return;
                            }
                            self.dispatch(AppAction::PlayEpisode {
                                subject_id: sid,
                                episode_id: entry.episode_id,
                                source_id: None,
                            });
                            return;
                        }
                    }
                    if let Some(path) = entry_local_exists {
                        self.play_local_file(
                            entry.subject_id,
                            &entry.title,
                            entry.episode_number,
                            path,
                        );
                    } else {
                        self.push_toast(
                            "无法恢复观看",
                            Some("本地文件不存在或条目未加载".into()),
                            ToastSeverity::Warning,
                        );
                    }
                }
            }
            AppAction::RemoveWatchHistoryEntry(entry_id) => {
                self.watch_history.retain(|e| e.id != entry_id);
                self.save_watch_history();
            }
            AppAction::ClearWatchHistory => {
                self.watch_history.clear();
                self.save_watch_history();
                self.push_toast("已清空观看历史记录", None, ToastSeverity::Info);
            }
            AppAction::ConfirmMergeLocalToBangumi => {
                self.confirm_merge_local_to_bangumi();
            }
            AppAction::DismissLocalBangumiMerge => {
                self.pending_local_bangumi_merge = None;
            }
            AppAction::PlayEpisode {
                subject_id,
                episode_id,
                source_id,
            } => {
                if !matches!(self.route, Route::Watch(_)) {
                    self.previous_route = self.route;
                }
                let opened_local_file =
                    self.activate_watch_subject(subject_id, episode_id, source_id.as_deref(), true);
                self.route = Route::Watch(subject_id);
                if self.services.is_live_runtime() {
                    if self
                        .subject(subject_id)
                        .is_some_and(|s| s.episodes.is_empty())
                        || (self.settings.bangumi.connected && !opened_local_file)
                    {
                        let _ = self.services.request_refresh_subject_detail(subject_id);
                    }
                    if source_id.is_none() && !opened_local_file {
                        let ep = self.playback.episode_number;
                        let _ = self.request_episode_sources(subject_id, (ep > 0.0).then_some(ep));
                    }
                }
            }
            AppAction::TogglePlayback => {
                let target_playing = self.playback.state != PlaybackState::Playing;
                self.set_playback_playing(target_playing);
            }
            AppAction::SetPlaybackPlaying(playing) => {
                self.set_playback_playing(playing);
            }
            AppAction::StopPlayback => {
                self.save_current_playback_resume(true);
                self.playback.auto_next_countdown_secs = None;
                self.playback.state = PlaybackState::Paused;
                self.services.on_playback_set_playing(false);
                self.seek_playback_to(0.0);
            }
            AppAction::SeekPlayback(pos) => {
                self.seek_playback_to(pos);
            }
            AppAction::SeekRelative(delta) => {
                let target = self.playback.position_secs + delta;
                self.seek_playback_to(target);
            }
            AppAction::SetVolume(vol) => {
                self.set_playback_volume(vol);
            }
            AppAction::AdjustVolume(delta) => {
                let base = if self.playback.muted {
                    0.0
                } else {
                    self.playback.volume
                };
                self.set_playback_volume(base + delta);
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
            AppAction::SetPlaybackSpeed(speed) => {
                self.apply_playback_speed(speed);
            }
            AppAction::CyclePlaybackSpeed(delta) => {
                let cur = self.playback.speed;
                let idx = PLAYBACK_SPEED_PRESETS
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| ((*a - cur).abs()).total_cmp(&((*b - cur).abs())))
                    .map_or(2, |(i, _)| i);
                let next_idx = idx
                    .saturating_add_signed(delta)
                    .min(PLAYBACK_SPEED_PRESETS.len() - 1);
                let next_speed = PLAYBACK_SPEED_PRESETS[next_idx];
                self.apply_playback_speed(next_speed);
                self.push_toast(
                    format!("播放倍速：{next_speed:.2}x"),
                    None,
                    ToastSeverity::Info,
                );
            }
            AppAction::SelectAudioTrack(track_id) => {
                self.select_audio_track(track_id);
            }
            AppAction::SelectSubtitleTrack(track_id) => {
                self.select_subtitle_track(track_id);
            }
            AppAction::CycleAudioTrack => {
                let audio_ids: Vec<i64> = self
                    .playback
                    .tracks
                    .iter()
                    .filter(|t| t.kind == TrackKind::Audio)
                    .map(|t| t.id)
                    .collect();
                if !audio_ids.is_empty() {
                    let next_id = match self.playback.active_audio_track {
                        Some(cur) => {
                            let pos = audio_ids.iter().position(|&id| id == cur).unwrap_or(0);
                            audio_ids[(pos + 1) % audio_ids.len()]
                        }
                        None => audio_ids[0],
                    };
                    self.select_audio_track(Some(next_id));
                }
            }
            AppAction::CycleSubtitleTrack => {
                let sub_ids: Vec<i64> = self
                    .playback
                    .tracks
                    .iter()
                    .filter(|t| t.kind == TrackKind::Subtitle)
                    .map(|t| t.id)
                    .collect();
                if !sub_ids.is_empty() {
                    let next_opt = match self.playback.active_subtitle_track {
                        Some(cur) => {
                            let pos = sub_ids.iter().position(|&id| id == cur).unwrap_or(0);
                            if pos + 1 < sub_ids.len() {
                                Some(sub_ids[pos + 1])
                            } else {
                                None
                            }
                        }
                        None => Some(sub_ids[0]),
                    };
                    self.select_subtitle_track(next_opt);
                }
            }
            AppAction::AddExternalSubtitle(path) => {
                let trimmed = path.trim();
                if !trimmed.is_empty() {
                    self.services.on_playback_add_external_subtitle(trimmed);
                    let name = Path::new(trimmed)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(trimmed)
                        .to_owned();
                    if !self.services.is_live_runtime() {
                        let next_id =
                            self.playback.tracks.iter().map(|t| t.id).max().unwrap_or(0) + 1;
                        self.playback.tracks.push(MediaTrack {
                            id: next_id,
                            kind: TrackKind::Subtitle,
                            title: Some(name.clone()),
                            lang: Some("ext".into()),
                            codec: None,
                            selected: true,
                            external: true,
                        });
                        self.select_subtitle_track(Some(next_id));
                    }
                    self.watch_overlay_panel = WatchOverlayPanel::None;
                    self.push_toast(
                        format!("已加载外挂字幕：{name}"),
                        None,
                        ToastSeverity::Success,
                    );
                }
            }
            AppAction::ToggleWatchOverlayPanel(panel) => {
                self.watch_overlay_panel = if self.watch_overlay_panel == panel {
                    WatchOverlayPanel::None
                } else {
                    panel
                };
            }
            AppAction::CloseWatchOverlayPanel => {
                self.watch_overlay_panel = WatchOverlayPanel::None;
            }
            AppAction::CancelAutoNext => {
                self.playback.auto_next_countdown_secs = None;
            }
            AppAction::TriggerAutoNextNow => {
                self.playback.auto_next_countdown_secs = None;
                self.dispatch(AppAction::PlayNextEpisode);
            }
            AppAction::PlayNextEpisode => {
                self.playback.auto_next_countdown_secs = None;
                if let Some((subject_id, episode_id)) = self.adjacent_episode_target(1) {
                    self.dispatch(AppAction::PlayEpisode {
                        subject_id,
                        episode_id: Some(episode_id),
                        source_id: None,
                    });
                }
            }
            AppAction::PlayPreviousEpisode => {
                if let Some((subject_id, episode_id)) = self.adjacent_episode_target(-1) {
                    self.dispatch(AppAction::PlayEpisode {
                        subject_id,
                        episode_id: Some(episode_id),
                        source_id: None,
                    });
                }
            }
            AppAction::SelectWatchSideTab(tab) => {
                self.watch_side_tab = tab;
                if tab == WatchSideTab::Sources {
                    let sid = self.active_watch_subject().id;
                    let ep = self.playback.episode_number;
                    let _ = self.request_episode_sources(sid, Some(ep));
                }
            }
            AppAction::SetEpisodeDisplayMode(mode) => {
                self.episode_display_mode = mode;
            }
            AppAction::SetDetailEpisodeMode(mode) => {
                self.detail_episode_mode = mode;
            }
            AppAction::SetWatchViewportMode(mode) => {
                self.set_watch_viewport_mode(mode);
            }
            AppAction::TogglePageFullscreen => {
                let next = if self.watch_viewport_mode == WatchViewportMode::PageFullscreen {
                    WatchViewportMode::Normal
                } else {
                    WatchViewportMode::PageFullscreen
                };
                self.set_watch_viewport_mode(next);
            }
            AppAction::ToggleMonitorFullscreen => {
                let next = if self.watch_viewport_mode == WatchViewportMode::MonitorFullscreen {
                    WatchViewportMode::Normal
                } else {
                    WatchViewportMode::MonitorFullscreen
                };
                self.set_watch_viewport_mode(next);
            }
            AppAction::TogglePip => {
                let next = if self.watch_viewport_mode == WatchViewportMode::Pip {
                    WatchViewportMode::Normal
                } else {
                    WatchViewportMode::Pip
                };
                self.set_watch_viewport_mode(next);
            }
            AppAction::ExitSpecialViewportMode => {
                self.watch_viewport_mode = WatchViewportMode::Normal;
                self.watch_stage_hovered = false;
            }
            AppAction::ClosePipAndPause => {
                self.watch_viewport_mode = WatchViewportMode::Normal;
                self.watch_stage_hovered = false;
                if self.playback.state == PlaybackState::Playing {
                    self.set_playback_playing(false);
                }
            }
            AppAction::SetWatchStageHovered(hovered) => {
                self.watch_stage_hovered = hovered;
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
            AppAction::CacheSingleEpisode {
                subject_id,
                episode_id,
            } => {
                let Some(subject) = self.subject(subject_id).cloned() else {
                    return;
                };
                if let Some(ep) = subject.episodes.iter().find(|e| e.id == episode_id) {
                    let ep_num = ep.number.round() as u32;
                    if self.services.is_live_runtime() {
                        if let Some(src) = self
                            .sources_for_episode(subject_id, Some(ep.number))
                            .into_iter()
                            .next()
                            .cloned()
                        {
                            self.enqueue_download(NewDownloadDraft {
                                uri: src.uri,
                                title_hint: src.title,
                                subject_id: Some(subject.id),
                                episode_number: Some(ep_num),
                                intent: StorageIntent::PermanentLibrary,
                                start_paused: false,
                            });
                        } else if self.services.submit_cache_episodes(
                            subject.id,
                            subject.display_title().to_owned(),
                            vec![(ep.id, ep.number)],
                            StorageIntent::PermanentLibrary,
                            PathBuf::from(&self.settings.download.permanent_library_dir),
                        ) {
                            self.pending_download_ops = self.pending_download_ops.saturating_add(1);
                            self.push_toast(
                                format!(
                                    "正在检索《{}》第 {} 话真实资源",
                                    subject.display_title(),
                                    format_ep(ep.number)
                                ),
                                Some("将自动从 Mikan / DMHY 匹配并加入缓存队列".into()),
                                ToastSeverity::Info,
                            );
                        } else {
                            self.push_toast(
                                "无法加入缓存队列",
                                Some("当前无可用后台下载服务".into()),
                                ToastSeverity::Warning,
                            );
                        }
                    } else {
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
                        let _ = self.mutate_episode_status(
                            subject_id,
                            episode_id,
                            EpisodeStatus::Downloading,
                        );
                    }
                }
            }
            AppAction::SelectDownload(id) => {
                if self.catalog.downloads.iter().any(|d| d.id == id) {
                    self.selected_download_id = Some(id);
                }
            }
            AppAction::SetDownloadFilter(filter) => {
                self.download_filter = filter;
                if filter != DownloadFilter::ArchivedLibrary {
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
            }
            AppAction::SetDownloadSearch(query) => {
                self.download_search = query;
            }
            AppAction::SelectDownloadInspectorTab(tab) => {
                self.download_inspector_tab = tab;
            }
            AppAction::ToggleCacheInspector => {
                self.cache_inspector_open = !self.cache_inspector_open;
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
                let is_live = self.services.is_live_runtime();
                if let Some(task) = self.catalog.downloads.iter_mut().find(|t| t.id == id) {
                    let was_done = task.progress >= 0.999;
                    let was_error = task.state == DownloadState::Error;
                    task.error_message = None;
                    task.state = if was_done {
                        DownloadState::Seeding
                    } else {
                        DownloadState::Downloading
                    };
                    if !is_live && !was_done && task.download_bps == 0 {
                        task.download_bps = 5_200_000;
                        task.upload_bps = 420_000;
                        let rem = task.total_bytes.saturating_sub(task.downloaded_bytes);
                        task.eta_secs = Some(rem / task.download_bps.max(1));
                    }
                    let name = task.name.clone();
                    self.services.on_download_resumed(&id);
                    self.push_toast(
                        if was_error {
                            "正在重试任务"
                        } else {
                            "已恢复任务"
                        },
                        Some(name),
                        ToastSeverity::Success,
                    );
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
                let is_live = self.services.is_live_runtime();
                self.services.on_resume_all_downloads();
                for task in &mut self.catalog.downloads {
                    if task.state == DownloadState::Paused {
                        let done = task.progress >= 0.999;
                        task.state = if done {
                            DownloadState::Seeding
                        } else {
                            DownloadState::Downloading
                        };
                        if !is_live && !done {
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
                    if delete_files {
                        self.request_local_library_rescan(false);
                    }
                    self.push_toast(
                        if delete_files {
                            "已移除任务并删除本地文件"
                        } else {
                            "已移除下载任务（保留本地文件）"
                        },
                        Some(removed.name),
                        ToastSeverity::Info,
                    );
                }
            }
            AppAction::PlayDownloadTask(id) => {
                self.play_download_task(&id);
            }
            AppAction::OpenDeleteDownloadDialog(id) => {
                if let Some(task) = self.catalog.downloads.iter().find(|t| t.id == id) {
                    self.delete_confirm_target = Some(DeleteConfirmTarget::Download {
                        id: task.id.clone(),
                        name: task.name.clone(),
                        intent: task.intent,
                        save_dir: task.save_dir.clone(),
                    });
                    self.delete_confirm_remove_files = false;
                }
            }
            AppAction::OpenDeleteLibraryEntryDialog(file_path) => {
                if let Some(entry) = self
                    .catalog
                    .library
                    .iter()
                    .find(|e| e.file_path == file_path)
                {
                    let ep_part = entry
                        .episode
                        .map_or_else(|| "合集".into(), |e| format!("第 {} 话", format_ep(e)));
                    self.delete_confirm_target = Some(DeleteConfirmTarget::ArchivedFile {
                        title: format!("{} · {ep_part}", entry.subject_title),
                        file_path: entry.file_path.clone(),
                        intent: entry.intent,
                    });
                    self.delete_confirm_remove_files = false;
                }
            }
            AppAction::SetDeleteConfirmRemoveFiles(remove) => {
                self.delete_confirm_remove_files = remove;
            }
            AppAction::CloseDeleteConfirmDialog => {
                self.delete_confirm_target = None;
                self.delete_confirm_remove_files = false;
            }
            AppAction::ConfirmDeleteDialog => {
                let target = self.delete_confirm_target.take();
                let delete_files = self.delete_confirm_remove_files;
                self.delete_confirm_remove_files = false;
                if let Some(target) = target {
                    match target {
                        DeleteConfirmTarget::Download { id, .. } => {
                            self.dispatch(AppAction::RemoveDownload { id, delete_files });
                        }
                        DeleteConfirmTarget::ArchivedFile { file_path, .. } => {
                            self.dispatch(AppAction::RemoveLibraryEntry {
                                file_path,
                                delete_file: delete_files,
                            });
                        }
                    }
                }
            }
            AppAction::RemoveLibraryEntry {
                file_path,
                delete_file,
            } => {
                if delete_file {
                    match std::fs::remove_file(&file_path) {
                        Ok(()) => {}
                        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                        Err(err) => {
                            self.push_toast(
                                "删除本地文件失败",
                                Some(err.to_string()),
                                ToastSeverity::Error,
                            );
                            return;
                        }
                    }
                }
                let before = self.catalog.library.len();
                self.catalog.library.retain(|e| e.file_path != file_path);
                if self.catalog.library.len() < before || delete_file {
                    self.push_toast(
                        if delete_file {
                            "已删除归档文件"
                        } else {
                            "已从列表移除（保留本地文件）"
                        },
                        Some(compact_display_path(&file_path, 48)),
                        ToastSeverity::Info,
                    );
                }
                if delete_file {
                    self.request_local_library_rescan(false);
                }
            }
            AppAction::PromoteDownloadToPermanent(id) => {
                let series_name = self
                    .catalog
                    .downloads
                    .iter()
                    .find(|t| t.id == id)
                    .and_then(|t| t.subject_id)
                    .and_then(|sid| self.subject(sid))
                    .map_or_else(|| "Anime".to_owned(), |s| s.display_title().to_owned());
                let mut promoted_entry = None;
                if let Some(task) = self.catalog.downloads.iter_mut().find(|t| t.id == id) {
                    task.intent = StorageIntent::PermanentLibrary;
                    if task.hardlink_target.is_none() {
                        let parsed = parse_anime_title(&task.name);
                        let lib_root = Path::new(&self.settings.download.permanent_library_dir);
                        let path = format_jellyfin_episode_path(
                            lib_root,
                            &series_name,
                            parsed.season.unwrap_or(1),
                            task.episode_number.unwrap_or(1.0),
                            parsed.fansub_group.as_deref(),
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
                self.services.on_clear_stream_cache();
                let before = self.catalog.library.len();
                self.catalog
                    .library
                    .retain(|entry| entry.intent != StorageIntent::StreamCache);
                let removed = before.saturating_sub(self.catalog.library.len());
                self.stream_cache_used_bytes = 0;
                self.push_toast(
                    if removed > 0 {
                        format!("已清理 {removed} 项临时流缓存")
                    } else {
                        "已触发临时流缓存清理".into()
                    },
                    Some("永久媒体库硬链接文件不受影响".into()),
                    ToastSeverity::Success,
                );
                self.request_local_library_rescan(false);
            }
            AppAction::HardlinkDownload(id) => {
                if let Some(task) = self.catalog.downloads.iter().find(|d| d.id == id).cloned() {
                    let parsed = parse_anime_title(&task.name);
                    let (title, season) = task
                        .subject_id
                        .and_then(|sid| self.subject(sid))
                        .map_or((task.name.clone(), parsed.season.unwrap_or(1)), |s| {
                            (s.display_title().to_owned(), s.season_number.max(1))
                        });
                    self.services.on_hardlink_to_library(
                        &id,
                        0,
                        &title,
                        season,
                        task.episode_number.unwrap_or(1.0),
                        parsed.fansub_group.as_deref(),
                    );
                    self.push_toast(
                        "已触发 Windows NTFS 硬链接归档",
                        Some(title),
                        ToastSeverity::Success,
                    );
                }
            }
            AppAction::SetSequentialDownload(enabled) => {
                self.sequential_download_enabled = enabled;
            }
            AppAction::SetLibraryFilter(filter) => {
                self.library_filter = filter;
            }
            AppAction::SetLibraryViewMode(mode) => {
                self.library_view_mode = mode;
            }
            AppAction::OpenAddLibraryDialog => {
                self.add_library_dialog_open = true;
            }
            AppAction::CloseAddLibraryDialog => {
                self.add_library_dialog_open = false;
            }
            AppAction::AddUserLibraryPath(raw_path) => {
                self.add_user_library_path(&raw_path);
            }
            AppAction::RemoveUserLibraryPath(path_to_remove) => {
                self.remove_user_library_path(&path_to_remove);
            }
            AppAction::RescanLocalLibrary => {
                if self.request_local_library_rescan(true) {
                    self.push_toast(
                        "正在后台扫描本地媒体库",
                        Some("扫描完成后将自动更新列表".into()),
                        ToastSeverity::Info,
                    );
                } else {
                    let groups = self.local_library_group_count(LocalLibraryFilter::All);
                    let files = self.local_media_items.len();
                    self.push_toast(
                        "本地库重新扫描完成",
                        Some(format!("共索引 {groups} 部番剧 · {files} 个视频文件")),
                        ToastSeverity::Success,
                    );
                }
            }
            AppAction::PlayLocalFile {
                subject_id,
                title,
                episode_number,
                path,
            } => {
                self.play_local_file(subject_id, &title, episode_number, &path);
            }
            AppAction::OpenBangumiAccountDialog => {
                self.bangumi_dialog_open = true;
                self.bangumi_auth_error = None;
                if self.bangumi_oauth_client_id.is_empty()
                    && let Some(saved_id) = &self.settings.bangumi_oauth_client_id
                {
                    self.bangumi_oauth_client_id = saved_id.clone();
                }
            }
            AppAction::CloseBangumiAccountDialog => {
                self.bangumi_dialog_open = false;
                self.bangumi_token_input.clear();
                self.bangumi_oauth_client_secret.clear();
                self.bangumi_auth_error = None;
                if self.bangumi_oauth_waiting {
                    self.services.cancel_bangumi_oauth_login();
                    self.bangumi_oauth_waiting = false;
                    self.bangumi_auth_busy = false;
                }
            }
            AppAction::SetBangumiAuthMethod(method) => {
                self.bangumi_auth_method = method;
                self.bangumi_auth_error = None;
            }
            AppAction::SetBangumiTokenInput(token) => {
                self.bangumi_token_input = token;
                self.bangumi_auth_error = None;
            }
            AppAction::SetBangumiOAuthClientId(client_id) => {
                self.bangumi_oauth_client_id = client_id;
                self.bangumi_auth_error = None;
            }
            AppAction::SetBangumiOAuthClientSecret(client_secret) => {
                self.bangumi_oauth_client_secret = client_secret;
                self.bangumi_auth_error = None;
            }
            AppAction::SubmitBangumiTokenLogin => {
                if self.bangumi_auth_busy {
                    return;
                }
                let token = self.bangumi_token_input.trim().to_owned();
                if token.is_empty() {
                    self.bangumi_auth_error = Some("请输入 Bangumi Personal Access Token".into());
                    return;
                }
                self.bangumi_auth_error = None;
                self.bangumi_token_input.clear();

                if self.services.submit_bangumi_token_login(&token) {
                    self.bangumi_auth_busy = true;
                } else if let Some(account) = self.services.on_bangumi_connect(&token, None) {
                    let display = account
                        .nickname
                        .clone()
                        .or_else(|| account.username.clone())
                        .unwrap_or_else(|| "Bangumi".into());
                    self.settings.bangumi = account;
                    self.settings.bangumi_last_sync_unix = Some(now_unix_secs());
                    self.bangumi_dialog_open = false;
                    let _ = save_settings(&self.paths, &self.settings);
                    self.push_toast(
                        format!("已登录 Bangumi · {display}"),
                        Some("凭据已加密保存于 Windows 凭据管理器".into()),
                        ToastSeverity::Success,
                    );
                } else if !self.services.is_live_bangumi_service() {
                    self.settings.bangumi = BangumiAccountConfig {
                        user_id: None,
                        username: Some("bangumi_user".into()),
                        nickname: Some("Bangumi 离线用户".into()),
                        avatar_url: None,
                        connected: true,
                    };
                    self.settings.bangumi_last_sync_unix = Some(now_unix_secs());
                    self.bangumi_dialog_open = false;
                    self.push_toast("Bangumi 令牌已配置（离线模式）", None, ToastSeverity::Info);
                } else {
                    self.bangumi_auth_error =
                        Some("无法验证 Bangumi 令牌，请检查网络或令牌是否有效".into());
                }
            }
            AppAction::StartBangumiOAuthLogin => {
                if self.bangumi_auth_busy || self.bangumi_oauth_waiting {
                    return;
                }
                let client_id = self.bangumi_oauth_client_id.trim().to_owned();
                let client_secret = self.bangumi_oauth_client_secret.trim().to_owned();
                if client_id.is_empty() {
                    self.bangumi_auth_error = Some("请输入 Bangumi OAuth2 App ID".into());
                    return;
                }
                if client_secret.is_empty() {
                    self.bangumi_auth_error = Some("请输入 Bangumi OAuth2 App Secret".into());
                    return;
                }
                self.bangumi_auth_error = None;
                self.settings.bangumi_oauth_client_id = Some(client_id.clone());
                self.bangumi_oauth_client_secret.clear();
                let _ = save_settings(&self.paths, &self.settings);

                if self
                    .services
                    .start_bangumi_oauth_login(&client_id, &client_secret)
                {
                    self.bangumi_auth_busy = true;
                    self.bangumi_oauth_waiting = true;
                } else {
                    self.bangumi_auth_error =
                        Some("当前处于离线模式，无法启动本地 OAuth2 浏览器授权".into());
                }
            }
            AppAction::CancelBangumiOAuthLogin => {
                self.services.cancel_bangumi_oauth_login();
                self.bangumi_oauth_waiting = false;
                self.bangumi_auth_busy = false;
                self.bangumi_oauth_client_secret.clear();
                self.bangumi_auth_error = Some("已取消浏览器授权".into());
            }
            AppAction::SyncBangumiCollections => {
                if self.bangumi_session_checking || self.bangumi_sync_busy {
                    return;
                }
                if !self.settings.bangumi.connected {
                    self.push_toast(
                        "请先登录 Bangumi 账号",
                        Some("登录后即可拉取真实追番列表".into()),
                        ToastSeverity::Warning,
                    );
                    return;
                }
                if self.services.request_sync_bangumi_collections() {
                    self.bangumi_sync_busy = true;
                } else {
                    self.settings.bangumi_last_sync_unix = Some(now_unix_secs());
                    self.push_toast("已完成本地追番列表刷新", None, ToastSeverity::Info);
                }
            }
            AppAction::ConnectBangumiToken {
                access_token,
                username,
            } => {
                if access_token.trim().is_empty() {
                    self.push_toast("Bangumi 令牌不能为空", None, ToastSeverity::Warning);
                    return;
                }
                if let Some(account) = self
                    .services
                    .on_bangumi_connect(&access_token, username.as_deref())
                {
                    self.settings.bangumi = account;
                    self.settings.bangumi_last_sync_unix = Some(now_unix_secs());
                    let _ = save_settings(&self.paths, &self.settings);
                    self.push_toast("已连接 Bangumi 账号", None, ToastSeverity::Success);
                } else if !self.services.is_live_bangumi_service() {
                    self.settings.bangumi.connected = true;
                    if username.is_some() {
                        self.settings.bangumi.username = username;
                    }
                    self.push_toast("Bangumi 令牌已配置", None, ToastSeverity::Info);
                } else {
                    self.settings.bangumi = BangumiAccountConfig::default();
                    self.push_toast(
                        "Bangumi 令牌验证失败",
                        Some("Token 无效或网络不可达".into()),
                        ToastSeverity::Error,
                    );
                }
            }
            AppAction::DisconnectBangumi => {
                self.services.cancel_bangumi_oauth_login();
                self.services.on_bangumi_disconnect();
                self.settings.bangumi = BangumiAccountConfig::default();
                self.settings.bangumi_last_sync_unix = None;
                self.bangumi_auth_busy = false;
                self.bangumi_oauth_waiting = false;
                self.bangumi_sync_busy = false;
                self.bangumi_session_checking = false;
                self.bangumi_cached_session_unverified = false;
                self.bangumi_auth_error = None;
                self.bangumi_token_input.clear();
                self.bangumi_oauth_client_secret.clear();
                self.clear_all_collection_flags();
                let _ = save_settings(&self.paths, &self.settings);
                self.push_toast(
                    "已退出 Bangumi 账号",
                    Some("已清除 Windows 凭据管理器中的登录凭据".into()),
                    ToastSeverity::Info,
                );
            }
            AppAction::ToggleCommandPalette => {
                self.command_palette_open = !self.command_palette_open;
                if self.command_palette_open {
                    self.command_query.clear();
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
                if let Some(u) = uri {
                    self.new_download_draft.uri = u;
                }
            }
            AppAction::CloseNewDownloadDialog => {
                self.new_download_dialog_open = false;
            }
            AppAction::DismissToast(id) => {
                self.toasts.retain(|t| t.id != id);
            }
            AppAction::SetTheme(theme) => {
                self.settings.theme = theme;
            }
            AppAction::SetColorfulDomains(enabled) => {
                self.settings.colorful_domains = enabled;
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
            AppAction::SetSuperResolution(pref) => {
                self.settings.player.super_resolution = pref;
                self.apply_video_enhancement_settings();
            }
            AppAction::SetVsrQuality(level) => {
                self.settings.player.vsr_quality = level.clamp(1, 4);
                self.apply_video_enhancement_settings();
            }
            AppAction::SetAnime4kPreset(preset) => {
                self.settings.player.anime4k_preset = preset;
                self.apply_video_enhancement_settings();
            }
            AppAction::SetHdrMode(mode) => {
                self.settings.player.hdr_mode = mode;
                self.apply_video_enhancement_settings();
            }
            AppAction::CycleSuperResolution => {
                let next = self.settings.player.super_resolution.next();
                self.settings.player.super_resolution = next;
                self.apply_video_enhancement_settings();
                self.push_toast(
                    format!("超分辨率：{}", next.label_zh()),
                    self.playback.enhancement.fallback_reason.clone(),
                    ToastSeverity::Info,
                );
            }
            AppAction::CycleHdrMode => {
                let next = self.settings.player.hdr_mode.next();
                self.settings.player.hdr_mode = next;
                self.apply_video_enhancement_settings();
                self.push_toast(
                    format!("HDR 模式：{}", next.label_zh()),
                    None,
                    ToastSeverity::Info,
                );
            }
            AppAction::SetDefaultPlaybackSpeed(speed) => {
                let clamped = speed.clamp(0.25, 4.0);
                self.settings.player.default_speed = clamped;
                self.apply_playback_speed(clamped);
                let _ = save_settings(&self.paths, &self.settings);
            }
            AppAction::SetAutoPlayNext(enabled) => {
                self.settings.player.auto_play_next = enabled;
                if !enabled {
                    self.playback.auto_next_countdown_secs = None;
                }
                let _ = save_settings(&self.paths, &self.settings);
            }
            AppAction::SetAutoMarkWatched(enabled) => {
                self.settings.player.auto_mark_watched = enabled;
                let _ = save_settings(&self.paths, &self.settings);
            }
            AppAction::SetAutoMarkThreshold(threshold) => {
                self.settings.player.auto_mark_watched_threshold = threshold.clamp(0.5, 0.99);
                let _ = save_settings(&self.paths, &self.settings);
            }
            AppAction::SetProxyMode(mode) => {
                self.settings.proxy.mode = mode;
                if mode == ProxyMode::System {
                    self.detected_system_proxy = resolve_system_proxy_url();
                }
                self.apply_proxy_change();
            }
            AppAction::SetProxyProtocol(protocol) => {
                self.settings.proxy.protocol = protocol;
                self.apply_proxy_change();
            }
            AppAction::SetProxyHost(host) => {
                self.settings.proxy.host = host.trim().to_owned();
                self.apply_proxy_change();
            }
            AppAction::SetProxyPort(port_str) => {
                if let Ok(port) = port_str.trim().parse::<u16>()
                    && port > 0
                {
                    self.settings.proxy.port = port;
                    self.apply_proxy_change();
                }
            }
            AppAction::SetProxyUsername(username) => {
                self.settings.proxy.username = username.trim().to_owned();
                self.apply_proxy_change();
            }
            AppAction::SetProxyPassword(password) => {
                self.settings.proxy.password = password;
                self.apply_proxy_change();
            }
            AppAction::SetProxyBtSocks5(enabled) => {
                self.settings.proxy.apply_to_bt_socks5 = enabled;
                self.apply_proxy_change();
                self.push_toast(
                    if enabled {
                        "已开启 BT 下载 SOCKS5 代理"
                    } else {
                        "已关闭 BT 下载代理"
                    },
                    Some("BT 会话代理设置将在下次重启下载引擎后完全生效".into()),
                    ToastSeverity::Info,
                );
            }
            AppAction::TestProxyConnectivity => {
                if self.settings.proxy.mode == ProxyMode::System {
                    self.detected_system_proxy = resolve_system_proxy_url();
                }
                if !self.proxy_test_busy {
                    if self.services.submit_proxy_test(self.settings.proxy.clone()) {
                        self.proxy_test_busy = true;
                        self.proxy_test_result = None;
                    } else {
                        self.proxy_test_result = Some(ProxyTestResult {
                            success: false,
                            latency_ms: None,
                            message: "离线模式无法探测网络代理".into(),
                        });
                    }
                }
            }
            AppAction::SetDhtEnabled(enabled) => {
                self.settings.download.enable_dht = enabled;
            }
            AppAction::SetStreamCacheQuota(gib) => {
                let clamped = gib.clamp(4, 512);
                self.settings.download.stream_cache_quota_gib = clamped;
                self.apply_storage_domain_change(
                    &format!("已更新流缓存配额为 {clamped} GiB"),
                    self.settings.download.stream_cache_dir.clone(),
                );
            }
            AppAction::SetStreamCacheDir(raw_path) => {
                self.update_download_dir(true, &raw_path);
            }
            AppAction::SetPermanentLibraryDir(raw_path) => {
                self.update_download_dir(false, &raw_path);
            }
            AppAction::ResetDownloadDirsToDefault => {
                let default_cache = self.paths.stream_cache_dir().to_string_lossy().into_owned();
                let default_perm = self
                    .paths
                    .default_permanent_library_dir()
                    .to_string_lossy()
                    .into_owned();
                if let Err(err) = std::fs::create_dir_all(&default_cache)
                    .and_then(|()| std::fs::create_dir_all(&default_perm))
                {
                    self.push_toast(
                        "恢复默认目录失败",
                        Some(err.to_string()),
                        ToastSeverity::Error,
                    );
                } else {
                    self.settings.download.stream_cache_dir = default_cache;
                    self.settings.download.permanent_library_dir = default_perm;
                    self.apply_storage_domain_change(
                        "已恢复默认缓存与媒体库目录",
                        self.settings.download.stream_cache_dir.clone(),
                    );
                }
            }
            AppAction::OpenSourceDialog(tab) => {
                self.source_dialog_open = true;
                self.source_dialog_tab = tab;
            }
            AppAction::CloseSourceDialog => {
                self.source_dialog_open = false;
            }
            AppAction::SetSourceDialogTab(tab) => {
                self.source_dialog_tab = tab;
            }
            AppAction::ToggleStreamingSource { id, enabled } => {
                if let Some(src) = self
                    .settings
                    .streaming_sources
                    .iter_mut()
                    .find(|s| s.id == id)
                {
                    src.enabled = enabled;
                    let name = src.name.clone();
                    self.apply_streaming_sources_update();
                    self.push_toast(
                        format!(
                            "{}：{}",
                            if enabled {
                                "已启用源"
                            } else {
                                "已停用源"
                            },
                            name
                        ),
                        None,
                        ToastSeverity::Info,
                    );
                }
            }
            AppAction::RemoveStreamingSource(id) => {
                if let Some(pos) = self
                    .settings
                    .streaming_sources
                    .iter()
                    .position(|s| s.id == id)
                {
                    let removed = self.settings.streaming_sources.remove(pos);
                    self.apply_streaming_sources_update();
                    self.push_toast(
                        format!("已移除数据源：{}", removed.name),
                        None,
                        ToastSeverity::Info,
                    );
                }
            }
            AppAction::UpsertStreamingSource(cfg) => {
                let name = cfg.name.clone();
                if let Some(existing) = self
                    .settings
                    .streaming_sources
                    .iter_mut()
                    .find(|s| s.id == cfg.id)
                {
                    *existing = cfg;
                } else {
                    self.settings.streaming_sources.push(cfg);
                }
                self.source_dialog_open = false;
                self.apply_streaming_sources_update();
                self.push_toast(
                    format!("已添加/更新流媒体源：{name}"),
                    Some("已热重载并保存至本地配置".into()),
                    ToastSeverity::Success,
                );
            }
            AppAction::ResetDefaultStreamingSources => {
                self.settings.streaming_sources = default_streaming_sources();
                self.settings.source_subscriptions.clear();
                self.apply_streaming_sources_update();
                self.push_toast(
                    "已恢复默认内置数据源（BT / RSS）",
                    None,
                    ToastSeverity::Info,
                );
            }
            AppAction::ImportSourcesFromJson(raw) => match parse_animeko_sources_json(&raw, None) {
                Ok(parsed) => {
                    let count = parsed.len();
                    for item in parsed {
                        if let Some(existing) = self
                            .settings
                            .streaming_sources
                            .iter_mut()
                            .find(|s| s.id == item.id)
                        {
                            *existing = item;
                        } else {
                            self.settings.streaming_sources.push(item);
                        }
                    }
                    self.source_dialog_open = false;
                    self.apply_streaming_sources_update();
                    self.push_toast(
                        format!("成功导入 {count} 个流媒体源"),
                        Some("已立即启用并保存".into()),
                        ToastSeverity::Success,
                    );
                }
                Err(err) => {
                    self.push_toast(
                        "导入规则 JSON 失败",
                        Some(err.to_string()),
                        ToastSeverity::Error,
                    );
                }
            },
            AppAction::AddSourceSubscription { name, url } => {
                let trimmed_url = url.trim().to_owned();
                if trimmed_url.is_empty() {
                    self.push_toast("请输入订阅地址 URL", None, ToastSeverity::Warning);
                    return;
                }
                let sub_name = if name.trim().is_empty() {
                    trimmed_url
                        .split('/')
                        .rfind(|s| !s.is_empty())
                        .unwrap_or("Animeko 订阅")
                        .to_owned()
                } else {
                    name.trim().to_owned()
                };
                let sub_id = if let Some(existing) = self
                    .settings
                    .source_subscriptions
                    .iter_mut()
                    .find(|s| s.url == trimmed_url)
                {
                    existing.name = sub_name;
                    existing.enabled = true;
                    existing.id.clone()
                } else {
                    let id = format!(
                        "sub-{:x}",
                        now_unix_secs()
                            .wrapping_add(self.settings.source_subscriptions.len() as u64)
                    );
                    self.settings
                        .source_subscriptions
                        .push(SourceSubscriptionConfig {
                            id: id.clone(),
                            name: sub_name,
                            url: trimmed_url,
                            enabled: true,
                            last_updated_unix: None,
                            source_count: 0,
                            last_error: None,
                        });
                    id
                };
                self.source_dialog_open = false;
                let _ = save_settings(&self.paths, &self.settings);
                self.dispatch(AppAction::RefreshSourceSubscription(sub_id));
            }
            AppAction::ToggleSourceSubscription { id, enabled } => {
                let mut target_url = None;
                let mut sub_name = String::new();
                if let Some(sub) = self
                    .settings
                    .source_subscriptions
                    .iter_mut()
                    .find(|s| s.id == id)
                {
                    sub.enabled = enabled;
                    target_url = Some(sub.url.clone());
                    sub_name = sub.name.clone();
                }
                if let Some(url) = target_url {
                    for src in &mut self.settings.streaming_sources {
                        if src.subscription_url.as_deref() == Some(url.as_str()) {
                            src.enabled = enabled;
                        }
                    }
                    self.apply_streaming_sources_update();
                    self.push_toast(
                        format!(
                            "{}订阅：{}",
                            if enabled { "已启用" } else { "已停用" },
                            sub_name
                        ),
                        None,
                        ToastSeverity::Info,
                    );
                }
            }
            AppAction::RefreshSourceSubscription(id) => {
                if let Some(sub) = self
                    .settings
                    .source_subscriptions
                    .iter()
                    .find(|s| s.id == id)
                    .cloned()
                {
                    if self
                        .services
                        .submit_fetch_source_subscription(sub.id.clone(), sub.url.clone())
                    {
                        self.pending_subscription_syncs =
                            self.pending_subscription_syncs.saturating_add(1);
                        self.push_toast(
                            format!("正在拉取 Animeko 订阅：{}", sub.name),
                            Some(sub.url),
                            ToastSeverity::Info,
                        );
                    } else {
                        self.push_toast(
                            "离线/测试模式无法拉取远程订阅",
                            None,
                            ToastSeverity::Warning,
                        );
                    }
                }
            }
            AppAction::RefreshAllSourceSubscriptions => {
                let enabled_subs: Vec<_> = self
                    .settings
                    .source_subscriptions
                    .iter()
                    .filter(|s| s.enabled)
                    .cloned()
                    .collect();
                if enabled_subs.is_empty() {
                    self.push_toast("暂无启用的远程订阅", None, ToastSeverity::Info);
                } else {
                    let mut queued = 0usize;
                    for sub in enabled_subs {
                        if self
                            .services
                            .submit_fetch_source_subscription(sub.id, sub.url)
                        {
                            self.pending_subscription_syncs =
                                self.pending_subscription_syncs.saturating_add(1);
                            queued += 1;
                        }
                    }
                    if queued > 0 {
                        self.push_toast(
                            format!("正在刷新 {queued} 个远程订阅源"),
                            None,
                            ToastSeverity::Info,
                        );
                    }
                }
            }
            AppAction::RemoveSourceSubscription(id) => {
                if let Some(pos) = self
                    .settings
                    .source_subscriptions
                    .iter()
                    .position(|s| s.id == id)
                {
                    let removed = self.settings.source_subscriptions.remove(pos);
                    self.settings
                        .streaming_sources
                        .retain(|s| s.subscription_url.as_deref() != Some(removed.url.as_str()));
                    self.apply_streaming_sources_update();
                    self.push_toast(
                        format!("已移除订阅及对应源：{}", removed.name),
                        None,
                        ToastSeverity::Info,
                    );
                }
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
                    self.playback.volume = self.settings.player.volume;
                    self.playback.speed = self.settings.player.default_speed.clamp(0.25, 4.0);
                    self.apply_video_enhancement_settings();
                    self.services
                        .on_streaming_sources_changed(&self.settings.streaming_sources);
                    self.services.on_proxy_changed(&self.settings.proxy);
                    self.services.on_source_preferences_changed(&self.settings);
                    self.request_local_library_rescan(false);
                    self.push_toast("已重新载入本地设置", None, ToastSeverity::Info);
                }
                Err(err) => self.push_toast(
                    "读取本地设置失败",
                    Some(err.to_string()),
                    ToastSeverity::Error,
                ),
            },
            AppAction::QuickFollowCurrentAnimeRss => {
                let subject = self.active_watch_subject().clone();
                let subject_id = subject.id;
                let title = subject.display_title().trim().to_owned();
                if subject_id > 0 && !title.is_empty() {
                    if let Some(existing) = self.rss_store.rules.iter().find(|r| {
                        matches!(r.kind, RssRuleKind::SingleAnime { subject_id: sid, .. } if sid == subject_id)
                    }) {
                        let name = existing.name.clone();
                        self.download_filter = DownloadFilter::RssSubscriptions;
                        self.push_toast(
                            format!("已开启「{name}」RSS 自动追新"),
                            Some("可在「缓存 → RSS 追新」查看或编辑规则".into()),
                            ToastSeverity::Info,
                        );
                    } else {
                        let current_src = self
                            .sources_for_episode(subject_id, Some(self.playback.episode_number))
                            .into_iter()
                            .next()
                            .cloned();
                        let fansub = current_src
                            .as_ref()
                            .and_then(|s| s.fansub_group.clone());
                        let resolution = current_src
                            .as_ref()
                            .and_then(|s| s.resolution.clone())
                            .or_else(|| Some("1080p".into()));
                        let min_ep = self.playback.episode_number.max(1.0);
                        let rule_id = format!("rss-bg-{subject_id}-{}", now_unix_secs());
                        let rule = RssSubscriptionRule {
                            id: rule_id,
                            name: title.clone(),
                            enabled: true,
                            kind: RssRuleKind::SingleAnime {
                                subject_id,
                                title: title.clone(),
                                min_episode: min_ep,
                            },
                            rss_url: None,
                            include_regex: String::new(),
                            exclude_regex: String::new(),
                            preferred_fansub: fansub,
                            preferred_resolution: resolution,
                            action: RssRuleAction::AutoDownload,
                            created_at_unix: now_unix_secs(),
                            last_checked_unix: None,
                        };
                        self.rss_store.rules.insert(0, rule);
                        self.save_rss_store();
                        self.trigger_rss_poll_now(false);
                        self.push_toast(
                            format!("已开启《{title}》RSS 自动追新"),
                            Some(format!("将从第 {} 话起自动检测并下载入库", format_ep(min_ep))),
                            ToastSeverity::Success,
                        );
                    }
                }
            }
            AppAction::OpenRssRuleDialog(rule_id) => {
                self.rss_editing_rule = rule_id
                    .as_deref()
                    .and_then(|id| self.rss_store.rules.iter().find(|r| r.id == id).cloned());
                self.rss_rule_dialog_open = true;
            }
            AppAction::CloseRssRuleDialog => {
                self.rss_rule_dialog_open = false;
                self.rss_editing_rule = None;
            }
            AppAction::SaveRssRule(boxed_rule) => {
                let mut rule = *boxed_rule;
                if rule.id.trim().is_empty() {
                    rule.id = format!("rss-rule-{}", now_unix_secs());
                }
                if rule.created_at_unix == 0 {
                    rule.created_at_unix = now_unix_secs();
                }
                if let Some(existing) = self.rss_store.rules.iter_mut().find(|r| r.id == rule.id) {
                    *existing = rule.clone();
                } else {
                    self.rss_store.rules.insert(0, rule.clone());
                }
                self.save_rss_store();
                self.rss_rule_dialog_open = false;
                self.rss_editing_rule = None;
                self.push_toast(
                    format!("已保存 RSS 追新规则「{}」", rule.name),
                    None,
                    ToastSeverity::Success,
                );
            }
            AppAction::DeleteRssRule(rule_id) => {
                let prev = self.rss_store.rules.len();
                self.rss_store.rules.retain(|r| r.id != rule_id);
                if self.rss_store.rules.len() != prev {
                    self.save_rss_store();
                    self.push_toast("已删除 RSS 追新规则", None, ToastSeverity::Info);
                }
            }
            AppAction::ToggleRssRuleEnabled(rule_id) => {
                if let Some(rule) = self.rss_store.rules.iter_mut().find(|r| r.id == rule_id) {
                    rule.enabled = !rule.enabled;
                    self.save_rss_store();
                }
            }
            AppAction::TriggerRssCheckNow => {
                self.trigger_rss_poll_now(true);
            }
            AppAction::SetRssPollIntervalMins(mins) => {
                self.rss_store.poll_interval_mins = mins.clamp(5, 360);
                self.save_rss_store();
            }
            AppAction::SetRssWindowsNotifications(enabled) => {
                self.rss_store.windows_notifications_enabled = enabled;
                self.save_rss_store();
            }
            AppAction::SetWatchSourceSearchQuery(query) => {
                self.watch_source_search_query = query;
            }
            AppAction::TriggerWatchSourceCustomSearch => {
                let keyword = self.watch_source_search_query.trim().to_owned();
                if keyword.is_empty() {
                    if self.playback.subject_id > 0 {
                        let _ = self.request_episode_sources(
                            self.playback.subject_id,
                            (self.playback.episode_number > 0.0)
                                .then_some(self.playback.episode_number),
                        );
                    }
                } else {
                    let sid = self.playback.subject_id;
                    let ep = (self.playback.episode_number > 0.0)
                        .then_some(self.playback.episode_number);
                    let ep_num = ep.unwrap_or(self.playback.episode_number);
                    let mut query = SourceQuery::new(&keyword).with_subject(sid);
                    if let Some(sub) = self.subject(sid) {
                        query = query.with_fallback_keyword(sub.display_title().to_owned());
                    }
                    if let Some(e) = ep {
                        query = query.with_episode(e);
                    }
                    if self
                        .services
                        .submit_sources_query(sid, ep_num, query.clone())
                    {
                        self.pending_sources_queries =
                            self.pending_sources_queries.saturating_add(1);
                        self.pending_sources_target = Some((sid, ep_num));
                    } else if let Some(mut items) = self.services.query_sources(&query) {
                        self.apply_source_memory_bonus(sid, &mut items);
                        self.sources_subject_id = Some(sid);
                        self.sources_episode = Some(ep_num);
                        self.catalog.sources = items;
                    }
                }
            }
            AppAction::SaveWatchSourceAlias => {
                let sid = self.playback.subject_id;
                let alias = self.watch_source_search_query.trim().to_owned();
                if sid > 0 && !alias.is_empty() {
                    let entry = self.source_memory.subjects.entry(sid).or_insert_with(|| {
                        SubjectSourceMemory {
                            subject_id: sid,
                            ..Default::default()
                        }
                    });
                    if !entry.custom_search_aliases.iter().any(|a| a == &alias) {
                        entry.custom_search_aliases.push(alias.clone());
                        self.save_source_memory();
                    }
                    self.push_toast("已保存番剧搜索别名", Some(alias), ToastSeverity::Success);
                }
            }
            AppAction::SetWatchSourceProtocolFilter(proto) => {
                self.watch_source_protocol_filter = proto;
            }
            AppAction::SetWatchSourceResolutionFilter(res) => {
                self.watch_source_resolution_filter = res;
            }
            AppAction::SetWatchSourceSubtitleFilter(sub) => {
                self.watch_source_subtitle_filter = sub;
            }
            AppAction::SetWatchSourceFansubFilter(fansub) => {
                self.watch_source_fansub_filter = fansub;
            }
            AppAction::ClearWatchSourceFilters => {
                self.watch_source_protocol_filter = None;
                self.watch_source_resolution_filter = None;
                self.watch_source_subtitle_filter = None;
                self.watch_source_fansub_filter = None;
            }
            AppAction::SetPreferredFansubGroups(raw) => {
                self.settings.preferred_fansub_groups = parse_comma_list(&raw);
                self.services.on_source_preferences_changed(&self.settings);
                let _ = save_settings(&self.paths, &self.settings);
            }
            AppAction::SetPreferredSubtitleLangs(raw) => {
                self.settings.preferred_subtitle_langs = parse_comma_list(&raw);
                self.services.on_source_preferences_changed(&self.settings);
                let _ = save_settings(&self.paths, &self.settings);
            }
            AppAction::SkipOpEd => {
                self.trigger_skip_op_ed();
            }
            AppAction::SetAutoSkipOpEd(enabled) => {
                self.settings.player.auto_skip_op_ed = enabled;
                let _ = save_settings(&self.paths, &self.settings);
            }
            AppAction::SetFixedSkipSecs(secs) => {
                self.settings.player.fixed_skip_secs = secs.clamp(15, 180);
                self.recompute_skip_segments();
                let _ = save_settings(&self.paths, &self.settings);
            }
            AppAction::LoadMoreTracking => {
                self.tracking_visible_limit = self.tracking_visible_limit.saturating_add(36);
            }
            AppAction::LoadMoreDetailEpisodes => {
                self.detail_episode_limit = self.detail_episode_limit.saturating_add(48);
            }
            AppAction::ToggleSettingsShowAllSources => {
                self.settings_show_all_sources = !self.settings_show_all_sources;
            }
        }

        // Navigating away from Route::Watch(_) always restores Normal viewport mode cleanly,
        // saves resume progress, and updates the background player pump's watch-surface active flag.
        let now_on_watch = matches!(self.route, Route::Watch(_));
        if was_on_watch && !now_on_watch {
            self.save_current_playback_resume(true);
            self.playback.auto_next_countdown_secs = None;
            self.watch_overlay_panel = WatchOverlayPanel::None;
        }
        if !now_on_watch {
            self.watch_viewport_mode = WatchViewportMode::Normal;
            self.watch_stage_hovered = false;
        }
        if now_on_watch != was_on_watch {
            self.services.set_watch_surface_active(now_on_watch);
        }
    }

    fn set_watch_viewport_mode(&mut self, mode: WatchViewportMode) {
        self.watch_stage_hovered = false;
        if matches!(self.route, Route::Watch(_)) {
            self.watch_viewport_mode = mode;
        } else {
            self.watch_viewport_mode = WatchViewportMode::Normal;
        }
    }

    fn apply_video_enhancement_settings(&mut self) {
        self.settings.player.vsr_quality = self.settings.player.vsr_quality.clamp(1, 4);
        self.playback
            .enhancement
            .sync_from_settings(&self.settings.player);
        self.services
            .on_video_enhancement_changed(&self.settings.player);
        if let Some(telemetry) = self.services.query_enhancement_telemetry() {
            self.playback.enhancement = telemetry;
        }
        let _ = save_settings(&self.paths, &self.settings);
    }

    /// Returns `true` when Watch is active in Page Fullscreen, Monitor Fullscreen, or PiP mode.
    #[must_use]
    pub fn is_special_watch_viewport(&self) -> bool {
        matches!(self.route, Route::Watch(_)) && self.watch_viewport_mode.is_special()
    }

    /// Shows the Watch top-left video overlay only when paused/buffering or hovered by the pointer.
    #[must_use]
    pub fn should_show_watch_overlay(&self) -> bool {
        self.watch_stage_hovered || self.playback.state != PlaybackState::Playing
    }

    fn set_playback_playing(&mut self, playing: bool) {
        if playing
            && self.services.is_live_runtime()
            && self.playback.state == PlaybackState::Idle
            && self.playback.stream_uri.is_empty()
            && let Route::Watch(subject_id) = self.route
            && subject_id > 0
        {
            let ep = self.playback.episode_number;
            self.pending_autoplay_target = Some((subject_id, ep));
            self.playback.state = PlaybackState::Buffering;
            self.playback.source_label = "正在自动检索最佳数据源…".into();
            let _ = self.request_episode_sources(subject_id, (ep > 0.0).then_some(ep));
            return;
        }
        self.playback.state = if playing {
            PlaybackState::Playing
        } else {
            PlaybackState::Paused
        };
        if !playing {
            self.save_current_playback_resume(true);
        } else {
            self.playback.auto_next_countdown_secs = None;
        }
        self.services.on_playback_set_playing(playing);
    }

    fn seek_playback_to(&mut self, pos: f64) {
        let clamped = if self.playback.duration_secs > 0.0 {
            pos.clamp(0.0, self.playback.duration_secs)
        } else {
            pos.max(0.0)
        };
        self.playback.position_secs = clamped;
        if self.playback.buffered_until_secs < clamped + 60.0 {
            self.playback.buffered_until_secs = (clamped + 180.0).min(self.playback.duration_secs);
        }
        self.services.on_playback_seek(clamped);
        self.save_current_playback_resume(true);
        self.maybe_auto_mark_current_episode_watched();
    }

    fn set_playback_volume(&mut self, vol: f32) {
        let clamped = vol.clamp(0.0, 1.0);
        self.playback.volume = clamped;
        self.settings.player.volume = clamped;
        self.playback.muted = clamped <= 0.001;
        self.services.on_playback_volume(clamped);
    }

    /// Returns `(subject_id, episode_id)` for the episode `delta` steps from the current playback
    /// episode (`-1` = previous, `+1` = next), if one exists.
    #[must_use]
    pub fn adjacent_episode_target(&self, delta: isize) -> Option<(SubjectId, u64)> {
        let subject_id = match self.route {
            Route::Watch(id) if id > 0 => id,
            _ => self.playback.subject_id,
        };
        if subject_id == 0 {
            return None;
        }
        let subject = self.subject(subject_id)?;
        if subject.episodes.is_empty() {
            return None;
        }
        let cur_idx = subject
            .episodes
            .iter()
            .position(|ep| ep.id == self.playback.episode_id)
            .or_else(|| {
                subject
                    .episodes
                    .iter()
                    .position(|ep| (ep.number - self.playback.episode_number).abs() < 0.01)
            })?;
        let target_idx = cur_idx.checked_add_signed(delta)?;
        let target_ep = subject.episodes.get(target_idx)?;
        Some((subject.id, target_ep.id))
    }

    /// Returns `true` when stepping `delta` episodes from the current playback episode is valid.
    #[must_use]
    pub fn can_step_episode(&self, delta: isize) -> bool {
        self.adjacent_episode_target(delta).is_some()
    }

    // -------------------------------------------------------------------------
    // Queries & Derived View Models
    // -------------------------------------------------------------------------

    fn rebuild_subject_index(&mut self) {
        self.subject_index = build_subject_index(&self.catalog.subjects);
        self.bump_catalog_revision();
    }

    fn bump_catalog_revision(&mut self) {
        self.catalog_revision = self.catalog_revision.saturating_add(1);
        if let Ok(mut guard) = self.rec_cache.write() {
            *guard = None;
        }
    }

    fn push_subject(&mut self, subject: BangumiSubject) {
        let idx = self.catalog.subjects.len();
        self.subject_index.insert(subject.id, idx);
        self.catalog.subjects.push(subject);
        self.bump_catalog_revision();
    }

    fn replace_subjects(&mut self, subjects: Vec<BangumiSubject>) {
        self.catalog.subjects = subjects;
        self.rebuild_subject_index();
    }

    fn subject_index_in_sync(&self) -> bool {
        let len = self.catalog.subjects.len();
        if self.subject_index.len() != len {
            return false;
        }
        if len == 0 {
            return true;
        }
        let first_ok = self.subject_index.get(&self.catalog.subjects[0].id) == Some(&0);
        let last_ok =
            self.subject_index.get(&self.catalog.subjects[len - 1].id) == Some(&(len - 1));
        first_ok && last_ok
    }

    #[must_use]
    pub fn subject(&self, subject_id: SubjectId) -> Option<&BangumiSubject> {
        if let Some(&idx) = self.subject_index.get(&subject_id)
            && let Some(sub) = self.catalog.subjects.get(idx)
            && sub.id == subject_id
        {
            return Some(sub);
        }
        if self.subject_index_in_sync() {
            return None;
        }
        self.catalog.subjects.iter().find(|s| s.id == subject_id)
    }

    fn subject_mut(&mut self, subject_id: SubjectId) -> Option<&mut BangumiSubject> {
        if let Some(&idx) = self.subject_index.get(&subject_id)
            && self
                .catalog
                .subjects
                .get(idx)
                .is_some_and(|s| s.id == subject_id)
        {
            return self.catalog.subjects.get_mut(idx);
        }
        if !self.subject_index_in_sync() {
            self.rebuild_subject_index();
            if let Some(&idx) = self.subject_index.get(&subject_id) {
                return self.catalog.subjects.get_mut(idx);
            }
        }
        None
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

    /// Bangumi trending / popular anime in live heat order.
    #[must_use]
    pub fn trending_subjects(&self) -> Vec<&BangumiSubject> {
        let mut items: Vec<&BangumiSubject> = self
            .trending_subject_ids
            .iter()
            .filter_map(|&id| self.subject(id))
            .collect();
        if items.is_empty() {
            items = self.catalog.subjects.iter().collect();
        }
        items
    }

    /// Bangumi top-ranked anime masterpieces ordered by Bangumi rank / score.
    #[must_use]
    pub fn top_ranked_subjects(&self) -> Vec<&AnimeSubject> {
        let mut items: Vec<&AnimeSubject> = self
            .top_ranked_subject_ids
            .iter()
            .filter_map(|&id| self.subject(id))
            .filter(|s| s.rank.is_some() || s.score > 0.0)
            .collect();
        if items.is_empty() {
            items = self.catalog.subjects.iter().collect();
            items.sort_by(|a, b| {
                a.rank
                    .unwrap_or(u32::MAX)
                    .cmp(&b.rank.unwrap_or(u32::MAX))
                    .then_with(|| b.score.total_cmp(&a.score))
            });
        }
        items
    }

    /// Inspects the user's `Watching` / `Done` anime tags (e.g. *葬送的芙莉莲* → `奇幻 / 治愈 / 冒险`)
    /// and ranks unwatched/other Bangumi subjects by shared tag overlap + Bangumi score.
    ///
    /// Returns `(reason_label, ranked_subjects)`.
    #[must_use]
    pub fn same_type_recommendations(&self) -> (String, Vec<&AnimeSubject>) {
        let (reason, _tags, items) = self.same_type_recommendations_detailed();
        (reason, items)
    }

    fn recommendation_cache_key(&self) -> RecommendationCacheKey {
        RecommendationCacheKey {
            catalog_revision: self.catalog_revision,
            subject_count: self.catalog.subjects.len(),
            first_sig: self.catalog.subjects.first().map(|s| (s.id, s.collection)),
            last_sig: self.catalog.subjects.last().map(|s| (s.id, s.collection)),
            active_subject_id: self.playback.subject_id,
        }
    }

    fn ensure_recommendation_cache(&self) -> RecommendationCache {
        let key = self.recommendation_cache_key();
        if let Ok(guard) = self.rec_cache.read()
            && let Some(cached) = guard.as_ref()
            && cached.key == key
        {
            return cached.clone();
        }

        let mut watched_or_watching: Vec<&AnimeSubject> = self
            .catalog
            .subjects
            .iter()
            .filter(|s| {
                matches!(
                    s.collection,
                    Some(CollectionStatus::Watching | CollectionStatus::Done)
                )
            })
            .collect();

        // Prioritize the user's currently active Watching anime (if it has genre tags),
        // then Watching subjects with curated genre tags & highest Bangumi score.
        let active_sid = self.playback.subject_id;
        watched_or_watching.sort_by(|a, b| {
            let a_active = a.id == active_sid && a.tags.iter().any(|t| is_curated_genre_tag(t));
            let b_active = b.id == active_sid && b.tags.iter().any(|t| is_curated_genre_tag(t));
            let a_watching = a.collection == Some(CollectionStatus::Watching);
            let b_watching = b.collection == Some(CollectionStatus::Watching);
            let a_has_curated = a.tags.iter().any(|t| is_curated_genre_tag(t));
            let b_has_curated = b.tags.iter().any(|t| is_curated_genre_tag(t));
            let a_has_tags = a.tags.iter().any(|t| is_meaningful_genre_tag(t));
            let b_has_tags = b.tags.iter().any(|t| is_meaningful_genre_tag(t));
            b_active
                .cmp(&a_active)
                .then_with(|| b_watching.cmp(&a_watching))
                .then_with(|| b_has_curated.cmp(&a_has_curated))
                .then_with(|| b_has_tags.cmp(&a_has_tags))
                .then_with(|| b.score.total_cmp(&a.score))
        });

        let anchor = watched_or_watching.first().copied();
        let watched_ids: HashSet<SubjectId> = watched_or_watching.iter().map(|s| s.id).collect();

        let mut taste_weights: HashMap<String, f32> = HashMap::new();
        let mut profile_tags: HashSet<String> = HashSet::new();
        for sub in &watched_or_watching {
            let base = if sub.collection == Some(CollectionStatus::Watching) {
                1.5
            } else {
                1.0
            };
            let anchor_boost = if anchor.is_some_and(|a| a.id == sub.id) {
                1.8
            } else {
                0.0
            };
            for tag in sub.tags.iter().filter(|t| is_meaningful_genre_tag(t)) {
                let lower = tag.to_lowercase();
                profile_tags.insert(lower.clone());
                let genre_mult = if is_curated_genre_tag(tag) { 1.4 } else { 0.8 };
                *taste_weights.entry(lower).or_insert(0.0) += (base + anchor_boost) * genre_mult;
            }
        }

        let mut anchor_tags: Vec<String> = anchor
            .map(|a| {
                let mut curated: Vec<String> = a
                    .tags
                    .iter()
                    .filter(|t| is_curated_genre_tag(t))
                    .take(3)
                    .cloned()
                    .collect();
                if curated.len() < 3 {
                    for t in a.tags.iter().filter(|t| is_meaningful_genre_tag(t)) {
                        if !curated.iter().any(|existing| existing == t) {
                            curated.push(t.clone());
                            if curated.len() >= 3 {
                                break;
                            }
                        }
                    }
                }
                curated
            })
            .unwrap_or_default();

        if anchor_tags.is_empty() {
            let mut ranked_tags: Vec<(String, f32)> =
                taste_weights.iter().map(|(k, &w)| (k.clone(), w)).collect();
            ranked_tags.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            anchor_tags = ranked_tags.into_iter().take(3).map(|(k, _)| k).collect();
        }

        let score_candidate = |sub: &AnimeSubject| -> (usize, f32) {
            let mut overlap_count = 0usize;
            let mut overlap_weight = 0.0f32;
            for tag in sub.tags.iter().filter(|t| is_meaningful_genre_tag(t)) {
                if let Some(&w) = taste_weights.get(&tag.to_lowercase()) {
                    overlap_count += 1;
                    overlap_weight += w;
                }
            }
            let cover_bonus = if sub.cover_url().starts_with("http") {
                1.2
            } else {
                0.0
            };
            let total = overlap_weight * 3.0 + sub.score.max(0.0) * 0.55 + cover_bonus;
            (overlap_count, total)
        };

        // Prefer unwatched / non-Watching / non-Done Bangumi subjects first.
        let mut primary: Vec<(&AnimeSubject, usize, f32)> = self
            .catalog
            .subjects
            .iter()
            .filter(|s| !watched_ids.contains(&s.id))
            .map(|s| {
                let (cnt, sc) = score_candidate(s);
                (s, cnt, sc)
            })
            .collect();
        primary.sort_by(|a, b| {
            (b.1 > 0)
                .cmp(&(a.1 > 0))
                .then_with(|| b.2.total_cmp(&a.2))
                .then_with(|| b.0.score.total_cmp(&a.0.score))
        });

        let mut ranked_ids: Vec<SubjectId> = primary.into_iter().map(|(s, _, _)| s.id).collect();

        // If the offline catalog has fewer than 5 unwatched subjects, top up from other non-anchor subjects.
        if ranked_ids.len() < 5 {
            let anchor_id = anchor.map(|a| a.id);
            let mut existing_ids: HashSet<SubjectId> = ranked_ids.iter().copied().collect();
            let mut extras: Vec<(&AnimeSubject, usize, f32)> = self
                .catalog
                .subjects
                .iter()
                .filter(|s| Some(s.id) != anchor_id && !existing_ids.contains(&s.id))
                .map(|s| {
                    let (cnt, sc) = score_candidate(s);
                    (s, cnt, sc)
                })
                .collect();
            extras.sort_by(|a, b| {
                (b.1 > 0)
                    .cmp(&(a.1 > 0))
                    .then_with(|| b.2.total_cmp(&a.2))
                    .then_with(|| b.0.score.total_cmp(&a.0.score))
            });
            for (s, _, _) in extras {
                if existing_ids.insert(s.id) {
                    ranked_ids.push(s.id);
                }
                if ranked_ids.len() >= 10 {
                    break;
                }
            }
        }

        let reason = match anchor {
            Some(a) => format!("因为你在看《{}》", a.display_title()),
            None => "为你精选高分人气动画".to_owned(),
        };

        let computed = RecommendationCache {
            key,
            profile_tags,
            reason,
            anchor_tags,
            ranked_ids,
        };
        if let Ok(mut guard) = self.rec_cache.write() {
            *guard = Some(computed.clone());
        }
        computed
    }

    /// Detailed variant of [`Self::same_type_recommendations`] also returning the top matched genre tags.
    #[must_use]
    pub fn same_type_recommendations_detailed(&self) -> (String, Vec<String>, Vec<&AnimeSubject>) {
        let cached = self.ensure_recommendation_cache();
        let ranked: Vec<&AnimeSubject> = cached
            .ranked_ids
            .iter()
            .filter_map(|&id| self.subject(id))
            .collect();
        (cached.reason, cached.anchor_tags, ranked)
    }

    /// Returns the lowercased set of meaningful genre tags across the user's `Watching`/`Done` profile.
    /// Cached per catalog revision to avoid repeated `HashSet` rebuilds when rendering card grids.
    #[must_use]
    pub fn watching_profile_tags(&self) -> HashSet<String> {
        let key = self.recommendation_cache_key();
        if let Ok(guard) = self.rec_cache.read()
            && let Some(cached) = guard.as_ref()
            && cached.key == key
        {
            return cached.profile_tags.clone();
        }
        self.ensure_recommendation_cache().profile_tags
    }

    /// Matches `subject`'s meaningful genre tags against a precomputed `profile_tags` set.
    #[must_use]
    pub fn shared_tags_from_profile(
        subject: &AnimeSubject,
        profile_tags: &HashSet<String>,
    ) -> Vec<String> {
        subject
            .tags
            .iter()
            .filter(|t| is_meaningful_genre_tag(t) && profile_tags.contains(&t.to_lowercase()))
            .take(2)
            .cloned()
            .collect()
    }

    /// Returns shared meaningful genre tags between `subject` and the user's `Watching`/`Done` profile.
    #[must_use]
    pub fn shared_tags_with_watching(&self, subject: &AnimeSubject) -> Vec<String> {
        let key = self.recommendation_cache_key();
        if let Ok(guard) = self.rec_cache.read()
            && let Some(cached) = guard.as_ref()
            && cached.key == key
        {
            return Self::shared_tags_from_profile(subject, &cached.profile_tags);
        }
        let cached = self.ensure_recommendation_cache();
        Self::shared_tags_from_profile(subject, &cached.profile_tags)
    }

    /// Seasonal Bangumi anime matching `(year, quarter)` — combines live Bangumi seasonal
    /// results when matching the active selection with instant client-side filtering over all
    /// hydrated Bangumi subjects!
    #[must_use]
    pub fn seasonal_subjects(
        &self,
        year: DiscoverSeasonYear,
        quarter: DiscoverQuarter,
    ) -> Vec<&AnimeSubject> {
        let mut items: Vec<&AnimeSubject> = Vec::new();
        let mut seen: HashSet<SubjectId> = HashSet::new();

        if year == self.discover_season_year
            && quarter == self.discover_quarter
            && let Some(ids) = &self.discover_season_results
        {
            for &id in ids {
                if let Some(sub) = self.subject(id)
                    && year.matches_air_date(&sub.air_date)
                    && quarter.matches_air_date(&sub.air_date)
                    && seen.insert(id)
                {
                    items.push(sub);
                }
            }
        }

        for sub in &self.catalog.subjects {
            if year.matches_air_date(&sub.air_date)
                && quarter.matches_air_date(&sub.air_date)
                && seen.insert(sub.id)
            {
                items.push(sub);
            }
        }

        sort_discover_subjects(&mut items, self.discover_sort);
        items
    }

    /// Anime displayed on `精选推荐 -> 题材探索` for `self.featured_genre`.
    #[must_use]
    pub fn featured_genre_subjects(&self) -> Vec<&AnimeSubject> {
        let genre_lower = self.featured_genre.trim().to_lowercase();
        let mut items: Vec<&AnimeSubject> = Vec::new();
        let mut seen: HashSet<SubjectId> = HashSet::new();

        if let Some(ids) = &self.discover_featured_genre_results {
            for &id in ids {
                if let Some(sub) = self.subject(id)
                    && seen.insert(id)
                {
                    items.push(sub);
                }
            }
        }

        for sub in &self.catalog.subjects {
            if seen.contains(&sub.id) {
                continue;
            }
            let matches = genre_lower.is_empty()
                || sub
                    .tags
                    .iter()
                    .any(|t| t.to_lowercase().contains(&genre_lower))
                || sub.summary.to_lowercase().contains(&genre_lower);
            if matches && seen.insert(sub.id) {
                items.push(sub);
            }
        }

        if self.discover_featured_genre_results.is_none() {
            items.sort_by(|a, b| {
                let a_http = a.cover_url().starts_with("http");
                let b_http = b.cover_url().starts_with("http");
                b_http
                    .cmp(&a_http)
                    .then_with(|| b.score.total_cmp(&a.score))
            });
        }
        items
    }

    /// Multi-faceted streaming index subjects for `找番 -> 分类索引`, combining live Bangumi
    /// search results with instant client-side filtering over all hydrated subjects.
    #[must_use]
    pub fn filtered_index_subjects(&self) -> Vec<&AnimeSubject> {
        let needle = self.discover_search_query.trim().to_lowercase();
        let genre_lower = self
            .discover_genre
            .as_deref()
            .map(|g| g.trim().to_lowercase())
            .filter(|g| !g.is_empty());

        let matches_filters = |s: &BangumiSubject, require_genre: bool| -> bool {
            let text_ok = needle.is_empty()
                || s.name.to_lowercase().contains(&needle)
                || s.name_cn.to_lowercase().contains(&needle)
                || s.summary.to_lowercase().contains(&needle)
                || s.tags.iter().any(|t| t.to_lowercase().contains(&needle));
            let genre_ok = !require_genre
                || genre_lower.as_ref().is_none_or(|gl| {
                    s.tags.iter().any(|t| t.to_lowercase().contains(gl))
                        || s.summary.to_lowercase().contains(gl)
                });
            let year_ok = self.discover_index_year.matches_air_date(&s.air_date);
            let quarter_ok = self.discover_index_quarter.matches_air_date(&s.air_date);
            text_ok && genre_ok && year_ok && quarter_ok
        };

        let mut items: Vec<&AnimeSubject> = Vec::new();
        let mut seen: HashSet<SubjectId> = HashSet::new();

        if let Some(ids) = &self.discover_search_results {
            // Live Bangumi results already matched the server-side tag/keyword query; still honor
            // year & quarter bounds strictly.
            for &id in ids {
                if let Some(sub) = self.subject(id)
                    && self.discover_index_year.matches_air_date(&sub.air_date)
                    && self.discover_index_quarter.matches_air_date(&sub.air_date)
                    && seen.insert(id)
                {
                    items.push(sub);
                }
            }
        }

        // Also include matching hydrated local catalog subjects for instant responsive feedback.
        for sub in &self.catalog.subjects {
            if !seen.contains(&sub.id) && matches_filters(sub, true) && seen.insert(sub.id) {
                items.push(sub);
            }
        }

        // Only re-sort when explicit ordering or when no live server ordering is active.
        if self.discover_search_results.is_none() || self.discover_sort != DiscoverSort::Recommended
        {
            sort_discover_subjects(&mut items, self.discover_sort);
        }
        items
    }

    /// Alias for [`Self::filtered_index_subjects`].
    #[must_use]
    pub fn discover_index_subjects(&self) -> Vec<&BangumiSubject> {
        self.filtered_index_subjects()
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

    /// Counts all 5 Bangumi collection buckets in a single linear pass over `catalog.subjects`,
    /// ordered to match [`CollectionStatus::all()`].
    #[must_use]
    pub fn collection_counts(&self) -> [usize; 5] {
        let mut counts = [0usize; 5];
        for s in &self.catalog.subjects {
            if let Some(status) = s.collection {
                let idx = match status {
                    CollectionStatus::Watching => 0,
                    CollectionStatus::Wish => 1,
                    CollectionStatus::Done => 2,
                    CollectionStatus::OnHold => 3,
                    CollectionStatus::Dropped => 4,
                };
                counts[idx] += 1;
            }
        }
        counts
    }

    /// Allocation-free check whether `home_hero_subjects()` is non-empty.
    #[must_use]
    pub fn has_home_hero_subjects(&self) -> bool {
        !self.catalog.subjects.is_empty()
    }

    /// Allocation-free check whether Discover's Featured spotlight hero has subjects.
    #[must_use]
    pub fn has_discover_featured_hero(&self) -> bool {
        !self.catalog.subjects.is_empty()
    }

    /// Opens the standalone Seanime-style Anime Detail page without auto-starting playback.
    pub fn open_anime_detail(&mut self, subject_id: SubjectId) {
        if !matches!(self.route, Route::Detail(_) | Route::Watch(_)) {
            self.detail_return_route = self.route;
            self.previous_route = self.route;
        }
        if self.detail_subject_id != subject_id {
            self.detail_episode_limit = 48;
        }
        self.detail_subject_id = subject_id;
        self.route = Route::Detail(subject_id);

        let (has_cached_detail, target_ep, target_has_local_file) = self
            .subject(subject_id)
            .map(|s| {
                let target_ep_obj = s
                    .episodes
                    .iter()
                    .find(|ep| {
                        ep.status != EpisodeStatus::Watched && ep.status != EpisodeStatus::Unaired
                    })
                    .or_else(|| s.episodes.first());
                let target_ep = target_ep_obj.map(|ep| ep.number);
                let target_has_local_file = target_ep_obj
                    .and_then(|ep| ep.local_path.as_deref())
                    .is_some_and(|p| {
                        self.local_media_items.iter().any(|item| item.path == p)
                            || Path::new(p).is_file()
                    });
                let has_cached_detail = !s.episodes.is_empty() && !s.summary.trim().is_empty();
                (has_cached_detail, target_ep, target_has_local_file)
            })
            .unwrap_or((false, None, false));

        if self.settings.bangumi.connected || (self.services.is_live_runtime() && !has_cached_detail)
        {
            let _ = self.services.request_refresh_subject_detail(subject_id);
        }
        if self.services.is_live_runtime()
            && self.sources_subject_id != Some(subject_id)
            && !target_has_local_file
        {
            let _ = self.request_episode_sources(subject_id, target_ep);
        }
    }

    /// Active Watch or Detail page subject (`None` when catalog is empty or ID missing).
    #[must_use]
    pub fn active_watch_subject_opt(&self) -> Option<&BangumiSubject> {
        let id = match self.route {
            Route::Watch(id) | Route::Detail(id) => id,
            _ if self.playback.subject_id > 0 => self.playback.subject_id,
            _ => self.detail_subject_id,
        };
        if id > 0
            && let Some(sub) = self.subject(id)
        {
            return Some(sub);
        }
        self.catalog.subjects.first()
    }

    /// Active subject for `Route::Detail(_)` or `Route::Watch(_)`.
    #[must_use]
    pub fn active_detail_subject(&self) -> &BangumiSubject {
        self.active_watch_subject()
    }

    /// Ordered Hero subjects for the Home Dashboard carousel (active watching -> recent history -> trending).
    #[must_use]
    pub fn home_hero_subjects(&self) -> Vec<&BangumiSubject> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for entry in &self.watch_history {
            if let Some(sid) = entry.subject_id
                && seen.insert(sid)
                && let Some(sub) = self.subject(sid)
            {
                out.push(sub);
            }
        }
        for sub in self.subjects_in_collection(CollectionStatus::Watching) {
            if seen.insert(sub.id) {
                out.push(sub);
            }
        }
        for sub in self.trending_subjects() {
            if out.len() >= 5 {
                break;
            }
            if seen.insert(sub.id) {
                out.push(sub);
            }
        }
        for sub in &self.catalog.subjects {
            if out.len() >= 5 {
                break;
            }
            if seen.insert(sub.id) {
                out.push(sub);
            }
        }
        out.truncate(5);
        out
    }

    /// Resumable 16:9 items for the Home Dashboard `继续观看` shelf.
    #[must_use]
    pub fn continue_watching_items(&self) -> Vec<ContinueWatchingItem> {
        let mut items = Vec::new();
        let mut seen_subjects = HashSet::new();
        for entry in &self.watch_history {
            if let Some(sid) = entry.subject_id
                && !seen_subjects.insert(sid)
            {
                continue;
            }
            let ratio = if entry.duration_secs > 0.0 {
                (entry.position_secs / entry.duration_secs).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            items.push(ContinueWatchingItem {
                subject_id: entry.subject_id.unwrap_or(0),
                title: entry.title.clone(),
                episode_id: entry.episode_id.unwrap_or(0),
                episode_number: entry.episode_number,
                episode_title: entry.episode_title.clone(),
                position_secs: entry.position_secs,
                duration_secs: entry.duration_secs,
                progress_ratio: ratio,
                source_label: entry.source_label.clone(),
            });
            if items.len() >= 8 {
                return items;
            }
        }

        for sub in self.subjects_in_collection(CollectionStatus::Watching) {
            if !seen_subjects.insert(sub.id) {
                continue;
            }
            let target_ep = sub
                .episodes
                .iter()
                .find(|ep| {
                    matches!(
                        ep.status,
                        EpisodeStatus::Cached | EpisodeStatus::Downloading | EpisodeStatus::Unwatched
                    )
                })
                .or_else(|| sub.episodes.first());
            let (ep_id, ep_num, ep_title, pos, dur) = match target_ep {
                Some(ep) => (
                    ep.id,
                    ep.number,
                    ep.display_title().to_owned(),
                    ep.resume_position_secs
                        .or_else(|| self.local_tracking.get_resume(sub.id, ep.id))
                        .unwrap_or(0.0),
                    f64::from(ep.duration_secs.unwrap_or(1440)),
                ),
                None => (
                    sub.id.saturating_mul(1000).saturating_add(1),
                    (sub.watched_episodes.saturating_add(1)) as f32,
                    format!("第 {} 话", sub.watched_episodes.saturating_add(1)),
                    0.0,
                    1440.0,
                ),
            };
            let ratio = if dur > 0.0 {
                (pos / dur).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            items.push(ContinueWatchingItem {
                subject_id: sub.id,
                title: sub.display_title().to_owned(),
                episode_id: ep_id,
                episode_number: ep_num,
                episode_title: ep_title,
                position_secs: pos,
                duration_secs: dur,
                progress_ratio: ratio,
                source_label: sub.studio.clone().unwrap_or_else(|| "追番进度".into()),
            });
            if items.len() >= 8 {
                break;
            }
        }
        items
    }

    /// Current local weekday mapped onto [`AirDay`] (UTC+8 fallback via std `SystemTime`).
    #[must_use]
    pub fn today_air_day() -> AirDay {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let local_days = (secs + 8 * 3600) / 86_400;
        let iso = ((local_days + 3) % 7) as u8 + 1;
        AirDay::from_iso_weekday(iso).unwrap_or(AirDay::Monday)
    }

    /// Number of anime airing today across the loaded schedule.
    #[must_use]
    pub fn today_schedule_count(&self) -> usize {
        self.schedule_for_day(Self::today_air_day()).len()
    }

    /// 6-column KPI summary for `本地库` (`Route::Library`).
    #[must_use]
    pub fn library_kpi_summary(&self) -> LibraryKpiSummary {
        let total_bytes = self.local_library_total_bytes(LocalLibraryFilter::All);
        let file_count = self.local_media_items.len();
        let anime_count = self.local_library_group_count(LocalLibraryFilter::All);
        let cached_count = self.local_library_group_count(LocalLibraryFilter::Cached);
        let user_added_count = self.local_library_group_count(LocalLibraryFilter::UserAdded);
        let watched_dirs_count = self.settings.user_library_dirs.len();
        LibraryKpiSummary {
            total_bytes,
            file_count,
            anime_count,
            cached_count,
            user_added_count,
            watched_dirs_count,
        }
    }

    /// Active Watch page subject (falls back to a static empty sentinel if catalog is empty).
    #[must_use]
    pub fn active_watch_subject(&self) -> &BangumiSubject {
        static EMPTY_SUBJECT: OnceLock<BangumiSubject> = OnceLock::new();
        self.active_watch_subject_opt().unwrap_or_else(|| {
            EMPTY_SUBJECT.get_or_init(|| BangumiSubject {
                id: 0,
                name: String::new(),
                name_cn: String::new(),
                summary: String::new(),
                score: 0.0,
                rank: None,
                air_date: String::new(),
                air_day: None,
                air_time: None,
                total_episodes: 0,
                aired_episodes: 0,
                watched_episodes: 0,
                season_number: 1,
                studio: None,
                tags: Vec::new(),
                images: SubjectImages::default(),
                collection: None,
                episodes: Vec::new(),
            })
        })
    }

    /// Ranked media sources for a given subject & optional episode number.
    #[must_use]
    pub fn sources_for_episode(
        &self,
        subject_id: SubjectId,
        episode_number: Option<f32>,
    ) -> Vec<&MediaSourceItem> {
        if self.services.is_live_runtime() && self.sources_subject_id != Some(subject_id) {
            return Vec::new();
        }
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
        if items.is_empty() && !self.services.is_live_runtime() {
            items = self.catalog.sources.iter().collect();
        }
        items.sort_by_key(|a| std::cmp::Reverse(a.quality_score));
        items
    }

    /// Number of currently enabled online streaming / self-hosted HTTP/HLS sources.
    #[must_use]
    pub fn enabled_online_source_count(&self) -> usize {
        self.settings
            .streaming_sources
            .iter()
            .filter(|s| s.enabled && s.kind.is_online_streaming())
            .count()
    }

    /// Total number of configured online streaming / self-hosted HTTP/HLS sources.
    #[must_use]
    pub fn configured_online_source_count(&self) -> usize {
        self.settings
            .streaming_sources
            .iter()
            .filter(|s| s.kind.is_online_streaming())
            .count()
    }

    /// Number of currently enabled BT / RSS sources.
    #[must_use]
    pub fn enabled_bt_source_count(&self) -> usize {
        self.settings
            .streaming_sources
            .iter()
            .filter(|s| s.enabled && !s.kind.is_online_streaming())
            .count()
    }

    /// Ranked media sources filtered by the active Watch source filter controls.
    #[must_use]
    pub fn filtered_sources_for_episode(
        &self,
        subject_id: SubjectId,
        episode_number: Option<f32>,
    ) -> Vec<&MediaSourceItem> {
        let mut items = self.sources_for_episode(subject_id, episode_number);
        if let Some(proto) = self.watch_source_protocol_filter {
            items.retain(|s| match proto {
                WatchSourceProtocolFilter::Online => {
                    matches!(s.protocol, SourceProtocol::Http | SourceProtocol::Hls)
                }
                WatchSourceProtocolFilter::BitTorrent => s.protocol == SourceProtocol::BitTorrent,
                WatchSourceProtocolFilter::Http => s.protocol == SourceProtocol::Http,
                WatchSourceProtocolFilter::Hls => s.protocol == SourceProtocol::Hls,
            });
        }
        if let Some(res_filter) = self
            .watch_source_resolution_filter
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            items.retain(|s| {
                s.resolution
                    .as_deref()
                    .is_some_and(|r| r.eq_ignore_ascii_case(res_filter))
            });
        }
        if let Some(sub_filter) = self
            .watch_source_subtitle_filter
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            items.retain(|s| {
                s.subtitle_tags
                    .iter()
                    .any(|t| t.eq_ignore_ascii_case(sub_filter))
            });
        }
        if let Some(fansub_filter) = self
            .watch_source_fansub_filter
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let needle = fansub_filter.to_ascii_lowercase();
            items.retain(|s| {
                s.fansub_group
                    .as_deref()
                    .is_some_and(|g| g.to_ascii_lowercase().contains(&needle))
                    || s.provider.to_ascii_lowercase().contains(&needle)
            });
        }
        items
    }

    /// Selected download task snapshot for the 4-tab Inspector in `缓存`.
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

    /// Count of items matching a given `DownloadFilter` tab in `缓存`.
    #[must_use]
    pub fn download_count(&self, filter: DownloadFilter) -> usize {
        if filter == DownloadFilter::ArchivedLibrary {
            return self.catalog.library.len();
        }
        if filter == DownloadFilter::RssSubscriptions {
            return self.rss_store.rules.len();
        }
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

    /// Storage summary `(permanent_bytes, stream_cache_bytes)` for `缓存`.
    #[must_use]
    pub fn library_storage_usage(&self) -> (u64, u64) {
        if self.services.is_live_runtime()
            && (self.permanent_library_used_bytes > 0
                || self.stream_cache_used_bytes > 0
                || self.catalog.library.is_empty())
        {
            return (
                self.permanent_library_used_bytes,
                self.stream_cache_used_bytes,
            );
        }
        self.catalog
            .library
            .iter()
            .fold((0, 0), |(perm, cache), e| match e.intent {
                StorageIntent::PermanentLibrary => (perm.saturating_add(e.size_bytes), cache),
                StorageIntent::StreamCache => (perm, cache.saturating_add(e.size_bytes)),
            })
    }

    /// Rebuilds the in-memory `本地库` index synchronously from cached downloads/library entries
    /// and all user-added directories (`settings.user_library_dirs`).
    ///
    /// Used as the deterministic fallback for `NoopServiceHooks` and unit tests; live UI actions
    /// call [`Self::request_local_library_rescan`] so directory traversal runs off the UI thread.
    pub fn rescan_local_library(&mut self) {
        let user_items = library::scan_user_library_dirs(
            &self.settings.user_library_dirs,
            &self.catalog.subjects,
        );
        if self.services.is_live_runtime() {
            self.catalog.library = library::scan_archived_library_entries(
                &self.settings.download.permanent_library_dir,
                &self.settings.download.stream_cache_dir,
                &self.catalog.subjects,
            );
        }
        self.merge_local_library_items(user_items);
    }

    /// Triggers an asynchronous background rescan of `settings.user_library_dirs` when supported
    /// by the active [`AppServiceHooks`], or falls back to synchronous [`Self::rescan_local_library`].
    /// Returns `true` when queued asynchronously.
    pub fn request_local_library_rescan(&mut self, notify_on_complete: bool) -> bool {
        if self.services.submit_local_library_scan_full(
            self.settings.user_library_dirs.clone(),
            self.settings.download.permanent_library_dir.clone(),
            self.settings.download.stream_cache_dir.clone(),
        ) {
            self.pending_local_library_scan = true;
            self.notify_local_scan_complete |= notify_on_complete;
            return true;
        }
        if self
            .services
            .submit_local_library_scan(self.settings.user_library_dirs.clone())
        {
            self.pending_local_library_scan = true;
            self.notify_local_scan_complete |= notify_on_complete;
            return true;
        }
        self.rescan_local_library();
        false
    }

    fn merge_local_library_items(&mut self, user_items: Vec<LocalMediaItem>) {
        let require_existing = self.services.is_live_runtime();
        let mut combined = library::build_cached_local_items_strict(
            &self.catalog,
            &self.settings,
            require_existing,
        );
        let mut seen_paths: HashSet<String> = combined
            .iter()
            .map(|item| library::normalize_path_key(&item.path))
            .collect();
        for item in user_items {
            if seen_paths.insert(library::normalize_path_key(&item.path)) {
                combined.push(item);
            }
        }
        self.local_media_items = combined;
    }

    fn merge_local_library_items_with_disk(
        &mut self,
        cached_disk_items: Vec<LocalMediaItem>,
        user_items: Vec<LocalMediaItem>,
    ) {
        let mut combined = cached_disk_items;
        let mut seen_paths: HashSet<String> = combined
            .iter()
            .map(|item| library::normalize_path_key(&item.path))
            .collect();
        let require_existing = self.services.is_live_runtime();
        for item in library::build_cached_local_items_strict(
            &self.catalog,
            &self.settings,
            require_existing,
        ) {
            if seen_paths.insert(library::normalize_path_key(&item.path)) {
                combined.push(item);
            }
        }
        for item in user_items {
            if seen_paths.insert(library::normalize_path_key(&item.path)) {
                combined.push(item);
            }
        }
        self.local_media_items = combined;
    }

    /// Returns all indexed local media files matching `filter`.
    #[must_use]
    pub fn local_media_items_for_filter(&self, filter: LocalLibraryFilter) -> Vec<&LocalMediaItem> {
        self.local_media_items
            .iter()
            .filter(|item| filter.matches_origin(item.origin))
            .collect()
    }

    /// Returns local media files matching the active `self.library_filter` (for `文件列表` view).
    #[must_use]
    pub fn filtered_local_media_items(&self) -> Vec<&LocalMediaItem> {
        self.local_media_items_for_filter(self.library_filter)
    }

    /// Returns grouped anime entries for a specific [`LocalLibraryFilter`].
    #[must_use]
    pub fn local_library_groups_for_filter(
        &self,
        filter: LocalLibraryFilter,
    ) -> Vec<LocalLibraryGroup> {
        let filtered: Vec<LocalMediaItem> = self
            .local_media_items
            .iter()
            .filter(|item| filter.matches_origin(item.origin))
            .cloned()
            .collect();
        library::group_local_media_items(&filtered)
    }

    /// Returns grouped anime entries for the active `self.library_filter` (for `海报网格` view).
    #[must_use]
    pub fn filtered_local_library_groups(&self) -> Vec<LocalLibraryGroup> {
        self.local_library_groups_for_filter(self.library_filter)
    }

    /// Number of anime groups matching `filter` inside `本地库`.
    #[must_use]
    pub fn local_library_group_count(&self, filter: LocalLibraryFilter) -> usize {
        self.local_library_groups_for_filter(filter).len()
    }

    /// Aggregate file size in bytes across all indexed files matching `filter`.
    #[must_use]
    pub fn local_library_total_bytes(&self, filter: LocalLibraryFilter) -> u64 {
        self.local_media_items
            .iter()
            .filter(|item| filter.matches_origin(item.origin))
            .fold(0u64, |acc, item| acc.saturating_add(item.size_bytes))
    }

    /// Searches anime titles, navigation routes, and quick actions for `Ctrl+K` Command Palette.
    #[must_use]
    pub fn search_commands(&self, query: &str) -> Vec<CommandEntry> {
        let mut all = Vec::new();

        // 1. Anime subjects -> opens Seanime Detail page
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

        // 2. Top-level routes
        let routes = [
            (
                "route:tracking",
                "前往 首页 / 我的追番",
                "Hero 聚光灯、继续观看与 Bangumi 五态海报墙",
                Some("Alt+1"),
            ),
            (
                "route:schedule",
                "前往 放送日历",
                "7 列周一至周日新番放送网格时间表",
                Some("Alt+2"),
            ),
            (
                "route:discover",
                "前往 找番",
                "精选推荐聚光灯、按季度与分类索引",
                Some("Alt+3"),
            ),
            (
                "route:library",
                "前往 本地库",
                "已缓存番剧与用户添加本地目录，一键本地播放",
                Some("Alt+4"),
            ),
            (
                "route:cache",
                "前往 缓存",
                "纯 Rust librqbit 下载管理、Piece Map 与本地媒体库",
                Some("Alt+5"),
            ),
            (
                "route:settings",
                "前往 设置",
                "Windows Mica 材质、Bangumi 同步与引擎配置",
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
                "action:bangumi_account",
                "登录 / 管理 Bangumi 账号",
                "配置个人访问令牌或 OAuth2 授权以同步真实追番",
                None,
            ),
            (
                "action:sync_bangumi",
                "立即同步 Bangumi 追番列表",
                "从 Bangumi 拉取最新五态收藏并推送待同步点格子",
                None,
            ),
            (
                "action:new_download",
                "新建缓存任务",
                "粘贴磁力链 / HTTP / HLS 并预解析",
                Some("Ctrl+N"),
            ),
            (
                "action:add_library_dir",
                "添加本地番剧目录",
                "扫描本地动画文件夹或视频文件加入本地库",
                None,
            ),
            (
                "action:pause_all",
                "暂停全部缓存任务",
                "立即暂停所有活跃 BT/HTTP 任务",
                None,
            ),
            (
                "action:resume_all",
                "恢复全部缓存任务",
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
            (
                "action:toggle_page_fullscreen",
                "切换页面全屏",
                "在应用窗口内沉浸式铺满播放视口",
                Some("T"),
            ),
            (
                "action:toggle_monitor_fullscreen",
                "切换显示器全屏",
                "进入或退出无边框原生显示器全屏",
                Some("F"),
            ),
            (
                "action:toggle_pip",
                "切换画中画 (PiP)",
                "切换为置顶悬浮 16:9 迷你播放窗口",
                Some("P"),
            ),
            (
                "action:cycle_vsr",
                "切换超分辨率 (RTX VSR / 高质量缩放)",
                "循环切换视频超分增强管线",
                None,
            ),
            (
                "action:cycle_hdr",
                "切换自动 HDR / 色调映射",
                "循环切换 HDR 输出与色调映射模式",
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

    // -------------------------------------------------------------------------
    // Internal Helpers
    // -------------------------------------------------------------------------

    fn clear_all_collection_flags(&mut self) {
        for subject in &mut self.catalog.subjects {
            subject.collection = None;
        }
        self.bump_catalog_revision();
    }

    fn open_bangumi_login_dialog(&mut self, error: Option<String>) {
        if !self.bangumi_dialog_open {
            self.bangumi_dialog_open = true;
            if self.bangumi_oauth_client_id.is_empty()
                && let Some(saved_id) = &self.settings.bangumi_oauth_client_id
            {
                self.bangumi_oauth_client_id = saved_id.clone();
            }
            self.bangumi_auth_error = error;
        } else if error.is_some() {
            self.bangumi_auth_error = error;
        }
    }

    fn apply_bangumi_event(&mut self, event: BangumiAsyncEvent) {
        match event {
            BangumiAsyncEvent::SessionMissing => {
                self.bangumi_session_checking = false;
                self.bangumi_cached_session_unverified = false;
                self.bangumi_sync_busy = false;
                self.bangumi_auth_busy = false;
                self.bangumi_oauth_waiting = false;
                let was_connected = self.settings.bangumi.connected;
                self.settings.bangumi = BangumiAccountConfig::default();
                self.settings.bangumi_last_sync_unix = None;
                self.clear_all_collection_flags();
                self.apply_local_tracking_to_catalog();
                if was_connected {
                    let _ = save_settings(&self.paths, &self.settings);
                }
                let has_local_activity = !self.local_tracking.collections.is_empty()
                    || !self.local_tracking.watched_episodes.is_empty()
                    || !self.settings.user_library_dirs.is_empty()
                    || !self.watch_history.is_empty();
                if was_connected || !has_local_activity {
                    self.open_bangumi_login_dialog(None);
                }
            }
            BangumiAsyncEvent::SessionExpired(msg) => {
                self.bangumi_session_checking = false;
                self.bangumi_cached_session_unverified = false;
                self.bangumi_sync_busy = false;
                self.bangumi_auth_busy = false;
                self.bangumi_oauth_waiting = false;
                self.settings.bangumi = BangumiAccountConfig::default();
                self.settings.bangumi_last_sync_unix = None;
                self.clear_all_collection_flags();
                self.apply_local_tracking_to_catalog();
                let _ = save_settings(&self.paths, &self.settings);
                self.push_toast(
                    "Bangumi 登录凭据已过期",
                    Some(msg.clone()),
                    ToastSeverity::Warning,
                );
                self.open_bangumi_login_dialog(Some(msg));
            }
            BangumiAsyncEvent::AuthSucceeded {
                account,
                collections,
                synced_at_unix,
                silent,
            } => {
                let display = account
                    .nickname
                    .clone()
                    .or_else(|| account.username.clone())
                    .unwrap_or_else(|| "Bangumi".into());
                let count = collections.len();
                self.settings.bangumi = account;
                self.bangumi_auth_busy = false;
                self.bangumi_oauth_waiting = false;
                self.bangumi_sync_busy = false;
                self.bangumi_session_checking = false;
                self.bangumi_cached_session_unverified = false;
                self.bangumi_auth_error = None;
                self.bangumi_token_input.clear();
                self.bangumi_oauth_client_secret.clear();
                self.apply_bangumi_collections(collections, synced_at_unix);
                let local_col_count = self.local_tracking.collections.len();
                let local_ep_count: usize = self
                    .local_tracking
                    .watched_episodes
                    .values()
                    .map(Vec::len)
                    .sum();
                if (local_col_count > 0 || local_ep_count > 0) && !silent {
                    self.pending_local_bangumi_merge = Some(LocalBangumiMergeSummary {
                        collection_count: local_col_count,
                        watched_episode_count: local_ep_count,
                    });
                }
                if !silent {
                    self.bangumi_dialog_open = false;
                    self.push_toast(
                        format!("已登录 Bangumi · {display}"),
                        Some(format!("已同步 {count} 部真实追番收藏")),
                        ToastSeverity::Success,
                    );
                }
            }
            BangumiAsyncEvent::AuthFailed(message) => {
                self.bangumi_session_checking = false;
                self.bangumi_cached_session_unverified = false;
                self.bangumi_auth_busy = false;
                self.bangumi_oauth_waiting = false;
                self.bangumi_sync_busy = false;
                self.bangumi_auth_error = Some(message.clone());
                self.push_toast("Bangumi 登录失败", Some(message), ToastSeverity::Error);
            }
            BangumiAsyncEvent::OAuthAuthorizeReady { authorize_url } => {
                if authorize_url.starts_with("https://") {
                    self.pending_external_urls.push(authorize_url);
                }
            }
            BangumiAsyncEvent::OAuthCancelled => {
                self.bangumi_oauth_waiting = false;
                self.bangumi_auth_busy = false;
            }
            BangumiAsyncEvent::CollectionsSynced {
                collections,
                synced_at_unix,
                silent,
            } => {
                let count = collections.len();
                self.bangumi_session_checking = false;
                self.bangumi_sync_busy = false;
                self.apply_bangumi_collections(collections, synced_at_unix);
                if !silent {
                    self.push_toast(
                        format!("Bangumi 追番同步完成（共 {count} 部）"),
                        Some("已更新全部五态收藏与观看进度".into()),
                        ToastSeverity::Success,
                    );
                }
            }
            BangumiAsyncEvent::SubjectDetailRefreshed(incoming) => {
                self.apply_subject_detail_refresh(incoming);
            }
            BangumiAsyncEvent::SyncError { operation, message } => {
                self.bangumi_session_checking = false;
                self.bangumi_cached_session_unverified = false;
                self.bangumi_sync_busy = false;
                self.push_toast(
                    format!("Bangumi {operation}失败"),
                    Some(message),
                    ToastSeverity::Error,
                );
            }
        }
    }

    fn apply_bangumi_collections(&mut self, collections: Vec<BangumiSubject>, synced_at_unix: u64) {
        self.clear_all_collection_flags();
        for mut incoming in collections {
            if incoming.display_title().trim().is_empty() {
                continue;
            }
            let watched = incoming.watched_episodes;
            if incoming.episodes.is_empty() && !self.services.is_live_runtime() {
                let total = incoming.total_episodes.max(watched).clamp(1, 200);
                let mut synth = synth_episodes_for_subject(&incoming, total);
                for ep in &mut synth {
                    if (ep.number.round() as u32) <= watched {
                        ep.status = EpisodeStatus::Watched;
                    } else if ep.status == EpisodeStatus::Watched {
                        ep.status = EpisodeStatus::Unwatched;
                    }
                }
                incoming.episodes = synth;
                if incoming.total_episodes == 0 {
                    incoming.total_episodes = total;
                }
            }
            if let Some(existing) = self.subject_mut(incoming.id) {
                existing.collection = incoming.collection;
                existing.watched_episodes = incoming.watched_episodes;
                if incoming.total_episodes > 0 {
                    existing.total_episodes = incoming.total_episodes;
                }
                if incoming.aired_episodes > 0 {
                    existing.aired_episodes = incoming.aired_episodes;
                }
                if incoming.score > 0.0 {
                    existing.score = incoming.score;
                }
                if incoming.rank.is_some() {
                    existing.rank = incoming.rank;
                }
                if incoming.images.poster_url.starts_with("http") {
                    existing.images = incoming.images;
                }
                if existing.summary.trim().is_empty() && !incoming.summary.trim().is_empty() {
                    existing.summary = incoming.summary;
                }
                if existing.air_date.trim().is_empty() && !incoming.air_date.trim().is_empty() {
                    existing.air_date = incoming.air_date;
                }
                for tag in incoming.tags {
                    if !existing.tags.iter().any(|t| t == &tag) && existing.tags.len() < 16 {
                        existing.tags.push(tag);
                    }
                }
                if existing.episodes.is_empty() {
                    existing.episodes = incoming.episodes;
                } else if !incoming.episodes.is_empty() {
                    for ep in &mut existing.episodes {
                        if let Some(inc) = incoming
                            .episodes
                            .iter()
                            .find(|inc| inc.id == ep.id)
                            .or_else(|| {
                                incoming
                                    .episodes
                                    .iter()
                                    .find(|inc| (inc.number - ep.number).abs() < 0.05)
                            })
                        {
                            ep.status = inc.status;
                        }
                    }
                } else {
                    for ep in &mut existing.episodes {
                        let ep_num = ep.number.round() as u32;
                        if ep_num <= watched {
                            ep.status = EpisodeStatus::Watched;
                        } else if ep.status == EpisodeStatus::Watched {
                            ep.status = EpisodeStatus::Unwatched;
                        }
                    }
                }
            } else {
                self.push_subject(incoming);
            }
        }
        self.bump_catalog_revision();
        self.settings.bangumi_last_sync_unix = Some(synced_at_unix);
        let _ = save_settings(&self.paths, &self.settings);
    }

    fn apply_subject_detail_refresh(&mut self, mut incoming: BangumiSubject) {
        if incoming.display_title().trim().is_empty() {
            return;
        }
        let sid = incoming.id;
        if let Some(existing) = self.subject_mut(sid) {
            if incoming.collection.is_none() {
                incoming.collection = existing.collection;
            }
            if incoming.summary.trim().is_empty() && !existing.summary.trim().is_empty() {
                incoming.summary = existing.summary.clone();
            }
            if incoming.studio.is_none() {
                incoming.studio = existing.studio.clone();
            }
            if !incoming.images.poster_url.starts_with("http")
                && existing.images.poster_url.starts_with("http")
            {
                incoming.images = existing.images.clone();
            }
            if !incoming.episodes.is_empty() {
                for ep in &mut incoming.episodes {
                    if let Some(old) = existing
                        .episodes
                        .iter()
                        .find(|e| (e.number - ep.number).abs() < 0.05)
                    {
                        ep.download_progress = old.download_progress;
                        ep.local_path = old.local_path.clone();
                        ep.resume_position_secs = old.resume_position_secs;
                        if ep.status == EpisodeStatus::Unwatched
                            && matches!(
                                old.status,
                                EpisodeStatus::Cached | EpisodeStatus::Downloading
                            )
                        {
                            ep.status = old.status;
                        }
                    }
                }
            } else {
                incoming.episodes = existing.episodes.clone();
            }
            *existing = incoming;
            self.bump_catalog_revision();
        } else {
            self.push_subject(incoming);
        }

        if self.playback.subject_id == sid
            && let Some(sub) = self.subject(sid).cloned()
            && let Some(ep) = sub
                .episodes
                .iter()
                .find(|e| (e.number - self.playback.episode_number).abs() < 0.05)
                .or_else(|| sub.episodes.first())
        {
            let old_ep_id = self.playback.episode_id;
            let old_ep_num = self.playback.episode_number;
            self.playback.episode_id = ep.id;
            self.playback.episode_number = ep.number;
            if !ep.display_title().is_empty() {
                self.playback.episode_title = ep.display_title().to_owned();
            }
            if self.pending_stream_target == Some((sid, old_ep_id)) {
                self.pending_stream_target = Some((sid, ep.id));
            }
            if (ep.number - old_ep_num).abs() >= 0.05
                && self.pending_autoplay_target == Some((sid, old_ep_num))
            {
                self.pending_autoplay_target = Some((sid, ep.number));
                let _ = self.request_episode_sources(sid, Some(ep.number));
            }
        }
    }

    fn trigger_season_query(&mut self) {
        let bounds = air_date_bounds_for_filter(self.discover_season_year, self.discover_quarter);
        let req = SearchSubjectsRequest::anime("")
            .with_sort(self.discover_sort.to_search_sort())
            .with_air_date_bounds(bounds);
        self.dispatch_discover_query(DiscoverQueryTarget::Season, req, 25);
    }

    fn trigger_index_query(&mut self) {
        let mut req = SearchSubjectsRequest::anime(&self.discover_search_query)
            .with_sort(self.discover_sort.to_search_sort());
        if let Some(genre) = &self.discover_genre {
            req = req.with_tag(genre);
        }
        let bounds =
            air_date_bounds_for_filter(self.discover_index_year, self.discover_index_quarter);
        if !bounds.is_empty() {
            req = req.with_air_date_bounds(bounds);
        }
        self.dispatch_discover_query(DiscoverQueryTarget::Index, req, 25);
    }

    fn trigger_featured_genre_query(&mut self) {
        let req = SearchSubjectsRequest::anime("")
            .with_sort(BangumiSort::Heat)
            .with_tag(&self.featured_genre);
        self.dispatch_discover_query(DiscoverQueryTarget::FeaturedGenre, req, 15);
    }

    fn dispatch_discover_query(
        &mut self,
        target: DiscoverQueryTarget,
        request: SearchSubjectsRequest,
        limit: usize,
    ) {
        self.discover_query_seq = self.discover_query_seq.saturating_add(1);
        let request_id = self.discover_query_seq;

        let submitted = self.services.submit_discover_query(DiscoverQueryRequest {
            request_id,
            target,
            request: request.clone(),
            limit,
        });
        if submitted {
            match target {
                DiscoverQueryTarget::Season => self.pending_season_query_id = Some(request_id),
                DiscoverQueryTarget::Index => self.pending_index_query_id = Some(request_id),
                DiscoverQueryTarget::FeaturedGenre => {
                    self.pending_genre_query_id = Some(request_id);
                }
            }
            return;
        }

        // Synchronous fallback for test / custom hooks that implement `search_bangumi_request` or
        // `search_bangumi` without an async channel.
        let found = self
            .services
            .search_bangumi_request(&request, limit)
            .or_else(|| {
                self.services.search_bangumi(
                    &request.keyword,
                    request.sort,
                    request.filter.tag.first().map(String::as_str),
                    limit,
                )
            });
        if let Some(items) = found {
            self.apply_discover_query_response(DiscoverQueryResponse {
                request_id,
                target,
                items,
            });
        }
    }

    fn apply_discover_query_response(&mut self, response: DiscoverQueryResponse) {
        let ids = self.merge_discovered_subjects(response.items);
        match response.target {
            DiscoverQueryTarget::Season => {
                if self.pending_season_query_id.is_none()
                    || self.pending_season_query_id == Some(response.request_id)
                {
                    self.pending_season_query_id = None;
                    self.discover_season_results = Some(ids);
                }
            }
            DiscoverQueryTarget::Index => {
                if self.pending_index_query_id.is_none()
                    || self.pending_index_query_id == Some(response.request_id)
                {
                    self.pending_index_query_id = None;
                    self.discover_search_results = Some(ids);
                }
            }
            DiscoverQueryTarget::FeaturedGenre => {
                if self.pending_genre_query_id.is_none()
                    || self.pending_genre_query_id == Some(response.request_id)
                {
                    self.pending_genre_query_id = None;
                    self.discover_featured_genre_results = Some(ids);
                }
            }
        }
    }

    fn merge_discovered_subjects(&mut self, found: Vec<BangumiSubject>) -> Vec<SubjectId> {
        let mut ids = Vec::with_capacity(found.len());
        for mut sub in found {
            if sub.display_title().trim().is_empty() {
                continue;
            }
            if sub.episodes.is_empty() && !self.services.is_live_runtime() {
                let total = sub.total_episodes.clamp(12, 24);
                sub.episodes = synth_episodes_for_subject(&sub, total);
                if sub.total_episodes == 0 {
                    sub.total_episodes = total;
                }
                if sub.aired_episodes == 0 {
                    sub.aired_episodes = total;
                }
            }
            let id = sub.id;
            if let Some(existing) = self.subject_mut(id) {
                if sub.images.poster_url.starts_with("http") {
                    existing.images = sub.images;
                }
                if existing.summary.trim().is_empty() && !sub.summary.trim().is_empty() {
                    existing.summary = sub.summary;
                }
                if existing.air_date.trim().is_empty() && !sub.air_date.trim().is_empty() {
                    existing.air_date = sub.air_date;
                }
                if existing.score <= 0.0 && sub.score > 0.0 {
                    existing.score = sub.score;
                }
                if existing.rank.is_none() {
                    existing.rank = sub.rank;
                }
                for tag in sub.tags {
                    if !existing.tags.iter().any(|t| t == &tag) && existing.tags.len() < 16 {
                        existing.tags.push(tag);
                    }
                }
            } else {
                self.push_subject(sub);
            }
            ids.push(id);
        }
        self.bump_catalog_revision();
        ids
    }

    fn mutate_episode_status(
        &mut self,
        subject_id: SubjectId,
        episode_id: u64,
        status: EpisodeStatus,
    ) -> Option<(String, f32)> {
        let (title, ep_num) = {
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
            } else if subject.watched_episodes > 0
                && subject.collection == Some(CollectionStatus::Wish)
            {
                subject.collection = Some(CollectionStatus::Watching);
            }
            (subject.display_title().to_owned(), ep_num)
        };
        self.bump_catalog_revision();
        Some((title, ep_num))
    }

    fn activate_watch_subject(
        &mut self,
        subject_id: SubjectId,
        episode_id: Option<u64>,
        source_id: Option<&str>,
        emit_toast: bool,
    ) -> bool {
        // Capture current playback progress before switching to a different episode/source.
        let prev_subject_id = self.playback.subject_id;
        let prev_episode_id = self.playback.episode_id;
        let prev_pos = self.playback.position_secs;
        let prev_dur = self.playback.duration_secs;
        if prev_subject_id > 0 && prev_pos > 1.0 {
            self.save_current_playback_resume(true);
        }

        let Some(subject) = self.subject(subject_id).cloned() else {
            return false;
        };
        let is_live = self.services.is_live_runtime();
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

        let (ep_id, ep_num, ep_title, ep_local_path, mut resume_pos) = match target_ep {
            Some(ref ep) => (
                ep.id,
                ep.number,
                ep.display_title().to_owned(),
                ep.local_path.clone(),
                ep.resume_position_secs
                    .or_else(|| self.local_tracking.get_resume(subject_id, ep.id))
                    .unwrap_or(if is_live { 0.0 } else { 142.0 }),
            ),
            None => {
                let fallback_ep_id = subject_id * 100 + 1;
                let fallback_resume = self
                    .local_tracking
                    .get_resume(subject_id, fallback_ep_id)
                    .unwrap_or(0.0);
                (fallback_ep_id, 1.0, "第 1 话".into(), None, fallback_resume)
            }
        };

        // Switching sources on the exact same episode preserves live position seamlessly.
        let is_source_switch_same_ep = source_id.is_some()
            && prev_subject_id == subject_id
            && prev_episode_id == ep_id
            && prev_pos > 2.0
            && (prev_dur <= 0.0 || prev_pos < prev_dur * 0.98);
        if is_source_switch_same_ep {
            resume_pos = prev_pos;
        }
        if !is_source_switch_same_ep
            && let Some(ep_dur) = target_ep
                .as_ref()
                .and_then(|e| e.duration_secs)
                .map(f64::from)
            && ep_dur > 60.0
            && resume_pos >= ep_dur * 0.95
        {
            resume_pos = 0.0;
        }

        if !is_live {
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

            let effective_uri = if let Some(dl_id) = matching_dl.as_ref() {
                if self
                    .services
                    .submit_start_streaming(dl_id, 0, subject_id, ep_id)
                {
                    self.pending_download_ops = self.pending_download_ops.saturating_add(1);
                    stream_uri
                } else {
                    self.services
                        .on_start_streaming(dl_id, 0)
                        .unwrap_or(stream_uri)
                }
            } else {
                stream_uri
            };

            let preserve_speed =
                if self.playback.subject_id == subject_id && self.playback.episode_id == ep_id {
                    self.playback.speed
                } else {
                    self.settings.player.default_speed.clamp(0.25, 4.0)
                };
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
                speed: preserve_speed,
                tracks: default_demo_tracks(),
                active_audio_track: Some(1),
                active_subtitle_track: Some(1),
                chapters: Vec::new(),
                aniskip_segments: Vec::new(),
                skip_segments: Vec::new(),
                active_skip_segment: None,
                auto_skipped_keys: HashSet::new(),
                auto_marked_current_ep: false,
                auto_next_countdown_secs: None,
                last_resume_saved_at_secs: resume_pos,
                backend: if self.settings.player.prefer_dx12_zero_copy {
                    VideoBackendKind::Dx12ZeroCopy
                } else {
                    VideoBackendKind::CpuFallback
                },
                enhancement: self.playback.enhancement.clone(),
            };
            self.watch_overlay_panel = WatchOverlayPanel::None;
            self.services.on_playback_open_at(
                &effective_uri,
                &MediaPlaybackHeaders::default(),
                subject_id,
                ep_id,
                (resume_pos > 5.0).then_some(resume_pos),
            );
            self.services.on_playback_set_speed(preserve_speed);
            self.recompute_skip_segments();
            self.record_watch_history_entry();
            if emit_toast {
                self.push_toast(
                    format!(
                        "正在播放《{}》第 {} 话",
                        subject.display_title(),
                        format_ep(ep_num)
                    ),
                    Some("边下边播流媒体已就绪".into()),
                    ToastSeverity::Info,
                );
            }
            return false;
        }

        // Live production mode: resolve ONLY real sources, real local files, or active downloads.
        self.pending_autoplay_target = None;
        self.pending_stream_target = None;

        let explicit_source = source_id
            .and_then(|sid| self.catalog.sources.iter().find(|s| s.id == sid))
            .cloned();

        let local_file = ep_local_path
            .filter(|p| Path::new(p).is_file())
            .or_else(|| {
                self.local_media_items
                    .iter()
                    .find(|item| {
                        item.subject_id == Some(subject_id)
                            && (item.episode_number - ep_num).abs() < 0.05
                            && Path::new(&item.path).is_file()
                    })
                    .map(|item| item.path.clone())
            });

        let matching_dl = self
            .catalog
            .downloads
            .iter()
            .find(|d| {
                d.subject_id == Some(subject_id)
                    && d.episode_number.is_none_or(|n| (n - ep_num).abs() < 0.05)
            })
            .map(|d| (d.id.clone(), preferred_video_file_index(&d.files)));

        let cached_best_source = if explicit_source.is_none()
            && self.sources_subject_id == Some(subject_id)
            && self
                .sources_episode
                .is_some_and(|prev| (prev - ep_num).abs() < 0.05)
        {
            self.sources_for_episode(subject_id, Some(ep_num))
                .first()
                .cloned()
                .cloned()
        } else {
            None
        };

        let next_state;
        let source_label;
        let mut effective_uri = String::new();
        let mut open_headers = MediaPlaybackHeaders::default();
        let mut download_id = None;
        let mut open_immediately = false;
        let mut opened_local_file = false;
        let mut toast_detail: Option<String> = None;

        if let Some(src) = explicit_source {
            if source_id.is_some() {
                self.record_subject_source_memory(subject_id, &src);
            }
            let (label, uri, dl_id, state, open_now, detail) =
                self.prepare_live_source_playback(subject_id, ep_id, ep_num, &src);
            source_label = label;
            effective_uri = uri;
            open_headers = headers_from_source(&src);
            download_id = dl_id;
            next_state = state;
            open_immediately = open_now;
            toast_detail = detail;
        } else if let Some(path) = local_file {
            source_label = format!("本地文件 · {}", compact_display_path(&path, 34));
            effective_uri = path;
            next_state = PlaybackState::Playing;
            open_immediately = true;
            opened_local_file = true;
            toast_detail = Some("本地视频已就绪".into());
        } else if let Some((dl_id, file_idx)) = matching_dl {
            download_id = Some(dl_id.clone());
            source_label = "缓存任务 · 边下边播".into();
            next_state = PlaybackState::Buffering;
            if self
                .services
                .submit_start_streaming(&dl_id, file_idx, subject_id, ep_id)
            {
                self.pending_download_ops = self.pending_download_ops.saturating_add(1);
            }
            toast_detail = Some("正在连接本地边下边播通道".into());
        } else if let Some(src) = cached_best_source {
            let (label, uri, dl_id, state, open_now, detail) =
                self.prepare_live_source_playback(subject_id, ep_id, ep_num, &src);
            source_label = label;
            effective_uri = uri;
            open_headers = headers_from_source(&src);
            download_id = dl_id;
            next_state = state;
            open_immediately = open_now;
            toast_detail = detail;
        } else {
            self.pending_autoplay_target = Some((subject_id, ep_num));
            next_state = PlaybackState::Buffering;
            source_label = "正在自动检索最佳数据源…".into();
        }

        let preserve_speed =
            if self.playback.subject_id == subject_id && self.playback.episode_id == ep_id {
                self.playback.speed
            } else {
                self.settings.player.default_speed.clamp(0.25, 4.0)
            };
        self.playback = PlaybackSession {
            subject_id,
            episode_id: ep_id,
            episode_number: ep_num,
            episode_title: ep_title,
            source_label,
            stream_uri: effective_uri.clone(),
            download_id,
            state: next_state,
            position_secs: resume_pos,
            duration_secs: 0.0,
            buffered_until_secs: 0.0,
            buffer_speed_bps: 0,
            volume: self.settings.player.volume,
            muted: false,
            speed: preserve_speed,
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
            last_resume_saved_at_secs: resume_pos,
            backend: if self.settings.player.prefer_dx12_zero_copy {
                VideoBackendKind::Dx12ZeroCopy
            } else {
                VideoBackendKind::CpuFallback
            },
            enhancement: self.playback.enhancement.clone(),
        };
        self.watch_overlay_panel = WatchOverlayPanel::None;
        if !opened_local_file {
            let _ = self.services.submit_aniskip_query(subject_id, ep_num);
        }
        self.recompute_skip_segments();
        if open_immediately && !effective_uri.is_empty() {
            self.services.on_playback_open_at(
                &effective_uri,
                &open_headers,
                subject_id,
                ep_id,
                (resume_pos > 5.0).then_some(resume_pos),
            );
            self.services.on_playback_set_speed(preserve_speed);
            self.record_watch_history_entry();
        }
        if emit_toast && open_immediately {
            self.push_toast(
                format!(
                    "正在播放《{}》第 {} 话",
                    subject.display_title(),
                    format_ep(ep_num)
                ),
                toast_detail,
                ToastSeverity::Info,
            );
        } else if emit_toast && let Some(detail) = toast_detail {
            self.push_toast(
                format!(
                    "准备播放《{}》第 {} 话",
                    subject.display_title(),
                    format_ep(ep_num)
                ),
                Some(detail),
                ToastSeverity::Info,
            );
        }
        opened_local_file
    }

    fn prepare_live_source_playback(
        &mut self,
        subject_id: SubjectId,
        ep_id: u64,
        ep_num: f32,
        src: &MediaSourceItem,
    ) -> (
        String,
        String,
        Option<DownloadId>,
        PlaybackState,
        bool,
        Option<String>,
    ) {
        let label = format!(
            "{} · {} {} · {}",
            src.fansub_group.as_deref().unwrap_or(&src.provider),
            src.resolution.as_deref().unwrap_or("1080p"),
            src.video_codec.as_deref().unwrap_or("HEVC"),
            src.provider
        );
        match src.protocol {
            SourceProtocol::Http | SourceProtocol::Hls => (
                label,
                src.uri.clone(),
                None,
                PlaybackState::Playing,
                true,
                Some("正在缓冲在线流媒体".into()),
            ),
            SourceProtocol::BitTorrent => {
                let existing_dl = self
                    .catalog
                    .downloads
                    .iter()
                    .find(|d| {
                        (src.info_hash.is_some() && d.info_hash == src.info_hash)
                            || d.source_uri == src.uri
                    })
                    .map(|d| (d.id.clone(), preferred_video_file_index(&d.files)));
                if let Some((dl_id, file_idx)) = existing_dl {
                    if self
                        .services
                        .submit_start_streaming(&dl_id, file_idx, subject_id, ep_id)
                    {
                        self.pending_download_ops = self.pending_download_ops.saturating_add(1);
                    }
                    (
                        label,
                        String::new(),
                        Some(dl_id),
                        PlaybackState::Buffering,
                        false,
                        Some("正在启动本地 BT 边下边播".into()),
                    )
                } else {
                    let req = AddDownloadRequest {
                        uri: src.uri.clone(),
                        save_dir: PathBuf::from(&self.settings.download.stream_cache_dir),
                        intent: StorageIntent::StreamCache,
                        subject_id: Some(subject_id),
                        episode_number: Some(ep_num),
                        start_paused: false,
                    };
                    if self.services.submit_download_enqueue(&req) {
                        self.pending_download_ops = self.pending_download_ops.saturating_add(1);
                        self.pending_stream_target = Some((subject_id, ep_id));
                        (
                            label,
                            String::new(),
                            None,
                            PlaybackState::Buffering,
                            false,
                            Some("正在连接 BT 节点准备边下边播".into()),
                        )
                    } else {
                        (
                            "连接数据源失败 · 请在右侧「数据源」切换其他源".into(),
                            String::new(),
                            None,
                            PlaybackState::Idle,
                            false,
                            None,
                        )
                    }
                }
            }
        }
    }

    fn try_autoplay_from_loaded_sources(&mut self, subject_id: SubjectId, ep_num: f32) -> bool {
        let Some(best_src) = self
            .sources_for_episode(subject_id, Some(ep_num))
            .first()
            .cloned()
            .cloned()
        else {
            self.playback.state = PlaybackState::Idle;
            self.playback.source_label = "未找到可用播放源 · 请在右侧「数据源」重试".into();
            return false;
        };

        let ep_id = self.playback.episode_id;
        let open_headers = headers_from_source(&best_src);
        let (label, uri, dl_id, state, open_now, _) =
            self.prepare_live_source_playback(subject_id, ep_id, ep_num, &best_src);
        self.playback.source_label = label;
        self.playback.stream_uri = uri.clone();
        self.playback.download_id = dl_id;
        self.playback.state = state;
        if open_now && !uri.is_empty() {
            let resume_at =
                (self.playback.position_secs > 5.0).then_some(self.playback.position_secs);
            self.services
                .on_playback_open_at(&uri, &open_headers, subject_id, ep_id, resume_at);
            self.services.on_playback_set_speed(self.playback.speed);
            self.record_watch_history_entry();
            if let Some(pos) = resume_at {
                self.push_toast(
                    format!("已从 {} 续播", format_mm_ss(pos)),
                    None,
                    ToastSeverity::Info,
                );
            }
        }
        true
    }

    fn apply_streaming_sources_update(&mut self) {
        self.services
            .on_streaming_sources_changed(&self.settings.streaming_sources);
        let _ = save_settings(&self.paths, &self.settings);
    }

    fn apply_subscription_sync_success(
        &mut self,
        subscription_id: &str,
        mut incoming_sources: Vec<StreamingSourceConfig>,
        synced_at_unix: u64,
    ) {
        let Some((sub_url, sub_enabled, sub_name)) = self
            .settings
            .source_subscriptions
            .iter()
            .find(|s| s.id == subscription_id)
            .map(|s| (s.url.clone(), s.enabled, s.name.clone()))
        else {
            return;
        };

        let prev_overrides: HashMap<String, bool> = self
            .settings
            .streaming_sources
            .iter()
            .filter(|s| s.subscription_url.as_deref() == Some(sub_url.as_str()))
            .map(|s| (s.id.clone(), s.enabled))
            .collect();

        for src in &mut incoming_sources {
            src.subscription_url = Some(sub_url.clone());
            src.enabled = if !sub_enabled {
                false
            } else {
                prev_overrides.get(&src.id).copied().unwrap_or(src.enabled)
            };
        }

        let count = incoming_sources.len();
        self.settings
            .streaming_sources
            .retain(|s| s.subscription_url.as_deref() != Some(sub_url.as_str()));
        self.settings.streaming_sources.extend(incoming_sources);

        if let Some(sub) = self
            .settings
            .source_subscriptions
            .iter_mut()
            .find(|s| s.id == subscription_id)
        {
            sub.last_updated_unix = Some(synced_at_unix);
            sub.source_count = count;
            sub.last_error = None;
        }

        self.apply_streaming_sources_update();
        if self.services.is_live_runtime()
            && let Route::Detail(sid) | Route::Watch(sid) = self.route
        {
            let target_ep = self.sources_episode.or(Some(self.playback.episode_number));
            let _ = self.request_episode_sources(sid, target_ep);
        }
        self.push_toast(
            format!("订阅《{sub_name}》同步成功"),
            Some(format!("共更新 {count} 个流媒体源")),
            ToastSeverity::Success,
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

        if self.services.submit_download_enqueue(&req) {
            self.pending_download_ops = self.pending_download_ops.saturating_add(1);
            self.new_download_dialog_open = false;
            self.new_download_draft.uri.clear();
            self.new_download_draft.title_hint.clear();
            self.push_toast(
                "正在加入纯 Rust 缓存队列",
                Some(if !draft.title_hint.trim().is_empty() {
                    draft.title_hint.trim().to_owned()
                } else {
                    compact_display_path(uri, 48)
                }),
                ToastSeverity::Info,
            );
            return;
        }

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
                format!("缓存任务 #{seq}")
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
            "已加入纯 Rust 缓存队列",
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
        if self.services.is_live_runtime() {
            let episodes: Vec<(u64, f32)> = unwatched.iter().map(|e| (e.id, e.number)).collect();
            if self.services.submit_cache_episodes(
                subject.id,
                subject.display_title().to_owned(),
                episodes,
                StorageIntent::PermanentLibrary,
                PathBuf::from(&self.settings.download.permanent_library_dir),
            ) {
                self.pending_download_ops = self.pending_download_ops.saturating_add(1);
                self.push_toast(
                    format!(
                        "正在为《{}》检索真实资源（{count} 集）",
                        subject.display_title()
                    ),
                    Some("将自动从 Mikan / DMHY 匹配并加入缓存队列".into()),
                    ToastSeverity::Info,
                );
            } else {
                self.push_toast(
                    "无法发起批量缓存",
                    Some("当前无可用后台下载服务".into()),
                    ToastSeverity::Warning,
                );
            }
            return;
        }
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
            self.dispatch(AppAction::OpenAnimeDetail(subject_id));
            return;
        }
        match cmd_id {
            "route:tracking" => self.dispatch(AppAction::Navigate(Route::Tracking)),
            "route:schedule" => self.dispatch(AppAction::Navigate(Route::Schedule)),
            "route:discover" => self.dispatch(AppAction::Navigate(Route::Discover)),
            "route:cache" => self.dispatch(AppAction::Navigate(Route::Cache)),
            "route:library" => self.dispatch(AppAction::Navigate(Route::Library)),
            "route:settings" => self.dispatch(AppAction::Navigate(Route::Settings)),
            "action:bangumi_account" => self.dispatch(AppAction::OpenBangumiAccountDialog),
            "action:sync_bangumi" => self.dispatch(AppAction::SyncBangumiCollections),
            "action:new_download" => self.dispatch(AppAction::OpenNewDownloadDialog(None)),
            "action:add_library_dir" => {
                self.dispatch(AppAction::Navigate(Route::Library));
                self.dispatch(AppAction::OpenAddLibraryDialog);
            }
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
            "action:toggle_page_fullscreen" => self.dispatch(AppAction::TogglePageFullscreen),
            "action:toggle_monitor_fullscreen" => self.dispatch(AppAction::ToggleMonitorFullscreen),
            "action:toggle_pip" => self.dispatch(AppAction::TogglePip),
            "action:cycle_vsr" => self.dispatch(AppAction::CycleSuperResolution),
            "action:cycle_hdr" => self.dispatch(AppAction::CycleHdrMode),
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

    fn add_user_library_path(&mut self, raw_path: &str) {
        let cleaned = library::sanitize_user_path(raw_path);
        if cleaned.is_empty() {
            self.push_toast("请输入本地目录或视频文件路径", None, ToastSeverity::Warning);
            return;
        }
        let target = Path::new(&cleaned);
        if !target.exists() {
            self.push_toast("路径不存在或无法访问", Some(cleaned), ToastSeverity::Error);
            return;
        }
        if target.is_file() && !library::is_supported_video_path(target) {
            self.push_toast(
                "不支持的视频文件格式",
                Some("支持 .mkv / .mp4 / .webm / .avi / .mov / .m4v".into()),
                ToastSeverity::Warning,
            );
            return;
        }

        let new_key = library::normalize_path_key(&cleaned);
        let already_exists = self
            .settings
            .user_library_dirs
            .iter()
            .any(|existing| library::normalize_path_key(existing) == new_key);

        if already_exists {
            self.add_library_dialog_open = false;
            if self.request_local_library_rescan(true) {
                self.push_toast(
                    "该本地路径已在库中，正在后台重新扫描",
                    Some(compact_display_path(&cleaned, 48)),
                    ToastSeverity::Info,
                );
            } else {
                self.push_toast(
                    "该本地路径已在库中，已重新扫描",
                    Some(compact_display_path(&cleaned, 48)),
                    ToastSeverity::Info,
                );
            }
            return;
        }

        self.settings.user_library_dirs.push(cleaned.clone());
        self.add_library_dialog_open = false;
        let _ = save_settings(&self.paths, &self.settings);

        if self.request_local_library_rescan(true) {
            self.push_toast(
                "已添加本地路径，正在后台扫描视频文件",
                Some(compact_display_path(&cleaned, 48)),
                ToastSeverity::Info,
            );
            return;
        }

        let scanned_count = library::scan_path_for_media(
            target,
            LocalLibraryOrigin::UserAdded,
            &self.catalog.subjects,
        )
        .len();

        if scanned_count > 0 {
            self.push_toast(
                format!("已添加本地路径并扫描到 {scanned_count} 个视频文件"),
                Some(compact_display_path(&cleaned, 48)),
                ToastSeverity::Success,
            );
        } else {
            self.push_toast(
                "已添加本地目录（暂未发现视频文件）",
                Some("放入 .mkv / .mp4 等动画视频后点击「重新扫描」即可显示".into()),
                ToastSeverity::Info,
            );
        }
    }

    fn remove_user_library_path(&mut self, path_to_remove: &str) {
        let remove_key = library::normalize_path_key(path_to_remove);
        let before = self.settings.user_library_dirs.len();
        self.settings
            .user_library_dirs
            .retain(|existing| library::normalize_path_key(existing) != remove_key);

        if self.settings.user_library_dirs.len() < before {
            self.request_local_library_rescan(false);
            let _ = save_settings(&self.paths, &self.settings);
            self.push_toast(
                "已从本地库索引移除该目录",
                Some("磁盘上的本地文件未被删除".into()),
                ToastSeverity::Info,
            );
        }
    }

    fn play_local_file(
        &mut self,
        subject_id: Option<SubjectId>,
        title: &str,
        episode_number: f32,
        path: &str,
    ) {
        if !matches!(self.route, Route::Watch(_)) {
            self.previous_route = self.route;
        }

        let resolved_sid = subject_id
            .filter(|&sid| self.subject(sid).is_some())
            .or_else(|| library::match_subject_id(title, &[], &self.catalog.subjects))
            .unwrap_or_else(|| self.ensure_local_watch_subject(title, episode_number, path));

        let (ep_id, ep_title, resume_pos) = self
            .subject(resolved_sid)
            .and_then(|sub| {
                sub.episodes
                    .iter()
                    .find(|ep| (ep.number - episode_number).abs() < 0.05)
                    .map(|ep| {
                        (
                            ep.id,
                            ep.display_title().to_owned(),
                            ep.resume_position_secs.unwrap_or(0.0),
                        )
                    })
            })
            .unwrap_or_else(|| {
                (
                    resolved_sid
                        .saturating_mul(1000)
                        .saturating_add(episode_number.max(1.0).round() as u64),
                    title.to_owned(),
                    0.0,
                )
            });

        self.save_current_playback_resume(true);
        let resume_pos = if resume_pos > 0.0 {
            resume_pos
        } else {
            self.local_tracking
                .get_resume(resolved_sid, ep_id)
                .unwrap_or(0.0)
        };
        let speed = self.settings.player.default_speed.clamp(0.25, 4.0);
        self.playback = PlaybackSession {
            subject_id: resolved_sid,
            episode_id: ep_id,
            episode_number,
            episode_title: ep_title,
            source_label: format!("本地文件 · {}", compact_display_path(path, 34)),
            stream_uri: path.to_owned(),
            download_id: None,
            state: PlaybackState::Playing,
            position_secs: resume_pos,
            duration_secs: 1440.0,
            buffered_until_secs: 1440.0,
            buffer_speed_bps: 0,
            volume: self.settings.player.volume,
            muted: false,
            speed,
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
            last_resume_saved_at_secs: resume_pos,
            backend: if self.settings.player.prefer_dx12_zero_copy {
                VideoBackendKind::Dx12ZeroCopy
            } else {
                VideoBackendKind::CpuFallback
            },
            enhancement: self.playback.enhancement.clone(),
        };
        self.watch_overlay_panel = WatchOverlayPanel::None;
        let _ = self
            .services
            .submit_aniskip_query(resolved_sid, episode_number);
        self.recompute_skip_segments();
        self.services.on_playback_open_at(
            path,
            &MediaPlaybackHeaders::default(),
            resolved_sid,
            ep_id,
            (resume_pos > 5.0).then_some(resume_pos),
        );
        self.services.on_playback_set_speed(speed);
        self.record_watch_history_entry();
        self.route = Route::Watch(resolved_sid);
        let resume_note = if resume_pos > 5.0 {
            format!(
                "已从 {} 续播 · {}",
                format_mm_ss(resume_pos),
                compact_display_path(path, 36)
            )
        } else {
            compact_display_path(path, 48)
        };
        self.push_toast(
            format!("正在本地播放《{title}》第 {} 话", format_ep(episode_number)),
            Some(resume_note),
            ToastSeverity::Info,
        );
    }

    fn play_download_task(&mut self, id: &DownloadId) {
        let Some(task) = self.catalog.downloads.iter().find(|t| t.id == *id).cloned() else {
            return;
        };

        let local_file = resolve_task_local_video_path(&task);
        let parsed = parse_anime_title(&task.name);
        let ep_num = task.episode_number.or(parsed.episode).unwrap_or(1.0);
        let display_title = task
            .subject_id
            .and_then(|sid| self.subject(sid))
            .map(|s| s.display_title().to_owned())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                if parsed.title.trim().is_empty() {
                    task.name.clone()
                } else {
                    parsed.title.clone()
                }
            });

        let is_complete = matches!(
            task.state,
            DownloadState::Completed | DownloadState::Seeding
        ) || task.progress >= 0.999;

        if is_complete && let Some(path) = local_file.as_deref() {
            self.play_local_file(task.subject_id, &display_title, ep_num, path);
            return;
        }

        if let Some(sid) = task.subject_id {
            let ep_id = self
                .subject(sid)
                .and_then(|sub| {
                    sub.episodes
                        .iter()
                        .find(|ep| (ep.number - ep_num).abs() < 0.05)
                        .or_else(|| sub.episodes.first())
                        .map(|ep| ep.id)
                })
                .unwrap_or_else(|| {
                    sid.saturating_mul(1000)
                        .saturating_add(ep_num.max(1.0).round() as u64)
                });

            if matches!(task.state, DownloadState::Paused | DownloadState::Error) {
                self.dispatch(AppAction::ResumeDownload(task.id.clone()));
            }

            let file_idx = preferred_video_file_index(&task.files);
            if self
                .services
                .submit_start_streaming(&task.id, file_idx, sid, ep_id)
            {
                self.pending_download_ops = self.pending_download_ops.saturating_add(1);
                if !matches!(self.route, Route::Watch(_)) {
                    self.previous_route = self.route;
                }
                let ep_title = self
                    .subject(sid)
                    .and_then(|sub| {
                        sub.episodes
                            .iter()
                            .find(|ep| ep.id == ep_id)
                            .map(|ep| ep.display_title().to_owned())
                    })
                    .unwrap_or_else(|| format!("第 {} 话", format_ep(ep_num)));
                self.save_current_playback_resume(true);
                let resume_pos = self.local_tracking.get_resume(sid, ep_id).unwrap_or(0.0);
                let speed = self.settings.player.default_speed.clamp(0.25, 4.0);
                self.playback = PlaybackSession {
                    subject_id: sid,
                    episode_id: ep_id,
                    episode_number: ep_num,
                    episode_title: ep_title,
                    source_label: format!(
                        "本地边下边播 · {}",
                        compact_display_path(&task.name, 28)
                    ),
                    stream_uri: String::new(),
                    download_id: Some(task.id.clone()),
                    state: PlaybackState::Buffering,
                    position_secs: resume_pos,
                    duration_secs: 1440.0,
                    buffered_until_secs: 0.0,
                    buffer_speed_bps: task.download_bps,
                    volume: self.settings.player.volume,
                    muted: false,
                    speed,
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
                    last_resume_saved_at_secs: resume_pos,
                    backend: if self.settings.player.prefer_dx12_zero_copy {
                        VideoBackendKind::Dx12ZeroCopy
                    } else {
                        VideoBackendKind::CpuFallback
                    },
                    enhancement: self.playback.enhancement.clone(),
                };
                self.watch_overlay_panel = WatchOverlayPanel::None;
                let _ = self.services.submit_aniskip_query(sid, ep_num);
                self.recompute_skip_segments();
                self.route = Route::Watch(sid);
                self.push_toast(
                    "正在启动本地边下边播",
                    Some(display_title),
                    ToastSeverity::Info,
                );
            } else if let Some(path) = local_file.as_deref() {
                self.play_local_file(Some(sid), &display_title, ep_num, path);
            } else {
                if !matches!(self.route, Route::Watch(_)) {
                    self.previous_route = self.route;
                }
                let _ = self.activate_watch_subject(sid, Some(ep_id), None, true);
                self.route = Route::Watch(sid);
            }
            return;
        }

        if let Some(path) = local_file.as_deref() {
            self.play_local_file(None, &display_title, ep_num, path);
            return;
        }

        let synthetic_sid = self.ensure_local_watch_subject(&display_title, ep_num, &task.save_dir);
        let ep_id = self
            .subject(synthetic_sid)
            .and_then(|sub| sub.episodes.first().map(|ep| ep.id))
            .unwrap_or_else(|| {
                synthetic_sid
                    .saturating_mul(1000)
                    .saturating_add(ep_num.max(1.0).round() as u64)
            });

        if matches!(task.state, DownloadState::Paused | DownloadState::Error) {
            self.dispatch(AppAction::ResumeDownload(task.id.clone()));
        }

        let file_idx = preferred_video_file_index(&task.files);
        if self
            .services
            .submit_start_streaming(&task.id, file_idx, synthetic_sid, ep_id)
        {
            self.pending_download_ops = self.pending_download_ops.saturating_add(1);
            if !matches!(self.route, Route::Watch(_)) {
                self.previous_route = self.route;
            }
            self.save_current_playback_resume(true);
            let resume_pos = self
                .local_tracking
                .get_resume(synthetic_sid, ep_id)
                .unwrap_or(0.0);
            let speed = self.settings.player.default_speed.clamp(0.25, 4.0);
            self.playback = PlaybackSession {
                subject_id: synthetic_sid,
                episode_id: ep_id,
                episode_number: ep_num,
                episode_title: format!("第 {} 话", format_ep(ep_num)),
                source_label: format!("本地边下边播 · {}", compact_display_path(&task.name, 28)),
                stream_uri: String::new(),
                download_id: Some(task.id.clone()),
                state: PlaybackState::Buffering,
                position_secs: resume_pos,
                duration_secs: 1440.0,
                buffered_until_secs: 0.0,
                buffer_speed_bps: task.download_bps,
                volume: self.settings.player.volume,
                muted: false,
                speed,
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
                last_resume_saved_at_secs: resume_pos,
                backend: if self.settings.player.prefer_dx12_zero_copy {
                    VideoBackendKind::Dx12ZeroCopy
                } else {
                    VideoBackendKind::CpuFallback
                },
                enhancement: self.playback.enhancement.clone(),
            };
            self.watch_overlay_panel = WatchOverlayPanel::None;
            self.recompute_skip_segments();
            self.route = Route::Watch(synthetic_sid);
            self.push_toast(
                "正在启动本地边下边播",
                Some(display_title),
                ToastSeverity::Info,
            );
        } else {
            self.push_toast(
                "任务尚未下载完成或正在解析元数据，暂无法播放",
                Some(task.name),
                ToastSeverity::Warning,
            );
        }
    }

    fn update_download_dir(&mut self, is_stream_cache: bool, raw_path: &str) {
        let trimmed = raw_path.trim().trim_matches('"').trim();
        if trimmed.is_empty() {
            self.push_toast("目录路径不能为空", None, ToastSeverity::Warning);
            return;
        }
        let target = PathBuf::from(trimmed);
        if let Err(err) = std::fs::create_dir_all(&target) {
            self.push_toast(
                "无法创建或访问所选目录",
                Some(format!("{trimmed}（{err}）")),
                ToastSeverity::Error,
            );
            return;
        }
        let normalized = target.to_string_lossy().into_owned();
        if is_stream_cache {
            self.settings.download.stream_cache_dir = normalized.clone();
            self.apply_storage_domain_change("已更新临时流缓存目录", normalized);
        } else {
            self.settings.download.permanent_library_dir = normalized.clone();
            self.apply_storage_domain_change("已更新永久媒体库目录", normalized);
        }
    }

    fn apply_storage_domain_change(&mut self, toast_title: &str, detail: String) {
        self.services.on_storage_domains_changed(
            &self.settings.download.stream_cache_dir,
            &self.settings.download.permanent_library_dir,
            self.settings.download.stream_cache_quota_gib,
        );
        if self.services.is_live_runtime() {
            self.free_disk_bytes = available_disk_space_bytes(Path::new(
                &self.settings.download.permanent_library_dir,
            ))
            .or_else(|| {
                available_disk_space_bytes(Path::new(&self.settings.download.stream_cache_dir))
            })
            .unwrap_or(0);
            self.free_disk_gib = self.free_disk_bytes as f32 / (1024.0 * 1024.0 * 1024.0);
        }
        match save_settings(&self.paths, &self.settings) {
            Ok(()) => {
                self.push_toast(toast_title, Some(detail), ToastSeverity::Success);
            }
            Err(err) => {
                self.push_toast(
                    "已更新当前运行目录，但保存设置失败",
                    Some(err.to_string()),
                    ToastSeverity::Warning,
                );
            }
        }
        self.request_local_library_rescan(false);
    }

    fn ensure_local_watch_subject(
        &mut self,
        title: &str,
        episode_number: f32,
        path: &str,
    ) -> SubjectId {
        let title_key = library::normalize_title_key(title);
        let synthetic_id = 900_000_000u64 + (library::fnv1a_64(&title_key) % 90_000_000);
        if self.subject(synthetic_id).is_some() {
            return synthetic_id;
        }

        let matching_files: Vec<LocalMediaItem> = self
            .local_media_items
            .iter()
            .filter(|item| library::normalize_title_key(&item.title) == title_key)
            .cloned()
            .collect();

        let episodes: Vec<EpisodeInfo> = if matching_files.is_empty() {
            vec![EpisodeInfo {
                id: synthetic_id * 1000 + episode_number.max(1.0).round() as u64,
                subject_id: synthetic_id,
                number: episode_number,
                sort_order: episode_number.max(1.0).round() as u32,
                name: format!("Episode {}", format_ep(episode_number)),
                name_cn: format!("第 {} 话（本地文件）", format_ep(episode_number)),
                air_date: None,
                duration_secs: Some(1440),
                thumbnail_url: None,
                status: EpisodeStatus::Cached,
                download_progress: None,
                local_path: Some(path.to_owned()),
                resume_position_secs: None,
            }]
        } else {
            matching_files
                .iter()
                .enumerate()
                .map(|(idx, item)| EpisodeInfo {
                    id: synthetic_id * 1000 + (idx as u64) + 1,
                    subject_id: synthetic_id,
                    number: item.episode_number,
                    sort_order: (idx as u32) + 1,
                    name: format!("Episode {}", format_ep(item.episode_number)),
                    name_cn: Path::new(&item.path)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&item.title)
                        .to_owned(),
                    air_date: None,
                    duration_secs: Some(1440),
                    thumbnail_url: None,
                    status: EpisodeStatus::Cached,
                    download_progress: None,
                    local_path: Some(item.path.clone()),
                    resume_position_secs: None,
                })
                .collect()
        };

        let total = episodes.len() as u32;
        self.push_subject(BangumiSubject {
            id: synthetic_id,
            name: title.to_owned(),
            name_cn: title.to_owned(),
            summary: format!("用户添加的本地番剧目录（共 {total} 个本地视频文件）。"),
            score: 0.0,
            rank: None,
            air_date: String::new(),
            air_day: None,
            air_time: None,
            total_episodes: total,
            aired_episodes: total,
            watched_episodes: 0,
            season_number: 1,
            studio: Some("本地媒体库".into()),
            tags: vec!["本地添加".into()],
            images: SubjectImages::default(),
            collection: None,
            episodes,
        });
        synthetic_id
    }

    /// Returns up to `limit` most recent incomplete watch history entries for the `继续观看` shelf.
    #[must_use]
    pub fn continue_watching_entries(&self, limit: usize) -> Vec<&WatchHistoryEntry> {
        self.watch_history
            .iter()
            .filter(|entry| !entry.is_completed() && entry.position_secs >= 10.0)
            .take(limit)
            .collect()
    }

    fn load_local_tracking_and_history(&mut self) {
        if let Ok(Some(env)) = load_json_versioned::<LocalTrackingState>(
            &self.paths.local_tracking_file(),
            LOCAL_TRACKING_SCHEMA_VERSION,
        ) {
            self.local_tracking = env.payload;
        }
        if let Ok(Some(env)) = load_json_versioned::<Vec<WatchHistoryEntry>>(
            &self.paths.watch_history_file(),
            WATCH_HISTORY_SCHEMA_VERSION,
        ) {
            self.watch_history = env.payload;
            self.watch_history
                .sort_by_key(|a| std::cmp::Reverse(a.last_watched_unix));
        }
        self.apply_local_tracking_to_catalog();
    }

    fn apply_local_tracking_to_catalog(&mut self) {
        let cached: Vec<BangumiSubject> = self
            .local_tracking
            .cached_subjects
            .values()
            .cloned()
            .collect();
        for sub in cached {
            if self.subject(sub.id).is_none() {
                self.push_subject(sub);
            }
        }

        let is_cloud = self.settings.bangumi.connected;
        if !is_cloud {
            let collections: Vec<(SubjectId, CollectionStatus)> = self
                .local_tracking
                .collections
                .iter()
                .map(|(&k, &v)| (k, v))
                .collect();
            for (sid, status) in collections {
                if let Some(sub) = self.subject_mut(sid) {
                    sub.collection = Some(status);
                }
            }
            let watched_map: Vec<(SubjectId, Vec<u64>)> = self
                .local_tracking
                .watched_episodes
                .iter()
                .map(|(&k, v)| (k, v.clone()))
                .collect();
            for (sid, watched_ids) in watched_map {
                if let Some(sub) = self.subject_mut(sid) {
                    for ep in &mut sub.episodes {
                        if watched_ids.contains(&ep.id) {
                            ep.status = EpisodeStatus::Watched;
                        }
                    }
                    sub.watched_episodes = sub
                        .episodes
                        .iter()
                        .filter(|ep| ep.status == EpisodeStatus::Watched)
                        .count() as u32;
                }
            }
        }

        let resume_entries: Vec<(String, f64)> = self
            .local_tracking
            .resume_positions
            .iter()
            .map(|(k, &v)| (k.clone(), v))
            .collect();
        for (key, secs) in resume_entries {
            if let Some((sid_str, ep_str)) = key.split_once(':')
                && let (Ok(sid), Ok(ep_id)) = (sid_str.parse::<u64>(), ep_str.parse::<u64>())
                && let Some(sub) = self.subject_mut(sid)
                && let Some(ep) = sub.episodes.iter_mut().find(|e| e.id == ep_id)
            {
                ep.resume_position_secs = Some(secs);
            }
        }
        self.bump_catalog_revision();
    }

    fn save_local_tracking(&self) {
        if self.paths.ensure_dirs().is_ok() {
            let _ = save_json_atomic(
                &self.paths.local_tracking_file(),
                LOCAL_TRACKING_SCHEMA_VERSION,
                &self.local_tracking,
            );
        }
    }

    fn save_watch_history(&self) {
        if self.paths.ensure_dirs().is_ok() {
            let _ = save_json_atomic(
                &self.paths.watch_history_file(),
                WATCH_HISTORY_SCHEMA_VERSION,
                &self.watch_history,
            );
        }
    }

    fn upsert_watch_history_from_playback(&mut self) {
        if self.playback.stream_uri.is_empty() && self.playback.subject_id == 0 {
            return;
        }
        let sid = (self.playback.subject_id > 0).then_some(self.playback.subject_id);
        let ep_id = (self.playback.episode_id > 0).then_some(self.playback.episode_id);
        let local_path = if Path::new(&self.playback.stream_uri).is_file() {
            Some(self.playback.stream_uri.clone())
        } else {
            None
        };
        let (title, poster_url) = if let Some(subject) = sid.and_then(|id| self.subject(id)) {
            (
                subject.display_title().to_owned(),
                subject.images.poster_url.clone(),
            )
        } else if !self.playback.episode_title.is_empty() {
            (self.playback.episode_title.clone(), String::new())
        } else {
            ("本地视频".to_owned(), String::new())
        };
        let key = if let (Some(s), Some(e)) = (sid, ep_id) {
            format!("bg:{s}:{e}")
        } else if let Some(lp) = &local_path {
            format!("file:{lp}")
        } else {
            format!("uri:{}", self.playback.stream_uri)
        };
        self.watch_history.retain(|entry| {
            if entry.id == key {
                return false;
            }
            if let (Some(s), Some(e)) = (sid, ep_id)
                && entry.subject_id == Some(s)
                && entry.episode_id == Some(e)
            {
                return false;
            }
            if let (Some(lp), Some(existing_lp)) = (&local_path, &entry.local_path)
                && lp == existing_lp
            {
                return false;
            }
            true
        });
        self.watch_history.insert(
            0,
            WatchHistoryEntry {
                id: key,
                subject_id: sid,
                title,
                poster_url,
                episode_id: ep_id,
                episode_number: self.playback.episode_number,
                episode_title: self.playback.episode_title.clone(),
                position_secs: self.playback.position_secs.max(0.0),
                duration_secs: self.playback.duration_secs.max(0.0),
                source_label: self.playback.source_label.clone(),
                local_path,
                last_watched_unix: now_unix_secs(),
            },
        );
        self.watch_history.truncate(MAX_WATCH_HISTORY_ITEMS);
    }

    fn record_watch_history_entry(&mut self) {
        self.upsert_watch_history_from_playback();
        self.save_watch_history();
    }

    fn save_current_playback_resume(&mut self, force_disk: bool) {
        let pos = self.playback.position_secs;
        if !pos.is_finite() || pos < 1.0 {
            return;
        }
        let sid = self.playback.subject_id;
        let ep_id = self.playback.episode_id;
        if sid > 0 && ep_id > 0 {
            self.local_tracking.set_resume(sid, ep_id, pos);
            if let Some(sub) = self.subject_mut(sid)
                && let Some(ep) = sub.episodes.iter_mut().find(|e| e.id == ep_id)
            {
                ep.resume_position_secs = Some(pos);
            }
        }
        self.upsert_watch_history_from_playback();
        self.playback.last_resume_saved_at_secs = pos;
        if force_disk {
            self.save_local_tracking();
            self.save_watch_history();
        }
    }

    fn maybe_auto_mark_current_episode_watched(&mut self) {
        if !self.settings.player.auto_mark_watched
            || self.playback.auto_marked_current_ep
            || self.playback.duration_secs <= 30.0
        {
            return;
        }
        let sid = self.playback.subject_id;
        let ep_id = self.playback.episode_id;
        if sid == 0 || ep_id == 0 {
            return;
        }
        let ratio = (self.playback.position_secs / self.playback.duration_secs).clamp(0.0, 1.0);
        if ratio < f64::from(self.settings.player.auto_mark_watched_threshold) {
            return;
        }
        self.playback.auto_marked_current_ep = true;
        let already_watched = self
            .subject(sid)
            .and_then(|s| s.episodes.iter().find(|e| e.id == ep_id))
            .is_some_and(|e| e.status == EpisodeStatus::Watched);
        if !already_watched {
            self.dispatch(AppAction::SetEpisodeStatus {
                subject_id: sid,
                episode_id: ep_id,
                status: EpisodeStatus::Watched,
            });
        }
    }

    fn apply_playback_speed(&mut self, speed: f64) {
        let clamped = speed.clamp(0.25, 4.0);
        self.playback.speed = clamped;
        self.services.on_playback_set_speed(clamped);
    }

    fn select_audio_track(&mut self, track_id: Option<i64>) {
        self.playback.active_audio_track = track_id;
        for track in &mut self.playback.tracks {
            if track.kind == TrackKind::Audio {
                track.selected = track_id == Some(track.id);
            }
        }
        self.services.on_playback_set_audio_track(track_id);
    }

    fn select_subtitle_track(&mut self, track_id: Option<i64>) {
        self.playback.active_subtitle_track = track_id;
        for track in &mut self.playback.tracks {
            if track.kind == TrackKind::Subtitle {
                track.selected = track_id == Some(track.id);
            }
        }
        self.services.on_playback_set_subtitle_track(track_id);
    }

    fn apply_proxy_change(&mut self) {
        let _ = save_settings(&self.paths, &self.settings);
        self.services.on_proxy_changed(&self.settings.proxy);
    }

    fn confirm_merge_local_to_bangumi(&mut self) {
        let collections: Vec<(SubjectId, CollectionStatus)> = self
            .local_tracking
            .collections
            .iter()
            .map(|(&k, &v)| (k, v))
            .collect();
        let watched_map: Vec<(SubjectId, Vec<u64>)> = self
            .local_tracking
            .watched_episodes
            .iter()
            .map(|(&k, v)| (k, v.clone()))
            .collect();

        let mut merged_collections = 0usize;
        let mut merged_episodes = 0usize;

        for (sid, local_status) in collections {
            let needs_update = self.subject(sid).is_none_or(|sub| sub.collection.is_none());
            if needs_update {
                if let Some(sub) = self.subject_mut(sid) {
                    sub.collection = Some(local_status);
                }
                self.services.on_collection_updated(sid, local_status);
                merged_collections += 1;
            }
        }

        for (sid, ep_ids) in watched_map {
            for ep_id in ep_ids {
                let needs_update = self
                    .subject(sid)
                    .and_then(|sub| sub.episodes.iter().find(|e| e.id == ep_id))
                    .is_none_or(|ep| ep.status != EpisodeStatus::Watched);
                if needs_update {
                    let _ = self.mutate_episode_status(sid, ep_id, EpisodeStatus::Watched);
                    self.services
                        .on_episode_status_updated(sid, ep_id, EpisodeStatus::Watched);
                    merged_episodes += 1;
                }
            }
        }

        self.pending_local_bangumi_merge = None;
        self.bump_catalog_revision();
        self.push_toast(
            "已将本地追番进度合并至 Bangumi",
            Some(format!(
                "同步 {merged_collections} 部收藏、{merged_episodes} 话已看记录"
            )),
            ToastSeverity::Success,
        );
    }

    /// Drains queued OS native Toast notifications for the desktop shell.
    pub fn take_pending_system_notifications(&mut self) -> Vec<PendingSystemNotification> {
        std::mem::take(&mut self.pending_system_notifications)
    }

    /// Returns `true` when an RSS auto-follow rule exists for `subject_id`.
    #[must_use]
    pub fn has_rss_rule_for_subject(&self, subject_id: SubjectId) -> bool {
        self.rss_store.rules.iter().any(|r| {
            matches!(
                r.kind,
                RssRuleKind::SingleAnime { subject_id: sid, .. } if sid == subject_id
            )
        })
    }

    fn load_rss_store(&mut self) {
        if let Ok(Some(env)) = load_json_versioned::<RssSubscriptionStore>(
            &self.paths.rss_state_file(),
            RSS_STORE_SCHEMA_VERSION,
        ) {
            self.rss_store = env.payload;
        }
    }

    fn save_rss_store(&self) {
        if self.paths.ensure_dirs().is_ok() {
            let _ = save_json_atomic(
                &self.paths.rss_state_file(),
                RSS_STORE_SCHEMA_VERSION,
                &self.rss_store,
            );
        }
    }

    fn push_system_notification(&mut self, title: impl Into<String>, body: impl Into<String>) {
        if self.rss_store.windows_notifications_enabled {
            self.pending_system_notifications
                .push(PendingSystemNotification {
                    title: title.into(),
                    body: body.into(),
                });
        }
    }

    fn notify_completed_rss_downloads(&mut self) {
        let mut newly_completed: Vec<(String, String, bool)> = Vec::new();
        for task in &self.catalog.downloads {
            if !matches!(
                task.state,
                DownloadState::Completed | DownloadState::Seeding
            ) {
                continue;
            }
            if task.source_uri.is_empty()
                || self.notified_rss_complete_uris.contains(&task.source_uri)
            {
                continue;
            }
            if self
                .rss_store
                .seen_episodes
                .iter()
                .any(|s| s.magnet_or_url == task.source_uri)
            {
                newly_completed.push((
                    task.source_uri.clone(),
                    task.name.clone(),
                    task.hardlink_target.is_some(),
                ));
            }
        }
        for (uri, name, hardlinked) in newly_completed {
            self.notified_rss_complete_uris.insert(uri);
            let detail = if hardlinked {
                format!("{name} 已完成下载并硬链接入永久媒体库")
            } else {
                format!("{name} 已完成下载")
            };
            self.push_toast(
                "RSS 新番下载完成",
                Some(detail.clone()),
                ToastSeverity::Success,
            );
            self.push_system_notification("Anineko · 新番下载完成", detail);
        }
    }

    fn trigger_rss_poll_now(&mut self, notify_if_unavailable: bool) {
        let enabled_rules: Vec<RssSubscriptionRule> = self
            .rss_store
            .rules
            .iter()
            .filter(|r| r.enabled)
            .cloned()
            .collect();
        if enabled_rules.is_empty() {
            if notify_if_unavailable {
                self.push_toast("暂无启用的 RSS 追新规则", None, ToastSeverity::Info);
            }
            return;
        }
        self.last_rss_poll_at = Some(Instant::now());
        if self.services.submit_rss_poll(
            enabled_rules,
            self.rss_store.seen_episodes.clone(),
            self.settings.clone(),
        ) {
            self.rss_poll_busy = true;
            self.rss_poll_manual = notify_if_unavailable;
            if notify_if_unavailable {
                self.push_toast("正在后台检查 RSS 更新…", None, ToastSeverity::Info);
            }
        } else if notify_if_unavailable {
            self.push_toast(
                "当前运行于离线预览模式",
                Some("后台 RSS 轮询仅在在线模式发起网络请求".into()),
                ToastSeverity::Info,
            );
        }
    }

    #[cfg(test)]
    fn apply_rss_poll_results(&mut self, results: Vec<RssPollResult>) -> bool {
        self.apply_rss_poll_results_with_mode(results, true)
    }

    fn apply_rss_poll_results_with_mode(
        &mut self,
        results: Vec<RssPollResult>,
        notify_on_error: bool,
    ) -> bool {
        let mut any_changed = false;
        let mut total_hits = 0usize;

        for res in results {
            let Some(rule) = self
                .rss_store
                .rules
                .iter_mut()
                .find(|r| r.id == res.rule_id)
            else {
                continue;
            };
            rule.last_checked_unix = Some(res.checked_at_unix);
            let rule_name = rule.name.clone();
            let rule_action = rule.action;
            any_changed = true;

            if let Some(err) = res.error
                && res.matched.is_empty()
            {
                if notify_on_error {
                    self.push_toast(
                        format!("RSS 检查失败：{rule_name}"),
                        Some(err),
                        ToastSeverity::Warning,
                    );
                }
                continue;
            }

            for hit in res.matched {
                total_hits += 1;
                let washout = matches!(hit.decision, RssMatchDecision::UpgradeWashout { .. });
                let ep_text = hit
                    .episode_number
                    .map(|e| format!("第 {} 话", format_ep(e)))
                    .unwrap_or_else(|| hit.item.title.clone());
                let action_suffix = match (rule_action, washout) {
                    (RssRuleAction::AutoDownload, true) => "（发现洗版升级，已自动入库下载）",
                    (RssRuleAction::AutoDownload, false) => "（已自动加入下载队列）",
                    (RssRuleAction::NotifyOnly, true) => "（发现更佳洗版资源）",
                    (RssRuleAction::NotifyOnly, false) => "（新番更新提醒）",
                };
                let toast_title = format!("RSS 追新 · {rule_name}");
                let toast_body = format!("{ep_text} · {}{action_suffix}", hit.item.title);
                self.push_toast(
                    toast_title.clone(),
                    Some(toast_body.clone()),
                    ToastSeverity::Success,
                );
                self.push_system_notification(toast_title, toast_body);

                let mut dl_id_str = None;
                if rule_action == RssRuleAction::AutoDownload
                    && !self
                        .catalog
                        .downloads
                        .iter()
                        .any(|t| t.source_uri == hit.item.uri)
                {
                    let draft = NewDownloadDraft {
                        uri: hit.item.uri.clone(),
                        title_hint: hit.item.title.clone(),
                        subject_id: hit.subject_id,
                        episode_number: hit.episode_number.map(|e| e.max(0.0).round() as u32),
                        intent: StorageIntent::PermanentLibrary,
                        start_paused: false,
                    };
                    self.enqueue_download(draft);
                    dl_id_str = self
                        .catalog
                        .downloads
                        .iter()
                        .find(|t| t.source_uri == hit.item.uri)
                        .map(|t| t.id.as_str().to_owned());
                }

                self.rss_store.seen_episodes.insert(
                    0,
                    RssSeenEpisodeRecord {
                        rule_id: hit.rule_id,
                        subject_id: hit.subject_id,
                        episode_key: hit.episode_key,
                        title: hit.item.title,
                        magnet_or_url: hit.item.uri,
                        revision: hit.revision,
                        score: hit.score,
                        matched_at_unix: res.checked_at_unix,
                        download_id: dl_id_str,
                    },
                );
            }
        }

        if any_changed {
            self.rss_store.seen_episodes.truncate(MAX_RSS_SEEN_ITEMS);
            self.save_rss_store();
        }
        total_hits > 0 || any_changed
    }

    fn load_source_memory(&mut self) {
        let path = self.paths.source_memory_file();
        if let Ok(raw) = std::fs::read_to_string(&path)
            && let Ok(parsed) = serde_json::from_str::<SourceMemoryStore>(&raw)
        {
            self.source_memory = parsed;
        }
    }

    fn save_source_memory(&self) {
        let path = self.paths.source_memory_file();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.source_memory) {
            let _ = std::fs::write(&path, json);
        }
    }

    fn record_subject_source_memory(&mut self, subject_id: SubjectId, src: &MediaSourceItem) {
        if subject_id == 0 {
            return;
        }
        let entry = self
            .source_memory
            .subjects
            .entry(subject_id)
            .or_insert_with(|| SubjectSourceMemory {
                subject_id,
                ..Default::default()
            });
        entry.subject_id = subject_id;
        if !src.provider.trim().is_empty() {
            entry.preferred_provider_id = Some(src.provider.trim().to_owned());
        }
        if let Some(fansub) = src
            .fansub_group
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            entry.preferred_fansub = Some(fansub.to_owned());
        }
        if let Some(res) = src
            .resolution
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            entry.preferred_resolution = Some(res.to_owned());
        }
        if let Some(sub) = src
            .subtitle_tags
            .iter()
            .map(|s| s.trim())
            .find(|s| !s.is_empty())
        {
            entry.preferred_subtitle_tag = Some(sub.to_owned());
        }
        self.save_source_memory();
    }

    fn apply_source_memory_bonus(&self, subject_id: SubjectId, items: &mut [MediaSourceItem]) {
        let pref = SourcePreference {
            preferred_groups: self.settings.preferred_fansub_groups.clone(),
            preferred_subtitles: self.settings.preferred_subtitle_langs.clone(),
            ..SourcePreference::default()
        };
        let memory = self.source_memory.subjects.get(&subject_id);
        for item in items.iter_mut() {
            let breakdown = score_source_item_with_memory(item, &pref, memory);
            item.quality_score = breakdown.score;
            item.score_reasons = breakdown.reasons;
        }
        items.sort_by(|a, b| {
            b.quality_score
                .cmp(&a.quality_score)
                .then_with(|| b.seeders.unwrap_or(0).cmp(&a.seeders.unwrap_or(0)))
                .then_with(|| a.title.cmp(&b.title))
        });
    }

    fn recompute_skip_segments(&mut self) {
        let chapters: Vec<(f64, String)> = self
            .playback
            .chapters
            .iter()
            .map(|c| (c.start_secs, c.title.clone()))
            .collect();
        let l1 = extract_skip_segments_from_chapters(&chapters, self.playback.duration_secs);
        let mut merged = l1.clone();

        for seg in &self.playback.aniskip_segments {
            let covered_by_l1 = l1.iter().any(|c| c.kind == seg.kind);
            if !covered_by_l1 {
                merged.push(seg.clone());
            }
        }

        let has_op = merged.iter().any(|s| s.kind == SkipSegmentKind::Op);
        if !has_op && self.playback.duration_secs >= 180.0 {
            let fixed = f64::from(self.settings.player.fixed_skip_secs.clamp(15, 180));
            merged.push(SkipSegment {
                kind: SkipSegmentKind::Op,
                start_secs: 0.0,
                end_secs: fixed.min((self.playback.duration_secs - 10.0).max(0.0)),
                source: SkipSegmentSource::FixedFallback,
            });
        }

        merged.sort_by(|a, b| a.start_secs.total_cmp(&b.start_secs));
        self.playback.skip_segments = merged;
        let _ = self.update_active_skip_segment();
    }

    fn update_active_skip_segment(&mut self) -> bool {
        let prev = self.playback.active_skip_segment.clone();
        let pos = self.playback.position_secs;
        let mut next = self
            .playback
            .skip_segments
            .iter()
            .find(|seg| pos >= seg.start_secs && pos < (seg.end_secs - 1.5).max(seg.start_secs))
            .cloned();

        if self.settings.player.auto_skip_op_ed
            && self.playback.state == PlaybackState::Playing
            && let Some(seg) = next.clone()
        {
            let key = format!(
                "{}:{}:{:?}:{:.0}",
                self.playback.subject_id, self.playback.episode_id, seg.kind, seg.start_secs
            );
            if self.playback.auto_skipped_keys.insert(key) {
                self.seek_playback_to(seg.end_secs);
                next = None;
            }
        }

        self.playback.active_skip_segment = next;
        prev != self.playback.active_skip_segment
    }

    fn trigger_skip_op_ed(&mut self) {
        if let Some(seg) = self.playback.active_skip_segment.clone() {
            self.seek_playback_to(seg.end_secs);
            let msg = match seg.kind {
                SkipSegmentKind::Op => "已跳过片头",
                SkipSegmentKind::Ed => "已跳过片尾",
            };
            self.push_toast(msg, None, ToastSeverity::Info);
        } else if self.playback.duration_secs > 0.0 {
            let fixed = f64::from(self.settings.player.fixed_skip_secs.clamp(15, 180));
            let target = (self.playback.position_secs + fixed)
                .min((self.playback.duration_secs - 1.0).max(0.0));
            self.seek_playback_to(target);
            self.push_toast(
                "已快进跳过片头",
                Some(format!("+{fixed:.0}s")),
                ToastSeverity::Info,
            );
        }
        let _ = self.update_active_skip_segment();
    }
}

fn parse_comma_list(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split([',', '，']) {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !out
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(trimmed))
        {
            out.push(trimmed.to_owned());
        }
    }
    out
}

fn build_subject_index(subjects: &[BangumiSubject]) -> HashMap<SubjectId, usize> {
    let mut map = HashMap::with_capacity(subjects.len());
    for (idx, sub) in subjects.iter().enumerate() {
        map.insert(sub.id, idx);
    }
    map
}

fn headers_from_source(src: &MediaSourceItem) -> MediaPlaybackHeaders {
    MediaPlaybackHeaders {
        referer: src.referer.clone(),
        user_agent: src.user_agent.clone(),
        http_headers: src.http_headers.clone(),
        http_proxy: None,
    }
}

fn default_demo_tracks() -> Vec<MediaTrack> {
    vec![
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
        MediaTrack {
            id: 2,
            kind: TrackKind::Subtitle,
            title: Some("繁日雙語 (ASS)".into()),
            lang: Some("cht".into()),
            codec: Some("ass".into()),
            selected: false,
            external: false,
        },
    ]
}

/// Formats seconds as `MM:SS` for resume playback toasts and history rows.
#[must_use]
pub fn format_mm_ss(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let mins = total / 60;
    let rem = total % 60;
    format!("{mins:02}:{rem:02}")
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn is_curated_genre_tag(tag: &str) -> bool {
    matches!(
        tag.trim(),
        "奇幻"
            | "冒险"
            | "治愈"
            | "日常"
            | "校园"
            | "恋爱"
            | "搞笑"
            | "喜剧"
            | "科幻"
            | "悬疑"
            | "推理"
            | "音乐"
            | "战斗"
            | "剧情"
            | "催泪"
            | "青春"
            | "热血"
            | "历史"
            | "古风"
            | "美食"
            | "异世界"
            | "魔法"
            | "机战"
            | "运动"
            | "百合"
            | "职场"
            | "致郁"
            | "励志"
            | "温馨"
            | "旅行"
            | "动作"
            | "智斗"
            | "硬核"
    )
}

fn preferred_video_file_index(files: &[DownloadFileEntry]) -> usize {
    const VIDEO_EXTS: &[&str] = &[
        ".mkv", ".mp4", ".webm", ".avi", ".mov", ".m4v", ".ts", ".flv",
    ];
    files
        .iter()
        .filter(|f| {
            let lower = f.relative_path.to_ascii_lowercase();
            f.is_video || VIDEO_EXTS.iter().any(|ext| lower.ends_with(ext))
        })
        .max_by_key(|f| f.size_bytes)
        .map_or(0, |f| f.index)
}

/// Resolves an existing local video file path for a download task (preferring hardlink target).
#[must_use]
pub fn resolve_task_local_video_path(task: &DownloadTaskSnapshot) -> Option<String> {
    if let Some(hl) = task.hardlink_target.as_deref()
        && Path::new(hl).is_file()
    {
        return Some(hl.to_owned());
    }
    let save_dir = Path::new(&task.save_dir);
    for file in task.files.iter().filter(|f| f.is_video) {
        let candidate = save_dir.join(&file.relative_path);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    for file in &task.files {
        let candidate = save_dir.join(&file.relative_path);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

fn is_meaningful_genre_tag(tag: &str) -> bool {
    let t = tag.trim();
    if t.is_empty() || t.chars().count() > 12 {
        return false;
    }
    if t.starts_with("20") || t.starts_with("19") {
        return false;
    }
    // Skip pure ASCII studio / franchise / format tags unless curated.
    if t.is_ascii() {
        return false;
    }
    !matches!(
        t,
        "日本"
            | "日本动画"
            | "漫改"
            | "漫画改"
            | "轻改"
            | "轻小说改"
            | "小说改"
            | "游戏改"
            | "原创"
            | "剧场版"
            | "续作"
            | "本地添加"
            | "东映动画"
            | "京阿尼"
            | "京都动画"
            | "节操社"
            | "骨头社"
            | "飞碟社"
            | "霸权社"
            | "芳文社"
            | "新房昭之"
            | "冈田麿里"
            | "麻枝准"
    ) && !t.ends_with('改')
}

fn sort_discover_subjects(items: &mut Vec<&BangumiSubject>, sort: DiscoverSort) {
    match sort {
        DiscoverSort::Recommended => {}
        DiscoverSort::Score => {
            items.sort_by(|a, b| {
                b.score
                    .total_cmp(&a.score)
                    .then_with(|| a.rank.unwrap_or(u32::MAX).cmp(&b.rank.unwrap_or(u32::MAX)))
            });
        }
        DiscoverSort::Rank => {
            items.sort_by(|a, b| {
                a.rank
                    .unwrap_or(u32::MAX)
                    .cmp(&b.rank.unwrap_or(u32::MAX))
                    .then_with(|| b.score.total_cmp(&a.score))
            });
        }
        DiscoverSort::Newest => {
            items.sort_by(|a, b| {
                b.air_date
                    .cmp(&a.air_date)
                    .then_with(|| b.score.total_cmp(&a.score))
            });
        }
    }
}

fn synth_episodes_for_subject(subject: &BangumiSubject, total: u32) -> Vec<EpisodeInfo> {
    (1..=total)
        .map(|ep| EpisodeInfo {
            id: subject.id.saturating_mul(1000) + u64::from(ep),
            subject_id: subject.id,
            number: ep as f32,
            sort_order: ep,
            name: format!("Episode {ep:02}"),
            name_cn: String::new(),
            air_date: (!subject.air_date.is_empty()).then(|| subject.air_date.clone()),
            duration_secs: Some(1440),
            thumbnail_url: None,
            status: if ep <= subject.watched_episodes {
                EpisodeStatus::Watched
            } else {
                EpisodeStatus::Unwatched
            },
            download_progress: None,
            local_path: None,
            resume_position_secs: None,
        })
        .collect()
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

/// Formats a compact single-line episode label (`08 · 葬送的芙莉莲`) for the episode list,
/// zero-padding whole episode numbers below 10 and stripping redundant leading prefixes.
#[must_use]
pub fn format_episode_compact_label(episode_number: f32, raw_title: &str) -> String {
    let num_str = if (episode_number.fract()).abs() < 0.05 {
        format!("{:02}", episode_number.round() as u32)
    } else {
        format_ep(episode_number)
    };
    let cleaned = strip_leading_episode_prefix(raw_title);
    if cleaned.is_empty() {
        format!("第 {num_str} 话")
    } else {
        format!("{num_str} · {cleaned}")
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

/// Shortens long Windows or POSIX paths into a crisp tail-preserving display string.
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
        fn on_playback_open(&self, uri: &str, _subject_id: u64, _episode_id: u64) {
            if let Ok(mut guard) = self.last_opened_uri.lock() {
                *guard = Some(uri.to_owned());
            }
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
    fn default_route_is_tracking_and_watch_navigation_remembers_back() {
        let mut app = AninekoApp::default();
        assert_eq!(app.route, Route::Tracking);
        assert!(app.catalog.subjects.len() >= 8);

        app.dispatch(AppAction::Navigate(Route::Discover));
        assert_eq!(app.route, Route::Discover);

        app.dispatch(AppAction::Navigate(Route::Watch(400_602)));
        assert_eq!(app.route, Route::Watch(400_602));
        assert_eq!(app.active_watch_subject().id, 400_602);
        assert_eq!(app.previous_route, Route::Discover);

        app.dispatch(AppAction::GoBack);
        assert_eq!(app.route, Route::Discover);

        app.dispatch(AppAction::Navigate(Route::Cache));
        assert_eq!(app.route, Route::Cache);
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

        let route_hits = app.search_commands("缓存");
        assert!(route_hits.iter().any(|c| c.id == "route:cache"));

        let action_hits = app.search_commands("暂停全部");
        assert!(action_hits.iter().any(|c| c.id == "action:pause_all"));

        app.dispatch(AppAction::ExecuteCommand("subject:400602".into()));
        assert_eq!(app.route, Route::Detail(400_602));
    }

    #[test]
    fn discover_search_and_watch_tabs_work() {
        let mut app = AninekoApp::default();
        app.dispatch(AppAction::SearchBangumi("芙莉莲".into()));
        assert_eq!(app.route, Route::Discover);
        assert_eq!(app.discover_tab, DiscoverTab::Index);
        assert!(
            app.discover_index_subjects()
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
        assert_eq!(app.episode_display_mode, EpisodeDisplayMode::List);

        app.dispatch(AppAction::SetEpisodeDisplayMode(EpisodeDisplayMode::Grid));
        assert_eq!(app.episode_display_mode, EpisodeDisplayMode::Grid);

        app.dispatch(AppAction::SetEpisodeDisplayMode(EpisodeDisplayMode::List));
        assert_eq!(app.episode_display_mode, EpisodeDisplayMode::List);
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

        app.dispatch(AppAction::ConnectBangumiToken {
            access_token: "test-pat-123".into(),
            username: Some("test_user".into()),
        });
        assert!(app.settings.bangumi.connected);
        assert!(hooks.tracker().is_authenticated());
        app.dispatch(AppAction::SetSubjectCollection {
            subject_id: 400_602,
            status: CollectionStatus::Watching,
        });
        app.dispatch(AppAction::QuickCheckInNext(400_602));

        let found_sources = app.refresh_episode_sources(400_602, Some(8.0));
        assert!(found_sources > 0);
        assert!(!app.catalog.sources.is_empty());

        let dl_snap = hooks.downloads().latest_snapshot();
        assert!(dl_snap.stream_bridge_base_url.is_some());
        app.dispatch(AppAction::SetSpeedLimitMode(SpeedLimitMode::Manual));
        app.dispatch(AppAction::PauseAllDownloads);
        app.dispatch(AppAction::ResumeAllDownloads);
        app.dispatch(AppAction::ClearStreamCache);

        app.dispatch(AppAction::PlayEpisode {
            subject_id: 400_602,
            episode_id: Some(1_200_008),
            source_id: None,
        });
        assert_eq!(app.route, Route::Watch(400_602));
        app.dispatch(AppAction::SeekPlayback(12.0));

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

        app.dispatch(AppAction::DisconnectBangumi);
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
        app.dispatch(AppAction::Navigate(Route::Library));
        assert_eq!(app.route, Route::Library);
        app.dispatch(AppAction::OpenAddLibraryDialog);
        assert!(app.add_library_dialog_open);

        // Add user directory (with surrounding quotes to test Windows "Copy as path" cleanup)
        let quoted_dir = format!("\"{}\"", media_dir.to_string_lossy());
        app.dispatch(AppAction::AddUserLibraryPath(quoted_dir));
        assert!(!app.add_library_dialog_open);
        assert_eq!(app.settings.user_library_dirs.len(), 1);

        // Verify filter counts: UserAdded sees the 2 scanned files (ignoring readme.txt)
        app.dispatch(AppAction::SetLibraryFilter(LocalLibraryFilter::UserAdded));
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
        app.dispatch(AppAction::SetLibraryFilter(LocalLibraryFilter::Cached));
        assert!(
            app.filtered_local_media_items()
                .iter()
                .all(|f| f.origin == LocalLibraryOrigin::Cached)
        );
        app.dispatch(AppAction::SetLibraryFilter(LocalLibraryFilter::All));
        assert!(app.filtered_local_media_items().len() > user_file_count);

        // Verify view mode switch
        assert_eq!(app.library_view_mode, LocalLibraryViewMode::PosterGrid);
        app.dispatch(AppAction::SetLibraryViewMode(
            LocalLibraryViewMode::FileList,
        ));
        assert_eq!(app.library_view_mode, LocalLibraryViewMode::FileList);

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
        app.dispatch(AppAction::PlayLocalFile {
            subject_id: Some(467_461),
            title: "胆大党".into(),
            episode_number: 5.0,
            path: mp4_path_str.clone(),
        });
        assert_eq!(app.route, Route::Watch(467_461));
        assert_eq!(app.playback.stream_uri, mp4_path_str);
        assert_eq!(
            hooks.last_opened_uri.lock().unwrap().as_deref(),
            Some(mp4_path_str.as_str())
        );

        // Remove user library folder — MUST NOT delete files on disk!
        let dir_str = media_dir.to_string_lossy().into_owned();
        app.dispatch(AppAction::RemoveUserLibraryPath(dir_str));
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
            episodes: Vec::new(),
        }
    }

    #[test]
    fn discover_seasonal_filtering_matches_year_and_quarter_accurately() {
        let mut app = AninekoApp::default();
        assert_eq!(app.discover_tab, DiscoverTab::Featured);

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

        app.dispatch(AppAction::SetDiscoverTab(DiscoverTab::Index));
        app.dispatch(AppAction::SetDiscoverGenre(Some("奇幻".into())));
        app.dispatch(AppAction::SetDiscoverIndexYear(DiscoverSeasonYear::Y2025));
        app.dispatch(AppAction::SetDiscoverIndexQuarter(DiscoverQuarter::Autumn));

        // Sort by Score -> 903_001 (8.9) before 903_002 (7.8).
        app.dispatch(AppAction::SetDiscoverSort(DiscoverSort::Score));
        let by_score = app.filtered_index_subjects();
        assert_eq!(by_score.len(), 2);
        assert_eq!(by_score[0].id, 903_001);
        assert_eq!(by_score[1].id, 903_002);

        // Sort by Newest -> 2025-10-18 (903_002) before 2025-10-04 (903_001).
        app.dispatch(AppAction::SetDiscoverSort(DiscoverSort::Newest));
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

        impl AppServiceHooks for AsyncDiscoverMock {
            fn submit_discover_query(&self, query: DiscoverQueryRequest) -> bool {
                self.pending.lock().unwrap().push(query);
                true
            }
            fn poll_discover_responses(&self) -> Vec<DiscoverQueryResponse> {
                std::mem::take(&mut *self.ready.lock().unwrap())
            }
        }

        let hooks = Arc::new(AsyncDiscoverMock {
            pending: std::sync::Mutex::new(Vec::new()),
            ready: std::sync::Mutex::new(Vec::new()),
        });
        let mut app = AninekoApp::new(temp_app_paths("async-discover"), hooks.clone());

        app.dispatch(AppAction::BrowseDiscoverSeason {
            year: DiscoverSeasonYear::Y2025,
            quarter: DiscoverQuarter::Winter,
        });
        app.dispatch(AppAction::SetDiscoverQuarter(DiscoverQuarter::Spring));

        let submitted = hooks.pending.lock().unwrap().clone();
        assert_eq!(submitted.len(), 2);
        let stale_req_id = submitted[0].request_id;
        let fresh_req_id = submitted[1].request_id;
        assert!(app.has_pending_discover_queries());

        // Deliver stale response first, then fresh response.
        hooks.ready.lock().unwrap().push(DiscoverQueryResponse {
            request_id: stale_req_id,
            target: DiscoverQueryTarget::Season,
            items: vec![test_subject(
                904_001,
                "旧冬番",
                "2025-01-12",
                7.5,
                Some(300),
                &["日常"],
                None,
            )],
        });
        hooks.ready.lock().unwrap().push(DiscoverQueryResponse {
            request_id: fresh_req_id,
            target: DiscoverQueryTarget::Season,
            items: vec![test_subject(
                904_002,
                "新春季热番",
                "2025-04-06",
                8.7,
                Some(25),
                &["奇幻"],
                None,
            )],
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
        assert_eq!(app.watch_viewport_mode, WatchViewportMode::Normal);

        // Outside Route::Watch, viewport mode stays Normal.
        app.dispatch(AppAction::TogglePageFullscreen);
        assert_eq!(app.watch_viewport_mode, WatchViewportMode::Normal);

        // Inside Route::Watch, all viewport modes transition cleanly.
        app.dispatch(AppAction::Navigate(Route::Watch(400_602)));
        app.dispatch(AppAction::TogglePageFullscreen);
        assert_eq!(app.watch_viewport_mode, WatchViewportMode::PageFullscreen);
        assert!(app.is_special_watch_viewport());

        app.dispatch(AppAction::ToggleMonitorFullscreen);
        assert_eq!(
            app.watch_viewport_mode,
            WatchViewportMode::MonitorFullscreen
        );

        app.dispatch(AppAction::TogglePip);
        assert_eq!(app.watch_viewport_mode, WatchViewportMode::Pip);

        app.dispatch(AppAction::TogglePip);
        assert_eq!(app.watch_viewport_mode, WatchViewportMode::Normal);

        app.dispatch(AppAction::SetWatchViewportMode(
            WatchViewportMode::MonitorFullscreen,
        ));
        app.dispatch(AppAction::ExitSpecialViewportMode);
        assert_eq!(app.watch_viewport_mode, WatchViewportMode::Normal);

        // Navigating away from Watch restores Normal automatically.
        app.dispatch(AppAction::TogglePip);
        assert_eq!(app.watch_viewport_mode, WatchViewportMode::Pip);
        app.dispatch(AppAction::Navigate(Route::Tracking));
        assert_eq!(app.watch_viewport_mode, WatchViewportMode::Normal);

        // GoBack also restores Normal automatically.
        app.dispatch(AppAction::Navigate(Route::Watch(400_602)));
        app.dispatch(AppAction::TogglePageFullscreen);
        assert_eq!(app.watch_viewport_mode, WatchViewportMode::PageFullscreen);
        app.dispatch(AppAction::GoBack);
        assert_eq!(app.watch_viewport_mode, WatchViewportMode::Normal);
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

        app.dispatch(AppAction::SetSuperResolution(
            SuperResolutionPreference::NvidiaVsr,
        ));
        app.dispatch(AppAction::SetVsrQuality(9));
        assert_eq!(app.settings.player.vsr_quality, 4);
        assert_eq!(app.playback.enhancement.vsr_effective_label, "RTX VSR L4");

        app.dispatch(AppAction::SetVsrQuality(0));
        assert_eq!(app.settings.player.vsr_quality, 1);
        assert_eq!(app.playback.enhancement.vsr_effective_label, "RTX VSR L1");

        app.dispatch(AppAction::SetHdrMode(HdrPreference::SdrToneMap));
        assert_eq!(app.settings.player.hdr_mode, HdrPreference::SdrToneMap);
        assert_eq!(app.playback.enhancement.hdr_effective_label, "色调映射");

        app.dispatch(AppAction::CycleSuperResolution);
        assert_eq!(
            app.settings.player.super_resolution,
            SuperResolutionPreference::QualityScaler
        );
        app.dispatch(AppAction::CycleHdrMode);
        assert_eq!(app.settings.player.hdr_mode, HdrPreference::Off);
    }

    #[test]
    fn watch_overlay_hides_while_playing_until_hovered() {
        let mut app = AninekoApp::new(temp_app_paths("watch-hover"), Arc::new(NoopServiceHooks));
        app.dispatch(AppAction::Navigate(Route::Watch(400_602)));
        assert_eq!(app.playback.state, PlaybackState::Playing);
        assert!(!app.watch_stage_hovered);
        assert!(!app.should_show_watch_overlay());

        app.dispatch(AppAction::SetWatchStageHovered(true));
        assert!(app.should_show_watch_overlay());

        app.dispatch(AppAction::SetWatchStageHovered(false));
        assert!(!app.should_show_watch_overlay());

        // Pausing reveals the overlay even when unhovered.
        app.dispatch(AppAction::TogglePlayback);
        assert_eq!(app.playback.state, PlaybackState::Paused);
        assert!(app.should_show_watch_overlay());

        // Resuming hides it again; viewport/route changes clear stale hover.
        app.dispatch(AppAction::TogglePlayback);
        app.dispatch(AppAction::SetWatchStageHovered(true));
        assert!(app.should_show_watch_overlay());
        app.dispatch(AppAction::TogglePageFullscreen);
        assert!(!app.watch_stage_hovered);
        assert!(!app.should_show_watch_overlay());

        app.dispatch(AppAction::SetWatchStageHovered(true));
        app.dispatch(AppAction::Navigate(Route::Tracking));
        assert!(!app.watch_stage_hovered);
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

        app.dispatch(AppAction::PlayEpisode {
            subject_id,
            episode_id: Some(ep_ids[0]),
            source_id: None,
        });
        assert_eq!(app.playback.state, PlaybackState::Playing);
        assert!(!app.can_step_episode(-1));
        assert!(app.can_step_episode(1));

        // Idempotent SetPlaybackPlaying + StopPlayback.
        app.dispatch(AppAction::SetPlaybackPlaying(false));
        assert_eq!(app.playback.state, PlaybackState::Paused);
        app.dispatch(AppAction::SetPlaybackPlaying(false));
        assert_eq!(app.playback.state, PlaybackState::Paused);
        app.dispatch(AppAction::SetPlaybackPlaying(true));
        assert_eq!(app.playback.state, PlaybackState::Playing);

        app.dispatch(AppAction::SeekPlayback(42.0));
        assert!((app.playback.position_secs - 42.0).abs() < 1e-6);
        app.dispatch(AppAction::SeekRelative(5.0));
        assert!((app.playback.position_secs - 47.0).abs() < 1e-6);
        app.dispatch(AppAction::SeekRelative(-100.0));
        assert!((app.playback.position_secs - 0.0).abs() < 1e-6);

        app.dispatch(AppAction::SeekPlayback(25.0));
        app.dispatch(AppAction::StopPlayback);
        assert_eq!(app.playback.state, PlaybackState::Paused);
        assert!((app.playback.position_secs - 0.0).abs() < 1e-6);

        // AdjustVolume unmutes on positive delta and clamps cleanly.
        app.dispatch(AppAction::SetVolume(0.4));
        app.dispatch(AppAction::ToggleMute);
        assert!(app.playback.muted);
        app.dispatch(AppAction::AdjustVolume(0.05));
        assert!(!app.playback.muted);
        assert!((app.playback.volume - 0.05).abs() < 1e-5);
        app.dispatch(AppAction::AdjustVolume(0.10));
        assert!((app.playback.volume - 0.15).abs() < 1e-5);
        app.dispatch(AppAction::AdjustVolume(-0.50));
        assert!(app.playback.muted);
        assert!((app.playback.volume - 0.0).abs() < 1e-5);

        // Next / Previous episode stepping.
        app.dispatch(AppAction::PlayNextEpisode);
        assert_eq!(app.playback.episode_id, ep_ids[1]);
        assert!(app.can_step_episode(-1));
        app.dispatch(AppAction::PlayPreviousEpisode);
        assert_eq!(app.playback.episode_id, ep_ids[0]);

        // ClosePipAndPause exits PiP and pauses playback.
        app.dispatch(AppAction::SetPlaybackPlaying(true));
        app.dispatch(AppAction::SetWatchViewportMode(WatchViewportMode::Pip));
        assert_eq!(app.watch_viewport_mode, WatchViewportMode::Pip);
        app.dispatch(AppAction::ClosePipAndPause);
        assert_eq!(app.watch_viewport_mode, WatchViewportMode::Normal);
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

        impl AppServiceHooks for LiveStub {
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
        live_app.dispatch(AppAction::OpenBangumiAccountDialog);
        assert!(live_app.bangumi_dialog_open);
        live_app.dispatch(AppAction::SubmitBangumiTokenLogin);
        assert!(live_app.bangumi_auth_error.is_some());
        assert!(!live_app.bangumi_auth_busy);

        // Submit non-empty token -> enters busy state and clears secret from memory immediately.
        live_app.dispatch(AppAction::SetBangumiTokenInput("pat-secret-value".into()));
        live_app.dispatch(AppAction::SubmitBangumiTokenLogin);
        assert!(live_app.bangumi_auth_busy);
        assert!(live_app.bangumi_token_input.is_empty());

        // Auth failure surfaces error inline.
        stub.events
            .lock()
            .unwrap()
            .push(BangumiAsyncEvent::AuthFailed(
                "Token 无效或已过期 (HTTP 401)".into(),
            ));
        assert!(live_app.tick_live_services());
        assert!(!live_app.bangumi_auth_busy);
        assert!(!live_app.settings.bangumi.connected);
        assert!(
            live_app
                .bangumi_auth_error
                .as_deref()
                .is_some_and(|e| e.contains("401"))
        );

        // OAuth2 flow queues browser URL and cancels cleanly.
        live_app.dispatch(AppAction::SetBangumiAuthMethod(BangumiAuthMethod::OAuth2));
        live_app.dispatch(AppAction::SetBangumiOAuthClientId("bgm12345".into()));
        live_app.dispatch(AppAction::SetBangumiOAuthClientSecret("sec999".into()));
        live_app.dispatch(AppAction::StartBangumiOAuthLogin);
        assert!(live_app.bangumi_oauth_waiting);
        assert!(live_app.bangumi_oauth_client_secret.is_empty());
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
        live_app.dispatch(AppAction::CancelBangumiOAuthLogin);
        assert!(!live_app.bangumi_oauth_waiting);
        assert_eq!(stub.cancelled.load(Ordering::SeqCst), 1);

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
        assert!(!live_app.bangumi_dialog_open);
        assert_eq!(
            live_app
                .subjects_in_collection(CollectionStatus::Watching)
                .len(),
            1
        );

        // Navigating to Watch while logged in requests async subject detail refresh.
        live_app.dispatch(AppAction::Navigate(Route::Watch(880_001)));
        assert_eq!(*stub.detail_requests.lock().unwrap(), vec![880_001]);

        // Disconnect clears account & collection flags.
        live_app.dispatch(AppAction::DisconnectBangumi);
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
        impl AppServiceHooks for PlaybackSnapStub {
            fn poll_playback_snapshot(&self) -> Option<anineko_media::PlaybackSnapshot> {
                self.snap.lock().unwrap().clone()
            }
        }

        let stub = Arc::new(PlaybackSnapStub {
            snap: std::sync::Mutex::new(None),
        });
        let mut app = AninekoApp::new(temp_app_paths("tick-changes"), stub.clone());
        app.dispatch(AppAction::Navigate(Route::Watch(400_602)));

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
        assert!(!changes.needs_page_remount(app.route));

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
        assert!(changes2.needs_page_remount(app.route));
    }

    #[test]
    fn has_active_background_work_tracks_idle_vs_active_state() {
        let mut app = AninekoApp::new(temp_app_paths("idle-check"), Arc::new(NoopServiceHooks));
        // Pause all seeded downloads -> Tracking screen should be completely idle.
        app.dispatch(AppAction::PauseAllDownloads);
        assert!(!app.has_active_background_work());

        // Entering Watch while playing -> active background work.
        app.dispatch(AppAction::Navigate(Route::Watch(400_602)));
        assert!(app.has_active_background_work());

        // Pausing playback on Watch -> idle again.
        app.dispatch(AppAction::TogglePlayback);
        assert!(!app.has_active_background_work());

        // Resuming downloads -> active background work.
        app.dispatch(AppAction::Navigate(Route::Tracking));
        app.dispatch(AppAction::ResumeAllDownloads);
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

        impl AppServiceHooks for AsyncIoStub {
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
            fn submit_local_library_scan(&self, _user_dirs: Vec<String>) -> bool {
                true
            }
            fn poll_local_library_scans(&self) -> Vec<Vec<LocalMediaItem>> {
                std::mem::take(&mut *self.scans_out.lock().unwrap())
            }
            fn set_watch_surface_active(&self, active: bool) {
                self.watch_active_log.lock().unwrap().push(active);
            }
            fn on_playback_open(&self, uri: &str, _subject_id: u64, _episode_id: u64) {
                self.opened_uris.lock().unwrap().push(uri.to_owned());
            }
        }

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
        app.dispatch(AppAction::PlayEpisode {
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
        app.dispatch(AppAction::SelectWatchSideTab(WatchSideTab::Sources));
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
        app.dispatch(AppAction::EnqueueDownload(NewDownloadDraft {
            uri: "magnet:?xt=urn:btih:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
            title_hint: "异步下载测试".into(),
            subject_id: Some(400_602),
            episode_number: Some(12),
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
        app.dispatch(AppAction::RescanLocalLibrary);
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
            app.local_media_items
                .iter()
                .any(|i| i.id == "local-async-1" && i.subject_id == Some(400_602))
        );

        // 5. Leaving Watch deactivates watch surface.
        app.dispatch(AppAction::Navigate(Route::Tracking));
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
        app.dispatch(AppAction::SetSubjectCollection {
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

        impl AppServiceHooks for LiveVerifyStub {
            fn is_live_bangumi_service(&self) -> bool {
                true
            }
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
                subject_id: SubjectId,
                subject_title: String,
                episodes: Vec<(u64, f32)>,
                _intent: StorageIntent,
                _save_dir: PathBuf,
            ) -> bool {
                self.cache_requests
                    .lock()
                    .unwrap()
                    .push((subject_id, subject_title, episodes));
                true
            }
            fn submit_download_enqueue(&self, request: &AddDownloadRequest) -> bool {
                self.enqueued_uris.lock().unwrap().push(request.uri.clone());
                true
            }
        }

        let paths = temp_app_paths("live-no-mock");
        let stub = Arc::new(LiveVerifyStub {
            snapshots: std::sync::Mutex::new(Vec::new()),
            cache_requests: std::sync::Mutex::new(Vec::new()),
            enqueued_uris: std::sync::Mutex::new(Vec::new()),
        });
        let mut app = AninekoApp::new(paths.clone(), stub.clone());

        // 1. Live mode starts completely clean: no mock downloads, library, local items, sources, or heatmap.
        assert!(app.catalog.subjects.is_empty());
        assert!(app.catalog.downloads.is_empty());
        assert!(app.catalog.library.is_empty());
        assert!(app.catalog.sources.is_empty());
        assert!(app.local_media_items.is_empty());
        assert!(app.activity_heatmap.is_empty());
        assert_eq!(app.dht_nodes, 0);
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
        assert_eq!(app.dht_nodes, 42);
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
        assert_eq!(app.dht_nodes, 0);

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

        app.dispatch(AppAction::CacheSingleEpisode {
            subject_id: 901_001,
            episode_id: ep1_id,
        });
        app.dispatch(AppAction::BatchCacheUnwatched(901_001));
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

        impl AppServiceHooks for AutoPlayStub {
            fn is_live_bangumi_service(&self) -> bool {
                true
            }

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

            fn poll_bangumi_events(&self) -> Vec<BangumiAsyncEvent> {
                std::mem::take(&mut *self.bangumi_events.lock().unwrap())
            }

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

            fn on_playback_open(&self, uri: &str, subject_id: SubjectId, episode_id: u64) {
                self.opened
                    .lock()
                    .unwrap()
                    .push((uri.to_owned(), subject_id, episode_id));
            }
        }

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
        app.dispatch(AppAction::Navigate(Route::Watch(910_001)));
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
        app.dispatch(AppAction::SelectWatchSideTab(WatchSideTab::Sources));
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
        app.dispatch(AppAction::Navigate(Route::Watch(910_002)));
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
        app.dispatch(AppAction::TogglePlayback);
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

        impl AppServiceHooks for RestoreStub {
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
        assert!(app.bangumi_session_checking);
        assert!(app.bangumi_sync_busy);
        assert!(app.is_bangumi_assumed_logged_in());
        assert!(app.has_pending_bangumi_activity());
        assert!(!app.bangumi_dialog_open);

        // Clicking Sync while checking is a silent no-op (no unauthenticated warning toast).
        let toasts_before = app.toasts.len();
        app.dispatch(AppAction::SyncBangumiCollections);
        assert_eq!(app.toasts.len(), toasts_before);

        // Missing credentials -> stop checking and pop up login dialog automatically.
        stub.events
            .lock()
            .unwrap()
            .push(BangumiAsyncEvent::SessionMissing);
        assert!(app.tick_live_services());
        assert!(!app.bangumi_session_checking);
        assert!(!app.bangumi_sync_busy);
        assert!(!app.is_bangumi_assumed_logged_in());
        assert!(app.bangumi_dialog_open);
        assert_eq!(app.bangumi_oauth_client_id, "saved-oauth-id");
        assert!(app.bangumi_auth_error.is_none());

        // Close dialog, re-run check, and receive SessionExpired -> pops up dialog with expiry reason.
        app.dispatch(AppAction::CloseBangumiAccountDialog);
        assert!(!app.bangumi_dialog_open);
        assert!(app.request_bangumi_session_restore());
        assert!(app.bangumi_session_checking);
        stub.events
            .lock()
            .unwrap()
            .push(BangumiAsyncEvent::SessionExpired(
                "保存的 Bangumi 令牌已失效 (HTTP 401)，请重新登录".into(),
            ));
        assert!(app.tick_live_services());
        assert!(!app.bangumi_session_checking);
        assert!(!app.bangumi_sync_busy);
        assert!(app.bangumi_dialog_open);
        assert!(
            app.bangumi_auth_error
                .as_deref()
                .is_some_and(|e| e.contains("401"))
        );

        // Close dialog, re-run check, and receive silent AuthSucceeded -> connected without dialog.
        app.dispatch(AppAction::CloseBangumiAccountDialog);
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
        assert!(!app.bangumi_session_checking);
        assert!(!app.bangumi_sync_busy);
        assert!(app.settings.bangumi.connected);
        assert!(app.is_bangumi_assumed_logged_in());
        assert!(!app.bangumi_dialog_open);

        // SyncError during startup check must clear bangumi_session_checking so UI never gets stuck.
        app.settings.bangumi = BangumiAccountConfig::default();
        assert!(app.request_bangumi_session_restore());
        assert!(app.bangumi_session_checking);
        stub.events
            .lock()
            .unwrap()
            .push(BangumiAsyncEvent::SyncError {
                operation: "会话恢复".into(),
                message: "网络超时".into(),
            });
        assert!(app.tick_live_services());
        assert!(!app.bangumi_session_checking);
        assert!(!app.bangumi_sync_busy);

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn load_or_default_hydrates_cached_bangumi_state_immediately_and_syncs_in_background() {
        struct CachedStub {
            restore_calls: AtomicUsize,
            cached_subject: BangumiSubject,
        }

        impl AppServiceHooks for CachedStub {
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
        assert!(app.bangumi_hydrated);
        assert!(!app.bangumi_session_checking);

        // Background restore runs once without replacing the cached list with a loading skeleton.
        assert!(app.request_bangumi_session_restore());
        assert!(!app.request_bangumi_session_restore());
        assert_eq!(stub.restore_calls.load(Ordering::SeqCst), 1);
        assert!(!app.bangumi_session_checking);
        assert!(app.bangumi_sync_busy);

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
        impl AppServiceHooks for DeleteHook {
            fn on_download_removed(&self, id: &DownloadId, delete_files: bool) {
                self.removed
                    .lock()
                    .unwrap()
                    .push((id.clone(), delete_files));
            }
        }

        let hook = Arc::new(DeleteHook::default());
        let mut app = AninekoApp::new(paths.clone(), hook.clone());
        let first_id = app.catalog.downloads[0].id.clone();
        let second_id = app.catalog.downloads[1].id.clone();

        // Default is keep local files (false).
        app.dispatch(AppAction::OpenDeleteDownloadDialog(first_id.clone()));
        assert!(matches!(
            app.delete_confirm_target,
            Some(DeleteConfirmTarget::Download { .. })
        ));
        assert!(!app.delete_confirm_remove_files);

        app.dispatch(AppAction::ConfirmDeleteDialog);
        assert!(app.delete_confirm_target.is_none());
        assert!(!app.catalog.downloads.iter().any(|t| t.id == first_id));
        assert_eq!(*hook.removed.lock().unwrap(), vec![(first_id, false)]);

        // Explicit toggle true deletes local files too.
        app.dispatch(AppAction::OpenDeleteDownloadDialog(second_id.clone()));
        app.dispatch(AppAction::SetDeleteConfirmRemoveFiles(true));
        app.dispatch(AppAction::ConfirmDeleteDialog);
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

        app.dispatch(AppAction::OpenDeleteLibraryEntryDialog(
            kept_file.to_string_lossy().into_owned(),
        ));
        app.dispatch(AppAction::ConfirmDeleteDialog);
        assert!(kept_file.exists(), "kept file must stay on disk");
        assert!(!app.catalog.library.iter().any(|e| e.id == "lib-kept"));

        app.dispatch(AppAction::OpenDeleteLibraryEntryDialog(
            deleted_file.to_string_lossy().into_owned(),
        ));
        app.dispatch(AppAction::SetDeleteConfirmRemoveFiles(true));
        app.dispatch(AppAction::ConfirmDeleteDialog);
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
        impl AppServiceHooks for StorageHook {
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

        let hook = Arc::new(StorageHook::default());
        let mut app = AninekoApp::new(paths.clone(), hook.clone());

        let new_cache = root.join("my_cache");
        let new_perm = root.join("my_library");
        app.dispatch(AppAction::SetStreamCacheDir(
            new_cache.to_string_lossy().into_owned(),
        ));
        assert!(new_cache.is_dir());
        assert_eq!(
            app.settings.download.stream_cache_dir,
            new_cache.to_string_lossy().as_ref()
        );

        app.dispatch(AppAction::SetPermanentLibraryDir(
            new_perm.to_string_lossy().into_owned(),
        ));
        assert!(new_perm.is_dir());
        assert_eq!(
            app.settings.download.permanent_library_dir,
            new_perm.to_string_lossy().as_ref()
        );

        app.dispatch(AppAction::SetStreamCacheQuota(50));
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
        app.dispatch(AppAction::ResetDownloadDirsToDefault);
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

        app.dispatch(AppAction::ResumeDownload(task_id.clone()));
        let resumed = app
            .catalog
            .downloads
            .iter()
            .find(|t| t.id == task_id)
            .unwrap();
        assert!(resumed.error_message.is_none());
        assert_ne!(resumed.state, DownloadState::Error);

        app.dispatch(AppAction::PlayDownloadTask(task_id));
        assert_eq!(app.route, Route::Watch(400_602));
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

        impl AppServiceHooks for SourceStub {
            fn is_live_bangumi_service(&self) -> bool {
                true
            }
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
                "factoryId": "web-selector",
                "version": 2,
                "arguments": {
                    "name": "测试Web源",
                    "tier": 0,
                    "searchConfig": { "searchUrl": "https://example.com/s?q={keyword}" }
                }
            }]
        }"#;
        app.dispatch(AppAction::ImportSourcesFromJson(import_json.into()));
        assert!(
            app.settings
                .streaming_sources
                .iter()
                .any(|s| s.id == "anm-test" && s.tier == 0)
        );
        assert!(!stub.reloaded_counts.lock().unwrap().is_empty());

        // 3. Add subscription -> queues fetch; Synced event replaces subscription sources and Toggle disables batch.
        app.dispatch(AppAction::AddSourceSubscription {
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

        app.dispatch(AppAction::ToggleSourceSubscription {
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
        app.dispatch(AppAction::Navigate(Route::Watch(999_001)));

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
        app.dispatch(AppAction::PlayEpisode {
            subject_id: 999_001,
            episode_id: None,
            source_id: None,
        });
        let _ = app.tick_live_services_detailed();
        assert_eq!(
            app.last_source_failures,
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
        app.dispatch(AppAction::Navigate(Route::Watch(400_602)));

        // Speed presets & cycle
        app.dispatch(AppAction::SetPlaybackSpeed(1.5));
        assert!((app.playback.speed - 1.5).abs() < 1e-6);
        app.dispatch(AppAction::CyclePlaybackSpeed(1));
        assert!((app.playback.speed - 2.0).abs() < 1e-6);
        app.dispatch(AppAction::CycleAudioTrack);
        app.dispatch(AppAction::CycleSubtitleTrack);
        app.dispatch(AppAction::AddExternalSubtitle("C:\\subs\\ep01.ass".into()));
        assert!(app.playback.tracks.iter().any(|t| t.external));

        // Seek & save resume -> reload restores resume & history
        let ep_id = app.playback.episode_id;
        app.playback.duration_secs = 1400.0;
        app.dispatch(AppAction::SeekPlayback(600.0));
        assert_eq!(app.local_tracking.get_resume(400_602, ep_id), Some(600.0));
        assert!(!app.continue_watching_entries(5).is_empty());

        // Switching source on same episode preserves live position seamlessly
        app.dispatch(AppAction::PlayEpisode {
            subject_id: 400_602,
            episode_id: Some(ep_id),
            source_id: Some("alt-source".into()),
        });
        assert!((app.playback.position_secs - 600.0).abs() < 1e-6);

        // Threshold auto-mark watched (85% default)
        app.playback.duration_secs = 1000.0;
        app.playback.auto_marked_current_ep = false;
        app.dispatch(AppAction::SeekPlayback(860.0));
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
        app.dispatch(AppAction::CancelAutoNext);
        assert_eq!(app.playback.auto_next_countdown_secs, None);

        app.playback.auto_next_countdown_secs = Some(3.0);
        let prev_ep_id = app.playback.episode_id;
        app.dispatch(AppAction::TriggerAutoNextNow);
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
        app.dispatch(AppAction::SetSubjectCollection {
            subject_id: 467_461,
            status: CollectionStatus::Watching,
        });
        let ep1_id = app.subject(467_461).unwrap().episodes[0].id;
        app.dispatch(AppAction::SetEpisodeStatus {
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
        assert!(reopened.pending_local_bangumi_merge.is_some());

        reopened.dispatch(AppAction::ConfirmMergeLocalToBangumi);
        assert!(reopened.pending_local_bangumi_merge.is_none());
        assert!(hooks.collection_updates.load(Ordering::SeqCst) >= 1);
        assert!(hooks.episode_updates.load(Ordering::SeqCst) >= 1);

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn stage2_rss_quick_follow_rule_crud_and_poll_results_work() {
        let paths = temp_app_paths("stage2-rss");
        let mut app =
            AninekoApp::load_or_default(paths.clone(), Arc::new(NoopServiceHooks)).unwrap();
        app.dispatch(AppAction::Navigate(Route::Watch(400_602)));

        // 1. Quick-follow creates SingleAnime rule persisted to rss_subscriptions.json
        assert!(!app.has_rss_rule_for_subject(400_602));
        app.dispatch(AppAction::QuickFollowCurrentAnimeRss);
        assert!(app.has_rss_rule_for_subject(400_602));
        assert_eq!(app.rss_store.rules.len(), 1);
        let rule_id = app.rss_store.rules[0].id.clone();

        // Reload restores RSS store from disk
        let reopened =
            AninekoApp::load_or_default(paths.clone(), Arc::new(NoopServiceHooks)).unwrap();
        assert!(reopened.has_rss_rule_for_subject(400_602));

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
        assert_eq!(app.rss_store.seen_episodes.len(), 1);
        assert_eq!(app.catalog.downloads.len(), dl_before + 1);
        let sys_notifs = app.take_pending_system_notifications();
        assert_eq!(sys_notifs.len(), 1);
        assert!(app.take_pending_system_notifications().is_empty());

        // 3. Rule CRUD & toggle/poll settings
        app.dispatch(AppAction::ToggleRssRuleEnabled(rule_id.clone()));
        assert!(!app.rss_store.rules[0].enabled);
        app.dispatch(AppAction::SetRssPollIntervalMins(30));
        assert_eq!(app.rss_store.poll_interval_mins, 30);
        app.dispatch(AppAction::SetRssWindowsNotifications(false));
        assert!(!app.rss_store.windows_notifications_enabled);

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
        };
        app.dispatch(AppAction::SaveRssRule(Box::new(custom_rule)));
        assert_eq!(app.rss_store.rules.len(), 2);

        app.dispatch(AppAction::DeleteRssRule(rule_id));
        assert_eq!(app.rss_store.rules.len(), 1);

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn stage3_source_memory_alias_and_watch_filters_persist() {
        let paths = temp_app_paths("stage3-source-memory");
        let _ = std::fs::remove_dir_all(&paths.config_dir);
        let mut app =
            AninekoApp::load_or_default(paths.clone(), Arc::new(NoopServiceHooks)).unwrap();
        app.dispatch(AppAction::Navigate(Route::Watch(400_602)));
        let sid = 400_602_u64;

        // Global preferences parsing (supports ASCII and full-width comma)
        app.dispatch(AppAction::SetPreferredFansubGroups("LoliHouse，ANi".into()));
        app.dispatch(AppAction::SetPreferredSubtitleLangs("CHS, CHT".into()));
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
        app.dispatch(AppAction::SetWatchSourceSearchQuery("葬送的芙莉莲".into()));
        app.dispatch(AppAction::SaveWatchSourceAlias);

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
        app.sources_subject_id = Some(sid);
        app.sources_episode = Some(9.0);
        app.catalog.sources = items;
        app.dispatch(AppAction::SetWatchSourceProtocolFilter(Some(
            WatchSourceProtocolFilter::Http,
        )));
        let http_only = app.filtered_sources_for_episode(sid, Some(9.0));
        assert_eq!(http_only.len(), 1);
        assert_eq!(http_only[0].id, "mem-other");

        app.dispatch(AppAction::SetWatchSourceProtocolFilter(Some(
            WatchSourceProtocolFilter::Online,
        )));
        let online_only = app.filtered_sources_for_episode(sid, Some(9.0));
        assert_eq!(online_only.len(), 1);
        assert_eq!(online_only[0].id, "mem-other");
        assert!(
            online_only
                .iter()
                .all(|s| matches!(s.protocol, SourceProtocol::Http | SourceProtocol::Hls))
        );

        app.dispatch(AppAction::ClearWatchSourceFilters);
        app.dispatch(AppAction::SetWatchSourceFansubFilter(Some(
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
        impl AppServiceHooks for SkipStubHooks {
            fn poll_playback_snapshot(&self) -> Option<anineko_media::PlaybackSnapshot> {
                self.snap.lock().unwrap().clone()
            }
        }

        let stub = Arc::new(SkipStubHooks {
            snap: std::sync::Mutex::new(None),
        });
        let paths = temp_app_paths("stage3-skip-oped");
        let _ = std::fs::remove_dir_all(&paths.config_dir);
        let mut app = AninekoApp::new(paths.clone(), stub.clone());
        app.dispatch(AppAction::Navigate(Route::Watch(400_602)));

        // Tier 3: fixed fallback when neither chapters nor AniSkip exist
        app.playback.duration_secs = 1440.0;
        app.playback.chapters.clear();
        app.playback.aniskip_segments.clear();
        app.dispatch(AppAction::SetFixedSkipSecs(85));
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
        app.dispatch(AppAction::SkipOpEd);
        assert!((app.playback.position_secs - 135.0).abs() < 0.01);
        assert!(app.playback.active_skip_segment.is_none());

        // Auto-skip OP/ED triggers once when entering ED window
        app.dispatch(AppAction::SetAutoSkipOpEd(true));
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
        app.dispatch(AppAction::SetSuperResolution(
            SuperResolutionPreference::QualityScaler,
        ));
        app.dispatch(AppAction::CycleSuperResolution);
        assert_eq!(
            app.settings.player.super_resolution,
            SuperResolutionPreference::Anime4k
        );
        assert_eq!(
            app.playback.enhancement.vsr_effective_label,
            format!("Anime4K {}", Anime4kPreset::ModeB.label_zh())
        );

        app.dispatch(AppAction::SetAnime4kPreset(Anime4kPreset::ModeAA));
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
        app.dispatch(AppAction::Navigate(Route::Schedule));
        assert_eq!(app.route, Route::Schedule);

        app.dispatch(AppAction::OpenAnimeDetail(400_602));
        assert_eq!(app.route, Route::Detail(400_602));
        assert_eq!(app.active_detail_subject().id, 400_602);
        assert_eq!(app.detail_return_route, Route::Schedule);

        app.dispatch(AppAction::PlayEpisode {
            subject_id: 400_602,
            episode_id: None,
            source_id: None,
        });
        assert_eq!(app.route, Route::Watch(400_602));
        assert_eq!(app.previous_route, Route::Detail(400_602));

        app.dispatch(AppAction::GoBack);
        assert_eq!(app.route, Route::Detail(400_602));

        app.dispatch(AppAction::GoBack);
        assert_eq!(app.route, Route::Schedule);

        // 2. DiscoverTab::Schedule routes directly to Route::Schedule
        app.dispatch(AppAction::Navigate(Route::Discover));
        assert_eq!(DiscoverTab::all().len(), 3);
        app.dispatch(AppAction::SetDiscoverTab(DiscoverTab::Schedule));
        assert_eq!(app.route, Route::Schedule);

        // 3. Home sections toggle & reorder & reset
        assert_eq!(app.settings.home_sections[0].kind, HomeSectionKind::Hero);
        app.dispatch(AppAction::MoveHomeSection {
            kind: HomeSectionKind::ContinueWatching,
            delta: -1,
        });
        assert_eq!(
            app.settings.home_sections[0].kind,
            HomeSectionKind::ContinueWatching
        );
        app.dispatch(AppAction::ToggleHomeSection(HomeSectionKind::Hero));
        let hero_cfg = app
            .settings
            .home_sections
            .iter()
            .find(|s| s.kind == HomeSectionKind::Hero)
            .unwrap();
        assert!(!hero_cfg.visible);
        app.dispatch(AppAction::ResetHomeSections);
        assert_eq!(app.settings.home_sections[0].kind, HomeSectionKind::Hero);
        assert!(app.settings.home_sections[0].visible);

        // 4. Sidebar collapse toggle & WatchOverlayPanel Episodes/Sources
        assert!(!app.settings.sidebar_expanded);
        app.dispatch(AppAction::ToggleSidebarExpanded);
        assert!(app.settings.sidebar_expanded);

        app.dispatch(AppAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Episodes));
        assert_eq!(app.watch_overlay_panel, WatchOverlayPanel::Episodes);
        app.dispatch(AppAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Sources));
        assert_eq!(app.watch_overlay_panel, WatchOverlayPanel::Sources);
        app.dispatch(AppAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Sources));
        assert_eq!(app.watch_overlay_panel, WatchOverlayPanel::None);

        // 5. Library KPI summary & Home helpers
        let kpi = app.library_kpi_summary();
        assert_eq!(kpi.anime_count, app.local_library_group_count(LocalLibraryFilter::All));
        assert!(!app.home_hero_subjects().is_empty());

        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn logged_out_startup_hydrates_cached_public_catalog_and_local_tracking() {
        struct PublicCacheStub {
            cached_subject: BangumiSubject,
        }

        impl AppServiceHooks for PublicCacheStub {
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

        let mut cached_subject = rich_demo_catalog().subjects.into_iter().next().unwrap();
        cached_subject.collection = Some(CollectionStatus::Done);
        let sid = cached_subject.id;

        let paths = temp_app_paths("logged-out-public-cache");
        let stub = Arc::new(PublicCacheStub { cached_subject });
        let app = AninekoApp::load_or_default(paths.clone(), stub).expect("load succeeds");

        assert!(!app.settings.bangumi.connected);
        assert!(app.bangumi_hydrated);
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

        impl AppServiceHooks for LocalFileLiveStub {
            fn is_live_runtime(&self) -> bool {
                true
            }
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

        app.dispatch(AppAction::PlayEpisode {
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

        app.dispatch(AppAction::SelectWatchSideTab(WatchSideTab::Sources));
        assert_eq!(
            stub.source_queries.load(Ordering::SeqCst),
            1,
            "explicitly opening Sources tab should query sources on demand"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn background_rss_poll_error_is_quiet_while_manual_rss_poll_notifies() {
        let mut app = AninekoApp::new(temp_app_paths("rss-quiet-error"), Arc::new(NoopServiceHooks));
        app.dispatch(AppAction::Navigate(Route::Watch(400_602)));
        app.dispatch(AppAction::QuickFollowCurrentAnimeRss);
        let rule_id = app.rss_store.rules[0].id.clone();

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
        assert!(!app.bangumi_dialog_open);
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
        assert!(app.bangumi_dialog_open);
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

        impl AppServiceHooks for QueryCountingStub {
            fn is_live_runtime(&self) -> bool {
                true
            }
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

        app.dispatch(AppAction::ResumeWatchHistory("hist-local-1".into()));
        assert_eq!(app.playback.state, PlaybackState::Playing);
        assert_eq!(
            app.playback.stream_uri,
            standalone_file.to_string_lossy()
        );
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

        impl AppServiceHooks for DetailLiveStub {
            fn is_live_runtime(&self) -> bool {
                true
            }
            fn submit_sources_query(
                &self,
                _subject_id: SubjectId,
                _episode_number: f32,
                _query: SourceQuery,
            ) -> bool {
                self.source_queries.fetch_add(1, Ordering::SeqCst);
                true
            }
            fn request_refresh_subject_detail(&self, _subject_id: SubjectId) -> bool {
                self.detail_refreshes.fetch_add(1, Ordering::SeqCst);
                true
            }
        }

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

        app.dispatch(AppAction::OpenAnimeDetail(sid));
        assert_eq!(app.route, Route::Detail(sid));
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
}
