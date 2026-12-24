//! Shared domain contracts, anime title parser, Jellyfin/Plex naming utilities,
//! and versioned atomic JSON storage for the Anineko workspace.

pub mod episodes;
pub mod model;
pub mod naming;
pub mod parser;
pub mod storage;

pub use episodes::{
    EpisodeState, LocalEpisode, SPECIAL_EPISODE_BASE, SeasonContext, format_iso_day,
    now_unix_minute, parse_iso_day, season_from_title, season_from_titles, special_episode_index,
    special_episode_number, title_before_season, today_unix_day,
};
pub use model::{
    AirDay, Anime4kPreset, AppSettings, AspectRatioMode, BangumiAccountConfig, BangumiSubject,
    CloseBehavior, CollectionStatus, DanmakuComment, DanmakuFilterKind, DanmakuFilterRule,
    DanmakuMode, DanmakuSettings, DemoCatalog, DownloadBackendKind, DownloadFileEntry, DownloadId,
    DownloadSettings, DownloadState, DownloadTaskSnapshot, EpisodeInfo, EpisodeStatus,
    FilePriority, HdrPreference, HomeSectionConfig, HomeSectionKind, LibraryEntry,
    LocalEpisodeFile, LocalLibraryFilter, LocalLibraryGroup, LocalLibraryOrigin,
    LocalLibraryViewMode, LocalMediaItem, LocalTrackingState, MediaSourceItem,
    NetworkProxySettings, PeerInfo, PieceState, PlayerSettings, ProxyMode, ProxyProtocol,
    RelatedSubject, RssRuleAction, RssRuleKind, RssSeenEpisodeRecord, RssSubscriptionRule,
    RssSubscriptionStore, ScheduleDay, ScheduleEntry, SourceMemoryStore, SourceProtocol,
    SourceSubscriptionConfig, SpeedLimitMode, SpeedLimitSchedule, SpeedSample, StorageIntent,
    StreamingSourceConfig, StreamingSourceKind, SubjectImages, SubjectSourceMemory,
    SuperResolutionPreference, ThemePreference, TrackerInfo, WatchHistoryEntry,
    WindowMaterialPreference, default_home_sections, default_streaming_sources, demo_catalog,
    is_loopback_or_local_uri, normalize_home_sections, resolve_system_proxy_url,
};
pub use naming::{
    format_jellyfin_episode_path, format_jellyfin_relative_path, sanitize_windows_filename,
};
pub use parser::{ParsedAnimeTitle, parse_anime_title};
pub use storage::{
    AppPaths, StorageError, VersionedEnvelope, load_json_versioned, save_json_atomic,
};
