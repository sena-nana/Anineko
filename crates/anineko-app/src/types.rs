use crate::formatters::{parse_air_month, parse_air_year};
use crate::services::AppServiceHooks;
use anineko_core::*;
use anineko_media::{MediaChapter, MediaTrack, PlaybackState, VideoBackendKind};
use anineko_tracker::{
    BangumiSort, SearchSort, SearchSubjectsRequest, SkipSegment, season_air_date_bounds,
    year_air_date_bounds,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;

pub(crate) const LOCAL_TRACKING_SCHEMA_VERSION: u32 = 1;
pub(crate) const WATCH_HISTORY_SCHEMA_VERSION: u32 = 1;
pub(crate) const RSS_STORE_SCHEMA_VERSION: u32 = 1;
pub(crate) const MAX_WATCH_HISTORY_ITEMS: usize = 200;
pub(crate) const MAX_RSS_SEEN_ITEMS: usize = 500;
pub const PLAYBACK_SPEED_PRESETS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

/// Strongly-typed Bangumi subject identifier.
pub type SubjectId = u64;

/// Baseline synthetic ID assigned to locally played/unlinked files so they never collide with
/// real Bangumi subject IDs (`< 900_000_000`) and must be guarded from remote Bangumi/AniSkip APIs.
pub const SYNTHETIC_LOCAL_SUBJECT_ID_BASE: SubjectId = 900_000_000;

/// Returns `true` when `subject_id` is a synthetic local-only placeholder ID.
#[must_use]
pub const fn is_synthetic_local_subject_id(subject_id: SubjectId) -> bool {
    subject_id >= SYNTHETIC_LOCAL_SUBJECT_ID_BASE
}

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
    /// One button that opens Bangumi in the browser, for builds that carry their own Bangumi app.
    OneClick,
    /// Bangumi Personal Access Token (`https://next.bgm.tv/demo/access-token`).
    #[default]
    AccessToken,
    /// Browser OAuth2 Authorization Code flow with local loopback callback.
    OAuth2,
}

impl BangumiAuthMethod {
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::OneClick => "用 Bangumi 登录",
            Self::AccessToken => "访问令牌",
            Self::OAuth2 => "自己的应用",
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
            Self::Index => "分类索引",
        }
    }
}

/// Categorized settings rail tabs on `Route::Settings`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsSection {
    #[default]
    General,
    Playback,
    Download,
    Sources,
    Account,
    Shortcuts,
    Advanced,
}

impl SettingsSection {
    #[must_use]
    pub const fn all() -> [Self; 7] {
        [
            Self::General,
            Self::Playback,
            Self::Download,
            Self::Sources,
            Self::Account,
            Self::Shortcuts,
            Self::Advanced,
        ]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::General => "常规与外观",
            Self::Playback => "播放与字幕",
            Self::Download => "下载与网络",
            Self::Sources => "数据源与订阅",
            Self::Account => "账号与同步",
            Self::Shortcuts => "快捷键",
            Self::Advanced => "高级与系统",
        }
    }
}

/// Computes the current `(year, quarter)` from UTC wall-clock time without external dependencies.
#[must_use]
pub fn current_year_and_quarter_utc() -> (u16, DiscoverQuarter) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0_i64, |d| d.as_secs() as i64);
    let days = secs.div_euclid(86_400) + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 }.div_euclid(146_097);
    let doe = days - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + i64::from(m <= 2)).clamp(2020, 2100) as u16;
    let quarter = match m {
        1..=3 => DiscoverQuarter::Winter,
        4..=6 => DiscoverQuarter::Spring,
        7..=9 => DiscoverQuarter::Summer,
        _ => DiscoverQuarter::Autumn,
    };
    (year, quarter)
}

/// Year filter for `找番 -> 按季度` and `分类索引`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoverSeasonYear {
    #[default]
    All,
    Year(u16),
    Earlier,
}

impl DiscoverSeasonYear {
    pub const Y2026: Self = Self::Year(2026);
    pub const Y2025: Self = Self::Year(2025);
    pub const Y2024: Self = Self::Year(2024);
    pub const Y2023: Self = Self::Year(2023);
    pub const Y2022: Self = Self::Year(2022);

    #[must_use]
    pub fn earliest_listed_year() -> u16 {
        current_year_and_quarter_utc().0.saturating_sub(4).max(2022)
    }

    #[must_use]
    pub fn all() -> Vec<Self> {
        let mut out = vec![Self::All];
        out.extend(Self::seasonal_choices());
        out
    }

