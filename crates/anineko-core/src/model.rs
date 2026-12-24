//! Core domain models for Bangumi tracking, media sources,
//! pure-Rust downloads, dual-domain media library, and user settings.

use serde::{Deserialize, Serialize};
use std::fmt;

use crate::episodes::SeasonContext;

/// Unique identifier for a download task across backends.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DownloadId(pub String);

impl DownloadId {
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DownloadId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for DownloadId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for DownloadId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// 5-state Bangumi collection status (想看 / 在看 / 看过 / 搁置 / 抛弃).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectionStatus {
    Wish,
    Watching,
    Done,
    OnHold,
    Dropped,
}

impl CollectionStatus {
    /// Bangumi v0 API integer code (`1=Wish, 2=Done, 3=Watching, 4=OnHold, 5=Dropped`).
    #[must_use]
    pub const fn bangumi_type_id(self) -> u8 {
        match self {
            Self::Wish => 1,
            Self::Done => 2,
            Self::Watching => 3,
            Self::OnHold => 4,
            Self::Dropped => 5,
        }
    }

    /// Parses a Bangumi v0 API integer collection type.
    #[must_use]
    pub const fn from_bangumi_type_id(id: u8) -> Option<Self> {
        match id {
            1 => Some(Self::Wish),
            2 => Some(Self::Done),
            3 => Some(Self::Watching),
            4 => Some(Self::OnHold),
            5 => Some(Self::Dropped),
            _ => None,
        }
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Wish => "想看",
            Self::Watching => "在看",
            Self::Done => "看过",
            Self::OnHold => "搁置",
            Self::Dropped => "抛弃",
        }
    }

    #[must_use]
    pub const fn all() -> [Self; 5] {
        [
            Self::Watching,
            Self::Wish,
            Self::Done,
            Self::OnHold,
            Self::Dropped,
        ]
    }
}

/// 5-state episode status for the interactive Bangumi episode grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpisodeStatus {
    Watched,
    Cached,
    Downloading,
    Unwatched,
    Unaired,
}

impl EpisodeStatus {
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Watched => "已看过",
            Self::Cached => "已缓存",
            Self::Downloading => "下载中",
            Self::Unwatched => "未看",
            Self::Unaired => "未放送",
        }
    }

    #[must_use]
    pub const fn is_playable(self) -> bool {
        !matches!(self, Self::Unaired)
    }
}

/// Day of the week for anime airing schedules and speed-limit schedules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AirDay {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl AirDay {
    /// ISO-8601 weekday number (`1 = Monday .. 7 = Sunday`), matching Bangumi's calendar API.
    #[must_use]
    pub const fn iso_weekday(self) -> u8 {
        match self {
            Self::Monday => 1,
            Self::Tuesday => 2,
            Self::Wednesday => 3,
            Self::Thursday => 4,
            Self::Friday => 5,
            Self::Saturday => 6,
            Self::Sunday => 7,
        }
    }

    #[must_use]
    pub const fn from_iso_weekday(day: u8) -> Option<Self> {
        match day {
            1 => Some(Self::Monday),
            2 => Some(Self::Tuesday),
            3 => Some(Self::Wednesday),
            4 => Some(Self::Thursday),
            5 => Some(Self::Friday),
            6 => Some(Self::Saturday),
            7 => Some(Self::Sunday),
            _ => None,
        }
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Monday => "周一",
            Self::Tuesday => "周二",
            Self::Wednesday => "周三",
            Self::Thursday => "周四",
            Self::Friday => "周五",
            Self::Saturday => "周六",
            Self::Sunday => "周日",
        }
    }

    #[must_use]
    pub const fn all() -> [Self; 7] {
        [
            Self::Monday,
            Self::Tuesday,
            Self::Wednesday,
            Self::Thursday,
            Self::Friday,
            Self::Saturday,
            Self::Sunday,
        ]
    }
}

/// Artwork URLs associated with a Bangumi subject.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubjectImages {
    pub poster_url: String,
    pub backdrop_url: Option<String>,
    pub thumbnail_url: Option<String>,
}

/// Single episode entry for a Bangumi subject.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EpisodeInfo {
    pub id: u64,
    pub subject_id: u64,
    /// Episode number (float supports recap episodes such as `12.5`).
    pub number: f32,
    pub sort_order: u32,
    pub name: String,
    pub name_cn: String,
    pub air_date: Option<String>,
    pub duration_secs: Option<u32>,
    pub thumbnail_url: Option<String>,
    pub status: EpisodeStatus,
    /// Download progress in `0.0..=1.0` when `status == EpisodeStatus::Downloading`.
    pub download_progress: Option<f32>,
    /// Local file path when cached or archived in the permanent library.
    pub local_path: Option<String>,
    /// Last playback position in seconds for seamless resume.
    pub resume_position_secs: Option<f64>,
}

impl EpisodeInfo {
    #[must_use]
    pub fn display_title(&self) -> &str {
        if !self.name_cn.trim().is_empty() {
            &self.name_cn
        } else if !self.name.trim().is_empty() {
            &self.name
        } else {
            ""
        }
    }
}

/// Bangumi anime subject with metadata, collection state, and episode list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BangumiSubject {
    pub id: u64,
    pub name: String,
    pub name_cn: String,
    pub summary: String,
    pub score: f32,
    pub rank: Option<u32>,
    pub air_date: String,
    pub air_day: Option<AirDay>,
    pub air_time: Option<String>,
    pub total_episodes: u32,
    pub aired_episodes: u32,
    pub watched_episodes: u32,
    pub season_number: u32,
    pub studio: Option<String>,
    pub tags: Vec<String>,
    pub images: SubjectImages,
    pub collection: Option<CollectionStatus>,
    #[serde(default)]
    pub user_rate: Option<u8>,
    #[serde(default)]
    pub user_comment: Option<String>,
    #[serde(default)]
    pub user_tags: Vec<String>,
    pub episodes: Vec<EpisodeInfo>,
    /// Specials (`SP`), numbered from [`SPECIAL_EPISODE_BASE`](crate::SPECIAL_EPISODE_BASE) and
    /// kept apart so they never count towards progress.
    #[serde(default)]
    pub specials: Vec<EpisodeInfo>,
    /// Prequels, sequels, side stories and films.
    #[serde(default)]
    pub related: Vec<RelatedSubject>,
}

/// Another anime tied to a subject.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RelatedSubject {
    pub id: u64,
    pub name: String,
    pub name_cn: String,
    /// Bangumi's label, such as `续集` or `番外篇`.
    pub relation: String,
    pub images: SubjectImages,
}

impl RelatedSubject {
    #[must_use]
    pub fn display_title(&self) -> &str {
        if self.name_cn.trim().is_empty() {
            &self.name
        } else {
            &self.name_cn
        }
    }
}

impl BangumiSubject {
    /// Returns the preferred localized display title (Chinese first, original fallback).
    #[must_use]
    pub fn display_title(&self) -> &str {
        if !self.name_cn.trim().is_empty() {
            &self.name_cn
        } else {
            &self.name
        }
    }

    /// Returns the primary Bangumi cover poster URL (`images.large` / `images.common`).
    #[must_use]
    pub fn cover_url(&self) -> &str {
        &self.images.poster_url
    }

    /// Number of aired episodes not yet marked watched.
    #[must_use]
    pub fn unwatched_aired_count(&self) -> u32 {
        self.aired_episodes.saturating_sub(self.watched_episodes)
    }

    /// Completion fraction in `0.0..=1.0`.
    #[must_use]
    pub fn watch_progress(&self) -> f32 {
        if self.total_episodes == 0 {
            return 0.0;
        }
        (self.watched_episodes as f32 / self.total_episodes as f32).clamp(0.0, 1.0)
    }
}

/// Compact item shown inside the weekly airing schedule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScheduleEntry {
    pub subject_id: u64,
    pub title: String,
    pub title_cn: String,
    pub poster_url: String,
    pub air_time: String,
    pub latest_episode: u32,
    pub score: f32,
    pub has_source: bool,
    pub best_fansub: Option<String>,
}

/// One day's broadcast schedule bucket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScheduleDay {
    pub day: AirDay,
    pub items: Vec<ScheduleEntry>,
}

/// Transport protocol of a discovered media source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceProtocol {
    BitTorrent,
    Http,
    Hls,
}

/// Playable or downloadable media source candidate (Mikan, DMHY, Nyaa, online stream).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaSourceItem {
    pub id: String,
    pub provider: String,
    pub title: String,
    pub protocol: SourceProtocol,
    pub uri: String,
    pub info_hash: Option<String>,
    pub fansub_group: Option<String>,
    pub episode: Option<f32>,
    pub resolution: Option<String>,
    pub video_codec: Option<String>,
    pub subtitle_tags: Vec<String>,
    pub file_size_bytes: Option<u64>,
    pub seeders: Option<u32>,
    pub leechers: Option<u32>,
    pub published_at: Option<String>,
    /// Deterministic quality score computed by `anineko-source` (higher is better).
    pub quality_score: i32,
    pub score_reasons: Vec<String>,
    #[serde(default)]
    pub referer: Option<String>,
    #[serde(default)]
    pub user_agent: Option<String>,
    #[serde(default)]
    pub http_headers: Vec<(String, String)>,
    #[serde(default)]
    pub tier: Option<u8>,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// Underlying download engine backend handling a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadBackendKind {
    Librqbit,
    HttpSegmented,
    Hls,
    ExternalQbittorrent,
    ExternalAria2,
}

/// Dual-domain storage policy separating ephemeral stream cache from permanent library archives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageIntent {
    /// Written to the LRU quota-managed stream cache directory; promotable to permanent storage.
    StreamCache,
    /// Written to the permanent download pool and hardlinked into the Jellyfin/Plex media library.
    PermanentLibrary,
}

/// Lifecycle state of a download task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadState {
    Queued,
    ResolvingMetadata,
    Downloading,
    Seeding,
    Paused,
    Checking,
    Completed,
    Error,
}

impl DownloadState {
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Queued => "排队中",
            Self::ResolvingMetadata => "解析元数据",
            Self::Downloading => "下载中",
            Self::Seeding => "做种中",
            Self::Paused => "已暂停",
            Self::Checking => "校验中",
            Self::Completed => "已完成",
            Self::Error => "出错",
        }
    }

    #[must_use]
    pub const fn is_active(self) -> bool {
        matches!(
            self,
            Self::ResolvingMetadata | Self::Downloading | Self::Checking
        )
    }
}

/// Per-file download priority inside a multi-file torrent or batch task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilePriority {
    Skip,
    Low,
    Normal,
    High,
    StreamCritical,
}

/// File entry within a download task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadFileEntry {
    pub index: usize,
    pub relative_path: String,
    pub size_bytes: u64,
    pub downloaded_bytes: u64,
    pub priority: FilePriority,
    pub is_video: bool,
    pub parsed_episode: Option<f32>,
}

impl DownloadFileEntry {
    #[must_use]
    pub fn progress(&self) -> f32 {
        if self.size_bytes == 0 {
            return 0.0;
        }
        (self.downloaded_bytes as f64 / self.size_bytes as f64).clamp(0.0, 1.0) as f32
    }
}

