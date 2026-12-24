//! Pure classification of what an [`AppAction`] can change on screen.
//!
//! Kept free of shell state so the rules are unit-testable; `apply_action` only executes them.

use anineko_app::{
    AccountAction, AppAction, DanmakuAction, DiscoverAction, DownloadAction, LibraryAction,
    PlaybackAction, Route, RssAction, SettingsAction, ShellAction, SourceAction, TrackingAction,
};

use super::CachedPageKey;

/// Refresh strategy derived from an action before it is dispatched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ActionEffects {
    pub refresh: Refresh,
    pub clears_bangumi_secrets: bool,
    pub syncs_autostart: bool,
    pub retries_failed_covers: bool,
}

/// How the active page reacts to an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refresh {
    /// Rebuild the active page (and chrome) from state.
    Page,
    /// Only overlays change; the page underneath stays mounted.
    OverlayOnly,
    /// The edited field already shows the new value; rebuilding would drop caret and focus.
    TextField,
    /// The Watch page updates its transport and floating panel without remounting the video surface.
    WatchInPlace(WatchUpdate),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WatchUpdate {
    Hover(bool),
    Panel,
    Transport,
}

impl ActionEffects {
    /// `watch_mounted` is whether the Watch page's in-place handles currently exist.
    pub(super) fn classify(action: &AppAction, route: Route, watch_mounted: bool) -> Self {
        let on_watch = watch_mounted && matches!(route, Route::Watch(_));
        let refresh = if is_text_field_edit(action) {
            Refresh::TextField
        } else if is_overlay_only(action) {
            Refresh::OverlayOnly
        } else if let Some(update) = on_watch.then(|| watch_update(action)).flatten() {
            Refresh::WatchInPlace(update)
        } else {
            Refresh::Page
        };
        Self {
            refresh,
            clears_bangumi_secrets: matches!(
                action,
                AppAction::Account(AccountAction::SubmitBangumiTokenLogin)
                    | AppAction::Account(AccountAction::StartBangumiOAuthLogin)
                    | AppAction::Account(AccountAction::CancelBangumiOAuthLogin)
                    | AppAction::Account(AccountAction::DisconnectBangumi)
            ),
            syncs_autostart: matches!(
                action,
                AppAction::Settings(SettingsAction::SetAutoStart(_))
                    | AppAction::Settings(SettingsAction::SetStartMinimized(_))
            ),
            retries_failed_covers: matches!(
                action,
                AppAction::Account(AccountAction::SyncBangumiCollections)
            ),
        }
    }
}

fn is_text_field_edit(action: &AppAction) -> bool {
    matches!(
        action,
        AppAction::Settings(SettingsAction::SetProxyHost(_))
            | AppAction::Settings(SettingsAction::SetProxyPort(_))
            | AppAction::Settings(SettingsAction::SetProxyUsername(_))
            | AppAction::Settings(SettingsAction::SetProxyPassword(_))
            | AppAction::Source(SourceAction::SetWatchSourceSearchQuery(_))
            | AppAction::Source(SourceAction::SetPreferredFansubGroups(_))
            | AppAction::Source(SourceAction::SetPreferredSubtitleLangs(_))
            | AppAction::Danmaku(DanmakuAction::SetDanmakuApiBaseUrl(_))
            | AppAction::Danmaku(DanmakuAction::SetDanmakuAppId(_))
            | AppAction::Danmaku(DanmakuAction::SetDanmakuAppSecret(_))
            | AppAction::Danmaku(DanmakuAction::SetDanmakuRuleDraftPattern(_))
            | AppAction::Account(AccountAction::SetBangumiTokenInput(_))
            | AppAction::Account(AccountAction::SetBangumiOAuthClientId(_))
            | AppAction::Account(AccountAction::SetBangumiOAuthClientSecret(_))
    )
}