    #[must_use]
    pub fn seasonal_choices() -> Vec<Self> {
        let cur = current_year_and_quarter_utc().0;
        let mut out = (0..5)
            .map(|i| Self::Year(cur.saturating_sub(i)))
            .collect::<Vec<_>>();
        out.push(Self::Earlier);
        out
    }

    #[must_use]
    pub fn label_zh(self) -> String {
        match self {
            Self::All => "全部".to_owned(),
            Self::Year(y) => y.to_string(),
            Self::Earlier => "更早".to_owned(),
        }
    }

    #[must_use]
    pub const fn numeric_year(self) -> Option<u16> {
        match self {
            Self::Year(y) => Some(y),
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
            Self::Year(target) => year == target,
            Self::Earlier => year < Self::earliest_listed_year(),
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

pub(crate) fn air_date_bounds_for_filter(
    year: DiscoverSeasonYear,
    quarter: DiscoverQuarter,
) -> Vec<String> {
    match (year, quarter.quarter_num()) {
        (DiscoverSeasonYear::Earlier, _) => {
            vec![format!(
                "<{}-01-01",
                DiscoverSeasonYear::earliest_listed_year()
            )]
        }
        (y, Some(q)) if y.numeric_year().is_some() => season_air_date_bounds(
            y.numeric_year()
                .unwrap_or_else(|| current_year_and_quarter_utc().0),
            q,
        )
        .unwrap_or_default(),
        (y, None) if y.numeric_year().is_some() => year_air_date_bounds(
            y.numeric_year()
                .unwrap_or_else(|| current_year_and_quarter_utc().0),
        ),
        _ => Vec::new(),
    }
}

/// Right 2-tab panel on the unified Watch page (`Route::Watch`) and 3-tab panel on `Route::Detail`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchSideTab {
    #[default]
    Episodes,
    Sources,
    Info,
}

impl WatchSideTab {
    #[must_use]
    pub const fn all() -> [Self; 2] {
        [Self::Episodes, Self::Sources]
    }

    #[must_use]
    pub const fn detail_tabs() -> [Self; 3] {
        [Self::Episodes, Self::Sources, Self::Info]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Episodes => "选集",
            Self::Sources => "片源",
            Self::Info => "简介与评价",
        }
    }
}

/// Presentation mode on `Route::Schedule` (放送日历).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleViewMode {
    #[default]
    DailyGrid,
    WeeklyCompact,
}

impl ScheduleViewMode {
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::DailyGrid => "按日卡片",
            Self::WeeklyCompact => "7日简表",
        }
    }
}

/// Top-level section switcher inside `Route::Cache` (缓存与下载).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheViewSection {
    #[default]
    Tasks,
    RssSubscriptions,
}

impl CacheViewSection {
    #[must_use]
    pub const fn all() -> [Self; 2] {
        [Self::Tasks, Self::RssSubscriptions]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Tasks => "下载任务",
            Self::RssSubscriptions => "自动追新",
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
    pub const fn all() -> [Self; 7] {
        [
            Self::All,
            Self::Downloading,
            Self::Seeding,
            Self::StreamCache,
            Self::Completed,
            Self::Paused,
            Self::RssSubscriptions,
        ]
    }

    #[must_use]
    pub const fn task_filters() -> [Self; 6] {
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
            Self::StreamCache => "临时缓存",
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

/// The given season and the three before it, newest first.
fn recent_seasons(year: u16, quarter: u8) -> [(u16, u8); 4] {
    let mut season = (year, quarter);
    std::array::from_fn(|_| {
        let current = season;
        season = match season {
            (y, 1) => (y - 1, 4),
            (y, q) => (y, q - 1),
        };
        current
    })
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

    let mut queue = VecDeque::from([HydrationTask::Calendar, HydrationTask::Trending]);
    let (year, quarter) = current_year_and_quarter_utc();
    for (slot, (year, quarter)) in recent_seasons(year, quarter.quarter_num().unwrap_or(1))
        .into_iter()
        .enumerate()
    {
        let limit = if slot == 0 { 20 } else { 15 };
        queue.push_back(HydrationTask::Season(slot, year, quarter, limit));
    }
    queue.extend([HydrationTask::TopRanked, HydrationTask::Genre]);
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
#[derive(Debug, Clone, PartialEq)]
pub struct NewDownloadDraft {
    pub uri: String,
    pub title_hint: String,
    pub subject_id: Option<SubjectId>,
    pub episode_number: Option<f32>,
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
    pub aspect_ratio: AspectRatioMode,
    pub subtitle_delay_secs: f64,
    pub subtitle_scale: f64,
    pub last_playback_error: Option<String>,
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
    Danmaku,
    Enhancement,
}

/// Sort order for `本地库` grouped anime cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalLibrarySort {
    #[default]
    Title,
    EpisodeCount,
    TotalSize,
}

impl LocalLibrarySort {
    #[must_use]
    pub const fn all() -> [Self; 3] {
        [Self::Title, Self::EpisodeCount, Self::TotalSize]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Title => "按名称",
            Self::EpisodeCount => "按集数",
            Self::TotalSize => "按体积",
        }
    }
}

/// How far a local show has been watched, for its poster in the media library.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LibraryProgress {
    /// Last local episode seen to the end.
    pub reached: Option<f32>,
    /// Local episodes not seen yet.
    pub watchable: usize,
}

/// One followed anime with an aired episode the user has not seen.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingUpdateItem {
    pub subject_id: SubjectId,
    pub title: String,
    /// `None` until the subject's episode list has been loaded.
    pub episode_id: Option<u64>,
    pub episode_number: f32,
    /// Aired episodes not watched yet, including this one.
    pub backlog: u32,
    pub state: EpisodeState,
}

