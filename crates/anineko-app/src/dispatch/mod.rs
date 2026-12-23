mod account;
mod danmaku;
mod discover;
mod download;
pub mod download_rss_ops;
mod library;
pub mod library_ops;
mod playback;
pub mod playback_ops;
mod rss;
mod settings;
mod shell;
mod source;
mod tracking;

use anineko_core::{EpisodeStatus, RssRuleAction, RssRuleKind, RssSubscriptionRule};
use anineko_media::PlaybackState;

use crate::actions::AppAction;
use crate::formatters::*;
use crate::persistence::save_settings;
use crate::state::AninekoApp;
use crate::types::*;

impl AninekoApp {
    /// Dispatches a UI or system [`AppAction`] and updates application state deterministically.
    pub fn dispatch(&mut self, action: impl Into<AppAction>) {
        self.dispatch_action(action.into());
    }

    fn dispatch_action(&mut self, action: AppAction) {
        let was_on_watch = matches!(self.nav.route, Route::Watch(_));
        match action {
            AppAction::Shell(action) => self.dispatch_shell(action),
            AppAction::Discover(action) => self.dispatch_discover(action),
            AppAction::Tracking(action) => self.dispatch_tracking(action),
            AppAction::Account(action) => self.dispatch_account(action),
            AppAction::Playback(action) => self.dispatch_playback(action),
            AppAction::Danmaku(action) => self.dispatch_danmaku(action),
            AppAction::Download(action) => self.dispatch_download(action),
            AppAction::Library(action) => self.dispatch_library(action),
            AppAction::Source(action) => self.dispatch_source(action),
            AppAction::Rss(action) => self.dispatch_rss(action),
            AppAction::Settings(action) => self.dispatch_settings(action),
        }

        // Navigating away from Route::Watch(_) always restores Normal viewport mode cleanly,
        // saves resume progress, and updates the background player pump's watch-surface active flag.
        let now_on_watch = matches!(self.nav.route, Route::Watch(_));
        if was_on_watch && !now_on_watch {
            self.save_current_playback_resume(true);
            self.playback.auto_next_countdown_secs = None;
            self.watch.overlay_panel = WatchOverlayPanel::None;
            self.player.bt_stall_since = None;
            if let Some(dl_id) = self.playback.download_id.take() {
                self.services.on_stop_streaming(&dl_id);
            }
        }
        if !now_on_watch {
            self.watch.viewport_mode = WatchViewportMode::Normal;
            self.watch.stage_hovered = false;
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
        if let Some(existing) = self.rss.store.rules.iter().find(|r| {
            matches!(r.kind, RssRuleKind::SingleAnime { subject_id: sid, .. } if sid == subject_id)
        }) {
            let name = existing.name.clone();
            self.downloads.section = CacheViewSection::RssSubscriptions;
            self.downloads.filter = DownloadFilter::RssSubscriptions;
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
            season: subject.season_context(),
        };
        self.rss.store.rules.insert(0, rule);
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
        self.watch.stage_hovered = false;
        if matches!(self.nav.route, Route::Watch(_)) {
            self.watch.viewport_mode = mode;
        } else {
            self.watch.viewport_mode = WatchViewportMode::Normal;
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
        matches!(self.nav.route, Route::Watch(_)) && self.watch.viewport_mode.is_special()
    }

    /// Shows the Watch top-left video overlay only when paused/buffering or hovered by the pointer.
    #[must_use]
    pub fn should_show_watch_overlay(&self) -> bool {
        self.watch.stage_hovered || self.playback.state != PlaybackState::Playing
    }

    pub(crate) fn set_playback_playing(&mut self, playing: bool) {
        if playing
            && self.services.is_live_runtime()
            && self.playback.state == PlaybackState::Idle
            && self.playback.stream_uri.is_empty()
            && let Route::Watch(subject_id) = self.nav.route
            && subject_id > 0
        {
            let ep = self.playback.episode_number;
            self.sources.pending_autoplay_target = Some((subject_id, ep));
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
        self.danmaku.engine.seek(clamped);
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
        let subject_id = match self.nav.route {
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
        let target_ep = subject
            .episodes
            .get(target_idx)
            .filter(|ep| ep.status != EpisodeStatus::Unaired)?;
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
