use crate::types::*;
use anineko_core::*;

/// All user and system actions dispatched through [`AninekoApp::dispatch`](crate::AninekoApp::dispatch),
/// grouped by the part of the app that handles them (`dispatch/<domain>.rs`).
#[derive(Debug, Clone, PartialEq)]
pub enum AppAction {
    Shell(ShellAction),
    Discover(DiscoverAction),
    Tracking(TrackingAction),
    Account(AccountAction),
    Playback(PlaybackAction),
    Danmaku(DanmakuAction),
    Download(DownloadAction),
    Library(LibraryAction),
    Source(SourceAction),
    Rss(RssAction),
    Settings(SettingsAction),
}

impl From<ShellAction> for AppAction {
    fn from(action: ShellAction) -> Self {
        Self::Shell(action)
    }
}

impl From<DiscoverAction> for AppAction {
    fn from(action: DiscoverAction) -> Self {
        Self::Discover(action)
    }
}

impl From<TrackingAction> for AppAction {
    fn from(action: TrackingAction) -> Self {
        Self::Tracking(action)
    }
}

impl From<AccountAction> for AppAction {
    fn from(action: AccountAction) -> Self {
        Self::Account(action)
    }
}

impl From<PlaybackAction> for AppAction {
    fn from(action: PlaybackAction) -> Self {
        Self::Playback(action)
    }
}

impl From<DanmakuAction> for AppAction {
    fn from(action: DanmakuAction) -> Self {
        Self::Danmaku(action)
    }
}

impl From<DownloadAction> for AppAction {
    fn from(action: DownloadAction) -> Self {
        Self::Download(action)
    }
}

impl From<LibraryAction> for AppAction {
    fn from(action: LibraryAction) -> Self {
        Self::Library(action)
    }
}

impl From<SourceAction> for AppAction {
    fn from(action: SourceAction) -> Self {
        Self::Source(action)
    }
}

impl From<RssAction> for AppAction {
    fn from(action: RssAction) -> Self {
        Self::Rss(action)
    }
}

impl From<SettingsAction> for AppAction {
    fn from(action: SettingsAction) -> Self {
        Self::Settings(action)
    }
}

/// Navigation, home layout, command palette, toasts and window-close confirmation.
#[derive(Debug, Clone, PartialEq)]
pub enum ShellAction {
    Navigate(Route),
    GoBack,
    GoForward,
    OpenAnimeDetail(SubjectId),
    ToggleSidebarExpanded,
    DismissOnboarding,
    SetSettingsSection(SettingsSection),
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
    ToggleCommandPalette,
    CloseCommandPalette,
    SetCommandQuery(String),
    ExecuteCommand(String),
    DismissToast(u64),
    ToggleSettingsShowAllSources,
    ResetOnboarding,
    OpenCloseConfirmDialog,
    CloseCloseConfirmDialog,
    ConfirmMinimizeToTray {
        remember: bool,
    },
    ConfirmExitApp {
        remember: bool,
    },
}

/// Discover tabs, season/genre browsing and the broadcast schedule.
#[derive(Debug, Clone, PartialEq)]
pub enum DiscoverAction {
    SetDiscoverHeroIndex(usize),
    SetScheduleWatchingOnly(bool),
    SetScheduleSelectedDay(AirDay),
    SetScheduleViewMode(ScheduleViewMode),
    SetDiscoverTab(DiscoverTab),
    SearchBangumi(String),
    LoadMoreDiscover,
    RetryDiscoverQuery,
    RetrySubjectDetail(SubjectId),
    RetryBangumiHydration,
    RetryFailedCovers,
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
}

/// Collections, episode check-ins, reviews and watch history.
#[derive(Debug, Clone, PartialEq)]
pub enum TrackingAction {
    UpdateSubjectReview {
        subject_id: SubjectId,
        rate: Option<u8>,
        comment: Option<String>,
        tags: Vec<String>,
    },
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
    /// Follows every airing anime in `在看` that is not followed yet.
    FollowAllAiring,
    /// Sets what following does by default, and finishes a follow that was waiting for it.
    SetFollowMode(RssRuleAction),
    /// Overrides one anime; `None` stops watching for its new episodes.
    SetSubjectFollowMode {
        subject_id: SubjectId,
        mode: Option<RssRuleAction>,
    },
    CloseFollowPrompt,
    ResumeWatchHistory(String),
    RemoveWatchHistoryEntry(String),
    ClearWatchHistory,
    ConfirmMergeLocalToBangumi,
    DismissLocalBangumiMerge,
    LoadMoreTracking,
    LoadMoreDetailEpisodes,
}