/// State of a single BitTorrent piece for the Piece Map inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PieceState {
    Missing,
    Requested,
    Downloaded,
    /// Highlighted sequential sliding-window piece prioritized for active playback.
    StreamWindow,
}

/// Tracker status row in the download inspector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackerInfo {
    pub url: String,
    pub status: String,
    pub peers: u32,
    pub seeders: Option<u32>,
    pub leechers: Option<u32>,
    pub last_announce_secs_ago: Option<u64>,
}

/// Connected swarm peer row in the download inspector.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeerInfo {
    pub addr: String,
    pub client: String,
    pub progress: f32,
    pub download_bps: u64,
    pub upload_bps: u64,
    pub flags: String,
}

/// Timestamped bandwidth sample for the real-time download/upload chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeedSample {
    pub timestamp_ms: u64,
    pub download_bps: u64,
    pub upload_bps: u64,
}

/// Visual presentation mode for a single timed danmaku comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DanmakuMode {
    #[default]
    Scroll,
    Top,
    Bottom,
}

/// Single timed danmaku comment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DanmakuComment {
    pub id: String,
    pub time_secs: f64,
    pub mode: DanmakuMode,
    /// Packed 24-bit RGB hex color (e.g. `0xFFFFFF`).
    pub color_rgb: u32,
    pub font_size: u16,
    pub text: String,
    pub sender_hash: Option<String>,
    pub source: String,
}

/// Matching strategy for a danmaku block rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DanmakuFilterKind {
    Keyword,
    Regex,
    SenderHash,
    Mode,
}

/// User-configured danmaku filter rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DanmakuFilterRule {
    pub id: String,
    pub enabled: bool,
    pub kind: DanmakuFilterKind,
    pub pattern: String,
    pub case_sensitive: bool,
}

fn default_danmaku_api_base() -> String {
    "https://api.dandanplay.net".to_owned()
}

fn default_danmaku_opacity() -> f32 {
    0.85
}

fn default_danmaku_density() -> f32 {
    0.75
}

fn default_danmaku_scroll_secs() -> f64 {
    8.0
}

fn default_danmaku_font_size() -> u16 {
    26
}

/// Persisted danmaku overlay & DandanPlay-compatible provider settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DanmakuSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_danmaku_opacity")]
    pub opacity: f32,
    #[serde(default = "default_danmaku_density")]
    pub density: f32,
    #[serde(default = "default_danmaku_scroll_secs")]
    pub scroll_duration_secs: f64,
    #[serde(default = "default_danmaku_font_size")]
    pub font_size: u16,
    #[serde(default = "default_true")]
    pub show_scroll: bool,
    #[serde(default = "default_true")]
    pub show_top: bool,
    #[serde(default = "default_true")]
    pub show_bottom: bool,
    #[serde(default = "default_danmaku_api_base")]
    pub api_base_url: String,
    #[serde(default)]
    pub app_id: Option<String>,
    #[serde(default)]
    pub app_secret: Option<String>,
    #[serde(default)]
    pub filter_rules: Vec<DanmakuFilterRule>,
}

impl Default for DanmakuSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            opacity: default_danmaku_opacity(),
            density: default_danmaku_density(),
            scroll_duration_secs: default_danmaku_scroll_secs(),
            font_size: default_danmaku_font_size(),
            show_scroll: true,
            show_top: true,
            show_bottom: true,
            api_base_url: default_danmaku_api_base(),
            app_id: None,
            app_secret: None,
            filter_rules: Vec::new(),
        }
    }
}

/// Global bandwidth throttling mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeedLimitMode {
    #[default]
    Unlimited,
    Manual,
    Scheduled,
}

/// Time-of-day scheduled bandwidth limit configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeedLimitSchedule {
    pub enabled: bool,
    /// Inclusive start hour (`0..=23`).
    pub start_hour: u8,
    /// Exclusive end hour (`0..=23`). May wrap midnight (e.g. `20` to `2`).
    pub end_hour: u8,
    /// Maximum download rate in KiB/s (`0` means unlimited).
    pub max_download_kib_s: u32,
    /// Maximum upload rate in KiB/s (`0` means unlimited).
    pub max_upload_kib_s: u32,
    pub active_days: Vec<AirDay>,
}

impl Default for SpeedLimitSchedule {
    fn default() -> Self {
        Self {
            enabled: false,
            start_hour: 19,
            end_hour: 23,
            max_download_kib_s: 4096,
            max_upload_kib_s: 512,
            active_days: AirDay::all().to_vec(),
        }
    }
}

/// Complete UI-ready snapshot of a single download task (pushed on a throttled cadence).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadTaskSnapshot {
    pub id: DownloadId,
    pub name: String,
    pub backend: DownloadBackendKind,
    pub intent: StorageIntent,
    pub state: DownloadState,
    pub subject_id: Option<u64>,
    pub episode_number: Option<f32>,
    pub info_hash: Option<String>,
    pub source_uri: String,
    pub save_dir: String,
    pub hardlink_target: Option<String>,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    pub uploaded_bytes: u64,
    pub download_bps: u64,
    pub upload_bps: u64,
    pub progress: f32,
    pub eta_secs: Option<u64>,
    pub ratio: f32,
    pub connected_peers: u32,
    pub connected_seeds: u32,
    pub total_pieces: u32,
    pub piece_length: u32,
    pub piece_states: Vec<PieceState>,
    pub files: Vec<DownloadFileEntry>,
    pub trackers: Vec<TrackerInfo>,
    pub peers: Vec<PeerInfo>,
    pub speed_history: Vec<SpeedSample>,
    /// Local HTTP Range streaming URL exposed by `anineko-download` while streaming.
    pub stream_url: Option<String>,
    pub error_message: Option<String>,
    pub created_at_unix: u64,
}

/// Indexed local media file in either the permanent Jellyfin library or the LRU stream cache.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryEntry {
    pub id: String,
    pub subject_id: Option<u64>,
    pub subject_title: String,
    pub season: u32,
    pub episode: Option<f32>,
    pub fansub_group: Option<String>,
    pub file_path: String,
    /// Original seeding file path when archived via NTFS hardlink.
    pub source_seed_path: Option<String>,
    pub is_hardlinked: bool,
    pub intent: StorageIntent,
    pub size_bytes: u64,
    pub added_at_unix: u64,
    pub last_accessed_unix: u64,
}

/// Source origin of an item displayed inside `本地库` (Local Library).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalLibraryOrigin {
    /// Automatically populated from Anineko's cached/completed downloads & archive library.
    #[default]
    Cached,
    /// Explicitly added by the user via a local folder or video file path.
    UserAdded,
}

impl LocalLibraryOrigin {
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Cached => "已缓存",
            Self::UserAdded => "本地添加",
        }
    }
}

/// Top filter tabs inside `本地库` (Local Library).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalLibraryFilter {
    #[default]
    All,
    Cached,
    UserAdded,
}

impl LocalLibraryFilter {
    #[must_use]
    pub const fn all() -> [Self; 3] {
        [Self::All, Self::Cached, Self::UserAdded]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Cached => "已缓存",
            Self::UserAdded => "本地添加",
        }
    }

    #[must_use]
    pub const fn matches_origin(self, origin: LocalLibraryOrigin) -> bool {
        match self {
            Self::All => true,
            Self::Cached => matches!(origin, LocalLibraryOrigin::Cached),
            Self::UserAdded => matches!(origin, LocalLibraryOrigin::UserAdded),
        }
    }
}

/// View density switcher inside `本地库` (Local Library).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalLibraryViewMode {
    #[default]
    PosterGrid,
    FileList,
}

impl LocalLibraryViewMode {
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::PosterGrid => "海报网格",
            Self::FileList => "文件列表",
        }
    }
}

/// Single playable local episode file belonging to a [`LocalLibraryGroup`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalEpisodeFile {
    pub path: String,
    pub episode_number: f32,
    pub resolution: Option<String>,
    pub codec: Option<String>,
    pub fansub_group: Option<String>,
    pub size_bytes: u64,
    pub origin: LocalLibraryOrigin,
}

/// Flat indexed local media file item (used for scanning & `文件列表` view).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalMediaItem {
    pub id: String,
    pub subject_id: Option<u64>,
    pub title: String,
    pub origin: LocalLibraryOrigin,
    pub path: String,
    pub directory: String,
    pub episode_number: f32,
    pub resolution: Option<String>,
    pub codec: Option<String>,
    pub fansub_group: Option<String>,
    pub size_bytes: u64,
}

/// Grouped local anime entry aggregating one or more local episode files under one title.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalLibraryGroup {
    pub subject_id: Option<u64>,
    pub title: String,
    pub origin: LocalLibraryOrigin,
    pub episode_count: usize,
    pub total_size_bytes: u64,
    pub directory: String,
    pub episodes: Vec<LocalEpisodeFile>,
}

/// Appearance theme mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

/// Windows backdrop material mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowMaterialPreference {
    #[default]
    Mica,
    Acrylic,
    Solid,
}

/// Main window close button behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseBehavior {
    #[default]
    AskWhenActive,
    MinimizeToTray,
    ExitImmediately,
}

impl CloseBehavior {
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::AskWhenActive => "有任务时询问",
            Self::MinimizeToTray => "最小化到系统托盘",
            Self::ExitImmediately => "直接退出",
        }
    }
}

/// Download manager configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadSettings {
    pub permanent_library_dir: String,
    pub stream_cache_dir: String,
    pub stream_cache_quota_gib: u32,
    pub max_active_downloads: u32,
    pub enable_dht: bool,
    pub enable_upnp: bool,
    pub auto_hardlink_on_complete: bool,
    pub speed_limit_mode: SpeedLimitMode,
    pub manual_max_download_kib_s: u32,
    pub manual_max_upload_kib_s: u32,
    pub schedule: SpeedLimitSchedule,
}

impl Default for DownloadSettings {
    fn default() -> Self {
        Self {
            permanent_library_dir: String::new(),
            stream_cache_dir: String::new(),
            stream_cache_quota_gib: 20,
            max_active_downloads: 4,
            enable_dht: true,
            enable_upnp: true,
            auto_hardlink_on_complete: true,
            speed_limit_mode: SpeedLimitMode::Unlimited,
            manual_max_download_kib_s: 0,
            manual_max_upload_kib_s: 0,
            schedule: SpeedLimitSchedule::default(),
        }
    }
}

/// Video super-resolution upscaling preference for the DX12/libmpv player pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuperResolutionPreference {
    #[default]
    Off,
    NvidiaVsr,
    QualityScaler,
    Anime4k,
}

impl SuperResolutionPreference {
    #[must_use]
    pub const fn all() -> [Self; 4] {
        [
            Self::Off,
            Self::NvidiaVsr,
            Self::QualityScaler,
            Self::Anime4k,
        ]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Off => "关闭",
            Self::NvidiaVsr => "NVIDIA RTX VSR",
            Self::QualityScaler => "高质量缩放",
            Self::Anime4k => "Anime4K GLSL",
        }
    }

    #[must_use]
    pub const fn short_label_zh(self) -> &'static str {
        match self {
            Self::Off => "VSR 关",
            Self::NvidiaVsr => "RTX VSR",
            Self::QualityScaler => "高质量缩放",
            Self::Anime4k => "Anime4K",
        }
    }

    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::NvidiaVsr,
            Self::NvidiaVsr => Self::QualityScaler,
            Self::QualityScaler => Self::Anime4k,
            Self::Anime4k => Self::Off,
        }
    }
}

