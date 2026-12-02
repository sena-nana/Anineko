//! Shared domain contracts, anime title parser, Jellyfin/Plex naming utilities,
//! and versioned atomic JSON storage for the Anineko workspace.

pub mod model;
pub mod naming;
pub mod parser;
pub mod storage;

pub use model::{
    AirDay, AppSettings, BangumiAccountConfig, BangumiSubject, CollectionStatus, DemoCatalog,
    DownloadBackendKind, DownloadFileEntry, DownloadId, DownloadSettings, DownloadState,
    DownloadTaskSnapshot, EpisodeInfo, EpisodeStatus, FilePriority, HdrPreference, LibraryEntry,
    LocalEpisodeFile, LocalLibraryFilter, LocalLibraryGroup, LocalLibraryOrigin,
    LocalLibraryViewMode, LocalMediaItem, MediaSourceItem, PeerInfo, PieceState, PlayerSettings,
    ScheduleDay, ScheduleEntry, SourceProtocol, SourceSubscriptionConfig, SpeedLimitMode,
    SpeedLimitSchedule, SpeedSample, StorageIntent, StreamingSourceConfig, StreamingSourceKind,
    SubjectImages, SuperResolutionPreference, ThemePreference, TrackerInfo,
    WindowMaterialPreference, default_streaming_sources, demo_catalog,
};
pub use naming::{
    format_jellyfin_episode_path, format_jellyfin_relative_path, sanitize_windows_filename,
};
pub use parser::{ParsedAnimeTitle, parse_anime_title};
pub use storage::{
    AppPaths, StorageError, VersionedEnvelope, load_json_versioned, save_json_atomic,
};