/// Bangumi sign-in, sync and sign-out.
#[derive(Debug, Clone, PartialEq)]
pub enum AccountAction {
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
}

/// Watch page transport, tracks, picture and player runtime.
#[derive(Debug, Clone, PartialEq)]
pub enum PlaybackAction {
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
    SetDx12ZeroCopy(bool),
    SetWatchViewportSize {
        width: u32,
        height: u32,
    },
    SetAspectRatio(AspectRatioMode),
    CycleAspectRatio,
    TakeScreenshot,
    SetSubtitleDelay(f64),
    SetSubtitleScale(f64),
    ReloadPlayerRuntime,
    InstallLibmpvRuntime,
    RetryCurrentPlaybackSource,
    /// `换一个`: plays the next-best source of the current episode, wrapping around.
    PlayNextSource,
    SetCustomLibmpvPath(Option<String>),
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
    SkipOpEd,
    SetAutoSkipOpEd(bool),
    SetFixedSkipSecs(u32),
}

/// Danmaku display, provider credentials and local comments.
#[derive(Debug, Clone, PartialEq)]
pub enum DanmakuAction {
    ToggleDanmaku,
    SetDanmakuEnabled(bool),
    SetDanmakuOpacity(f32),
    SetDanmakuDensity(f32),
    SetDanmakuFontSize(u16),
    SetDanmakuModeFilter {
        scroll: Option<bool>,
        top: Option<bool>,
        bottom: Option<bool>,
    },
    SetDanmakuApiBaseUrl(String),
    SetDanmakuAppId(String),
    SetDanmakuAppSecret(String),
    ImportLocalDanmakuFile(String),
    SendLocalDanmaku(String),
    ReloadDanmaku,
    SetDanmakuRuleDraftKind(DanmakuFilterKind),
    SetDanmakuRuleDraftPattern(String),
    /// Adds the drafted rule after checking that it can be applied.
    AddDanmakuRule,
    SetDanmakuRuleEnabled {
        id: String,
        enabled: bool,
    },
    RemoveDanmakuRule(String),
}

/// Download tasks, transfer limits, storage locations and the shared delete confirmation.
#[derive(Debug, Clone, PartialEq)]
pub enum DownloadAction {
    PromoteActiveStreamToPermanent,
    PromoteSubjectStreamToPermanent(SubjectId),
    CacheSingleEpisode {
        subject_id: SubjectId,
        episode_id: u64,
    },
    SetCacheSection(CacheViewSection),
    SelectDownload(DownloadId),
    SetDownloadFilter(DownloadFilter),
    SetDownloadSearch(String),
    SelectDownloadInspectorTab(DownloadInspectorTab),
    ToggleCacheInspector,
    PauseDownload(DownloadId),
    ResumeDownload(DownloadId),
    PauseAllDownloads,
    /// How many library downloads run at once (`0` = no limit).
    SetMaxActiveDownloads(u32),
    /// Enters or leaves multi-select; leaving clears the selection.
    SetDownloadSelecting(bool),
    ToggleDownloadSelected(DownloadId),
    /// Selects every task the current filter shows, or none if all of them already are.
    ToggleAllDownloadsSelected,
    PauseSelectedDownloads,
    ResumeSelectedDownloads,
    OpenDeleteSelectedDownloadsDialog,
    ResumeAllDownloads,
    RemoveDownload {
        id: DownloadId,
        delete_files: bool,
    },
    PlayDownloadTask(DownloadId),
    OpenDeleteDownloadDialog(DownloadId),
    OpenDeleteLibraryEntryDialog(String),
    OpenDeleteUserLibraryDirDialog(String),
    OpenDeleteRssRuleDialog(String),
    OpenDeleteStreamingSourceDialog(String),
    OpenDeleteSourceSubscriptionDialog(String),
    SetDeleteConfirmRemoveFiles(bool),
    CloseDeleteConfirmDialog,
    ConfirmDeleteDialog,
    PromoteDownloadToPermanent(DownloadId),
    SetFilePriority {
        id: DownloadId,
        file_index: usize,
        priority: FilePriority,
    },
    SetSpeedLimitMode(SpeedLimitMode),
    /// Fixed transfer caps used by [`SpeedLimitMode::Manual`] in KiB/s (`0` = uncapped direction).
    SetSpeedCaps {
        download_kib_s: u32,
        upload_kib_s: u32,
    },
    /// Local-time hour window `[start, end)` used by [`SpeedLimitMode::Scheduled`].
    SetSpeedScheduleHours {
        start_hour: u8,
        end_hour: u8,
    },
    EnqueueDownload(NewDownloadDraft),
    BatchCacheUnwatched(SubjectId),
    ClearStreamCache,
    HardlinkDownload(DownloadId),
    SetSequentialDownload(bool),
    OpenNewDownloadDialog(Option<String>),
    CloseNewDownloadDialog,
    SetAutoHardlink(bool),
    SetDhtEnabled(bool),
    SetStreamCacheQuota(u32),
    SetStreamCacheDir(String),
    SetPermanentLibraryDir(String),
    ResetDownloadDirsToDefault,
}

