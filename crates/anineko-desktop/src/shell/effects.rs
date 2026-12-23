//! Pure classification of what an [`AppAction`] can change on screen.
//!
//! Kept free of shell state so the rules are unit-testable; `apply_action` only executes them.

use anineko_app::{AppAction, Route};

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
                AppAction::SubmitBangumiTokenLogin
                    | AppAction::StartBangumiOAuthLogin
                    | AppAction::CancelBangumiOAuthLogin
                    | AppAction::DisconnectBangumi
            ),
            syncs_autostart: matches!(
                action,
                AppAction::SetAutoStart(_) | AppAction::SetStartMinimized(_)
            ),
            retries_failed_covers: matches!(action, AppAction::SyncBangumiCollections),
        }
    }
}

fn is_text_field_edit(action: &AppAction) -> bool {
    matches!(
        action,
        AppAction::SetProxyHost(_)
            | AppAction::SetProxyPort(_)
            | AppAction::SetProxyUsername(_)
            | AppAction::SetProxyPassword(_)
            | AppAction::SetWatchSourceSearchQuery(_)
            | AppAction::SetPreferredFansubGroups(_)
            | AppAction::SetPreferredSubtitleLangs(_)
            | AppAction::SetDanmakuApiBaseUrl(_)
            | AppAction::SetDanmakuAppId(_)
            | AppAction::SetDanmakuAppSecret(_)
            | AppAction::SetBangumiTokenInput(_)
            | AppAction::SetBangumiOAuthClientId(_)
            | AppAction::SetBangumiOAuthClientSecret(_)
    )
}

fn is_overlay_only(action: &AppAction) -> bool {
    matches!(
        action,
        AppAction::ToggleCommandPalette
            | AppAction::CloseCommandPalette
            | AppAction::SetCommandQuery(_)
            | AppAction::OpenNewDownloadDialog(_)
            | AppAction::CloseNewDownloadDialog
            | AppAction::OpenAddLibraryDialog
            | AppAction::CloseAddLibraryDialog
            | AppAction::OpenBangumiAccountDialog
            | AppAction::CloseBangumiAccountDialog
            | AppAction::SetBangumiAuthMethod(_)
            | AppAction::OpenDeleteDownloadDialog(_)
            | AppAction::OpenDeleteLibraryEntryDialog(_)
            | AppAction::OpenDeleteUserLibraryDirDialog(_)
            | AppAction::OpenDeleteRssRuleDialog(_)
            | AppAction::OpenDeleteStreamingSourceDialog(_)
            | AppAction::OpenDeleteSourceSubscriptionDialog(_)
            | AppAction::SetDeleteConfirmRemoveFiles(_)
            | AppAction::CloseDeleteConfirmDialog
            | AppAction::OpenSourceDialog(_)
            | AppAction::EditStreamingSource(_)
            | AppAction::CloseSourceDialog
            | AppAction::SetSourceDialogTab(_)
            | AppAction::OpenRssRuleDialog(_)
            | AppAction::CloseRssRuleDialog
            | AppAction::OpenHomeLayoutDialog
            | AppAction::CloseHomeLayoutDialog
            | AppAction::OpenLocalEpisodesDrawer(_)
            | AppAction::CloseLocalEpisodesDrawer
            | AppAction::OpenBangumiBindDialog { .. }
            | AppAction::CloseBangumiBindDialog
            | AppAction::SetBangumiBindQuery(_)
            | AppAction::DismissLocalBangumiMerge
            | AppAction::OpenCloseConfirmDialog
            | AppAction::CloseCloseConfirmDialog
            | AppAction::ConfirmMinimizeToTray { .. }
            | AppAction::ConfirmExitApp { .. }
            | AppAction::DismissToast(_)
    )
}