/// HDR output and tone-mapping preference for the DX12/libmpv player pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HdrPreference {
    #[default]
    Auto,
    Passthrough,
    SdrToneMap,
    Off,
}

impl HdrPreference {
    #[must_use]
    pub const fn all() -> [Self; 4] {
        [Self::Auto, Self::Passthrough, Self::SdrToneMap, Self::Off]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Auto => "自动 (推荐)",
            Self::Passthrough => "HDR 直通",
            Self::SdrToneMap => "SDR 色调映射",
            Self::Off => "关闭",
        }
    }

    #[must_use]
    pub const fn short_label_zh(self) -> &'static str {
        match self {
            Self::Auto => "Auto HDR",
            Self::Passthrough => "HDR 直通",
            Self::SdrToneMap => "色调映射",
            Self::Off => "HDR 关",
        }
    }

    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Auto => Self::Passthrough,
            Self::Passthrough => Self::SdrToneMap,
            Self::SdrToneMap => Self::Off,
            Self::Off => Self::Auto,
        }
    }
}

fn default_vsr_quality() -> u8 {
    2
}

fn default_speed() -> f64 {
    1.0
}

fn default_auto_next_countdown() -> u8 {
    5
}

fn default_fixed_skip_secs() -> u32 {
    85
}

fn default_auto_mark_threshold() -> f32 {
    0.85
}

fn default_volume() -> f32 {
    0.8
}

/// Built-in Anime4K GLSL shader preset mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anime4kPreset {
    ModeA,
    #[default]
    ModeB,
    ModeC,
    ModeAA,
}

impl Anime4kPreset {
    #[must_use]
    pub const fn all() -> [Self; 4] {
        [Self::ModeA, Self::ModeB, Self::ModeC, Self::ModeAA]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::ModeA => "Mode A (修复)",
            Self::ModeB => "Mode B (均衡)",
            Self::ModeC => "Mode C (去噪)",
            Self::ModeAA => "Mode A+A (极致)",
        }
    }

    #[must_use]
    pub const fn short_label_zh(self) -> &'static str {
        match self {
            Self::ModeA => "A4K-A",
            Self::ModeB => "A4K-B",
            Self::ModeC => "A4K-C",
            Self::ModeAA => "A4K-A+A",
        }
    }
}

/// Video display aspect ratio mode applied to `libmpv` playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AspectRatioMode {
    #[default]
    Auto,
    Ratio16x9,
    Ratio4x3,
    Ratio21x9,
    Stretch,
}

impl AspectRatioMode {
    #[must_use]
    pub const fn all() -> [Self; 5] {
        [
            Self::Auto,
            Self::Ratio16x9,
            Self::Ratio4x3,
            Self::Ratio21x9,
            Self::Stretch,
        ]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Auto => "自动 (原始比例)",
            Self::Ratio16x9 => "16:9 宽屏",
            Self::Ratio4x3 => "4:3 经典",
            Self::Ratio21x9 => "21:9 影院",
            Self::Stretch => "拉伸铺满",
        }
    }

    #[must_use]
    pub const fn short_label_zh(self) -> &'static str {
        match self {
            Self::Auto => "自动比例",
            Self::Ratio16x9 => "16:9",
            Self::Ratio4x3 => "4:3",
            Self::Ratio21x9 => "21:9",
            Self::Stretch => "拉伸",
        }
    }

    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Auto => Self::Ratio16x9,
            Self::Ratio16x9 => Self::Ratio4x3,
            Self::Ratio4x3 => Self::Ratio21x9,
            Self::Ratio21x9 => Self::Stretch,
            Self::Stretch => Self::Auto,
        }
    }

    #[must_use]
    pub const fn mpv_aspect_override(self) -> &'static str {
        match self {
            Self::Auto | Self::Stretch => "-1",
            Self::Ratio16x9 => "16:9",
            Self::Ratio4x3 => "4:3",
            Self::Ratio21x9 => "21:9",
        }
    }

    #[must_use]
    pub const fn keepaspect(self) -> bool {
        !matches!(self, Self::Stretch)
    }
}

/// Media playback preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerSettings {
    pub prefer_dx12_zero_copy: bool,
    pub enable_anime4k_wgsl: bool,
    /// Playback fraction (`0.0..=1.0`) at which Anineko offers/performs Bangumi episode check-in.
    #[serde(default = "default_auto_mark_threshold")]
    pub auto_mark_watched_threshold: f32,
    #[serde(default = "default_volume")]
    pub volume: f32,
    #[serde(default)]
    pub super_resolution: SuperResolutionPreference,
    #[serde(default = "default_vsr_quality")]
    pub vsr_quality: u8,
    #[serde(default)]
    pub hdr_mode: HdrPreference,
    #[serde(default = "default_speed")]
    pub default_speed: f64,
    #[serde(default = "default_true")]
    pub auto_play_next: bool,
    #[serde(default = "default_auto_next_countdown")]
    pub auto_next_countdown_secs: u8,
    #[serde(default = "default_true")]
    pub auto_mark_watched: bool,
    #[serde(default)]
    pub auto_skip_op_ed: bool,
    #[serde(default = "default_fixed_skip_secs")]
    pub fixed_skip_secs: u32,
    #[serde(default)]
    pub anime4k_preset: Anime4kPreset,
    #[serde(default)]
    pub custom_libmpv_path: Option<String>,
    #[serde(default)]
    pub aspect_ratio: AspectRatioMode,
}

impl Default for PlayerSettings {
    fn default() -> Self {
        Self {
            prefer_dx12_zero_copy: true,
            enable_anime4k_wgsl: false,
            auto_mark_watched_threshold: default_auto_mark_threshold(),
            volume: default_volume(),
            super_resolution: SuperResolutionPreference::Off,
            vsr_quality: default_vsr_quality(),
            hdr_mode: HdrPreference::Auto,
            default_speed: default_speed(),
            auto_play_next: true,
            auto_next_countdown_secs: default_auto_next_countdown(),
            auto_mark_watched: true,
            auto_skip_op_ed: false,
            fixed_skip_secs: default_fixed_skip_secs(),
            anime4k_preset: Anime4kPreset::ModeB,
            custom_libmpv_path: None,
            aspect_ratio: AspectRatioMode::Auto,
        }
    }
}

/// Network proxy operating mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyMode {
    #[default]
    Direct,
    System,
    Custom,
}

impl ProxyMode {
    #[must_use]
    pub const fn all() -> [Self; 3] {
        [Self::Direct, Self::System, Self::Custom]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Direct => "直连",
            Self::System => "跟随系统",
            Self::Custom => "自定义",
        }
    }
}

/// Proxy protocol for custom proxy mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyProtocol {
    #[default]
    Http,
    Socks5,
}

impl ProxyProtocol {
    #[must_use]
    pub const fn all() -> [Self; 2] {
        [Self::Http, Self::Socks5]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Http => "HTTP",
            Self::Socks5 => "SOCKS5",
        }
    }

    #[must_use]
    pub const fn scheme(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Socks5 => "socks5",
        }
    }
}

fn default_proxy_host() -> String {
    "127.0.0.1".to_owned()
}

fn default_proxy_port() -> u16 {
    7890
}

/// Unified network proxy settings applied across Bangumi, media sources, covers, and optional BT.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkProxySettings {
    pub mode: ProxyMode,
    pub protocol: ProxyProtocol,
    #[serde(default = "default_proxy_host")]
    pub host: String,
    #[serde(default = "default_proxy_port")]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub apply_to_bt_socks5: bool,
}

impl Default for NetworkProxySettings {
    fn default() -> Self {
        Self {
            mode: ProxyMode::Direct,
            protocol: ProxyProtocol::Http,
            host: default_proxy_host(),
            port: default_proxy_port(),
            username: String::new(),
            password: String::new(),
            apply_to_bt_socks5: false,
        }
    }
}

impl NetworkProxySettings {
    /// Builds the custom proxy URL (`http://...` or `socks5://...`) if host/port are valid.
    #[must_use]
    pub fn custom_proxy_url(&self) -> Option<String> {
        let host = self.host.trim();
        if host.is_empty() || self.port == 0 {
            return None;
        }
        let host = host
            .strip_prefix("http://")
            .or_else(|| host.strip_prefix("https://"))
            .or_else(|| host.strip_prefix("socks5://"))
            .or_else(|| host.strip_prefix("socks5h://"))
            .unwrap_or(host)
            .trim_end_matches('/');
        if host.is_empty() {
            return None;
        }
        let scheme = self.protocol.scheme();
        let user = percent_encode_userinfo(self.username.trim());
        let pass = percent_encode_userinfo(self.password.trim());
        if !user.is_empty() {
            if !pass.is_empty() {
                Some(format!("{scheme}://{user}:{pass}@{host}:{}", self.port))
            } else {
                Some(format!("{scheme}://{user}@{host}:{}", self.port))
            }
        } else {
            Some(format!("{scheme}://{host}:{}", self.port))
        }
    }

    /// Resolves the effective HTTP/HTTPS/SOCKS proxy URL for outbound HTTP requests and `libmpv`.
    #[must_use]
    pub fn effective_http_proxy_url(&self) -> Option<String> {
        match self.mode {
            ProxyMode::Direct => None,
            ProxyMode::Custom => self.custom_proxy_url(),
            ProxyMode::System => resolve_system_proxy_url(),
        }
    }

    /// Resolves the effective SOCKS5 proxy URL for `librqbit` when `apply_to_bt_socks5` is enabled.
    #[must_use]
    pub fn effective_bt_socks5_url(&self) -> Option<String> {
        if !self.apply_to_bt_socks5 {
            return None;
        }
        let url = self.effective_http_proxy_url()?;
        if url.starts_with("socks5://") || url.starts_with("socks5h://") {
            Some(url)
        } else if self.mode == ProxyMode::Custom && self.protocol == ProxyProtocol::Socks5 {
            self.custom_proxy_url()
        } else {
            None
        }
    }
}

/// Returns `true` when `uri` targets a local file or loopback address (`127.0.0.1` / `localhost` / `[::1]`)
/// that must bypass any configured proxy.
#[must_use]
pub fn is_loopback_or_local_uri(uri: &str) -> bool {
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return true;
    }
    let after_scheme = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .unwrap_or(&lower);
    let authority = after_scheme.split('/').next().unwrap_or(after_scheme);
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(rest) = host_port.strip_prefix('[') {
        rest.split(']').next().unwrap_or(rest)
    } else {
        host_port.split(':').next().unwrap_or(host_port)
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1") || host.starts_with("127.")
}

