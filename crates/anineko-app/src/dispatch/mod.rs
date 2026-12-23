pub mod download_rss_ops;
pub mod library_ops;
pub mod playback_ops;

use std::path::{Path, PathBuf};

use anineko_core::{
    BangumiAccountConfig, DownloadId, DownloadState, EpisodeStatus, LocalLibraryFilter, ProxyMode,
    RssRuleAction, RssRuleKind, RssSubscriptionRule, SourceSubscriptionConfig, SpeedLimitMode,
    StorageIntent, StreamingSourceKind, SubjectSourceMemory, ThemePreference,
    default_streaming_sources, format_jellyfin_episode_path, normalize_home_sections,
    parse_anime_title, resolve_system_proxy_url,
};
use anineko_media::{MediaTrack, PlaybackState, TrackKind, VideoBackendKind};
use anineko_source::{SourceQuery, parse_animeko_sources_json};

use crate::actions::AppAction;
use crate::formatters::*;
use crate::library;
use crate::persistence::{load_settings, save_settings};
use crate::services::ProxyTestResult;
use crate::state::AninekoApp;
use crate::types::*;

impl AninekoApp {
    /// Dispatches a UI or system [`AppAction`] and updates application state deterministically.
    pub fn dispatch(&mut self, action: AppAction) {
        let was_on_watch = matches!(self.route, Route::Watch(_));
        match action {
            AppAction::Navigate(route) => match route {
                Route::Detail(subject_id) => {
                    self.open_anime_detail(subject_id);
                }
                Route::Watch(subject_id) => {
                    let prev_route = self.route;
                    if !matches!(self.route, Route::Watch(_)) {
                        self.previous_route = self.route;
                    }
                    self.route = Route::Watch(subject_id);
                    self.push_nav_history(prev_route);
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
                            let _ =
                                self.request_episode_sources(subject_id, (ep > 0.0).then_some(ep));
                        }
                    }
                }
                other => {
                    let prev_route = self.route;
                    self.route = other;
                    self.push_nav_history(prev_route);
                }
            },
            AppAction::OpenAnimeDetail(subject_id) => {
                self.open_anime_detail(subject_id);
            }
            AppAction::GoBack => {
                if let Some(target) = self.nav_back_stack.pop() {
                    if self.route != target {
                        self.nav_forward_stack.push(self.route);
                        if self.nav_forward_stack.len() > 50 {
                            self.nav_forward_stack.remove(0);
                        }
                    }
                    if let Route::Detail(sid) = target {
                        self.detail_subject_id = sid;
                    }
                    self.route = target;
                } else {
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
            }
            AppAction::GoForward => {
                if let Some(target) = self.nav_forward_stack.pop() {
                    if self.route != target {
                        self.nav_back_stack.push(self.route);
                        if self.nav_back_stack.len() > 50 {
                            self.nav_back_stack.remove(0);
                        }
                    }
                    if let Route::Detail(sid) = target {
                        self.detail_subject_id = sid;
                    }
                    self.route = target;
                }
            }
            AppAction::ToggleSidebarExpanded => {
                self.settings.sidebar_expanded = !self.settings.sidebar_expanded;
                let _ = save_settings(&self.paths, &self.settings);
            }
            AppAction::DismissOnboarding => {
                self.settings.onboarding_completed = true;
                self.persist_settings_quiet();
            }
            AppAction::SetSettingsSection(section) => {
                self.settings_section = section;
            }
            AppAction::CycleTheme => {
                let next = match self.settings.theme {
                    ThemePreference::System => ThemePreference::Dark,
                    ThemePreference::Dark => ThemePreference::Light,
                    ThemePreference::Light => ThemePreference::System,
                };
                self.settings.theme = next;
                self.persist_settings_quiet();
                self.push_toast(
                    format!(
                        "已切换外观主题：{}",
                        match next {
                            ThemePreference::System => "跟随系统",
                            ThemePreference::Dark => "深色模式",
                            ThemePreference::Light => "浅色模式",
                        }
                    ),
                    None,
                    ToastSeverity::Info,
                );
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
                        .clamp(0, len.saturating_sub(1) as isize)
                        as usize;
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
                        .and_then(|b| self.settings.home_sections.iter().position(|s| s.kind == b))
                        .unwrap_or(self.settings.home_sections.len());
                    self.settings.home_sections.insert(dst_idx, item);
                    let _ = save_settings(&self.paths, &self.settings);
                }
            }
            AppAction::ResetHomeSections => {
                self.settings.home_sections = anineko_core::default_home_sections();
                let _ = save_settings(&self.paths, &self.settings);
            }
            AppAction::SetDiscoverHeroIndex(idx) => {
                self.discover_hero_index = idx;
            }
            AppAction::SetScheduleWatchingOnly(only) => {
                self.schedule_watching_only = only;
            }
            AppAction::SetScheduleSelectedDay(day) => {
                self.schedule_selected_day = day;
            }
            AppAction::SetScheduleViewMode(mode) => {
                self.schedule_view_mode = mode;
            }
            AppAction::SetDiscoverTab(tab) => {
                self.discover_tab = tab;
                match tab {
                    DiscoverTab::Seasonal => {
                        if self.discover_season_year == DiscoverSeasonYear::All {
                            self.discover_season_year =
                                DiscoverSeasonYear::Year(current_year_and_quarter_utc().0);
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
                    DiscoverTab::Featured => {}
                }
            }
            AppAction::SearchBangumi(query) => {
                let trimmed = query.trim().to_owned();
                let prev_route = self.route;
                self.discover_search_query = trimmed;
                self.discover_search_results = None;
                self.route = Route::Discover;
                self.push_nav_history(prev_route);
                self.discover_tab = DiscoverTab::Index;
                self.trigger_index_query();
            }
            AppAction::LoadMoreDiscover => match self.discover_tab {
                DiscoverTab::Seasonal => {
                    if self.pending_season_query_id.is_none() {
                        let offset = self.discover_season_results.as_ref().map_or(0, Vec::len);
                        if offset > 0 {
                            self.trigger_season_query_page(offset);
                        } else {
                            self.trigger_season_query();
                        }
                    }
                }
                DiscoverTab::Index => {
                    if self.pending_index_query_id.is_none() {
                        let offset = self.discover_search_results.as_ref().map_or(0, Vec::len);
                        if offset > 0 {
                            self.trigger_index_query_page(offset);
                        } else {
                            self.trigger_index_query();
                        }
                    }
                }
                DiscoverTab::Featured => {}
            },
            AppAction::RetryDiscoverQuery => {
                if self.services.is_live_runtime()
                    && !self.bangumi_hydrated
                    && !self.bangumi_hydrating
                {
                    self.bangumi_hydration_error = None;
                    self.hydration_retry_requested = true;
                }
                match self.discover_tab {
                    DiscoverTab::Featured => {
                        self.trigger_season_query();
                        self.trigger_featured_genre_query();
                    }
                    DiscoverTab::Seasonal => self.trigger_season_query(),
                    DiscoverTab::Index => self.trigger_index_query(),
                }
            }
            AppAction::RetrySubjectDetail(subject_id) => {
                self.detail_load_error = None;
                if !is_synthetic_local_subject_id(subject_id) {
                    let _ = self.services.request_refresh_subject_detail(subject_id);
                }
                let _ = self.request_episode_sources(subject_id, None);
            }
            AppAction::RetryBangumiHydration => {
                self.bangumi_hydration_error = None;
                self.hydration_retry_requested = true;
                self.cover_retry_requested = true;
            }
            AppAction::RetryFailedCovers => {
                self.cover_retry_requested = true;
            }
            AppAction::UpdateSubjectReview {
                subject_id,
                rate,
                comment,
                tags,
            } => {
                let clean_rate = rate.filter(|&r| (1..=10).contains(&r));
                let clean_comment = comment
                    .map(|c| c.trim().to_owned())
                    .filter(|c| !c.is_empty());
                let clean_tags: Vec<String> = tags
                    .into_iter()
                    .map(|t| t.trim().to_owned())
                    .filter(|t| !t.is_empty())
                    .collect();
                let (status, subject_clone) = if let Some(subject) = self.subject_mut(subject_id) {
                    let status = subject
                        .collection
                        .unwrap_or(anineko_core::CollectionStatus::Watching);
                    subject.collection = Some(status);
                    subject.user_rate = clean_rate;
                    subject.user_comment = clean_comment.clone();
                    subject.user_tags = clean_tags.clone();
                    (status, Some(subject.clone()))
                } else {
                    (anineko_core::CollectionStatus::Watching, None)
                };
                self.bump_catalog_revision();
                if let Some(sub) = &subject_clone
                    && !is_synthetic_local_subject_id(subject_id)
                {
                    self.services.ensure_cached_subject(sub);
                }
                if !self.settings.bangumi.connected {
                    self.local_tracking.collections.insert(subject_id, status);
                    self.save_local_tracking();
                }
                if !is_synthetic_local_subject_id(subject_id) {
                    self.services.on_subject_review_updated(
                        subject_id,
                        status,
                        clean_rate,
                        clean_comment,
                        clean_tags,
                    );
                }
                self.push_toast("已保存评分与短评", None, ToastSeverity::Success);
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
                let prev_route = self.route;
                self.discover_season_year = year;
                self.discover_quarter = quarter;
                self.discover_season_results = None;
                self.route = Route::Discover;
                self.push_nav_history(prev_route);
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
                let prev_route = self.route;
                let cleaned = genre.trim().to_owned();
                self.discover_search_query.clear();
                self.discover_genre = (!cleaned.is_empty()).then_some(cleaned);
                self.discover_index_year = DiscoverSeasonYear::All;
                self.discover_index_quarter = DiscoverQuarter::All;
                self.discover_sort = DiscoverSort::Recommended;
                self.discover_search_results = None;
                self.route = Route::Discover;
                self.push_nav_history(prev_route);
                self.discover_tab = DiscoverTab::Index;
                self.trigger_index_query();
            }
            AppAction::BrowseDiscoverTopRanked => {
                let prev_route = self.route;
                self.discover_search_query.clear();
                self.discover_genre = None;
                self.discover_index_year = DiscoverSeasonYear::All;
                self.discover_index_quarter = DiscoverQuarter::All;
                self.discover_sort = DiscoverSort::Rank;
                self.discover_search_results = None;
                self.route = Route::Discover;
                self.push_nav_history(prev_route);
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
                    DiscoverTab::Featured => {}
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
                    if !is_synthetic_local_subject_id(subject_id)
                        && (is_cloud || !self.services.is_live_bangumi_service())
                    {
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
                    if !is_synthetic_local_subject_id(subject_id)
                        && (is_cloud || !self.services.is_live_bangumi_service())
                    {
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
                            if !catalog_ep_has_local_file && let Some(path) = entry_local_exists {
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
                let prev_route = self.route;
                if !matches!(self.route, Route::Watch(_)) {
                    self.previous_route = self.route;
                }
                let opened_local_file =
                    self.activate_watch_subject(subject_id, episode_id, source_id.as_deref(), true);
                self.route = Route::Watch(subject_id);
                self.push_nav_history(prev_route);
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
                self.set_watch_osd(if target_playing {
                    "继续播放"
                } else {
                    "已暂停"
                });
            }
            AppAction::SetPlaybackPlaying(playing) => {
                self.set_playback_playing(playing);
                self.set_watch_osd(if playing { "播放" } else { "暂停" });
            }
            AppAction::StopPlayback => {
                self.save_current_playback_resume(true);
                self.playback.auto_next_countdown_secs = None;
                self.playback.state = PlaybackState::Paused;
                self.playback_bt_stall_since = None;
                self.services.on_playback_set_playing(false);
                if let Some(dl_id) = self.playback.download_id.take() {
                    self.services.on_stop_streaming(&dl_id);
                }
                self.clear_danmaku_overlay();
                self.seek_playback_to(0.0);
            }
            AppAction::SeekPlayback(pos) => {
                self.seek_playback_to(pos);
                self.set_watch_osd(format!("跳转至 {}", format_mm_ss(pos)));
            }
            AppAction::SeekRelative(delta) => {
                let target = self.playback.position_secs + delta;
                self.seek_playback_to(target);
                self.set_watch_osd(if delta >= 0.0 {
                    format!("快进 +{}s", delta.round() as i64)
                } else {
                    format!("快退 {}s", delta.round() as i64)
                });
            }
            AppAction::SetVolume(vol) => {
                self.set_playback_volume(vol);
                self.set_watch_osd(format!("音量 {:.0}%", self.playback.volume * 100.0));
            }
            AppAction::AdjustVolume(delta) => {
                let base = if self.playback.muted {
                    0.0
                } else {
                    self.playback.volume
                };
                self.set_playback_volume(base + delta);
                self.set_watch_osd(if self.playback.muted {
                    "已静音".to_owned()
                } else {
                    format!("音量 {:.0}%", self.playback.volume * 100.0)
                });
            }
            AppAction::ToggleMute => {
                self.playback.muted = !self.playback.muted;
                let effective = if self.playback.muted {
                    0.0
                } else {
                    self.playback.volume
                };
                self.services.on_playback_volume(effective);
                self.set_watch_osd(if self.playback.muted {
                    "已静音".to_owned()
                } else {
                    format!("取消静音 · {:.0}%", self.playback.volume * 100.0)
                });
            }
            AppAction::SetPlaybackSpeed(speed) => {
                self.apply_playback_speed(speed);
                self.set_watch_osd(format!("倍速 {:.2}x", self.playback.speed));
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
                self.set_watch_osd(format!("倍速 {next_speed:.2}x"));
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
            AppAction::PromoteSubjectStreamToPermanent(subject_id) => {
                if let Some(id) = self
                    .playback
                    .download_id
                    .clone()
                    .filter(|_| self.playback.subject_id == subject_id)
                    .or_else(|| {
                        self.catalog
                            .downloads
                            .iter()
                            .find(|d| {
                                d.subject_id == Some(subject_id)
                                    && d.intent == StorageIntent::StreamCache
                            })
                            .map(|d| d.id.clone())
                    })
                {
                    self.dispatch(AppAction::PromoteDownloadToPermanent(id));
                } else if self
                    .catalog
                    .downloads
                    .iter()
                    .any(|d| d.subject_id == Some(subject_id))
                {
                    self.push_toast("该作品缓存任务已在永久媒体库中", None, ToastSeverity::Info);
                } else {
                    self.push_toast(
                        "该作品暂无可转为永久保留的临时缓存任务",
                        None,
                        ToastSeverity::Info,
                    );
                }
            }
            AppAction::RefreshEpisodeSources {
                subject_id,
                episode_number,
            } => {
                if subject_id > 0 {
                    let _ = self.request_episode_sources(subject_id, episode_number);
                    self.push_toast("正在重新检索本集数据源…", None, ToastSeverity::Info);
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
            AppAction::SetCacheSection(section) => {
                self.cache_section = section;
                match section {
                    CacheViewSection::Tasks => {
                        if self.download_filter == DownloadFilter::RssSubscriptions {
                            self.download_filter = DownloadFilter::All;
                        }
                    }
                    CacheViewSection::RssSubscriptions => {
                        self.download_filter = DownloadFilter::RssSubscriptions;
                    }
                }
            }
            AppAction::SelectDownload(id) => {
                if self.catalog.downloads.iter().any(|d| d.id == id) {
                    // Selecting opens the inspector; selecting the same task again closes it.
                    self.cache_inspector_open = !(self.cache_inspector_open
                        && self.selected_download_id.as_ref() == Some(&id));
                    self.selected_download_id = Some(id);
                }
            }
            AppAction::SetDownloadFilter(filter) => {
                if filter == DownloadFilter::ArchivedLibrary {
                    self.navigate(Route::Library);
                    self.library_filter = LocalLibraryFilter::Cached;
                    return;
                }
                if filter == DownloadFilter::RssSubscriptions {
                    self.cache_section = CacheViewSection::RssSubscriptions;
                    self.download_filter = filter;
                    return;
                }
                self.cache_section = CacheViewSection::Tasks;
                self.download_filter = filter;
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
                } else if let Some(item) = self.local_media_items.iter().find(|i| {
                    library::normalize_path_key(&i.path) == library::normalize_path_key(&file_path)
                }) {
                    let intent = match item.origin {
                        anineko_core::LocalLibraryOrigin::Cached => StorageIntent::PermanentLibrary,
                        anineko_core::LocalLibraryOrigin::UserAdded => StorageIntent::StreamCache,
                    };
                    self.delete_confirm_target = Some(DeleteConfirmTarget::ArchivedFile {
                        title: format!("{} · 第 {} 话", item.title, format_ep(item.episode_number)),
                        file_path: item.path.clone(),
                        intent,
                    });
                    self.delete_confirm_remove_files = false;
                }
            }
            AppAction::OpenDeleteUserLibraryDirDialog(dir_path) => {
                self.delete_confirm_target =
                    Some(DeleteConfirmTarget::UserLibraryDir { path: dir_path });
                self.delete_confirm_remove_files = false;
            }
            AppAction::OpenDeleteRssRuleDialog(rule_id) => {
                if let Some(rule) = self.rss_store.rules.iter().find(|r| r.id == rule_id) {
                    self.delete_confirm_target = Some(DeleteConfirmTarget::RssRule {
                        id: rule.id.clone(),
                        name: rule.name.clone(),
                    });
                    self.delete_confirm_remove_files = false;
                }
            }
            AppAction::OpenDeleteStreamingSourceDialog(source_id) => {
                if let Some(src) = self
                    .settings
                    .streaming_sources
                    .iter()
                    .find(|s| s.id == source_id)
                {
                    self.delete_confirm_target = Some(DeleteConfirmTarget::StreamingSource {
                        id: src.id.clone(),
                        name: src.name.clone(),
                    });
                    self.delete_confirm_remove_files = false;
                }
            }
            AppAction::OpenDeleteSourceSubscriptionDialog(sub_id) => {
                if let Some(sub) = self
                    .settings
                    .source_subscriptions
                    .iter()
                    .find(|s| s.id == sub_id)
                {
                    self.delete_confirm_target = Some(DeleteConfirmTarget::SourceSubscription {
                        id: sub.id.clone(),
                        name: sub.name.clone(),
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
                        DeleteConfirmTarget::UserLibraryDir { path } => {
                            self.dispatch(AppAction::RemoveUserLibraryPath(path));
                        }
                        DeleteConfirmTarget::RssRule { id, .. } => {
                            self.dispatch(AppAction::DeleteRssRule(id));
                        }
                        DeleteConfirmTarget::StreamingSource { id, .. } => {
                            self.dispatch(AppAction::RemoveStreamingSource(id));
                        }
                        DeleteConfirmTarget::SourceSubscription { id, .. } => {
                            self.dispatch(AppAction::RemoveSourceSubscription(id));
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
                let before_lib = self.catalog.library.len();
                let target_key = library::normalize_path_key(&file_path);
                self.catalog
                    .library
                    .retain(|e| library::normalize_path_key(&e.file_path) != target_key);
                let before_items = self.local_media_items.len();
                self.local_media_items
                    .retain(|i| library::normalize_path_key(&i.path) != target_key);
                if self.catalog.library.len() < before_lib
                    || self.local_media_items.len() < before_items
                    || delete_file
                {
                    self.push_toast(
                        if delete_file {
                            "已删除本地媒体文件"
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
                let download = &mut self.settings.download;
                download.speed_limit_mode = mode;
                // Both caps at 0 means "uncapped", which would make manual mode a silent no-op.
                if mode == SpeedLimitMode::Manual
                    && download.manual_max_download_kib_s == 0
                    && download.manual_max_upload_kib_s == 0
                {
                    download.manual_max_download_kib_s = DEFAULT_MANUAL_DOWNLOAD_KIB_S;
                    download.manual_max_upload_kib_s = DEFAULT_MANUAL_UPLOAD_KIB_S;
                }
                // Choosing the mode is the opt-in; the engine ignores a disabled schedule.
                download.schedule.enabled = mode == SpeedLimitMode::Scheduled;
                self.apply_speed_settings();
                let label = speed_limit_summary(&self.settings.download);
                self.push_toast(format!("下载限速：{label}"), None, ToastSeverity::Info);
            }
            AppAction::SetSpeedCaps {
                download_kib_s,
                upload_kib_s,
            } => {
                let download = &mut self.settings.download;
                let (down, up) = match download.speed_limit_mode {
                    SpeedLimitMode::Scheduled => (
                        &mut download.schedule.max_download_kib_s,
                        &mut download.schedule.max_upload_kib_s,
                    ),
                    SpeedLimitMode::Unlimited | SpeedLimitMode::Manual => (
                        &mut download.manual_max_download_kib_s,
                        &mut download.manual_max_upload_kib_s,
                    ),
                };
                *down = download_kib_s.min(MAX_SPEED_LIMIT_KIB_S);
                *up = upload_kib_s.min(MAX_SPEED_LIMIT_KIB_S);
                self.apply_speed_settings();
            }
            AppAction::SetSpeedScheduleHours {
                start_hour,
                end_hour,
            } => {
                let schedule = &mut self.settings.download.schedule;
                schedule.start_hour = start_hour.min(23);
                schedule.end_hour = end_hour.min(23);
                self.apply_speed_settings();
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
                self.services
                    .on_download_runtime_options_changed(&self.settings.download, enabled);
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
            AppAction::SetLocalLibrarySearch(q) => {
                self.local_library_search = q;
            }
            AppAction::SetLocalLibrarySort(sort) => {
                self.local_library_sort = sort;
            }
            AppAction::OpenLocalEpisodesDrawer(group_key) => {
                self.local_episodes_drawer_group = Some(group_key);
            }
            AppAction::CloseLocalEpisodesDrawer => {
                self.local_episodes_drawer_group = None;
            }
            AppAction::OpenBangumiBindDialog {
                group_key,
                initial_query,
            } => {
                let q = initial_query.trim().to_owned();
                self.bangumi_bind_dialog_group = Some(group_key);
                self.bangumi_bind_query = q.clone();
                if self.services.is_live_runtime() && q.chars().count() >= 2 {
                    self.trigger_palette_search(&q);
                }
            }
            AppAction::CloseBangumiBindDialog => {
                self.bangumi_bind_dialog_group = None;
            }
            AppAction::SetBangumiBindQuery(q) => {
                self.bangumi_bind_query = q;
                let trimmed = self.bangumi_bind_query.trim().to_owned();
                if self.services.is_live_runtime() && trimmed.chars().count() >= 2 {
                    self.trigger_palette_search(&trimmed);
                }
            }
            AppAction::BindLocalGroupToBangumi {
                group_key,
                subject_id,
            } => {
                if !group_key.trim().is_empty() && subject_id > 0 {
                    self.local_bindings
                        .bindings
                        .insert(group_key.clone(), subject_id);
                    if let Some(group) = self.find_local_library_group(&group_key) {
                        let title_key =
                            format!("title:{}", library::normalize_title_key(&group.title));
                        let dir_key =
                            format!("dir:{}", library::normalize_path_key(&group.directory));
                        if title_key != "title:" {
                            self.local_bindings.bindings.insert(title_key, subject_id);
                        }
                        if dir_key != "dir:" {
                            self.local_bindings.bindings.insert(dir_key, subject_id);
                        }
                    }
                    let _ =
                        crate::persistence::save_local_bindings(&self.paths, &self.local_bindings);
                    library::resolve_subject_matches_with_bindings(
                        &mut self.local_media_items,
                        &self.catalog.subjects,
                        &self.local_bindings,
                    );
                    library::resolve_library_entry_matches_with_bindings(
                        &mut self.catalog.library,
                        &self.catalog.subjects,
                        &self.local_bindings,
                    );
                    self.bangumi_bind_dialog_group = None;
                    let target_title = self
                        .subject(subject_id)
                        .map(|s| s.display_title().to_owned())
                        .unwrap_or_else(|| format!("条目 #{subject_id}"));
                    self.push_toast(
                        "已手动关联 Bangumi 作品",
                        Some(target_title),
                        ToastSeverity::Success,
                    );
                }
            }
            AppAction::UnbindLocalGroup(group_key) => {
                let mut removed = self.local_bindings.bindings.remove(&group_key).is_some();
                if let Some(group) = self.find_local_library_group(&group_key) {
                    let title_key = format!("title:{}", library::normalize_title_key(&group.title));
                    let dir_key = format!("dir:{}", library::normalize_path_key(&group.directory));
                    removed |= self.local_bindings.bindings.remove(&title_key).is_some();
                    removed |= self.local_bindings.bindings.remove(&dir_key).is_some();
                }
                if removed {
                    let _ =
                        crate::persistence::save_local_bindings(&self.paths, &self.local_bindings);
                    self.rescan_local_library();
                    self.bangumi_bind_dialog_group = None;
                    self.push_toast("已解除本地目录关联", None, ToastSeverity::Info);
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
                let trimmed = self.command_query.trim().to_owned();
                if self.services.is_live_runtime() && trimmed.chars().count() >= 2 {
                    self.trigger_palette_search(&trimmed);
                } else {
                    self.pending_palette_query_id = None;
                    if trimmed.is_empty() {
                        self.command_palette_remote_results.clear();
                    }
                }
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
                self.persist_settings_quiet();
            }
            AppAction::SetWindowMaterial(material) => {
                self.settings.window_material = material;
                self.persist_settings_quiet();
            }
            AppAction::SetAutoHardlink(enabled) => {
                self.settings.download.auto_hardlink_on_complete = enabled;
                self.services.on_download_runtime_options_changed(
                    &self.settings.download,
                    self.sequential_download_enabled,
                );
                self.persist_settings_quiet();
            }
            AppAction::SetDx12ZeroCopy(enabled) => {
                self.settings.player.prefer_dx12_zero_copy = enabled;
                self.services.on_playback_set_dx12_zero_copy(enabled);
                self.playback.backend = if enabled {
                    VideoBackendKind::Dx12ZeroCopy
                } else {
                    VideoBackendKind::CpuFallback
                };
                self.persist_settings_quiet();
            }
            AppAction::SetWatchViewportSize { width, height } => {
                self.services.on_playback_set_viewport_size(width, height);
            }
            AppAction::SetAspectRatio(mode) => {
                self.settings.player.aspect_ratio = mode;
                self.playback.aspect_ratio = mode;
                self.services.on_playback_set_aspect_ratio(mode);
                self.persist_settings_quiet();
            }
            AppAction::CycleAspectRatio => {
                let next = self.playback.aspect_ratio.next();
                self.settings.player.aspect_ratio = next;
                self.playback.aspect_ratio = next;
                self.services.on_playback_set_aspect_ratio(next);
                self.persist_settings_quiet();
                self.set_watch_osd(format!("画面比例：{}", next.label_zh()));
                self.push_toast(
                    format!("画面比例：{}", next.label_zh()),
                    None,
                    ToastSeverity::Info,
                );
            }
            AppAction::TakeScreenshot => {
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let title = self
                    .active_watch_subject_opt()
                    .map(|s| s.display_title().to_owned())
                    .unwrap_or_else(|| "anineko".into());
                let sanitized: String = title
                    .chars()
                    .map(|c| {
                        if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                            '_'
                        } else {
                            c
                        }
                    })
                    .take(48)
                    .collect();
                let filename = format!(
                    "{}_ep{}_{}.png",
                    sanitized.trim(),
                    format_ep(self.playback.episode_number),
                    ts
                );
                let out_path = self.paths.data_dir.join("screenshots").join(filename);
                match self.services.on_playback_take_screenshot(&out_path) {
                    Ok(()) => {
                        self.set_watch_osd("已保存视频截图");
                        self.push_toast(
                            "已保存截图",
                            Some(compact_display_path(&out_path.to_string_lossy(), 52)),
                            ToastSeverity::Success,
                        );
                    }
                    Err(err) => {
                        self.push_toast("截图失败", Some(err), ToastSeverity::Error);
                    }
                }
            }
            AppAction::SetSubtitleDelay(secs) => {
                let clamped = (secs * 10.0).round() / 10.0;
                let clamped = clamped.clamp(-60.0, 60.0);
                self.playback.subtitle_delay_secs = clamped;
                self.services.on_playback_set_subtitle_delay(clamped);
                self.set_watch_osd(format!("字幕延迟 {clamped:+.1}s"));
            }
            AppAction::SetSubtitleScale(scale) => {
                let clamped = scale.clamp(0.3, 3.0);
                self.playback.subtitle_scale = clamped;
                self.services.on_playback_set_subtitle_scale(clamped);
                self.set_watch_osd(format!("字幕缩放 {:.0}%", clamped * 100.0));
            }
            AppAction::ToggleDanmaku => {
                let next = !self.settings.danmaku.enabled;
                self.dispatch(AppAction::SetDanmakuEnabled(next));
                self.set_watch_osd(if next {
                    "弹幕已开启"
                } else {
                    "弹幕已关闭"
                });
            }
            AppAction::SetDanmakuEnabled(enabled) => {
                self.settings.danmaku.enabled = enabled;
                self.sync_danmaku_engine_settings();
                if enabled {
                    let sid = self.playback.subject_id;
                    let ep_id = self.playback.episode_id;
                    if sid > 0 && ep_id > 0 && self.danmaku_fetched_key != Some((sid, ep_id)) {
                        self.trigger_danmaku_fetch_for_active_episode(false);
                    } else {
                        self.danmaku_engine.seek(self.playback.position_secs);
                        self.push_danmaku_overlay(true);
                    }
                    self.push_toast("弹幕已开启", None, ToastSeverity::Info);
                } else {
                    self.clear_danmaku_overlay();
                    self.push_toast("弹幕已关闭", None, ToastSeverity::Info);
                }
                self.persist_settings_quiet();
            }
            AppAction::SetDanmakuOpacity(opacity) => {
                self.settings.danmaku.opacity = opacity.clamp(0.15, 1.0);
                self.sync_danmaku_engine_settings();
                self.push_danmaku_overlay(true);
                self.persist_settings_quiet();
            }
            AppAction::SetDanmakuDensity(density) => {
                self.settings.danmaku.density = density.clamp(0.15, 1.0);
                self.sync_danmaku_engine_settings();
                self.push_danmaku_overlay(true);
                self.persist_settings_quiet();
            }
            AppAction::SetDanmakuFontSize(font_size) => {
                self.settings.danmaku.font_size = font_size.clamp(14, 48);
                self.sync_danmaku_engine_settings();
                self.push_danmaku_overlay(true);
                self.persist_settings_quiet();
            }
            AppAction::SetDanmakuModeFilter {
                scroll,
                top,
                bottom,
            } => {
                if let Some(v) = scroll {
                    self.settings.danmaku.show_scroll = v;
                }
                if let Some(v) = top {
                    self.settings.danmaku.show_top = v;
                }
                if let Some(v) = bottom {
                    self.settings.danmaku.show_bottom = v;
                }
                self.sync_danmaku_engine_settings();
                self.push_danmaku_overlay(true);
                self.persist_settings_quiet();
            }
            AppAction::SetDanmakuApiBaseUrl(url) => {
                let trimmed = url.trim().trim_end_matches('/').to_owned();
                if !trimmed.is_empty() {
                    self.settings.danmaku.api_base_url = trimmed;
                    self.persist_settings_quiet();
                }
            }
            AppAction::SetDanmakuAppId(app_id) => {
                let trimmed = app_id.trim().to_owned();
                self.settings.danmaku.app_id = (!trimmed.is_empty()).then_some(trimmed);
                self.persist_settings_quiet();
            }
            AppAction::SetDanmakuAppSecret(app_secret) => {
                let trimmed = app_secret.trim().to_owned();
                self.settings.danmaku.app_secret = (!trimmed.is_empty()).then_some(trimmed);
                self.persist_settings_quiet();
            }
            AppAction::ImportLocalDanmakuFile(path) => {
                let trimmed = path.trim();
                if trimmed.is_empty() {
                    return;
                }
                match anineko_danmaku::load_local_danmaku_file(Path::new(trimmed)) {
                    Ok(comments) => {
                        let count = comments.len();
                        self.danmaku_comments = comments.clone();
                        self.sync_danmaku_engine_settings();
                        self.danmaku_engine.load_comments(comments);
                        self.danmaku_engine.seek(self.playback.position_secs);
                        self.danmaku_source_label = "本地导入 (XML / JSON)".to_owned();
                        self.danmaku_error = None;
                        self.danmaku_loading = false;
                        self.danmaku_fetched_key =
                            Some((self.playback.subject_id, self.playback.episode_id));
                        self.settings.danmaku.enabled = true;
                        self.push_danmaku_overlay(true);
                        self.persist_settings_quiet();
                        self.push_toast(
                            format!("已导入 {count} 条本地弹幕"),
                            Some(trimmed.to_owned()),
                            ToastSeverity::Success,
                        );
                    }
                    Err(err) => {
                        self.push_toast(
                            "导入本地弹幕文件失败",
                            Some(err.to_string()),
                            ToastSeverity::Error,
                        );
                    }
                }
            }
            AppAction::SendLocalDanmaku(text) => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    self.danmaku_engine.push_live_comment(
                        trimmed,
                        anineko_core::DanmakuMode::Scroll,
                        0xFFFFFF,
                        self.playback.position_secs,
                    );
                    self.danmaku_comments.push(anineko_core::DanmakuComment {
                        id: format!("local-{}", self.danmaku_comments.len() + 1),
                        time_secs: self.playback.position_secs,
                        mode: anineko_core::DanmakuMode::Scroll,
                        color_rgb: 0xFFFFFF,
                        font_size: self.settings.danmaku.font_size,
                        text: trimmed.to_owned(),
                        sender_hash: Some("local".to_owned()),
                        source: "local".to_owned(),
                    });
                    self.danmaku_send_draft.clear();
                    if !self.settings.danmaku.enabled {
                        self.settings.danmaku.enabled = true;
                        self.sync_danmaku_engine_settings();
                    }
                    self.push_danmaku_overlay(true);
                }
            }
            AppAction::ReloadDanmaku => {
                if !self.settings.danmaku.enabled {
                    self.settings.danmaku.enabled = true;
                }
                self.trigger_danmaku_fetch_for_active_episode(true);
            }
            AppAction::ReloadPlayerRuntime => {
                self.services
                    .on_reload_player_runtime(self.settings.player.custom_libmpv_path.clone());
                self.push_toast("正在重新检测并加载播放引擎…", None, ToastSeverity::Info);
            }
            AppAction::InstallLibmpvRuntime => {
                if !self.libmpv_install_state.is_busy() {
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.libmpv_install_rx = Some(rx);
                    self.libmpv_install_state =
                        crate::runtime_installer::LibmpvInstallState::FetchingRelease;
                    let runtime_dir = anineko_media::managed_runtime_dir()
                        .unwrap_or_else(|| self.paths.data_dir.join("runtime"));
                    let proxy_url = self.settings.proxy.effective_http_proxy_url();
                    crate::runtime_installer::spawn_libmpv_install(runtime_dir, proxy_url, tx);
                    self.push_toast(
                        "开始下载并安装 libmpv 播放内核",
                        Some("安装完成后将自动启用".into()),
                        ToastSeverity::Info,
                    );
                }
            }
            AppAction::RetryCurrentPlaybackSource => {
                self.playback.last_playback_error = None;
                self.playback_fallback_attempts = 0;
                self.playback_bt_stall_since = None;
                if let Some(src_id) = self.current_playback_source_id.clone() {
                    let sid = self.playback.subject_id;
                    let ep_id = self.playback.episode_id;
                    let _ = self.activate_watch_subject(sid, Some(ep_id), Some(&src_id), true);
                } else {
                    self.set_playback_playing(true);
                }
            }
            AppAction::SetCustomLibmpvPath(path) => {
                let cleaned = path.and_then(|p| {
                    let t = p.trim().to_owned();
                    (!t.is_empty()).then_some(t)
                });
                self.settings.player.custom_libmpv_path = cleaned.clone();
                self.services.on_reload_player_runtime(cleaned);
                let _ = save_settings(&self.paths, &self.settings);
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
                self.services.on_download_runtime_options_changed(
                    &self.settings.download,
                    self.sequential_download_enabled,
                );
                self.persist_settings_quiet();
                self.push_toast(
                    if enabled {
                        "已开启 DHT 网络发现"
                    } else {
                        "已关闭 DHT 网络发现"
                    },
                    Some("BT 会话网络拓扑变更将在下次启动时生效".into()),
                    ToastSeverity::Info,
                );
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
                self.source_editing_id = None;
                self.source_dialog_open = true;
                self.source_dialog_tab = tab;
            }
            AppAction::EditStreamingSource(id) => {
                // JSON-API sources have a free-form payload the field editor cannot represent.
                if self.settings.streaming_sources.iter().any(|s| {
                    s.id == id && !matches!(s.kind, StreamingSourceKind::AnimekoJsonApi { .. })
                }) {
                    self.source_editing_id = Some(id);
                    self.source_dialog_tab = SourceDialogTab::CustomServer;
                    self.source_dialog_open = true;
                }
            }
            AppAction::CloseSourceDialog => {
                self.source_dialog_open = false;
                self.source_editing_id = None;
            }
            AppAction::SetSourceDialogTab(tab) => {
                self.source_dialog_tab = tab;
                if tab != SourceDialogTab::CustomServer {
                    self.source_editing_id = None;
                }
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
            AppAction::TestStreamingSource(id) => {
                let target = self
                    .settings
                    .streaming_sources
                    .iter()
                    .find(|s| s.id == id)
                    .and_then(|s| s.kind.probe_url().map(|u| (s.name.clone(), u.to_owned())));
                match target {
                    Some((_name, url)) => {
                        if self.services.submit_source_connectivity_test(
                            &id,
                            &url,
                            &self.settings.proxy,
                        ) {
                            self.source_test_busy.insert(id);
                        } else {
                            self.source_test_results.insert(
                                id,
                                ProxyTestResult {
                                    success: true,
                                    latency_ms: Some(0),
                                    message: "离线预览模式下跳过实时探测".into(),
                                },
                            );
                        }
                    }
                    None => {
                        self.source_test_results.insert(
                            id,
                            ProxyTestResult {
                                success: false,
                                latency_ms: None,
                                message: "该规则未提供可测试的单一基础地址".into(),
                            },
                        );
                    }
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
                    self.source_test_results.remove(&id);
                    self.source_test_busy.remove(&id);
                    self.apply_streaming_sources_update();
                    self.push_toast(
                        format!("已移除数据源：{}", removed.name),
                        None,
                        ToastSeverity::Info,
                    );
                }
            }
            AppAction::UpsertStreamingSource(mut cfg) => {
                if let Some(editing_id) = self.source_editing_id.take() {
                    cfg.id = editing_id;
                }
                let name = cfg.name.clone();
                if let Some(existing) = self
                    .settings
                    .streaming_sources
                    .iter_mut()
                    .find(|s| s.id == cfg.id)
                {
                    // The form only edits name, protocol and credentials; keep everything else.
                    cfg.enabled = existing.enabled;
                    cfg.tags = std::mem::take(&mut existing.tags);
                    cfg.subscription_url = existing.subscription_url.take();
                    if let (
                        StreamingSourceKind::CustomHttpApi { headers: new, .. },
                        StreamingSourceKind::CustomHttpApi { headers: old, .. },
                    ) = (&mut cfg.kind, &mut existing.kind)
                    {
                        *new = std::mem::take(old);
                    }
                    *existing = cfg;
                } else {
                    self.settings.streaming_sources.push(cfg);
                }
                self.source_dialog_open = false;
                self.apply_streaming_sources_update();
                self.push_toast(
                    format!("已添加/更新数据源：{name}"),
                    None,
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
                let sid = self.active_watch_subject().id;
                let ep_hint = self.playback.episode_number.max(1.0);
                self.quick_follow_anime_rss(sid, ep_hint);
            }
            AppAction::QuickFollowAnimeRss(subject_id) => {
                let ep_hint = if self.playback.subject_id == subject_id {
                    self.playback.episode_number.max(1.0)
                } else {
                    1.0
                };
                self.quick_follow_anime_rss(subject_id, ep_hint);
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
            AppAction::ToggleWatchSourceFilters => {
                self.watch_sources_filters_open = !self.watch_sources_filters_open;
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
            AppAction::SetCloseBehavior(behavior) => {
                self.settings.close_behavior = behavior;
                self.persist_settings_quiet();
            }
            AppAction::SetAutoStart(enabled) => {
                self.settings.auto_start = enabled;
                self.persist_settings_quiet();
            }
            AppAction::SetStartMinimized(minimized) => {
                self.settings.start_minimized = minimized;
                self.persist_settings_quiet();
            }
            AppAction::ResetOnboarding => {
                self.settings.onboarding_completed = false;
                self.persist_settings_quiet();
                self.push_toast(
                    "已重置新手引导",
                    Some("返回首页即可再次看到快速上手指南".into()),
                    ToastSeverity::Info,
                );
            }
            AppAction::OpenCloseConfirmDialog => {
                self.close_confirm_dialog_open = true;
            }
            AppAction::CloseCloseConfirmDialog => {
                self.close_confirm_dialog_open = false;
            }
            AppAction::ConfirmMinimizeToTray { remember } => {
                self.close_confirm_dialog_open = false;
                if remember {
                    self.settings.close_behavior = anineko_core::CloseBehavior::MinimizeToTray;
                    self.persist_settings_quiet();
                }
            }
            AppAction::ConfirmExitApp { remember } => {
                self.close_confirm_dialog_open = false;
                if remember {
                    self.settings.close_behavior = anineko_core::CloseBehavior::ExitImmediately;
                    self.persist_settings_quiet();
                }
            }
        }

        // Navigating away from Route::Watch(_) always restores Normal viewport mode cleanly,
        // saves resume progress, and updates the background player pump's watch-surface active flag.
        let now_on_watch = matches!(self.route, Route::Watch(_));
        if was_on_watch && !now_on_watch {
            self.save_current_playback_resume(true);
            self.playback.auto_next_countdown_secs = None;
            self.watch_overlay_panel = WatchOverlayPanel::None;
            self.playback_bt_stall_since = None;
            if let Some(dl_id) = self.playback.download_id.take() {
                self.services.on_stop_streaming(&dl_id);
            }
        }
        if !now_on_watch {
            self.watch_viewport_mode = WatchViewportMode::Normal;
            self.watch_stage_hovered = false;
        }
        if now_on_watch != was_on_watch {
            self.services.set_watch_surface_active(now_on_watch);
            if !now_on_watch {
                self.clear_danmaku_overlay();
            } else {
                self.push_danmaku_overlay(true);
            }
        }
    }

    pub(crate) fn persist_settings_quiet(&self) {
        let _ = save_settings(&self.paths, &self.settings);
    }

    fn apply_speed_settings(&mut self) {
        self.services
            .on_download_speed_settings_changed(&self.settings.download);
        self.persist_settings_quiet();
    }

    pub(crate) fn quick_follow_anime_rss(&mut self, subject_id: SubjectId, episode_hint: f32) {
        let Some(subject) = self.subject(subject_id).cloned() else {
            return;
        };
        let title = subject.display_title().trim().to_owned();
        if subject_id == 0 || title.is_empty() {
            return;
        }
        if let Some(existing) = self.rss_store.rules.iter().find(|r| {
            matches!(r.kind, RssRuleKind::SingleAnime { subject_id: sid, .. } if sid == subject_id)
        }) {
            let name = existing.name.clone();
            self.cache_section = CacheViewSection::RssSubscriptions;
            self.download_filter = DownloadFilter::RssSubscriptions;
            self.push_toast(
                format!("已开启「{name}」RSS 自动追新"),
                Some("可在「媒体库 → 自动追新」查看或编辑规则".into()),
                ToastSeverity::Info,
            );
            return;
        }
        let ep_opt = (episode_hint > 0.0).then_some(episode_hint);
        let current_src = self
            .sources_for_episode(subject_id, ep_opt)
            .into_iter()
            .next()
            .cloned();
        let fansub = current_src.as_ref().and_then(|s| s.fansub_group.clone());
        let resolution = current_src
            .as_ref()
            .and_then(|s| s.resolution.clone())
            .or_else(|| Some("1080p".into()));
        let min_ep = episode_hint.max(1.0);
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
            Some(format!(
                "将从第 {} 话起自动检测并下载入库",
                format_ep(min_ep)
            )),
            ToastSeverity::Success,
        );
    }

    pub(crate) fn set_watch_viewport_mode(&mut self, mode: WatchViewportMode) {
        self.watch_stage_hovered = false;
        if matches!(self.route, Route::Watch(_)) {
            self.watch_viewport_mode = mode;
        } else {
            self.watch_viewport_mode = WatchViewportMode::Normal;
        }
    }

    pub(crate) fn apply_video_enhancement_settings(&mut self) {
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

    pub(crate) fn set_playback_playing(&mut self, playing: bool) {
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

    pub(crate) fn seek_playback_to(&mut self, pos: f64) {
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
        self.danmaku_engine.seek(clamped);
        self.push_danmaku_overlay(true);
        self.save_current_playback_resume(true);
        self.maybe_auto_mark_current_episode_watched();
    }

    pub(crate) fn set_playback_volume(&mut self, vol: f32) {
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
}