/// Local library folders, grouping and Bangumi binding.
#[derive(Debug, Clone, PartialEq)]
pub enum LibraryAction {
    RemoveLibraryEntry {
        file_path: String,
        delete_file: bool,
    },
    SetLibraryFilter(LocalLibraryFilter),
    SetLibraryViewMode(LocalLibraryViewMode),
    OpenAddLibraryDialog,
    CloseAddLibraryDialog,
    AddUserLibraryPath(String),
    RemoveUserLibraryPath(String),
    RescanLocalLibrary,
    SetLocalLibrarySearch(String),
    SetLocalLibrarySort(LocalLibrarySort),
    OpenLocalEpisodesDrawer(String),
    CloseLocalEpisodesDrawer,
    OpenBangumiBindDialog {
        group_key: String,
        initial_query: String,
    },
    CloseBangumiBindDialog,
    SetBangumiBindQuery(String),
    BindLocalGroupToBangumi {
        group_key: String,
        subject_id: SubjectId,
    },
    UnbindLocalGroup(String),
    PlayLocalFile {
        subject_id: Option<SubjectId>,
        title: String,
        episode_number: f32,
        path: String,
    },
}

/// Streaming sources, source subscriptions and watch-page source filters.
#[derive(Debug, Clone, PartialEq)]
pub enum SourceAction {
    RefreshEpisodeSources {
        subject_id: SubjectId,
        episode_number: Option<f32>,
    },
    OpenSourceDialog(SourceDialogTab),
    EditStreamingSource(String),
    CloseSourceDialog,
    SetSourceDialogTab(SourceDialogTab),
    ToggleStreamingSource {
        id: String,
        enabled: bool,
    },
    RemoveStreamingSource(String),
    TestStreamingSource(String),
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
    SetWatchSourceSearchQuery(String),
    TriggerWatchSourceCustomSearch,
    SaveWatchSourceAlias,
    SetWatchSourceProtocolFilter(Option<WatchSourceProtocolFilter>),
    SetWatchSourceResolutionFilter(Option<String>),
    SetWatchSourceSubtitleFilter(Option<String>),
    SetWatchSourceFansubFilter(Option<String>),
    ClearWatchSourceFilters,
    ToggleWatchSourceFilters,
    /// Shows or hides the full source list below the current source.
    ToggleWatchSourceAdvanced,
    SetPreferredFansubGroups(String),
    SetPreferredSubtitleLangs(String),
}

/// Auto-follow (RSS) rules and polling.
#[derive(Debug, Clone, PartialEq)]
pub enum RssAction {
    OpenRssRuleDialog(Option<String>),
    CloseRssRuleDialog,
    SaveRssRule(Box<RssSubscriptionRule>),
    DeleteRssRule(String),
    ToggleRssRuleEnabled(String),
    TriggerRssCheckNow,
    SetRssPollIntervalMins(u32),
    SetRssWindowsNotifications(bool),
}

/// Appearance, proxy, startup and settings persistence.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingsAction {
    CycleTheme,
    SetTheme(ThemePreference),
    SetWindowMaterial(WindowMaterialPreference),
    SetProxyMode(ProxyMode),
    SetProxyProtocol(ProxyProtocol),
    SetProxyHost(String),
    SetProxyPort(String),
    SetProxyUsername(String),
    SetProxyPassword(String),
    SetProxyBtSocks5(bool),
    TestProxyConnectivity,
    SaveSettings,
    ReloadSettings,
    SetCloseBehavior(CloseBehavior),
    SetAutoStart(bool),
    SetStartMinimized(bool),
    ExportBackup(String),
    ImportBackup(String),
    SetCheckUpdatesOnStart(bool),
    CheckForUpdates,
    DownloadUpdate,
    /// Runs the downloaded installer; the desktop shell then exits.
    InstallUpdate,
}