/// Resolves the OS/environment proxy URL (`ALL_PROXY` / `HTTPS_PROXY` / `HTTP_PROXY` or Windows Internet Settings).
#[must_use]
pub fn resolve_system_proxy_url() -> Option<String> {
    for key in [
        "ALL_PROXY",
        "all_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
    ] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(normalize_proxy_url(trimmed));
            }
        }
    }

    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let Ok(settings) = hkcu.open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Internet Settings",
            KEY_READ,
        ) else {
            return None;
        };
        let enabled = settings
            .get_value::<u32, _>("ProxyEnable")
            .is_ok_and(|v| v == 1);
        if !enabled {
            return None;
        }
        let Ok(raw_server) = settings.get_value::<String, _>("ProxyServer") else {
            return None;
        };
        let raw = raw_server.trim();
        if raw.is_empty() {
            return None;
        }
        // Windows ProxyServer may be "127.0.0.1:7890" or "http=127.0.0.1:7890;https=127.0.0.1:7890;socks=127.0.0.1:7891"
        if !raw.contains('=') {
            return Some(normalize_proxy_url(raw));
        }
        let mut http_val: Option<String> = None;
        let mut https_val: Option<String> = None;
        let mut socks_val: Option<String> = None;
        for part in raw.split(';') {
            let Some((k, v)) = part.split_once('=') else {
                continue;
            };
            let v = v.trim();
            if v.is_empty() {
                continue;
            }
            match k.trim().to_ascii_lowercase().as_str() {
                "https" => https_val = Some(normalize_proxy_url(v)),
                "http" => http_val = Some(normalize_proxy_url(v)),
                "socks" | "socks5" => {
                    socks_val = Some(format!(
                        "socks5://{}",
                        v.trim_start_matches("socks5://")
                            .trim_start_matches("socks://")
                    ))
                }
                _ => {}
            }
        }
        https_val.or(http_val).or(socks_val)
    }

    #[cfg(not(windows))]
    {
        None
    }
}

fn percent_encode_userinfo(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                use std::fmt::Write;
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

fn normalize_proxy_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("http://{trimmed}")
    }
}

/// Single persisted playback history record for `观看历史` and `继续观看`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchHistoryEntry {
    pub id: String,
    pub subject_id: Option<u64>,
    pub title: String,
    #[serde(default)]
    pub poster_url: String,
    pub episode_id: Option<u64>,
    pub episode_number: f32,
    #[serde(default)]
    pub episode_title: String,
    pub position_secs: f64,
    pub duration_secs: f64,
    #[serde(default)]
    pub source_label: String,
    #[serde(default)]
    pub local_path: Option<String>,
    pub last_watched_unix: u64,
}

impl WatchHistoryEntry {
    #[must_use]
    pub fn progress_ratio(&self) -> f64 {
        if self.duration_secs <= 0.0 {
            return 0.0;
        }
        (self.position_secs / self.duration_secs).clamp(0.0, 1.0)
    }

    #[must_use]
    pub fn is_completed(&self) -> bool {
        self.duration_secs > 0.0 && self.progress_ratio() >= 0.95
    }
}

/// Local-only anime tracking state persisted in `local_tracking.json` for unauthenticated mode
/// and offline episode resume positions.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalTrackingState {
    pub collections: std::collections::BTreeMap<u64, CollectionStatus>,
    pub watched_episodes: std::collections::BTreeMap<u64, Vec<u64>>,
    /// Keyed by `"{subject_id}:{episode_id}"`.
    pub resume_positions: std::collections::BTreeMap<String, f64>,
    pub cached_subjects: std::collections::BTreeMap<u64, BangumiSubject>,
}

impl LocalTrackingState {
    #[must_use]
    pub fn resume_key(subject_id: u64, episode_id: u64) -> String {
        format!("{subject_id}:{episode_id}")
    }

    #[must_use]
    pub fn get_resume(&self, subject_id: u64, episode_id: u64) -> Option<f64> {
        self.resume_positions
            .get(&Self::resume_key(subject_id, episode_id))
            .copied()
    }

    pub fn set_resume(&mut self, subject_id: u64, episode_id: u64, secs: f64) {
        if secs.is_finite() && secs >= 0.0 {
            self.resume_positions
                .insert(Self::resume_key(subject_id, episode_id), secs);
        }
    }

    pub fn set_episode_watched(&mut self, subject_id: u64, episode_id: u64, watched: bool) {
        let list = self.watched_episodes.entry(subject_id).or_default();
        if watched {
            if !list.contains(&episode_id) {
                list.push(episode_id);
            }
        } else {
            list.retain(|&id| id != episode_id);
        }
    }
}

/// Kind of RSS subscription rule: either tracking a single anime or a global RSS feed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RssRuleKind {
    SingleAnime {
        subject_id: u64,
        title: String,
        #[serde(default)]
        min_episode: f32,
    },
    #[default]
    GlobalFeed,
}

/// Action taken when an RSS rule matches a new or upgraded release.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RssRuleAction {
    NotifyOnly,
    #[default]
    AutoDownload,
}

impl RssRuleAction {
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::NotifyOnly => "仅提醒",
            Self::AutoDownload => "自动下载入库",
        }
    }
}

/// Persistent RSS auto-follow subscription rule (`rss_subscriptions.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RssSubscriptionRule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub kind: RssRuleKind,
    /// Custom RSS/Atom URL; when `None`, queries enabled BT aggregator sources (for `SingleAnime`).
    pub rss_url: Option<String>,
    pub include_regex: String,
    pub exclude_regex: String,
    pub preferred_fansub: Option<String>,
    pub preferred_resolution: Option<String>,
    pub action: RssRuleAction,
    pub created_at_unix: u64,
    pub last_checked_unix: Option<u64>,
    /// Switched off because the anime left `在看`; following it again switches the rule back on.
    pub paused_by_collection: bool,
    /// Episode numbering of the followed subject, filled in from the catalog before each check.
    #[serde(skip)]
    pub season: SeasonContext,
}

impl Default for RssSubscriptionRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: true,
            kind: RssRuleKind::GlobalFeed,
            rss_url: None,
            include_regex: String::new(),
            exclude_regex: String::new(),
            preferred_fansub: None,
            preferred_resolution: None,
            action: RssRuleAction::AutoDownload,
            created_at_unix: 0,
            last_checked_unix: None,
            paused_by_collection: false,
            season: SeasonContext::default(),
        }
    }
}

/// Recorded RSS match used for deduplication and v2/higher-score washout upgrades.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RssSeenEpisodeRecord {
    pub rule_id: String,
    pub subject_id: Option<u64>,
    pub episode_key: String,
    pub title: String,
    pub magnet_or_url: String,
    pub revision: u8,
    pub score: i32,
    pub matched_at_unix: u64,
    pub download_id: Option<String>,
}

fn default_rss_poll_mins() -> u32 {
    15
}

/// Root persisted store for RSS auto-follow rules and seen episode history (`rss_subscriptions.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RssSubscriptionStore {
    #[serde(default = "default_rss_poll_mins")]
    pub poll_interval_mins: u32,
    #[serde(default = "default_true")]
    pub windows_notifications_enabled: bool,
    pub rules: Vec<RssSubscriptionRule>,
    pub seen_episodes: Vec<RssSeenEpisodeRecord>,
}

impl Default for RssSubscriptionStore {
    fn default() -> Self {
        Self {
            poll_interval_mins: default_rss_poll_mins(),
            windows_notifications_enabled: true,
            rules: Vec::new(),
            seen_episodes: Vec::new(),
        }
    }
}

/// Per-subject remembered source preferences & custom search aliases (`source_memory.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubjectSourceMemory {
    pub subject_id: u64,
    pub preferred_provider_id: Option<String>,
    pub preferred_fansub: Option<String>,
    pub preferred_resolution: Option<String>,
    pub preferred_subtitle_tag: Option<String>,
    pub custom_search_aliases: Vec<String>,
}

/// Persisted map of per-subject remembered source preferences and search aliases (`source_memory.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceMemoryStore {
    pub subjects: std::collections::BTreeMap<u64, SubjectSourceMemory>,
}

/// Non-secret Bangumi account profile cached in settings (tokens live in OS keyring).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BangumiAccountConfig {
    pub user_id: Option<u64>,
    pub username: Option<String>,
    pub nickname: Option<String>,
    pub avatar_url: Option<String>,
    pub connected: bool,
}

fn default_true() -> bool {
    true
}

fn default_source_tier() -> u8 {
    2
}

/// Kind & configuration payload for a persisted streaming media source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamingSourceKind {
    /// Mikan Project RSS source (`https://mikanani.me`, `https://mikanime.tv`, or mirror).
    Mikan { base_url: String },
    /// DMHY RSS source (`https://share.dmhy.org` or mirror).
    Dmhy { base_url: String },
    /// ACG.RIP RSS source (`https://acg.rip`).
    AcgRip { base_url: String },
    /// Nyaa RSS source (`https://nyaa.si`).
    Nyaa { base_url: String },
    /// Bangumi.moe JSON search API (`https://bangumi.moe`).
    BangumiMoe { base_url: String },
    /// Animes.Garden DMHY/Mikan mirror JSON API (`https://api.animes.garden`).
    AnimesGarden { base_url: String },
    /// Kisssub / Comicat RSS source (`https://www.kisssub.org`, `https://www.comicat.org`).
    Kisssub { base_url: String },
    /// Generic RSS / Atom source (Animeko `factoryId: "rss"`).
    GenericRss { feed_url: String },
    /// Animeko `factoryId: "json-api"` v2 / v1 arguments JSON.
    AnimekoJsonApi { arguments: serde_json::Value },
    /// Custom HTTP JSON aggregation/resolution API endpoint.
    CustomHttpApi {
        endpoint_url: String,
        #[serde(default)]
        api_key: Option<String>,
        #[serde(default)]
        headers: Vec<(String, String)>,
    },
    /// Self-hosted Jellyfin media library.
    Jellyfin {
        server_url: String,
        api_key: String,
        #[serde(default)]
        user_id: Option<String>,
    },
    /// Self-hosted Emby media library.
    Emby {
        server_url: String,
        api_key: String,
        #[serde(default)]
        user_id: Option<String>,
    },
    /// WebDAV directory source.
    WebDav {
        base_url: String,
        #[serde(default)]
        username: Option<String>,
        #[serde(default)]
        password: Option<String>,
        #[serde(default)]
        root_path: String,
    },
    /// Alist cloud storage / drive server.
    Alist {
        server_url: String,
        #[serde(default)]
        token: Option<String>,
        #[serde(default)]
        root_path: String,
    },
}