fn watch_update(action: &AppAction) -> Option<WatchUpdate> {
    match action {
        AppAction::SetWatchStageHovered(hovered) => Some(WatchUpdate::Hover(*hovered)),
        AppAction::ToggleWatchOverlayPanel(_)
        | AppAction::CloseWatchOverlayPanel
        | AppAction::ToggleWatchSourceFilters
        | AppAction::SetWatchSourceProtocolFilter(_)
        | AppAction::SetWatchSourceResolutionFilter(_)
        | AppAction::SetWatchSourceSubtitleFilter(_)
        | AppAction::SetWatchSourceFansubFilter(_)
        | AppAction::ClearWatchSourceFilters
        | AppAction::TriggerWatchSourceCustomSearch
        | AppAction::SaveWatchSourceAlias
        | AppAction::ToggleDanmaku
        | AppAction::SetDanmakuEnabled(_)
        | AppAction::SetDanmakuOpacity(_)
        | AppAction::SetDanmakuDensity(_)
        | AppAction::SetDanmakuFontSize(_)
        | AppAction::SetDanmakuModeFilter { .. }
        | AppAction::ImportLocalDanmakuFile(_)
        | AppAction::SendLocalDanmaku(_)
        | AppAction::ReloadDanmaku
        | AppAction::SetEpisodeDisplayMode(_)
        | AppAction::SelectWatchSideTab(_)
        | AppAction::SetSubtitleDelay(_)
        | AppAction::SetSubtitleScale(_)
        | AppAction::SetAspectRatio(_)
        | AppAction::CycleAspectRatio => Some(WatchUpdate::Panel),
        AppAction::SeekPlayback(_)
        | AppAction::SeekRelative(_)
        | AppAction::SetVolume(_)
        | AppAction::AdjustVolume(_)
        | AppAction::ToggleMute
        | AppAction::TogglePlayback
        | AppAction::SetPlaybackPlaying(_)
        | AppAction::StopPlayback => Some(WatchUpdate::Transport),
        _ => None,
    }
}