fn is_overlay_only(action: &AppAction) -> bool {
    matches!(
        action,
        AppAction::Shell(ShellAction::ToggleCommandPalette)
            | AppAction::Shell(ShellAction::CloseCommandPalette)
            | AppAction::Shell(ShellAction::SetCommandQuery(_))
            | AppAction::Download(DownloadAction::OpenNewDownloadDialog(_))
            | AppAction::Download(DownloadAction::CloseNewDownloadDialog)
            | AppAction::Library(LibraryAction::OpenAddLibraryDialog)
            | AppAction::Library(LibraryAction::CloseAddLibraryDialog)
            | AppAction::Account(AccountAction::OpenBangumiAccountDialog)
            | AppAction::Account(AccountAction::CloseBangumiAccountDialog)
            | AppAction::Account(AccountAction::SetBangumiAuthMethod(_))
            | AppAction::Download(DownloadAction::OpenDeleteDownloadDialog(_))
            | AppAction::Download(DownloadAction::OpenDeleteSelectedDownloadsDialog)
            | AppAction::Download(DownloadAction::OpenDeleteLibraryEntryDialog(_))
            | AppAction::Download(DownloadAction::OpenDeleteUserLibraryDirDialog(_))
            | AppAction::Download(DownloadAction::OpenDeleteRssRuleDialog(_))
            | AppAction::Download(DownloadAction::OpenDeleteStreamingSourceDialog(_))
            | AppAction::Download(DownloadAction::OpenDeleteSourceSubscriptionDialog(_))
            | AppAction::Download(DownloadAction::SetDeleteConfirmRemoveFiles(_))
            | AppAction::Download(DownloadAction::CloseDeleteConfirmDialog)
            | AppAction::Source(SourceAction::OpenSourceDialog(_))
            | AppAction::Source(SourceAction::EditStreamingSource(_))
            | AppAction::Source(SourceAction::CloseSourceDialog)
            | AppAction::Source(SourceAction::SetSourceDialogTab(_))
            | AppAction::Rss(RssAction::OpenRssRuleDialog(_))
            | AppAction::Rss(RssAction::CloseRssRuleDialog)
            | AppAction::Shell(ShellAction::OpenHomeLayoutDialog)
            | AppAction::Shell(ShellAction::CloseHomeLayoutDialog)
            | AppAction::Library(LibraryAction::OpenLocalEpisodesDrawer(_))
            | AppAction::Library(LibraryAction::CloseLocalEpisodesDrawer)
            | AppAction::Library(LibraryAction::OpenBangumiBindDialog { .. })
            | AppAction::Library(LibraryAction::CloseBangumiBindDialog)
            | AppAction::Library(LibraryAction::SetBangumiBindQuery(_))
            | AppAction::Tracking(TrackingAction::DismissLocalBangumiMerge)
            | AppAction::Tracking(TrackingAction::CloseFollowPrompt)
            | AppAction::Shell(ShellAction::OpenCloseConfirmDialog)
            | AppAction::Shell(ShellAction::CloseCloseConfirmDialog)
            | AppAction::Shell(ShellAction::ConfirmMinimizeToTray { .. })
            | AppAction::Shell(ShellAction::ConfirmExitApp { .. })
            | AppAction::Shell(ShellAction::DismissToast(_))
    )
}

fn watch_update(action: &AppAction) -> Option<WatchUpdate> {
    match action {
        AppAction::Playback(PlaybackAction::SetWatchStageHovered(hovered)) => {
            Some(WatchUpdate::Hover(*hovered))
        }
        AppAction::Playback(PlaybackAction::ToggleWatchOverlayPanel(_))
        | AppAction::Playback(PlaybackAction::CloseWatchOverlayPanel)
        | AppAction::Source(SourceAction::ToggleWatchSourceFilters)
        | AppAction::Source(SourceAction::ToggleWatchSourceAdvanced)
        | AppAction::Source(SourceAction::SetWatchSourceProtocolFilter(_))
        | AppAction::Source(SourceAction::SetWatchSourceResolutionFilter(_))
        | AppAction::Source(SourceAction::SetWatchSourceSubtitleFilter(_))
        | AppAction::Source(SourceAction::SetWatchSourceFansubFilter(_))
        | AppAction::Source(SourceAction::ClearWatchSourceFilters)
        | AppAction::Source(SourceAction::TriggerWatchSourceCustomSearch)
        | AppAction::Source(SourceAction::SaveWatchSourceAlias)
        | AppAction::Danmaku(DanmakuAction::ToggleDanmaku)
        | AppAction::Danmaku(DanmakuAction::SetDanmakuEnabled(_))
        | AppAction::Danmaku(DanmakuAction::SetDanmakuOpacity(_))
        | AppAction::Danmaku(DanmakuAction::SetDanmakuDensity(_))
        | AppAction::Danmaku(DanmakuAction::SetDanmakuFontSize(_))
        | AppAction::Danmaku(DanmakuAction::SetDanmakuModeFilter { .. })
        | AppAction::Danmaku(DanmakuAction::ImportLocalDanmakuFile(_))
        | AppAction::Danmaku(DanmakuAction::SendLocalDanmaku(_))
        | AppAction::Danmaku(DanmakuAction::ReloadDanmaku)
        | AppAction::Playback(PlaybackAction::SetEpisodeDisplayMode(_))
        | AppAction::Playback(PlaybackAction::SelectWatchSideTab(_))
        | AppAction::Playback(PlaybackAction::SetSubtitleDelay(_))
        | AppAction::Playback(PlaybackAction::SetSubtitleScale(_))
        | AppAction::Playback(PlaybackAction::SetAspectRatio(_))
        | AppAction::Playback(PlaybackAction::CycleAspectRatio) => Some(WatchUpdate::Panel),
        AppAction::Playback(PlaybackAction::SeekPlayback(_))
        | AppAction::Playback(PlaybackAction::SeekRelative(_))
        | AppAction::Playback(PlaybackAction::SetVolume(_))
        | AppAction::Playback(PlaybackAction::AdjustVolume(_))
        | AppAction::Playback(PlaybackAction::ToggleMute)
        | AppAction::Playback(PlaybackAction::TogglePlayback)
        | AppAction::Playback(PlaybackAction::SetPlaybackPlaying(_))
        | AppAction::Playback(PlaybackAction::StopPlayback) => Some(WatchUpdate::Transport),
        _ => None,
    }
}