impl StreamingSourceKind {
    #[must_use]
    pub const fn kind_label_zh(&self) -> &'static str {
        match self {
            Self::Mikan { .. } => "Mikan",
            Self::Dmhy { .. } => "DMHY",
            Self::AcgRip { .. } => "ACG.RIP",
            Self::Nyaa { .. } => "Nyaa",
            Self::BangumiMoe { .. } => "萌番组",
            Self::AnimesGarden { .. } => "Animes.Garden",
            Self::Kisssub { .. } => "爱恋/漫猫",
            Self::GenericRss { .. } => "RSS",
            Self::AnimekoJsonApi { .. } => "JSON API",
            Self::CustomHttpApi { .. } => "HTTP API",
            Self::Jellyfin { .. } => "Jellyfin",
            Self::Emby { .. } => "Emby",
            Self::WebDav { .. } => "WebDAV",
            Self::Alist { .. } => "Alist",
        }
    }

    #[must_use]
    pub const fn factory_id(&self) -> &'static str {
        match self {
            Self::Mikan { .. } => "mikan",
            Self::Dmhy { .. } => "dmhy",
            Self::AcgRip { .. } => "acg.rip",
            Self::Nyaa { .. } => "nyaa",
            Self::BangumiMoe { .. } => "bangumi.moe",
            Self::AnimesGarden { .. } => "animes.garden",
            Self::Kisssub { .. } => "kisssub",
            Self::GenericRss { .. } => "rss",
            Self::AnimekoJsonApi { .. } => "json-api",
            Self::CustomHttpApi { .. } => "custom-http-api",
            Self::Jellyfin { .. } => "jellyfin",
            Self::Emby { .. } => "emby",
            Self::WebDav { .. } => "webdav",
            Self::Alist { .. } => "alist",
        }
    }

    /// Returns `true` for online streaming / self-hosted HTTP/HLS sources, and `false` for BT/RSS feeds.
    #[must_use]
    pub const fn is_online_streaming(&self) -> bool {
        matches!(
            self,
            Self::AnimekoJsonApi { .. }
                | Self::CustomHttpApi { .. }
                | Self::Jellyfin { .. }
                | Self::Emby { .. }
                | Self::WebDav { .. }
                | Self::Alist { .. }
        )
    }

    /// Best-effort base URL or endpoint URL used to probe source reachability.
    #[must_use]
    pub fn probe_url(&self) -> Option<&str> {
        match self {
            Self::Mikan { base_url }
            | Self::Dmhy { base_url }
            | Self::AcgRip { base_url }
            | Self::Nyaa { base_url }
            | Self::BangumiMoe { base_url }
            | Self::AnimesGarden { base_url }
            | Self::Kisssub { base_url }
            | Self::WebDav { base_url, .. } => Some(base_url.as_str()),
            Self::GenericRss { feed_url } => Some(feed_url.as_str()),
            Self::CustomHttpApi { endpoint_url, .. } => Some(endpoint_url.as_str()),
            Self::Jellyfin { server_url, .. }
            | Self::Emby { server_url, .. }
            | Self::Alist { server_url, .. } => Some(server_url.as_str()),
            Self::AnimekoJsonApi { arguments } => arguments
                .get("searchUrl")
                .and_then(serde_json::Value::as_str)
                .or_else(|| {
                    arguments
                        .get("searchConfig")
                        .and_then(|sc| sc.get("baseUrl"))
                        .and_then(serde_json::Value::as_str)
                })
                .or_else(|| {
                    arguments
                        .get("searchConfig")
                        .and_then(|sc| sc.get("search"))
                        .and_then(|s| s.get("request"))
                        .and_then(|r| r.get("url"))
                        .and_then(serde_json::Value::as_str)
                })
                .or_else(|| {
                    arguments
                        .get("searchConfig")
                        .and_then(|sc| sc.get("searchUrl"))
                        .and_then(serde_json::Value::as_str)
                }),
        }
    }
}

/// Persisted streaming media source entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamingSourceConfig {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_source_tier")]
    pub tier: u8,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub subscription_url: Option<String>,
    pub kind: StreamingSourceKind,
}

/// Persisted Animeko-compatible remote source subscription entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSubscriptionConfig {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub last_updated_unix: Option<u64>,
    #[serde(default)]
    pub source_count: usize,
    #[serde(default)]
    pub last_error: Option<String>,
}

fn deserialize_streaming_sources<'de, D>(
    deserializer: D,
) -> Result<Vec<StreamingSourceConfig>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw_items = Vec::<serde_json::Value>::deserialize(deserializer)?;
    let mut out = Vec::with_capacity(raw_items.len());
    for item in raw_items {
        if let Ok(cfg) = serde_json::from_value::<StreamingSourceConfig>(item) {
            out.push(cfg);
        }
    }
    Ok(out)
}

/// Default built-in streaming & BitTorrent sources.
#[must_use]
pub fn default_streaming_sources() -> Vec<StreamingSourceConfig> {
    vec![
        StreamingSourceConfig {
            id: "builtin-mikan".into(),
            name: "蜜柑计划 (Mikan)".into(),
            enabled: true,
            tier: 2,
            tags: Vec::new(),
            subscription_url: None,
            kind: StreamingSourceKind::Mikan {
                base_url: "https://mikanani.me".into(),
            },
        },
        StreamingSourceConfig {
            id: "builtin-mikan-cn".into(),
            name: "蜜柑计划 CN (Mikanime)".into(),
            enabled: true,
            tier: 2,
            tags: Vec::new(),
            subscription_url: None,
            kind: StreamingSourceKind::Mikan {
                base_url: "https://mikanime.tv".into(),
            },
        },
        StreamingSourceConfig {
            id: "builtin-dmhy".into(),
            name: "动漫花园 (DMHY)".into(),
            enabled: true,
            tier: 2,
            tags: Vec::new(),
            subscription_url: None,
            kind: StreamingSourceKind::Dmhy {
                base_url: "https://share.dmhy.org".into(),
            },
        },
        StreamingSourceConfig {
            id: "builtin-animes-garden".into(),
            name: "动漫花园镜像 (Animes.Garden)".into(),
            enabled: true,
            tier: 2,
            tags: Vec::new(),
            subscription_url: None,
            kind: StreamingSourceKind::AnimesGarden {
                base_url: "https://api.animes.garden".into(),
            },
        },
        StreamingSourceConfig {
            id: "builtin-acgrip".into(),
            name: "ACG.RIP".into(),
            enabled: true,
            tier: 2,
            tags: Vec::new(),
            subscription_url: None,
            kind: StreamingSourceKind::AcgRip {
                base_url: "https://acg.rip".into(),
            },
        },
        StreamingSourceConfig {
            id: "builtin-nyaa".into(),
            name: "Nyaa (国际动漫 BT)".into(),
            enabled: true,
            tier: 2,
            tags: Vec::new(),
            subscription_url: None,
            kind: StreamingSourceKind::Nyaa {
                base_url: "https://nyaa.si".into(),
            },
        },
        StreamingSourceConfig {
            id: "builtin-bangumi-moe".into(),
            name: "萌番组 (Bangumi.moe)".into(),
            enabled: true,
            tier: 2,
            tags: Vec::new(),
            subscription_url: None,
            kind: StreamingSourceKind::BangumiMoe {
                base_url: "https://bangumi.moe".into(),
            },
        },
        StreamingSourceConfig {
            id: "builtin-kisssub".into(),
            name: "爱恋动漫 (Kisssub)".into(),
            enabled: true,
            tier: 2,
            tags: Vec::new(),
            subscription_url: None,
            kind: StreamingSourceKind::Kisssub {
                base_url: "https://www.kisssub.org".into(),
            },
        },
        StreamingSourceConfig {
            id: "builtin-comicat".into(),
            name: "漫猫动漫 (Comicat)".into(),
            enabled: false,
            tier: 2,
            tags: Vec::new(),
            subscription_url: None,
            kind: StreamingSourceKind::Kisssub {
                base_url: "https://www.comicat.org".into(),
            },
        },
    ]
}

/// Modular section kinds configurable on the Seanime-style Home Dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HomeSectionKind {
    Hero,
    /// Saved as `continue_watching` before the home page was merged.
    #[serde(alias = "continue_watching")]
    WeekUpdates,
    TrackingGrid,
    TodaySchedule,
    LocalLibraryQuick,
}

impl HomeSectionKind {
    #[must_use]
    pub const fn all() -> [Self; 5] {
        [
            Self::Hero,
            Self::WeekUpdates,
            Self::TrackingGrid,
            Self::TodaySchedule,
            Self::LocalLibraryQuick,
        ]
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Hero => "接着看",
            Self::WeekUpdates => "本周更新",
            Self::TrackingGrid => "我的追番墙",
            Self::TodaySchedule => "今日放送预览",
            Self::LocalLibraryQuick => "本地库快捷入口",
        }
    }

    #[must_use]
    pub const fn description_zh(self) -> &'static str {
        match self {
            Self::Hero => "一键播放上次看到的位置，或下一话可以看的更新",
            Self::WeekUpdates => "在看的新番各更新到哪一话，能不能看，下一话什么时候放送",
            Self::TrackingGrid => "按 Bangumi 5 态标签与观看历史浏览海报墙",
            Self::TodaySchedule => "展示今日放送新番条带，并快速跳转 7 日完整周历",
            Self::LocalLibraryQuick => "展示最近已缓存或本地添加的番剧卡片",
        }
    }
}

/// Persisted visibility and ordering entry for one Home Dashboard section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HomeSectionConfig {
    pub kind: HomeSectionKind,
    #[serde(default = "default_true")]
    pub visible: bool,
}

impl HomeSectionConfig {
    #[must_use]
    pub const fn new(kind: HomeSectionKind, visible: bool) -> Self {
        Self { kind, visible }
    }
}

/// Default Seanime-style Home Dashboard section ordering and visibility.
#[must_use]
pub fn default_home_sections() -> Vec<HomeSectionConfig> {
    vec![
        HomeSectionConfig::new(HomeSectionKind::Hero, true),
        HomeSectionConfig::new(HomeSectionKind::WeekUpdates, true),
        HomeSectionConfig::new(HomeSectionKind::TrackingGrid, true),
        HomeSectionConfig::new(HomeSectionKind::TodaySchedule, true),
        HomeSectionConfig::new(HomeSectionKind::LocalLibraryQuick, false),
    ]
}

/// Ensures every known [`HomeSectionKind`] exists once in `sections` (preserving order).
#[must_use]
pub fn normalize_home_sections(sections: Vec<HomeSectionConfig>) -> Vec<HomeSectionConfig> {
    let mut out = Vec::with_capacity(HomeSectionKind::all().len());
    for entry in sections {
        if !out
            .iter()
            .any(|existing: &HomeSectionConfig| existing.kind == entry.kind)
        {
            out.push(entry);
        }
    }
    for def in default_home_sections() {
        if !out.iter().any(|existing| existing.kind == def.kind) {
            out.push(def);
        }
    }
    out
}