/// One card of the home page's `本周更新`.
#[derive(Debug, Clone, PartialEq)]
pub struct HomeUpdateItem {
    pub subject_id: SubjectId,
    pub title: String,
    pub episode_id: Option<u64>,
    /// The next episode to watch, or the next one to air when the user is caught up.
    pub episode_number: Option<f32>,
    pub state: EpisodeState,
    pub backlog: u32,
    /// When the next episode airs; set only for [`EpisodeState::Unaired`].
    pub air_label: Option<String>,
    /// Set for a half-watched episode.
    pub resume: Option<ContinueWatchingItem>,
}

/// What a pending follow applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowTarget {
    Subject(SubjectId),
    /// Every airing anime in `在看` that is not followed yet.
    AllAiring,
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
    pub file_path: Option<String>,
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
    CustomServer,
    AnimekoSubscription,
    RuleJson,
}

impl SourceDialogTab {
    #[must_use]
    pub const fn all() -> [Self; 3] {
        [
            Self::CustomServer,
            Self::AnimekoSubscription,
            Self::RuleJson,
        ]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::CustomServer => "自建库 / API",
            Self::AnimekoSubscription => "远程订阅",
            Self::RuleJson => "JSON API / RSS",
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
    Downloads(Vec<DownloadId>),
    ArchivedFile {
        title: String,
        file_path: String,
        intent: StorageIntent,
    },
    UserLibraryDir {
        path: String,
    },
    RssRule {
        id: String,
        name: String,
    },
    StreamingSource {
        id: String,
        name: String,
    },
    SourceSubscription {
        id: String,
        name: String,
    },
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
    /// Update progress shown in settings changed.
    pub settings_changed: bool,
    /// Player runtime availability or its install progress changed.
    pub player_runtime_changed: bool,
    /// An episode may have become ready, started downloading or stopped waiting.
    pub episode_states_changed: bool,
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
            || self.settings_changed
            || self.player_runtime_changed
            || self.episode_states_changed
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
            Route::Schedule => {
                self.bangumi_changed || self.discover_changed || self.episode_states_changed
            }
            Route::Cache => self.downloads_changed,
            Route::Discover => self.discover_changed || self.bangumi_changed,
            Route::Tracking => {
                self.bangumi_changed || self.player_runtime_changed || self.episode_states_changed
            }
            Route::Library => {
                self.library_changed || self.downloads_changed || self.bangumi_changed
            }
            Route::Settings => {
                self.bangumi_changed
                    || self.playback_structural
                    || self.sources_changed
                    || self.settings_changed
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
pub(crate) struct RecommendationCacheKey {
    pub(crate) catalog_revision: u64,
    pub(crate) subject_count: usize,
    pub(crate) first_sig: Option<(SubjectId, Option<CollectionStatus>)>,
    pub(crate) last_sig: Option<(SubjectId, Option<CollectionStatus>)>,
    pub(crate) active_subject_id: SubjectId,
}

#[derive(Debug, Clone)]
pub(crate) struct RecommendationCache {
    pub(crate) key: RecommendationCacheKey,
    pub(crate) profile_tags: HashSet<String>,
    pub(crate) reason: String,
    pub(crate) anchor_tags: Vec<String>,
    pub(crate) ranked_ids: Vec<SubjectId>,
}

#[cfg(test)]
mod season_tests {
    use super::recent_seasons;

    #[test]
    fn recent_seasons_wrap_across_the_year() {
        assert_eq!(
            recent_seasons(2027, 2),
            [(2027, 2), (2027, 1), (2026, 4), (2026, 3)]
        );
    }
}