/// KeepAlive pages whose cached view is stale after `action`.
///
/// The match is exhaustive on purpose: a new action does not compile until its reach is stated.
pub(super) fn stale_pages(action: &AppAction) -> &'static [CachedPageKey] {
    use CachedPageKey::{Cache, Discover, Library, Schedule, Settings, Tracking};
    match action {
        AppAction::Navigate(_)
        | AppAction::GoBack
        | AppAction::GoForward
        | AppAction::OpenAnimeDetail(_)
        | AppAction::ToggleSidebarExpanded
        | AppAction::CycleTheme
        | AppAction::OpenHomeLayoutDialog
        | AppAction::CloseHomeLayoutDialog
        | AppAction::OpenLocalEpisodesDrawer(_)
        | AppAction::CloseLocalEpisodesDrawer
        | AppAction::OpenBangumiBindDialog { .. }
        | AppAction::CloseBangumiBindDialog
        | AppAction::SetBangumiBindQuery(_)
        | AppAction::TogglePlayback
        | AppAction::SetPlaybackPlaying(_)
        | AppAction::StopPlayback
        | AppAction::SeekPlayback(_)
        | AppAction::SeekRelative(_)
        | AppAction::SetVolume(_)
        | AppAction::AdjustVolume(_)
        | AppAction::ToggleMute
        | AppAction::SetPlaybackSpeed(_)
        | AppAction::CyclePlaybackSpeed(_)
        | AppAction::SelectAudioTrack(_)
        | AppAction::SelectSubtitleTrack(_)
        | AppAction::CycleAudioTrack
        | AppAction::CycleSubtitleTrack
        | AppAction::AddExternalSubtitle(_)
        | AppAction::ToggleWatchOverlayPanel(_)
        | AppAction::CloseWatchOverlayPanel
        | AppAction::CancelAutoNext
        | AppAction::TriggerAutoNextNow
        | AppAction::PlayNextEpisode
        | AppAction::PlayPreviousEpisode
        | AppAction::SelectWatchSideTab(_)
        | AppAction::SetEpisodeDisplayMode(_)
        | AppAction::SetDetailEpisodeMode(_)
        | AppAction::SetWatchViewportMode(_)
        | AppAction::TogglePageFullscreen
        | AppAction::ToggleMonitorFullscreen
        | AppAction::TogglePip
        | AppAction::ExitSpecialViewportMode
        | AppAction::ClosePipAndPause
        | AppAction::SetWatchStageHovered(_)
        | AppAction::SkipOpEd
        | AppAction::LoadMoreDetailEpisodes
        | AppAction::OpenAddLibraryDialog
        | AppAction::CloseAddLibraryDialog
        | AppAction::OpenBangumiAccountDialog
        | AppAction::CloseBangumiAccountDialog
        | AppAction::SetBangumiAuthMethod(_)
        | AppAction::SetBangumiTokenInput(_)
        | AppAction::SetBangumiOAuthClientId(_)
        | AppAction::SetBangumiOAuthClientSecret(_)
        | AppAction::ToggleCommandPalette
        | AppAction::CloseCommandPalette
        | AppAction::SetCommandQuery(_)
        | AppAction::OpenNewDownloadDialog(_)
        | AppAction::CloseNewDownloadDialog
        | AppAction::DismissToast(_)
        | AppAction::OpenSourceDialog(_)
        | AppAction::CloseSourceDialog
        | AppAction::SetSourceDialogTab(_)
        | AppAction::OpenDeleteDownloadDialog(_)
        | AppAction::OpenDeleteLibraryEntryDialog(_)
        | AppAction::OpenDeleteUserLibraryDirDialog(_)
        | AppAction::OpenDeleteRssRuleDialog(_)
        | AppAction::OpenDeleteStreamingSourceDialog(_)
        | AppAction::OpenDeleteSourceSubscriptionDialog(_)
        | AppAction::SetDeleteConfirmRemoveFiles(_)
        | AppAction::CloseDeleteConfirmDialog
        | AppAction::EditStreamingSource(_)
        | AppAction::OpenRssRuleDialog(_)
        | AppAction::CloseRssRuleDialog
        | AppAction::DismissLocalBangumiMerge
        | AppAction::SetWatchSourceSearchQuery(_)
        | AppAction::TriggerWatchSourceCustomSearch
        | AppAction::SaveWatchSourceAlias
        | AppAction::SetWatchSourceProtocolFilter(_)
        | AppAction::SetWatchSourceResolutionFilter(_)
        | AppAction::SetWatchSourceSubtitleFilter(_)
        | AppAction::SetWatchSourceFansubFilter(_)
        | AppAction::ClearWatchSourceFilters
        | AppAction::ToggleWatchSourceFilters
        | AppAction::RefreshEpisodeSources { .. }
        | AppAction::SetWatchViewportSize { .. }
        | AppAction::TakeScreenshot
        | AppAction::SetSubtitleDelay(_)
        | AppAction::SetSubtitleScale(_)
        | AppAction::ToggleDanmaku
        | AppAction::SetDanmakuEnabled(_)
        | AppAction::SetDanmakuOpacity(_)
        | AppAction::SetDanmakuDensity(_)
        | AppAction::SetDanmakuFontSize(_)
        | AppAction::SetDanmakuModeFilter { .. }
        | AppAction::ImportLocalDanmakuFile(_)
        | AppAction::SendLocalDanmaku(_)
        | AppAction::ReloadDanmaku
        | AppAction::RetrySubjectDetail(_)
        | AppAction::RetryFailedCovers
        | AppAction::OpenCloseConfirmDialog
        | AppAction::CloseCloseConfirmDialog => &[],

        AppAction::PlayEpisode { .. }
        | AppAction::PlayLocalFile { .. }
        | AppAction::ResumeWatchHistory(_)
        | AppAction::PlayDownloadTask(_)
        | AppAction::ToggleHomeSection(_)
        | AppAction::MoveHomeSection { .. }
        | AppAction::ReorderHomeSection { .. }
        | AppAction::ResetHomeSections
        | AppAction::DismissOnboarding
        | AppAction::SetCollectionTab(_)
        | AppAction::OpenTrackingHistoryTab
        | AppAction::SetTrackingViewMode(_)
        | AppAction::RemoveWatchHistoryEntry(_)
        | AppAction::ClearWatchHistory
        | AppAction::LoadMoreTracking => &[Tracking],

        AppAction::SetScheduleWatchingOnly(_)
        | AppAction::SetScheduleSelectedDay(_)
        | AppAction::SetScheduleViewMode(_) => &[Schedule],

        AppAction::SetDiscoverHeroIndex(_)
        | AppAction::SetDiscoverTab(_)
        | AppAction::SearchBangumi(_)
        | AppAction::LoadMoreDiscover
        | AppAction::RetryDiscoverQuery
        | AppAction::SetDiscoverSeasonYear(_)
        | AppAction::SetDiscoverQuarter(_)
        | AppAction::SelectFeaturedSeason { .. }
        | AppAction::BrowseDiscoverSeason { .. }
        | AppAction::SetFeaturedGenre(_)
        | AppAction::BrowseDiscoverGenre(_)
        | AppAction::BrowseDiscoverTopRanked
        | AppAction::SetDiscoverGenre(_)
        | AppAction::SetDiscoverIndexYear(_)
        | AppAction::SetDiscoverIndexQuarter(_)
        | AppAction::SetDiscoverSort(_) => &[Discover],

        AppAction::RetryBangumiHydration => &[Discover, Tracking],

        AppAction::SetSubjectCollection { .. }
        | AppAction::UpdateSubjectReview { .. }
        | AppAction::SetEpisodeStatus { .. }
        | AppAction::QuickCheckInNext(_)
        | AppAction::MarkCurrentEpisodeWatched
        | AppAction::ConfirmMergeLocalToBangumi => &[Tracking, Schedule, Discover],

        AppAction::SetCacheSection(_)
        | AppAction::SelectDownload(_)
        | AppAction::SetDownloadFilter(_)
        | AppAction::SetDownloadSearch(_)
        | AppAction::SelectDownloadInspectorTab(_)
        | AppAction::ToggleCacheInspector
        | AppAction::PauseDownload(_)
        | AppAction::ResumeDownload(_)
        | AppAction::PauseAllDownloads
        | AppAction::ResumeAllDownloads
        | AppAction::SetFilePriority { .. }
        | AppAction::SetSequentialDownload(_)
        | AppAction::QuickFollowCurrentAnimeRss
        | AppAction::QuickFollowAnimeRss(_)
        | AppAction::SaveRssRule(_)
        | AppAction::DeleteRssRule(_)
        | AppAction::ToggleRssRuleEnabled(_)
        | AppAction::TriggerRssCheckNow
        | AppAction::SetRssPollIntervalMins(_)
        | AppAction::SetRssWindowsNotifications(_) => &[Cache],

        AppAction::RemoveDownload { .. }
        | AppAction::ConfirmDeleteDialog
        | AppAction::RemoveLibraryEntry { .. }
        | AppAction::PromoteDownloadToPermanent(_)
        | AppAction::EnqueueDownload(_)
        | AppAction::BatchCacheUnwatched(_)
        | AppAction::ClearStreamCache
        | AppAction::HardlinkDownload(_)
        | AppAction::PromoteActiveStreamToPermanent
        | AppAction::PromoteSubjectStreamToPermanent(_)
        | AppAction::CacheSingleEpisode { .. } => &[Cache, Library, Tracking],

        AppAction::SetLibraryFilter(_)
        | AppAction::SetLibraryViewMode(_)
        | AppAction::SetLocalLibrarySearch(_)
        | AppAction::SetLocalLibrarySort(_)
        | AppAction::AddUserLibraryPath(_)
        | AppAction::RemoveUserLibraryPath(_)
        | AppAction::BindLocalGroupToBangumi { .. }
        | AppAction::UnbindLocalGroup(_)
        | AppAction::RescanLocalLibrary => &[Library, Tracking],

        AppAction::SetStreamCacheQuota(_)
        | AppAction::SetSpeedCaps { .. }
        | AppAction::SetSpeedScheduleHours { .. }
        | AppAction::SetSpeedLimitMode(_)
        | AppAction::SetStreamCacheDir(_)
        | AppAction::SetPermanentLibraryDir(_)
        | AppAction::ResetDownloadDirsToDefault
        | AppAction::SetDhtEnabled(_)
        | AppAction::SetAutoHardlink(_) => &[Settings, Cache],

        AppAction::SetSettingsSection(_)
        | AppAction::ToggleStreamingSource { .. }
        | AppAction::SetDanmakuAppSecret(_)
        | AppAction::SetDanmakuAppId(_)
        | AppAction::SetDanmakuApiBaseUrl(_)
        | AppAction::RemoveStreamingSource(_)
        | AppAction::TestStreamingSource(_)
        | AppAction::UpsertStreamingSource(_)
        | AppAction::ResetDefaultStreamingSources
        | AppAction::ImportSourcesFromJson(_)
        | AppAction::AddSourceSubscription { .. }
        | AppAction::ToggleSourceSubscription { .. }
        | AppAction::RefreshSourceSubscription(_)
        | AppAction::RefreshAllSourceSubscriptions
        | AppAction::RemoveSourceSubscription(_)
        | AppAction::SetDx12ZeroCopy(_)
        | AppAction::SetAspectRatio(_)
        | AppAction::CycleAspectRatio
        | AppAction::ReloadPlayerRuntime
        | AppAction::InstallLibmpvRuntime
        | AppAction::RetryCurrentPlaybackSource
        | AppAction::SetCustomLibmpvPath(_)
        | AppAction::SetSuperResolution(_)
        | AppAction::SetVsrQuality(_)
        | AppAction::SetAnime4kPreset(_)
        | AppAction::SetHdrMode(_)
        | AppAction::CycleSuperResolution
        | AppAction::CycleHdrMode
        | AppAction::SetDefaultPlaybackSpeed(_)
        | AppAction::SetAutoPlayNext(_)
        | AppAction::SetAutoMarkWatched(_)
        | AppAction::SetAutoMarkThreshold(_)
        | AppAction::SetProxyMode(_)
        | AppAction::SetProxyProtocol(_)
        | AppAction::SetProxyHost(_)
        | AppAction::SetProxyPort(_)
        | AppAction::SetProxyUsername(_)
        | AppAction::SetProxyPassword(_)
        | AppAction::SetProxyBtSocks5(_)
        | AppAction::TestProxyConnectivity
        | AppAction::SaveSettings
        | AppAction::SetPreferredFansubGroups(_)
        | AppAction::SetPreferredSubtitleLangs(_)
        | AppAction::SetAutoSkipOpEd(_)
        | AppAction::SetFixedSkipSecs(_)
        | AppAction::ToggleSettingsShowAllSources
        | AppAction::SetCloseBehavior(_)
        | AppAction::SetAutoStart(_)
        | AppAction::SetStartMinimized(_) => &[Settings],

        AppAction::ResetOnboarding => &[Tracking, Settings],

        AppAction::ConfirmMinimizeToTray { remember } | AppAction::ConfirmExitApp { remember } => {
            if *remember {
                &[Settings]
            } else {
                &[]
            }
        }

        AppAction::SetTheme(_)
        | AppAction::SetWindowMaterial(_)
        | AppAction::ReloadSettings
        | AppAction::SubmitBangumiTokenLogin
        | AppAction::StartBangumiOAuthLogin
        | AppAction::CancelBangumiOAuthLogin
        | AppAction::SyncBangumiCollections
        | AppAction::ConnectBangumiToken { .. }
        | AppAction::DisconnectBangumi
        | AppAction::ExecuteCommand(_) => &CachedPageKey::ALL,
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
            (AppAction::SetSubtitleDelay(0.5), WatchUpdate::Panel),
            (
                AppAction::SetAspectRatio(AspectRatioMode::Ratio16x9),
                WatchUpdate::Panel,
            ),
            (
                AppAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Tracks),
                WatchUpdate::Panel,
            ),
            (AppAction::TogglePlayback, WatchUpdate::Transport),
        ] {
            assert_eq!(refresh(&action, watch, true), Refresh::WatchInPlace(update));
            assert_eq!(refresh(&action, watch, false), Refresh::Page);
            assert_eq!(refresh(&action, Route::Settings, true), Refresh::Page);
        }
    }

    #[test]
    fn typing_in_settings_never_rebuilds_the_page_but_marks_it_stale() {
        let action = AppAction::SetDanmakuAppId("id".into());
        assert_eq!(refresh(&action, Route::Settings, false), Refresh::TextField);
        assert_eq!(stale_pages(&action), &[CachedPageKey::Settings]);
    }

    #[test]
    fn checking_in_an_episode_refreshes_every_page_that_shows_progress() {
        let pages = stale_pages(&AppAction::QuickCheckInNext(1));
        for key in [
            CachedPageKey::Tracking,
            CachedPageKey::Schedule,
            CachedPageKey::Discover,
        ] {
            assert!(pages.contains(&key), "{key:?}");
        }
    }
}