/// Top-level persisted application settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppSettings {
    pub theme: ThemePreference,
    pub window_material: WindowMaterialPreference,
    /// Whether the collapsible left navigation sidebar is expanded (`180px`) or collapsed (`60px` icon rail).
    #[serde(default = "default_true")]
    pub sidebar_expanded: bool,
    /// Whether the user has completed or dismissed the first-run onboarding card on Home.
    #[serde(default)]
    pub onboarding_completed: bool,
    /// What following an airing anime does with new episodes; `None` until the user is asked.
    #[serde(default)]
    pub follow_mode: Option<RssRuleAction>,
    /// Ordered Home Dashboard modules and their visibility flags.
    #[serde(default = "default_home_sections")]
    pub home_sections: Vec<HomeSectionConfig>,
    pub window_width: f64,
    pub window_height: f64,
    pub preferred_fansub_groups: Vec<String>,
    pub preferred_subtitle_langs: Vec<String>,
    pub download: DownloadSettings,
    pub player: PlayerSettings,
    pub bangumi: BangumiAccountConfig,
    /// Non-secret Unix timestamp of the last successful Bangumi collection sync.
    #[serde(default)]
    pub bangumi_last_sync_unix: Option<u64>,
    /// Non-secret Bangumi OAuth2 App ID remembered across restarts (client secrets & tokens are NEVER persisted here).
    #[serde(default)]
    pub bangumi_oauth_client_id: Option<String>,
    /// User-added local anime folders or video file paths indexed by `本地库`.
    #[serde(default)]
    pub user_library_dirs: Vec<String>,
    /// Configured streaming & media sources (Jellyfin/Emby/WebDAV/Alist, JSON API, HTTP API, BT/RSS).
    #[serde(
        default = "default_streaming_sources",
        deserialize_with = "deserialize_streaming_sources"
    )]
    pub streaming_sources: Vec<StreamingSourceConfig>,
    /// Subscribed remote Animeko source list URLs.
    #[serde(default)]
    pub source_subscriptions: Vec<SourceSubscriptionConfig>,
    /// Unified network proxy settings (Direct / System / Custom HTTP or SOCKS5).
    #[serde(default)]
    pub proxy: NetworkProxySettings,
    /// Danmaku rendering & DandanPlay-compatible API settings.
    #[serde(default)]
    pub danmaku: DanmakuSettings,
    /// Look for a newer release once after each start.
    #[serde(default = "default_true")]
    pub check_updates_on_start: bool,
    /// Action taken when the main window close button is clicked.
    #[serde(default)]
    pub close_behavior: CloseBehavior,
    /// Whether Anineko registers under HKCU Windows Run key to launch on user login.
    #[serde(default)]
    pub auto_start: bool,
    /// Whether startup launches minimized straight to the system tray.
    #[serde(default)]
    pub start_minimized: bool,
    /// Last saved main window logical X coordinate (`None` = OS center).
    #[serde(default)]
    pub window_x: Option<f64>,
    /// Last saved main window logical Y coordinate (`None` = OS center).
    #[serde(default)]
    pub window_y: Option<f64>,
    /// Whether the main window was maximized when last saved.
    #[serde(default)]
    pub window_maximized: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            window_material: WindowMaterialPreference::Mica,
            sidebar_expanded: true,
            onboarding_completed: false,
            follow_mode: None,
            home_sections: default_home_sections(),
            window_width: 1280.0,
            window_height: 820.0,
            preferred_fansub_groups: vec![
                "LoliHouse".into(),
                "Nekomoe kissaten".into(),
                "ANi".into(),
                "VCB-Studio".into(),
            ],
            preferred_subtitle_langs: vec!["CHS".into(), "CHT".into(), "JP".into()],
            download: DownloadSettings::default(),
            player: PlayerSettings::default(),
            bangumi: BangumiAccountConfig::default(),
            bangumi_last_sync_unix: None,
            bangumi_oauth_client_id: None,
            user_library_dirs: Vec::new(),
            streaming_sources: default_streaming_sources(),
            source_subscriptions: Vec::new(),
            proxy: NetworkProxySettings::default(),
            danmaku: DanmakuSettings::default(),
            check_updates_on_start: true,
            close_behavior: CloseBehavior::AskWhenActive,
            auto_start: false,
            start_minimized: false,
            window_x: None,
            window_y: None,
            window_maximized: false,
        }
    }
}

/// Bundled deterministic seed fixtures for offline previews, tests, and `visual-capture`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DemoCatalog {
    pub subjects: Vec<BangumiSubject>,
    pub schedule: Vec<ScheduleDay>,
    pub sources: Vec<MediaSourceItem>,
    pub downloads: Vec<DownloadTaskSnapshot>,
    pub library: Vec<LibraryEntry>,
}