/// KeepAlive pages whose cached view is stale after `action`.
///
/// The match is exhaustive on purpose: a new action does not compile until its reach is stated.
pub(super) fn stale_pages(action: &AppAction) -> &'static [CachedPageKey] {
    use CachedPageKey::{Cache, Discover, Library, Schedule, Settings, Tracking};
    match action {
        AppAction::Shell(ShellAction::Navigate(_))
        | AppAction::Shell(ShellAction::GoBack)
        | AppAction::Shell(ShellAction::GoForward)
        | AppAction::Shell(ShellAction::OpenAnimeDetail(_))
        | AppAction::Shell(ShellAction::ToggleSidebarExpanded)
        | AppAction::Settings(SettingsAction::CycleTheme)
        | AppAction::Shell(ShellAction::OpenHomeLayoutDialog)
        | AppAction::Shell(ShellAction::CloseHomeLayoutDialog)
        | AppAction::Library(LibraryAction::OpenLocalEpisodesDrawer(_))
        | AppAction::Library(LibraryAction::CloseLocalEpisodesDrawer)
        | AppAction::Library(LibraryAction::OpenBangumiBindDialog { .. })
        | AppAction::Library(LibraryAction::CloseBangumiBindDialog)
        | AppAction::Library(LibraryAction::SetBangumiBindQuery(_))
        | AppAction::Playback(PlaybackAction::TogglePlayback)
        | AppAction::Playback(PlaybackAction::SetPlaybackPlaying(_))
        | AppAction::Playback(PlaybackAction::StopPlayback)
        | AppAction::Playback(PlaybackAction::SeekPlayback(_))
        | AppAction::Playback(PlaybackAction::SeekRelative(_))
        | AppAction::Playback(PlaybackAction::SetVolume(_))
        | AppAction::Playback(PlaybackAction::AdjustVolume(_))
        | AppAction::Playback(PlaybackAction::ToggleMute)
        | AppAction::Playback(PlaybackAction::SetPlaybackSpeed(_))
        | AppAction::Playback(PlaybackAction::CyclePlaybackSpeed(_))
        | AppAction::Playback(PlaybackAction::SelectAudioTrack(_))
        | AppAction::Playback(PlaybackAction::SelectSubtitleTrack(_))
        | AppAction::Playback(PlaybackAction::CycleAudioTrack)
        | AppAction::Playback(PlaybackAction::CycleSubtitleTrack)
        | AppAction::Playback(PlaybackAction::AddExternalSubtitle(_))
        | AppAction::Playback(PlaybackAction::ToggleWatchOverlayPanel(_))
        | AppAction::Playback(PlaybackAction::CloseWatchOverlayPanel)
        | AppAction::Playback(PlaybackAction::CancelAutoNext)
        | AppAction::Playback(PlaybackAction::TriggerAutoNextNow)
        | AppAction::Playback(PlaybackAction::PlayNextEpisode)
        | AppAction::Playback(PlaybackAction::PlayPreviousEpisode)
        | AppAction::Playback(PlaybackAction::SelectWatchSideTab(_))
        | AppAction::Playback(PlaybackAction::SetEpisodeDisplayMode(_))
        | AppAction::Playback(PlaybackAction::SetDetailEpisodeMode(_))
        | AppAction::Playback(PlaybackAction::SetWatchViewportMode(_))
        | AppAction::Playback(PlaybackAction::TogglePageFullscreen)
        | AppAction::Playback(PlaybackAction::ToggleMonitorFullscreen)
        | AppAction::Playback(PlaybackAction::TogglePip)
        | AppAction::Playback(PlaybackAction::ExitSpecialViewportMode)
        | AppAction::Playback(PlaybackAction::ClosePipAndPause)
        | AppAction::Playback(PlaybackAction::SetWatchStageHovered(_))
        | AppAction::Playback(PlaybackAction::SkipOpEd)
        | AppAction::Tracking(TrackingAction::LoadMoreDetailEpisodes)
        | AppAction::Library(LibraryAction::OpenAddLibraryDialog)
        | AppAction::Library(LibraryAction::CloseAddLibraryDialog)
        | AppAction::Account(AccountAction::OpenBangumiAccountDialog)
        | AppAction::Account(AccountAction::CloseBangumiAccountDialog)
        | AppAction::Account(AccountAction::SetBangumiAuthMethod(_))
        | AppAction::Account(AccountAction::SetBangumiTokenInput(_))
        | AppAction::Account(AccountAction::SetBangumiOAuthClientId(_))
        | AppAction::Account(AccountAction::SetBangumiOAuthClientSecret(_))
        | AppAction::Shell(ShellAction::ToggleCommandPalette)
        | AppAction::Shell(ShellAction::CloseCommandPalette)
        | AppAction::Shell(ShellAction::SetCommandQuery(_))
        | AppAction::Download(DownloadAction::OpenNewDownloadDialog(_))
        | AppAction::Download(DownloadAction::CloseNewDownloadDialog)
        | AppAction::Shell(ShellAction::DismissToast(_))
        | AppAction::Source(SourceAction::OpenSourceDialog(_))
        | AppAction::Source(SourceAction::CloseSourceDialog)
        | AppAction::Source(SourceAction::SetSourceDialogTab(_))
        | AppAction::Download(DownloadAction::OpenDeleteSelectedDownloadsDialog)
        | AppAction::Download(DownloadAction::OpenDeleteDownloadDialog(_))
        | AppAction::Download(DownloadAction::OpenDeleteLibraryEntryDialog(_))
        | AppAction::Download(DownloadAction::OpenDeleteUserLibraryDirDialog(_))
        | AppAction::Download(DownloadAction::OpenDeleteRssRuleDialog(_))
        | AppAction::Download(DownloadAction::OpenDeleteStreamingSourceDialog(_))
        | AppAction::Download(DownloadAction::OpenDeleteSourceSubscriptionDialog(_))
        | AppAction::Download(DownloadAction::SetDeleteConfirmRemoveFiles(_))
        | AppAction::Download(DownloadAction::CloseDeleteConfirmDialog)
        | AppAction::Source(SourceAction::EditStreamingSource(_))
        | AppAction::Rss(RssAction::OpenRssRuleDialog(_))
        | AppAction::Rss(RssAction::CloseRssRuleDialog)
        | AppAction::Tracking(TrackingAction::DismissLocalBangumiMerge)
        | AppAction::Tracking(TrackingAction::CloseFollowPrompt)
        | AppAction::Source(SourceAction::SetWatchSourceSearchQuery(_))
        | AppAction::Source(SourceAction::TriggerWatchSourceCustomSearch)
        | AppAction::Source(SourceAction::SaveWatchSourceAlias)
        | AppAction::Source(SourceAction::SetWatchSourceProtocolFilter(_))
        | AppAction::Source(SourceAction::SetWatchSourceResolutionFilter(_))
        | AppAction::Source(SourceAction::SetWatchSourceSubtitleFilter(_))
        | AppAction::Source(SourceAction::SetWatchSourceFansubFilter(_))
        | AppAction::Source(SourceAction::ClearWatchSourceFilters)
        | AppAction::Source(SourceAction::ToggleWatchSourceFilters)
        | AppAction::Source(SourceAction::ToggleWatchSourceAdvanced)
        | AppAction::Playback(PlaybackAction::PlayNextSource)
        | AppAction::Source(SourceAction::RefreshEpisodeSources { .. })
        | AppAction::Playback(PlaybackAction::SetWatchViewportSize { .. })
        | AppAction::Playback(PlaybackAction::TakeScreenshot)
        | AppAction::Playback(PlaybackAction::SetSubtitleDelay(_))
        | AppAction::Playback(PlaybackAction::SetSubtitleScale(_))
        | AppAction::Danmaku(DanmakuAction::ToggleDanmaku)
        | AppAction::Danmaku(DanmakuAction::SetDanmakuEnabled(_))
        | AppAction::Danmaku(DanmakuAction::SetDanmakuOpacity(_))
        | AppAction::Danmaku(DanmakuAction::SetDanmakuDensity(_))
        | AppAction::Danmaku(DanmakuAction::SetDanmakuFontSize(_))
        | AppAction::Danmaku(DanmakuAction::SetDanmakuModeFilter { .. })
        | AppAction::Danmaku(DanmakuAction::ImportLocalDanmakuFile(_))
        | AppAction::Danmaku(DanmakuAction::SendLocalDanmaku(_))
        | AppAction::Danmaku(DanmakuAction::ReloadDanmaku)
        | AppAction::Discover(DiscoverAction::RetrySubjectDetail(_))
        | AppAction::Discover(DiscoverAction::RetryFailedCovers)
        | AppAction::Shell(ShellAction::OpenCloseConfirmDialog)
        | AppAction::Shell(ShellAction::CloseCloseConfirmDialog) => &[],

        AppAction::Playback(PlaybackAction::PlayEpisode { .. })
        | AppAction::Library(LibraryAction::PlayLocalFile { .. })
        | AppAction::Tracking(TrackingAction::ResumeWatchHistory(_))
        | AppAction::Download(DownloadAction::PlayDownloadTask(_))
        | AppAction::Shell(ShellAction::ToggleHomeSection(_))
        | AppAction::Shell(ShellAction::MoveHomeSection { .. })
        | AppAction::Shell(ShellAction::ReorderHomeSection { .. })
        | AppAction::Shell(ShellAction::ResetHomeSections)
        | AppAction::Shell(ShellAction::DismissOnboarding)
        | AppAction::Tracking(TrackingAction::SetCollectionTab(_))
        | AppAction::Tracking(TrackingAction::OpenTrackingHistoryTab)
        | AppAction::Tracking(TrackingAction::SetTrackingViewMode(_))
        | AppAction::Tracking(TrackingAction::RemoveWatchHistoryEntry(_))
        | AppAction::Tracking(TrackingAction::ClearWatchHistory)
        | AppAction::Tracking(TrackingAction::LoadMoreTracking) => &[Tracking],

        AppAction::Discover(DiscoverAction::SetScheduleWatchingOnly(_))
        | AppAction::Discover(DiscoverAction::SetScheduleSelectedDay(_))
        | AppAction::Discover(DiscoverAction::SetScheduleViewMode(_)) => &[Schedule],

        AppAction::Discover(DiscoverAction::SetDiscoverHeroIndex(_))
        | AppAction::Discover(DiscoverAction::SetDiscoverTab(_))
        | AppAction::Discover(DiscoverAction::SearchBangumi(_))
        | AppAction::Discover(DiscoverAction::LoadMoreDiscover)
        | AppAction::Discover(DiscoverAction::RetryDiscoverQuery)
        | AppAction::Discover(DiscoverAction::SetDiscoverSeasonYear(_))
        | AppAction::Discover(DiscoverAction::SetDiscoverQuarter(_))
        | AppAction::Discover(DiscoverAction::SelectFeaturedSeason { .. })
        | AppAction::Discover(DiscoverAction::BrowseDiscoverSeason { .. })
        | AppAction::Discover(DiscoverAction::SetFeaturedGenre(_))
        | AppAction::Discover(DiscoverAction::BrowseDiscoverGenre(_))
        | AppAction::Discover(DiscoverAction::BrowseDiscoverTopRanked)
        | AppAction::Discover(DiscoverAction::SetDiscoverGenre(_))
        | AppAction::Discover(DiscoverAction::SetDiscoverIndexYear(_))
        | AppAction::Discover(DiscoverAction::SetDiscoverIndexQuarter(_))
        | AppAction::Discover(DiscoverAction::SetDiscoverSort(_)) => &[Discover],

        AppAction::Discover(DiscoverAction::RetryBangumiHydration) => &[Discover, Tracking],

        // The collection drives the follow rules listed under downloads.
        AppAction::Tracking(TrackingAction::SetSubjectCollection { .. }) => {
            &[Tracking, Schedule, Discover, Library, Cache]
        }

        AppAction::Tracking(TrackingAction::FollowAllAiring)
        | AppAction::Tracking(TrackingAction::SetFollowMode(_))
        | AppAction::Tracking(TrackingAction::SetSubjectFollowMode { .. }) => {
            &[Tracking, Cache, Settings]
        }

        AppAction::Tracking(TrackingAction::UpdateSubjectReview { .. })
        | AppAction::Tracking(TrackingAction::SetEpisodeStatus { .. })
        | AppAction::Tracking(TrackingAction::QuickCheckInNext(_))
        | AppAction::Playback(PlaybackAction::MarkCurrentEpisodeWatched)
        | AppAction::Tracking(TrackingAction::ConfirmMergeLocalToBangumi) => {
            &[Tracking, Schedule, Discover, Library, Cache]
        }

        AppAction::Download(DownloadAction::SetCacheSection(_))
        | AppAction::Download(DownloadAction::SelectDownload(_))
        | AppAction::Download(DownloadAction::SetDownloadFilter(_))
        | AppAction::Download(DownloadAction::SetDownloadSearch(_))
        | AppAction::Download(DownloadAction::SelectDownloadInspectorTab(_))
        | AppAction::Download(DownloadAction::ToggleCacheInspector)
        | AppAction::Download(DownloadAction::PauseDownload(_))
        | AppAction::Download(DownloadAction::ResumeDownload(_))
        | AppAction::Download(DownloadAction::SetDownloadSelecting(_))
        | AppAction::Download(DownloadAction::ToggleDownloadSelected(_))
        | AppAction::Download(DownloadAction::ToggleAllDownloadsSelected)
        | AppAction::Download(DownloadAction::PauseSelectedDownloads)
        | AppAction::Download(DownloadAction::ResumeSelectedDownloads)
        | AppAction::Download(DownloadAction::PauseAllDownloads)
        | AppAction::Download(DownloadAction::ResumeAllDownloads)
        | AppAction::Download(DownloadAction::SetFilePriority { .. })
        | AppAction::Download(DownloadAction::SetSequentialDownload(_))
        | AppAction::Rss(RssAction::SaveRssRule(_))
        | AppAction::Rss(RssAction::DeleteRssRule(_))
        | AppAction::Rss(RssAction::ToggleRssRuleEnabled(_))
        | AppAction::Rss(RssAction::TriggerRssCheckNow)
        | AppAction::Rss(RssAction::SetRssPollIntervalMins(_))
        | AppAction::Rss(RssAction::SetRssWindowsNotifications(_)) => &[Cache],

        AppAction::Download(DownloadAction::RemoveDownload { .. })
        | AppAction::Download(DownloadAction::ConfirmDeleteDialog)
        | AppAction::Library(LibraryAction::RemoveLibraryEntry { .. })
        | AppAction::Download(DownloadAction::PromoteDownloadToPermanent(_))
        | AppAction::Download(DownloadAction::EnqueueDownload(_))
        | AppAction::Download(DownloadAction::BatchCacheUnwatched(_))
        | AppAction::Download(DownloadAction::ClearStreamCache)
        | AppAction::Download(DownloadAction::HardlinkDownload(_))
        | AppAction::Download(DownloadAction::PromoteActiveStreamToPermanent)
        | AppAction::Download(DownloadAction::PromoteSubjectStreamToPermanent(_))
        | AppAction::Download(DownloadAction::CacheSingleEpisode { .. }) => {
            &[Cache, Library, Tracking]
        }

        AppAction::Library(LibraryAction::SetLibraryFilter(_))
        | AppAction::Library(LibraryAction::SetLibraryViewMode(_))
        | AppAction::Library(LibraryAction::SetLocalLibrarySearch(_))
        | AppAction::Library(LibraryAction::SetLocalLibrarySort(_))
        | AppAction::Library(LibraryAction::AddUserLibraryPath(_))
        | AppAction::Library(LibraryAction::RemoveUserLibraryPath(_))
        | AppAction::Library(LibraryAction::BindLocalGroupToBangumi { .. })
        | AppAction::Library(LibraryAction::UnbindLocalGroup(_))
        | AppAction::Library(LibraryAction::RescanLocalLibrary) => &[Library, Tracking],

        AppAction::Download(DownloadAction::SetStreamCacheQuota(_))
        | AppAction::Download(DownloadAction::SetSpeedCaps { .. })
        | AppAction::Download(DownloadAction::SetSpeedScheduleHours { .. })
        | AppAction::Download(DownloadAction::SetSpeedLimitMode(_))
        | AppAction::Download(DownloadAction::SetStreamCacheDir(_))
        | AppAction::Download(DownloadAction::SetPermanentLibraryDir(_))
        | AppAction::Download(DownloadAction::ResetDownloadDirsToDefault)
        | AppAction::Download(DownloadAction::SetDhtEnabled(_))
        | AppAction::Download(DownloadAction::SetMaxActiveDownloads(_))
        | AppAction::Download(DownloadAction::SetAutoHardlink(_)) => &[Settings, Cache],

        AppAction::Shell(ShellAction::SetSettingsSection(_))
        | AppAction::Source(SourceAction::ToggleStreamingSource { .. })
        | AppAction::Danmaku(DanmakuAction::SetDanmakuAppSecret(_))
        | AppAction::Danmaku(DanmakuAction::SetDanmakuAppId(_))
        | AppAction::Danmaku(DanmakuAction::SetDanmakuApiBaseUrl(_))
        | AppAction::Danmaku(DanmakuAction::SetDanmakuRuleDraftKind(_))
        | AppAction::Danmaku(DanmakuAction::SetDanmakuRuleDraftPattern(_))
        | AppAction::Danmaku(DanmakuAction::AddDanmakuRule)
        | AppAction::Danmaku(DanmakuAction::SetDanmakuRuleEnabled { .. })
        | AppAction::Danmaku(DanmakuAction::RemoveDanmakuRule(_))
        | AppAction::Settings(SettingsAction::ExportBackup(_))
        | AppAction::Settings(SettingsAction::SetCheckUpdatesOnStart(_))
        | AppAction::Settings(SettingsAction::CheckForUpdates)
        | AppAction::Settings(SettingsAction::DownloadUpdate)
        | AppAction::Settings(SettingsAction::InstallUpdate)
        | AppAction::Source(SourceAction::RemoveStreamingSource(_))
        | AppAction::Source(SourceAction::TestStreamingSource(_))
        | AppAction::Source(SourceAction::UpsertStreamingSource(_))
        | AppAction::Source(SourceAction::ResetDefaultStreamingSources)
        | AppAction::Source(SourceAction::ImportSourcesFromJson(_))
        | AppAction::Source(SourceAction::AddSourceSubscription { .. })
        | AppAction::Source(SourceAction::ToggleSourceSubscription { .. })
        | AppAction::Source(SourceAction::RefreshSourceSubscription(_))
        | AppAction::Source(SourceAction::RefreshAllSourceSubscriptions)
        | AppAction::Source(SourceAction::RemoveSourceSubscription(_))
        | AppAction::Playback(PlaybackAction::SetDx12ZeroCopy(_))
        | AppAction::Playback(PlaybackAction::SetAspectRatio(_))
        | AppAction::Playback(PlaybackAction::CycleAspectRatio)
        | AppAction::Playback(PlaybackAction::ReloadPlayerRuntime)
        | AppAction::Playback(PlaybackAction::InstallLibmpvRuntime)
        | AppAction::Playback(PlaybackAction::RetryCurrentPlaybackSource)
        | AppAction::Playback(PlaybackAction::SetCustomLibmpvPath(_))
        | AppAction::Playback(PlaybackAction::SetSuperResolution(_))
        | AppAction::Playback(PlaybackAction::SetVsrQuality(_))
        | AppAction::Playback(PlaybackAction::SetAnime4kPreset(_))
        | AppAction::Playback(PlaybackAction::SetHdrMode(_))
        | AppAction::Playback(PlaybackAction::CycleSuperResolution)
        | AppAction::Playback(PlaybackAction::CycleHdrMode)
        | AppAction::Playback(PlaybackAction::SetDefaultPlaybackSpeed(_))
        | AppAction::Playback(PlaybackAction::SetAutoPlayNext(_))
        | AppAction::Playback(PlaybackAction::SetAutoMarkWatched(_))
        | AppAction::Playback(PlaybackAction::SetAutoMarkThreshold(_))
        | AppAction::Settings(SettingsAction::SetProxyMode(_))
        | AppAction::Settings(SettingsAction::SetProxyProtocol(_))
        | AppAction::Settings(SettingsAction::SetProxyHost(_))
        | AppAction::Settings(SettingsAction::SetProxyPort(_))
        | AppAction::Settings(SettingsAction::SetProxyUsername(_))
        | AppAction::Settings(SettingsAction::SetProxyPassword(_))
        | AppAction::Settings(SettingsAction::SetProxyBtSocks5(_))
        | AppAction::Settings(SettingsAction::TestProxyConnectivity)
        | AppAction::Settings(SettingsAction::SaveSettings)
        | AppAction::Source(SourceAction::SetPreferredFansubGroups(_))
        | AppAction::Source(SourceAction::SetPreferredSubtitleLangs(_))
        | AppAction::Playback(PlaybackAction::SetAutoSkipOpEd(_))
        | AppAction::Playback(PlaybackAction::SetFixedSkipSecs(_))
        | AppAction::Shell(ShellAction::ToggleSettingsShowAllSources)
        | AppAction::Settings(SettingsAction::SetCloseBehavior(_))
        | AppAction::Settings(SettingsAction::SetAutoStart(_))
        | AppAction::Settings(SettingsAction::SetStartMinimized(_)) => &[Settings],

        AppAction::Shell(ShellAction::ResetOnboarding) => &[Tracking, Settings],

        AppAction::Shell(ShellAction::ConfirmMinimizeToTray { remember })
        | AppAction::Shell(ShellAction::ConfirmExitApp { remember }) => {
            if *remember {
                &[Settings]
            } else {
                &[]
            }
        }

        AppAction::Settings(SettingsAction::SetTheme(_))
        | AppAction::Settings(SettingsAction::SetWindowMaterial(_))
        | AppAction::Settings(SettingsAction::ReloadSettings)
        | AppAction::Settings(SettingsAction::ImportBackup(_))
        | AppAction::Account(AccountAction::SubmitBangumiTokenLogin)
        | AppAction::Account(AccountAction::StartBangumiOAuthLogin)
        | AppAction::Account(AccountAction::CancelBangumiOAuthLogin)
        | AppAction::Account(AccountAction::SyncBangumiCollections)
        | AppAction::Account(AccountAction::ConnectBangumiToken { .. })
        | AppAction::Account(AccountAction::DisconnectBangumi)
        | AppAction::Shell(ShellAction::ExecuteCommand(_)) => &CachedPageKey::ALL,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anineko_app::{AspectRatioMode, ModalKind, WatchOverlayPanel};

    fn refresh(action: &AppAction, route: Route, mounted: bool) -> Refresh {
        ActionEffects::classify(action, route, mounted).refresh
    }

    #[test]
    fn closing_any_modal_keeps_the_page_mounted() {
        for kind in ModalKind::ALL {
            let action = kind.close_action();
            assert_eq!(
                refresh(&action, Route::Tracking, false),
                Refresh::OverlayOnly,
                "{kind:?}"
            );
            assert!(stale_pages(&action).is_empty(), "{kind:?}");
        }
    }

    #[test]
    fn watch_controls_update_in_place_only_while_watch_is_mounted() {
        let watch = Route::Watch(1);
        for (action, update) in [
            (
                AppAction::Playback(PlaybackAction::SetSubtitleDelay(0.5)),
                WatchUpdate::Panel,
            ),
            (
                AppAction::Playback(PlaybackAction::SetAspectRatio(AspectRatioMode::Ratio16x9)),
                WatchUpdate::Panel,
            ),
            (
                AppAction::Playback(PlaybackAction::ToggleWatchOverlayPanel(
                    WatchOverlayPanel::Tracks,
                )),
                WatchUpdate::Panel,
            ),
            (
                AppAction::Playback(PlaybackAction::TogglePlayback),
                WatchUpdate::Transport,
            ),
        ] {
            assert_eq!(refresh(&action, watch, true), Refresh::WatchInPlace(update));
            assert_eq!(refresh(&action, watch, false), Refresh::Page);
            assert_eq!(refresh(&action, Route::Settings, true), Refresh::Page);
        }
    }

    #[test]
    fn typing_in_settings_never_rebuilds_the_page_but_marks_it_stale() {
        let action = AppAction::Danmaku(DanmakuAction::SetDanmakuAppId("id".into()));
        assert_eq!(refresh(&action, Route::Settings, false), Refresh::TextField);
        assert_eq!(stale_pages(&action), &[CachedPageKey::Settings]);
    }

    #[test]
    fn checking_in_an_episode_refreshes_every_page_that_shows_progress() {
        let pages = stale_pages(&AppAction::Tracking(TrackingAction::QuickCheckInNext(1)));
        for key in [
            CachedPageKey::Tracking,
            CachedPageKey::Schedule,
            CachedPageKey::Discover,
        ] {
            assert!(pages.contains(&key), "{key:?}");
        }
    }
}