/// Generates realistic, deterministic Bangumi + download demo fixtures.
#[must_use]
pub fn demo_catalog() -> DemoCatalog {
    const FRIEREN_TITLES: [&str; 12] = [
        "冒险的终点",
        "就算不是魔法也没关系",
        "杀人魔法",
        "灵魂长眠之地",
        "死者的幻影",
        "村庄的英雄",
        "宛如童话一般",
        "葬送的芙莉莲",
        "断头台阿乌拉",
        "强大的魔法使",
        "北方诸国的冬天",
        "真正的勇者",
    ];
    let frieren_episodes = (1..=12u32)
        .map(|ep| {
            let status = match ep {
                1..=7 => EpisodeStatus::Watched,
                8 => EpisodeStatus::Cached,
                9 => EpisodeStatus::Downloading,
                10 => EpisodeStatus::Unwatched,
                _ => EpisodeStatus::Unaired,
            };
            EpisodeInfo {
                id: 1_200_000 + u64::from(ep),
                subject_id: 400_602,
                number: ep as f32,
                sort_order: ep,
                name: format!("Episode {ep:02}"),
                name_cn: FRIEREN_TITLES[(ep - 1) as usize].into(),
                air_date: Some(format!("2025-10-{:02}", (ep * 2).min(28))),
                duration_secs: Some(1440),
                thumbnail_url: None,
                status,
                download_progress: (status == EpisodeStatus::Downloading).then_some(0.62),
                local_path: (status == EpisodeStatus::Cached).then(|| {
                    format!(
                        r"D:\Anime\葬送的芙莉莲\Season 01\葬送的芙莉莲 - S01E{ep:02} [LoliHouse].mkv"
                    )
                }),
                resume_position_secs: (ep == 8).then_some(412.5),
            }
        })
        .collect();

    const DUNGEON_TITLES: [&str; 12] = [
        "水煮走地鸡与果酱馅饼",
        "烤蛇鸡与煎蛋卷",
        "活盔甲全餐",
        "煮白菜与兽人料理",
        "点心与宝藏虫",
        "宫廷料理与水栖马",
        "水煮海怪",
        "木莓与烧烤",
        "触手与温蒂妮",
        "巨蛙与地上料理",
        "炎龙决战",
        "炎龙烧肉",
    ];
    let dungeon_episodes = (1..=12u32)
        .map(|ep| {
            let status = match ep {
                1..=5 => EpisodeStatus::Watched,
                6 => EpisodeStatus::Cached,
                7..=10 => EpisodeStatus::Unwatched,
                _ => EpisodeStatus::Unaired,
            };
            EpisodeInfo {
                id: 1_300_000 + u64::from(ep),
                subject_id: 395_490,
                number: ep as f32,
                sort_order: ep,
                name: format!("Episode {ep:02}"),
                name_cn: DUNGEON_TITLES[(ep - 1) as usize].into(),
                air_date: Some(format!("2025-10-{:02}", (ep * 2 + 1).min(28))),
                duration_secs: Some(1470),
                thumbnail_url: None,
                status,
                download_progress: None,
                local_path: (status == EpisodeStatus::Cached)
                    .then(|| format!(r"D:\Anime\迷宫饭\Season 01\迷宫饭 - S01E{ep:02} [ANi].mp4")),
                resume_position_secs: (ep == 6).then_some(185.0),
            }
        })
        .collect();

    const MAKEINE_TITLES: [&str; 12] = [
        "专业青梅竹马八奈见杏菜的惨败",
        "为你献上败北的契约",
        "还没战斗就输了",
        "当你凝视败犬女主时",
        "惑乱的暑假与部室",
        "没被甩过的人才能丢石头",
        "幸福结局的另一侧",
        "如有烦恼请找顾问",
        "老师以为我是天花板的污渍",
        "现在说再见还太早",
        "结果责任由谁来承担",
        "难道我是最终回的配角？",
    ];
    let makeine_episodes = (1..=12u32)
        .map(|ep| {
            let status = if ep <= 12 {
                EpisodeStatus::Watched
            } else {
                EpisodeStatus::Unwatched
            };
            EpisodeInfo {
                id: 1_400_000 + u64::from(ep),
                subject_id: 464_376,
                number: ep as f32,
                sort_order: ep,
                name: format!("Episode {ep:02}"),
                name_cn: MAKEINE_TITLES[(ep - 1) as usize].into(),
                air_date: Some(format!("2024-07-{:02}", (ep * 2).min(28))),
                duration_secs: Some(1420),
                thumbnail_url: None,
                status,
                download_progress: None,
                local_path: None,
                resume_position_secs: None,
            }
        })
        .collect();

    let subjects = vec![
        BangumiSubject {
            id: 400_602,
            name: "葬送のフリーレン".into(),
            name_cn: "葬送的芙莉莲".into(),
            summary: "打倒魔王之后，寿命漫长的精灵魔法使芙莉莲踏上重新认识人类的温柔旅途。".into(),
            score: 8.8,
            rank: Some(9),
            air_date: "2023-09-29".into(),
            air_day: Some(AirDay::Friday),
            air_time: Some("23:00".into()),
            total_episodes: 12,
            aired_episodes: 10,
            watched_episodes: 7,
            season_number: 1,
            studio: Some("MADHOUSE".into()),
            tags: vec!["奇幻".into(), "冒险".into(), "治愈".into(), "漫画改".into()],
            images: SubjectImages {
                poster_url: "https://lain.bgm.tv/pic/cover/l/13/c5/400602_ZI8Y9.jpg".into(),
                backdrop_url: Some("https://lain.bgm.tv/pic/cover/l/13/c5/400602_ZI8Y9.jpg".into()),
                thumbnail_url: Some(
                    "https://lain.bgm.tv/pic/cover/m/13/c5/400602_ZI8Y9.jpg".into(),
                ),
            },
            collection: Some(CollectionStatus::Watching),
            user_rate: None,
            user_comment: None,
            user_tags: Vec::new(),
            specials: Vec::new(),
            related: Vec::new(),
            episodes: frieren_episodes,
        },
        BangumiSubject {
            id: 395_490,
            name: "ダンジョン飯".into(),
            name_cn: "迷宫饭".into(),
            summary: "为了在迷宫深处救回被炎龙吞下的妹妹，莱欧斯一行决定把魔物做成美味料理。"
                .into(),
            score: 8.4,
            rank: Some(46),
            air_date: "2024-01-04".into(),
            air_day: Some(AirDay::Thursday),
            air_time: Some("22:30".into()),
            total_episodes: 12,
            aired_episodes: 10,
            watched_episodes: 5,
            season_number: 1,
            studio: Some("TRIGGER".into()),
            tags: vec!["奇幻".into(), "美食".into(), "冒险".into()],
            images: SubjectImages {
                poster_url: "https://lain.bgm.tv/pic/cover/l/c5/88/395490_7G1z7.jpg".into(),
                backdrop_url: None,
                thumbnail_url: None,
            },
            collection: Some(CollectionStatus::Watching),
            user_rate: None,
            user_comment: None,
            user_tags: Vec::new(),
            specials: Vec::new(),
            related: Vec::new(),
            episodes: dungeon_episodes,
        },
        BangumiSubject {
            id: 464_376,
            name: "負けヒロインが多すぎる！".into(),
            name_cn: "败犬女主太多了！".into(),
            summary: "平凡高中生温水和彦接连目击校园里的败犬女主失恋现场，日常由此喧闹起来。"
                .into(),
            score: 8.2,
            rank: Some(112),
            air_date: "2024-07-13".into(),
            air_day: Some(AirDay::Saturday),
            air_time: Some("24:30".into()),
            total_episodes: 12,
            aired_episodes: 12,
            watched_episodes: 12,
            season_number: 1,
            studio: Some("A-1 Pictures".into()),
            tags: vec![
                "校园".into(),
                "恋爱".into(),
                "喜剧".into(),
                "轻小说改".into(),
            ],
            images: SubjectImages {
                poster_url: "https://lain.bgm.tv/pic/cover/l/8f/2a/464376_28992.jpg".into(),
                backdrop_url: None,
                thumbnail_url: None,
            },
            collection: Some(CollectionStatus::Done),
            user_rate: None,
            user_comment: None,
            user_tags: Vec::new(),
            specials: Vec::new(),
            related: Vec::new(),
            episodes: makeine_episodes,
        },
        BangumiSubject {
            id: 467_461,
            name: "ダンダダン".into(),
            name_cn: "胆大党".into(),
            summary: "相信幽灵的少女与相信外星人的少年，在高速失控的青春怪谈中并肩狂奔。".into(),
            score: 8.1,
            rank: Some(158),
            air_date: "2024-10-03".into(),
            air_day: Some(AirDay::Thursday),
            air_time: Some("24:26".into()),
            total_episodes: 12,
            aired_episodes: 12,
            watched_episodes: 0,
            season_number: 1,
            studio: Some("Science SARU".into()),
            tags: vec!["科幻".into(), "奇幻".into(), "动作".into(), "漫画改".into()],
            images: SubjectImages {
                poster_url: "https://lain.bgm.tv/pic/cover/l/03/9b/467461_80909.jpg".into(),
                backdrop_url: None,
                thumbnail_url: None,
            },
            collection: Some(CollectionStatus::Wish),
            user_rate: None,
            user_comment: None,
            user_tags: Vec::new(),
            specials: Vec::new(),
            related: Vec::new(),
            episodes: Vec::new(),
        },
    ];

    let schedule = vec![
        ScheduleDay {
            day: AirDay::Thursday,
            items: vec![
                ScheduleEntry {
                    subject_id: 395_490,
                    title: "ダンジョン飯".into(),
                    title_cn: "迷宫饭".into(),
                    poster_url: "https://lain.bgm.tv/pic/cover/l/c5/88/395490_7G1z7.jpg".into(),
                    air_time: "22:30".into(),
                    latest_episode: 10,
                    score: 8.4,
                    has_source: true,
                    best_fansub: Some("ANi".into()),
                },
                ScheduleEntry {
                    subject_id: 467_461,
                    title: "ダンダダン".into(),
                    title_cn: "胆大党".into(),
                    poster_url: "https://lain.bgm.tv/pic/cover/l/03/9b/467461_80909.jpg".into(),
                    air_time: "24:26".into(),
                    latest_episode: 12,
                    score: 8.1,
                    has_source: true,
                    best_fansub: Some("LoliHouse".into()),
                },
            ],
        },
        ScheduleDay {
            day: AirDay::Friday,
            items: vec![ScheduleEntry {
                subject_id: 400_602,
                title: "葬送のフリーレン".into(),
                title_cn: "葬送的芙莉莲".into(),
                poster_url: "https://lain.bgm.tv/pic/cover/l/13/c5/400602_ZI8Y9.jpg".into(),
                air_time: "23:00".into(),
                latest_episode: 10,
                score: 8.8,
                has_source: true,
                best_fansub: Some("LoliHouse".into()),
            }],
        },
        ScheduleDay {
            day: AirDay::Saturday,
            items: vec![ScheduleEntry {
                subject_id: 464_376,
                title: "負けヒロインが多すぎる！".into(),
                title_cn: "败犬女主太多了！".into(),
                poster_url: "https://lain.bgm.tv/pic/cover/l/8f/2a/464376_28992.jpg".into(),
                air_time: "24:30".into(),
                latest_episode: 12,
                score: 8.2,
                has_source: true,
                best_fansub: Some("Sakurato".into()),
            }],
        },
    ];

    let sources = vec![
        MediaSourceItem {
            id: "mikan-frieren-09-lolihouse".into(),
            provider: "Mikan".into(),
            title: "[LoliHouse] 葬送的芙莉莲 / Sousou no Frieren - 09 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]".into(),
            protocol: SourceProtocol::BitTorrent,
            uri: "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567".into(),
            info_hash: Some("0123456789abcdef0123456789abcdef01234567".into()),
            fansub_group: Some("LoliHouse".into()),
            episode: Some(9.0),
            resolution: Some("1080p".into()),
            video_codec: Some("HEVC".into()),
            subtitle_tags: vec!["CHS".into(), "CHT".into(), "SOFT".into()],
            file_size_bytes: Some(542_183_424),
            seeders: Some(148),
            leechers: Some(22),
            published_at: Some("2025-10-18T16:10:00Z".into()),
            quality_score: 96,
            score_reasons: vec![
                "偏好字幕组 +30".into(),
                "1080p HEVC 10-bit +25".into(),
                "简繁内封字幕 +20".into(),
                "高活跃做种数 +21".into(),
            ],
            referer: None,
            user_agent: None,
            http_headers: Vec::new(),
            tier: Some(2),
            tags: Vec::new(),
        },
        MediaSourceItem {
            id: "dmhy-frieren-09-ani".into(),
            provider: "DMHY".into(),
            title: "[ANi] 葬送的芙莉莲 - 09 [1080P][Baha][WEB-DL][AAC AVC][CHT].mp4".into(),
            protocol: SourceProtocol::BitTorrent,
            uri: "magnet:?xt=urn:btih:fedcba9876543210fedcba9876543210fedcba98".into(),
            info_hash: Some("fedcba9876543210fedcba9876543210fedcba98".into()),
            fansub_group: Some("ANi".into()),
            episode: Some(9.0),
            resolution: Some("1080p".into()),
            video_codec: Some("AVC".into()),
            subtitle_tags: vec!["CHT".into()],
            file_size_bytes: Some(468_920_320),
            seeders: Some(94),
            leechers: Some(15),
            published_at: Some("2025-10-18T15:35:00Z".into()),
            quality_score: 84,
            score_reasons: vec![
                "偏好字幕组 +25".into(),
                "1080p WEB-DL +20".into(),
                "繁体字幕 +15".into(),
                "稳定做种 +24".into(),
            ],
            referer: None,
            user_agent: None,
            http_headers: Vec::new(),
            tier: Some(2),
            tags: Vec::new(),
        },
    ];

    let mut piece_states = Vec::with_capacity(64);
    for idx in 0..64 {
        let state = if !(28..62).contains(&idx) {
            PieceState::Downloaded
        } else if (28..36).contains(&idx) {
            PieceState::StreamWindow
        } else if (36..42).contains(&idx) {
            PieceState::Requested
        } else {
            PieceState::Missing
        };
        piece_states.push(state);
    }

    let downloads = vec![
        DownloadTaskSnapshot {
            id: DownloadId::new("dl-frieren-ep09"),
            name: "[LoliHouse] 葬送的芙莉莲 - 09 [1080p HEVC-10bit]".into(),
            backend: DownloadBackendKind::Librqbit,
            intent: StorageIntent::StreamCache,
            state: DownloadState::Downloading,
            subject_id: Some(400_602),
            episode_number: Some(9.0),
            info_hash: Some("0123456789abcdef0123456789abcdef01234567".into()),
            source_uri: "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567".into(),
            save_dir: r"C:\Users\Demo\AppData\Local\Anineko\stream_cache".into(),
            hardlink_target: Some(
                r"D:\Anime\葬送的芙莉莲\Season 01\葬送的芙莉莲 - S01E09 [LoliHouse].mkv".into(),
            ),
            total_bytes: 542_183_424,
            downloaded_bytes: 336_153_722,
            uploaded_bytes: 48_234_496,
            download_bps: 8_420_000,
            upload_bps: 640_000,
            progress: 0.62,
            eta_secs: Some(24),
            ratio: 0.14,
            connected_peers: 34,
            connected_seeds: 19,
            total_pieces: 517,
            piece_length: 1_048_576,
            piece_states,
            files: vec![DownloadFileEntry {
                index: 0,
                relative_path:
                    "[LoliHouse] Sousou no Frieren - 09 [WebRip 1080p HEVC-10bit AAC].mkv".into(),
                size_bytes: 542_183_424,
                downloaded_bytes: 336_153_722,
                priority: FilePriority::StreamCritical,
                is_video: true,
                parsed_episode: Some(9.0),
            }],
            trackers: vec![
                TrackerInfo {
                    url: "udp://tracker.opentrackr.org:1337/announce".into(),
                    status: "Working".into(),
                    peers: 112,
                    seeders: Some(86),
                    leechers: Some(26),
                    last_announce_secs_ago: Some(42),
                },
                TrackerInfo {
                    url: "http://t.acg.rip:6699/announce".into(),
                    status: "Working".into(),
                    peers: 64,
                    seeders: Some(49),
                    leechers: Some(15),
                    last_announce_secs_ago: Some(18),
                },
            ],
            peers: vec![
                PeerInfo {
                    addr: "203.0.113.14:51413".into(),
                    client: "qBittorrent 5.0.3".into(),
                    progress: 1.0,
                    download_bps: 3_620_000,
                    upload_bps: 0,
                    flags: "D U E".into(),
                },
                PeerInfo {
                    addr: "198.51.100.88:6881".into(),
                    client: "librqbit 9.1.0".into(),
                    progress: 0.88,
                    download_bps: 2_190_000,
                    upload_bps: 410_000,
                    flags: "D U".into(),
                },
            ],
            speed_history: vec![
                SpeedSample {
                    timestamp_ms: 1_000,
                    download_bps: 4_200_000,
                    upload_bps: 320_000,
                },
                SpeedSample {
                    timestamp_ms: 2_000,
                    download_bps: 6_850_000,
                    upload_bps: 510_000,
                },
                SpeedSample {
                    timestamp_ms: 3_000,
                    download_bps: 8_420_000,
                    upload_bps: 640_000,
                },
            ],
            stream_url: Some("http://127.0.0.1:18920/stream/dl-frieren-ep09/0".into()),
            error_message: None,
            created_at_unix: 1_760_800_000,
        },
        DownloadTaskSnapshot {
            id: DownloadId::new("dl-frieren-ep08"),
            name: "[LoliHouse] 葬送的芙莉莲 - 08 [1080p HEVC-10bit]".into(),
            backend: DownloadBackendKind::Librqbit,
            intent: StorageIntent::PermanentLibrary,
            state: DownloadState::Seeding,
            subject_id: Some(400_602),
            episode_number: Some(8.0),
            info_hash: Some("11223344556677889900aabbccddeeff11223344".into()),
            source_uri: "magnet:?xt=urn:btih:11223344556677889900aabbccddeeff11223344".into(),
            save_dir: r"D:\Anime\_seeding".into(),
            hardlink_target: Some(
                r"D:\Anime\葬送的芙莉莲\Season 01\葬送的芙莉莲 - S01E08 [LoliHouse].mkv".into(),
            ),
            total_bytes: 518_421_100,
            downloaded_bytes: 518_421_100,
            uploaded_bytes: 792_300_000,
            download_bps: 0,
            upload_bps: 1_120_000,
            progress: 1.0,
            eta_secs: Some(0),
            ratio: 1.53,
            connected_peers: 11,
            connected_seeds: 4,
            total_pieces: 495,
            piece_length: 1_048_576,
            piece_states: vec![PieceState::Downloaded; 64],
            files: vec![DownloadFileEntry {
                index: 0,
                relative_path:
                    "[LoliHouse] Sousou no Frieren - 08 [WebRip 1080p HEVC-10bit AAC].mkv".into(),
                size_bytes: 518_421_100,
                downloaded_bytes: 518_421_100,
                priority: FilePriority::Normal,
                is_video: true,
                parsed_episode: Some(8.0),
            }],
            trackers: Vec::new(),
            peers: Vec::new(),
            speed_history: vec![SpeedSample {
                timestamp_ms: 3_000,
                download_bps: 0,
                upload_bps: 1_120_000,
            }],
            stream_url: None,
            error_message: None,
            created_at_unix: 1_760_200_000,
        },
    ];

    let library = vec![LibraryEntry {
        id: "lib-frieren-s01e08".into(),
        subject_id: Some(400_602),
        subject_title: "葬送的芙莉莲".into(),
        season: 1,
        episode: Some(8.0),
        fansub_group: Some("LoliHouse".into()),
        file_path: r"D:\Anime\葬送的芙莉莲\Season 01\葬送的芙莉莲 - S01E08 [LoliHouse].mkv".into(),
        source_seed_path: Some(
            r"D:\Anime\_seeding\[LoliHouse] Sousou no Frieren - 08 [WebRip 1080p HEVC-10bit AAC].mkv"
                .into(),
        ),
        is_hardlinked: true,
        intent: StorageIntent::PermanentLibrary,
        size_bytes: 518_421_100,
        added_at_unix: 1_760_205_000,
        last_accessed_unix: 1_760_810_000,
    }];

    DemoCatalog {
        subjects,
        schedule,
        sources,
        downloads,
        library,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_status_round_trips_bangumi_codes() {
        for status in CollectionStatus::all() {
            let code = status.bangumi_type_id();
            assert_eq!(CollectionStatus::from_bangumi_type_id(code), Some(status));
        }
        assert_eq!(CollectionStatus::from_bangumi_type_id(0), None);
        assert_eq!(CollectionStatus::from_bangumi_type_id(99), None);
    }

    #[test]
    fn air_day_round_trips_iso_weekday() {
        for day in AirDay::all() {
            let num = day.iso_weekday();
            assert_eq!(AirDay::from_iso_weekday(num), Some(day));
        }
        assert_eq!(AirDay::from_iso_weekday(0), None);
        assert_eq!(AirDay::from_iso_weekday(8), None);
    }

    #[test]
    fn demo_catalog_serializes_and_deserializes_cleanly() {
        let catalog = demo_catalog();
        assert!(!catalog.subjects.is_empty());
        assert!(!catalog.downloads.is_empty());
        assert!(catalog.subjects[0].unwatched_aired_count() == 3);
        let json = serde_json::to_string(&catalog).expect("serialize demo catalog");
        let decoded: DemoCatalog = serde_json::from_str(&json).expect("deserialize demo catalog");
        assert_eq!(decoded, catalog);
    }

    #[test]
    fn app_settings_defaults_are_sane() {
        let settings = AppSettings::default();
        assert_eq!(settings.download.stream_cache_quota_gib, 20);
        assert!(settings.download.auto_hardlink_on_complete);
        assert!(settings.player.prefer_dx12_zero_copy);
        assert!(settings.user_library_dirs.is_empty());
        let json = serde_json::to_string(&settings).expect("serialize settings");
        let parsed: AppSettings = serde_json::from_str(&json).expect("deserialize settings");
        assert_eq!(parsed, settings);

        // Verify backwards compatibility when older settings.json omits `user_library_dirs`,
        // `bangumi_last_sync_unix`, `bangumi_oauth_client_id`, `sidebar_expanded`,
        // `home_sections`, and new player enhancement fields (`super_resolution`, `vsr_quality`, `hdr_mode`).
        let mut legacy_val: serde_json::Value =
            serde_json::from_str(&json).expect("parse json value");
        let root_obj = legacy_val.as_object_mut().expect("settings object");
        root_obj.remove("user_library_dirs");
        root_obj.remove("bangumi_last_sync_unix");
        root_obj.remove("bangumi_oauth_client_id");
        root_obj.remove("sidebar_expanded");
        root_obj.remove("home_sections");
        if let Some(player_obj) = root_obj.get_mut("player").and_then(|v| v.as_object_mut()) {
            player_obj.remove("super_resolution");
            player_obj.remove("vsr_quality");
            player_obj.remove("hdr_mode");
        }
        let decoded_legacy: AppSettings =
            serde_json::from_value(legacy_val).expect("deserialize legacy settings");
        assert!(decoded_legacy.sidebar_expanded);
        assert_eq!(decoded_legacy.home_sections, default_home_sections());
        assert_eq!(
            normalize_home_sections(vec![HomeSectionConfig::new(
                HomeSectionKind::TrackingGrid,
                false
            )]),
            vec![
                HomeSectionConfig::new(HomeSectionKind::TrackingGrid, false),
                HomeSectionConfig::new(HomeSectionKind::Hero, true),
                HomeSectionConfig::new(HomeSectionKind::WeekUpdates, true),
                HomeSectionConfig::new(HomeSectionKind::TodaySchedule, true),
                HomeSectionConfig::new(HomeSectionKind::LocalLibraryQuick, false),
            ]
        );
        assert!(decoded_legacy.user_library_dirs.is_empty());
        assert!(!decoded_legacy.bangumi.connected);
        assert_eq!(decoded_legacy.bangumi_last_sync_unix, None);
        assert_eq!(decoded_legacy.bangumi_oauth_client_id, None);
        assert_eq!(
            decoded_legacy.player.super_resolution,
            SuperResolutionPreference::Off
        );
        assert_eq!(decoded_legacy.player.vsr_quality, 2);
        assert_eq!(decoded_legacy.player.hdr_mode, HdrPreference::Auto);
        assert!((decoded_legacy.player.default_speed - 1.0).abs() < 1e-6);
        assert!(decoded_legacy.player.auto_play_next);
        assert_eq!(decoded_legacy.player.auto_next_countdown_secs, 5);
        assert!(decoded_legacy.player.auto_mark_watched);
        assert!((decoded_legacy.player.auto_mark_watched_threshold - 0.85).abs() < 1e-6);
        assert_eq!(decoded_legacy.proxy.mode, ProxyMode::Direct);
    }

    #[test]
    fn proxy_settings_url_and_loopback_bypass_work() {
        let mut proxy = NetworkProxySettings {
            mode: ProxyMode::Custom,
            protocol: ProxyProtocol::Http,
            host: "127.0.0.1".into(),
            port: 7890,
            username: "user".into(),
            password: "p@ss:word".into(),
            apply_to_bt_socks5: true,
        };
        assert_eq!(
            proxy.effective_http_proxy_url().as_deref(),
            Some("http://user:p%40ss%3Aword@127.0.0.1:7890")
        );
        assert_eq!(proxy.effective_bt_socks5_url(), None);

        proxy.protocol = ProxyProtocol::Socks5;
        proxy.username.clear();
        proxy.password.clear();
        assert_eq!(
            proxy.effective_http_proxy_url().as_deref(),
            Some("socks5://127.0.0.1:7890")
        );
        assert_eq!(
            proxy.effective_bt_socks5_url().as_deref(),
            Some("socks5://127.0.0.1:7890")
        );

        proxy.mode = ProxyMode::Direct;
        assert_eq!(proxy.effective_http_proxy_url(), None);
        assert_eq!(proxy.effective_bt_socks5_url(), None);

        assert!(is_loopback_or_local_uri(
            "http://127.0.0.1:18920/stream/dl/0"
        ));
        assert!(is_loopback_or_local_uri("http://localhost:8096/Items"));
        assert!(is_loopback_or_local_uri("C:\\Anime\\ep01.mkv"));
        assert!(!is_loopback_or_local_uri("https://api.bgm.tv/v0/me"));
    }

    #[test]
    fn settings_deserialize_skips_removed_web_selector_and_kazumi_sources() {
        let mut settings = AppSettings::default();
        let json = serde_json::to_value(&settings).expect("serialize settings");
        let mut obj = json.as_object().expect("settings object").clone();
        obj.insert(
            "streaming_sources".into(),
            serde_json::json!([
                {
                    "id": "builtin-mikan",
                    "name": "蜜柑计划 (Mikan)",
                    "enabled": true,
                    "tier": 2,
                    "tags": [],
                    "subscription_url": null,
                    "kind": { "type": "mikan", "base_url": "https://mikanani.me" }
                },
                {
                    "id": "legacy-ws",
                    "name": "Legacy WebSelector",
                    "enabled": true,
                    "tier": 1,
                    "tags": [],
                    "subscription_url": null,
                    "kind": { "type": "animeko_web_selector", "arguments": {} }
                },
                {
                    "id": "legacy-kz",
                    "name": "Legacy Kazumi",
                    "enabled": true,
                    "tier": 2,
                    "tags": [],
                    "subscription_url": null,
                    "kind": { "type": "kazumi_rule", "rule": {} }
                },
                {
                    "id": "custom-jf",
                    "name": "My Jellyfin",
                    "enabled": true,
                    "tier": 0,
                    "tags": [],
                    "subscription_url": null,
                    "kind": { "type": "jellyfin", "server_url": "http://127.0.0.1:8096", "api_key": "k", "user_id": null }
                },
                {
                    "id": "json-api-src",
                    "name": "My JSON API",
                    "enabled": true,
                    "tier": 0,
                    "tags": [],
                    "subscription_url": null,
                    "kind": { "type": "animeko_json_api", "arguments": { "searchConfig": { "baseUrl": "https://api.example.invalid" } } }
                }
            ]),
        );

        let decoded: AppSettings =
            serde_json::from_value(serde_json::Value::Object(obj)).expect("deserialize settings");
        settings.streaming_sources = decoded.streaming_sources.clone();
        assert_eq!(settings.streaming_sources.len(), 3);
        assert_eq!(settings.streaming_sources[0].id, "builtin-mikan");
        assert_eq!(settings.streaming_sources[1].id, "custom-jf");
        assert_eq!(settings.streaming_sources[2].id, "json-api-src");
        assert_eq!(
            settings.streaming_sources[2].kind.probe_url(),
            Some("https://api.example.invalid")
        );
    }
}
