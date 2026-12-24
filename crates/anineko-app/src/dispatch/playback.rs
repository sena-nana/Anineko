//! Watch page transport, tracks, picture and player runtime.

use std::path::Path;

use anineko_core::EpisodeStatus;
use anineko_media::{MediaTrack, PlaybackState, TrackKind, VideoBackendKind};

use crate::actions::{PlaybackAction, TrackingAction};
use crate::formatters::*;
use crate::persistence::save_settings;
use crate::state::AninekoApp;
use crate::types::*;

impl AninekoApp {
    pub(super) fn dispatch_playback(&mut self, action: PlaybackAction) {
        match action {
            PlaybackAction::PlayEpisode {
                subject_id,
                episode_id,
                source_id,
            } => {
                let prev_route = self.nav.route;
                if !matches!(self.nav.route, Route::Watch(_)) {
                    self.nav.previous_route = self.nav.route;
                }
                let opened_local_file =
                    self.activate_watch_subject(subject_id, episode_id, source_id.as_deref(), true);
                self.nav.route = Route::Watch(subject_id);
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
            PlaybackAction::TogglePlayback => {
                let target_playing = self.playback.state != PlaybackState::Playing;
                self.set_playback_playing(target_playing);
                self.set_watch_osd(if target_playing {
                    "继续播放"
                } else {
                    "已暂停"
                });
            }
            PlaybackAction::SetPlaybackPlaying(playing) => {
                self.set_playback_playing(playing);
                self.set_watch_osd(if playing { "播放" } else { "暂停" });
            }
            PlaybackAction::StopPlayback => {
                self.save_current_playback_resume(true);
                self.playback.auto_next_countdown_secs = None;
                self.playback.state = PlaybackState::Paused;
                self.player.bt_stall_since = None;
                self.services.on_playback_set_playing(false);
                if let Some(dl_id) = self.playback.download_id.take() {
                    self.services.on_stop_streaming(&dl_id);
                }
                self.clear_danmaku_overlay();
                self.seek_playback_to(0.0);
            }
            PlaybackAction::SeekPlayback(pos) => {
                self.seek_playback_to(pos);
                self.set_watch_osd(format!("跳转至 {}", format_mm_ss(pos)));
            }
            PlaybackAction::SeekRelative(delta) => {
                let target = self.playback.position_secs + delta;
                self.seek_playback_to(target);
                self.set_watch_osd(if delta >= 0.0 {
                    format!("快进 +{}s", delta.round() as i64)
                } else {
                    format!("快退 {}s", delta.round() as i64)
                });
            }
            PlaybackAction::SetVolume(vol) => {
                self.set_playback_volume(vol);
                self.set_watch_osd(format!("音量 {:.0}%", self.playback.volume * 100.0));
            }
            PlaybackAction::AdjustVolume(delta) => {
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
            PlaybackAction::ToggleMute => {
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
            PlaybackAction::SetPlaybackSpeed(speed) => {
                self.apply_playback_speed(speed);
                self.set_watch_osd(format!("倍速 {:.2}x", self.playback.speed));
            }
            PlaybackAction::CyclePlaybackSpeed(delta) => {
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
            PlaybackAction::SelectAudioTrack(track_id) => {
                self.select_audio_track(track_id);
            }
            PlaybackAction::SelectSubtitleTrack(track_id) => {
                self.select_subtitle_track(track_id);
            }
            PlaybackAction::CycleAudioTrack => {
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
            PlaybackAction::CycleSubtitleTrack => {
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
            PlaybackAction::AddExternalSubtitle(path) => {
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
                    self.watch.overlay_panel = WatchOverlayPanel::None;
                    self.push_toast(
                        format!("已加载外挂字幕：{name}"),
                        None,
                        ToastSeverity::Success,
                    );
                }
            }
            PlaybackAction::ToggleWatchOverlayPanel(panel) => {
                self.watch.overlay_panel = if self.watch.overlay_panel == panel {
                    WatchOverlayPanel::None
                } else {
                    panel
                };
            }
            PlaybackAction::CloseWatchOverlayPanel => {
                self.watch.overlay_panel = WatchOverlayPanel::None;
            }
            PlaybackAction::CancelAutoNext => {
                self.playback.auto_next_countdown_secs = None;
            }
            PlaybackAction::TriggerAutoNextNow => {
                self.playback.auto_next_countdown_secs = None;
                self.dispatch(PlaybackAction::PlayNextEpisode);
            }
            PlaybackAction::PlayNextEpisode => {
                self.playback.auto_next_countdown_secs = None;
                if let Some((subject_id, episode_id)) = self.adjacent_episode_target(1) {
                    self.dispatch(PlaybackAction::PlayEpisode {
                        subject_id,
                        episode_id: Some(episode_id),
                        source_id: None,
                    });
                }
            }
            PlaybackAction::PlayPreviousEpisode => {
                if let Some((subject_id, episode_id)) = self.adjacent_episode_target(-1) {
                    self.dispatch(PlaybackAction::PlayEpisode {
                        subject_id,
                        episode_id: Some(episode_id),
                        source_id: None,
                    });
                }
            }
            PlaybackAction::SelectWatchSideTab(tab) => {
                self.watch.side_tab = tab;
                if tab == WatchSideTab::Sources {
                    let sid = self.active_watch_subject().id;
                    let ep = self.playback.episode_number;
                    let _ = self.request_episode_sources(sid, Some(ep));
                }
            }
            PlaybackAction::SetEpisodeDisplayMode(mode) => {
                self.watch.episode_display_mode = mode;
            }
            PlaybackAction::SetDetailEpisodeMode(mode) => {
                self.watch.detail_episode_mode = mode;
            }
            PlaybackAction::SetWatchViewportMode(mode) => {
                self.set_watch_viewport_mode(mode);
            }
            PlaybackAction::TogglePageFullscreen => {
                let next = if self.watch.viewport_mode == WatchViewportMode::PageFullscreen {
                    WatchViewportMode::Normal
                } else {
                    WatchViewportMode::PageFullscreen
                };
                self.set_watch_viewport_mode(next);
            }
            PlaybackAction::ToggleMonitorFullscreen => {
                let next = if self.watch.viewport_mode == WatchViewportMode::MonitorFullscreen {
                    WatchViewportMode::Normal
                } else {
                    WatchViewportMode::MonitorFullscreen
                };
                self.set_watch_viewport_mode(next);
            }
            PlaybackAction::TogglePip => {
                let next = if self.watch.viewport_mode == WatchViewportMode::Pip {
                    WatchViewportMode::Normal
                } else {
                    WatchViewportMode::Pip
                };
                self.set_watch_viewport_mode(next);
            }
            PlaybackAction::ExitSpecialViewportMode => {
                self.watch.viewport_mode = WatchViewportMode::Normal;
                self.watch.stage_hovered = false;
            }
            PlaybackAction::ClosePipAndPause => {
                self.watch.viewport_mode = WatchViewportMode::Normal;
                self.watch.stage_hovered = false;
                if self.playback.state == PlaybackState::Playing {
                    self.set_playback_playing(false);
                }
            }
            PlaybackAction::SetWatchStageHovered(hovered) => {
                self.watch.stage_hovered = hovered;
            }
            PlaybackAction::MarkCurrentEpisodeWatched => {
                let subject_id = self.playback.subject_id;
                let episode_id = self.playback.episode_id;
                self.dispatch(TrackingAction::SetEpisodeStatus {
                    subject_id,
                    episode_id,
                    status: EpisodeStatus::Watched,
                });
            }
            PlaybackAction::SetDx12ZeroCopy(enabled) => {
                self.settings.player.prefer_dx12_zero_copy = enabled;
                self.services.on_playback_set_dx12_zero_copy(enabled);
                self.playback.backend = if enabled {
                    VideoBackendKind::Dx12ZeroCopy
                } else {
                    VideoBackendKind::CpuFallback
                };
                self.persist_settings_quiet();
            }
            PlaybackAction::SetWatchViewportSize { width, height } => {
                self.services.on_playback_set_viewport_size(width, height);
            }
            PlaybackAction::SetAspectRatio(mode) => {
                self.settings.player.aspect_ratio = mode;
                self.playback.aspect_ratio = mode;
                self.services.on_playback_set_aspect_ratio(mode);
                self.persist_settings_quiet();
            }
            PlaybackAction::CycleAspectRatio => {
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
            PlaybackAction::TakeScreenshot => {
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
            PlaybackAction::SetSubtitleDelay(secs) => {
                let clamped = (secs * 10.0).round() / 10.0;
                let clamped = clamped.clamp(-60.0, 60.0);
                self.playback.subtitle_delay_secs = clamped;
                self.services.on_playback_set_subtitle_delay(clamped);
                self.set_watch_osd(format!("字幕延迟 {clamped:+.1}s"));
            }
            PlaybackAction::SetSubtitleScale(scale) => {
                let clamped = scale.clamp(0.3, 3.0);
                self.playback.subtitle_scale = clamped;
                self.services.on_playback_set_subtitle_scale(clamped);
                self.set_watch_osd(format!("字幕缩放 {:.0}%", clamped * 100.0));
            }
            PlaybackAction::ReloadPlayerRuntime => {
                self.services
                    .on_reload_player_runtime(self.settings.player.custom_libmpv_path.clone());
                self.push_toast("正在重新检测并加载播放引擎…", None, ToastSeverity::Info);
            }
            PlaybackAction::InstallLibmpvRuntime => {
                if !self.player.install_state.is_busy() {
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.player.install_rx = Some(rx);
                    self.player.install_state =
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
            PlaybackAction::PlayNextSource => {
                let Some(source_id) = self.next_source().map(|s| s.id.clone()) else {
                    self.push_toast("没有别的片源了", None, ToastSeverity::Info);
                    return;
                };
                self.dispatch(PlaybackAction::PlayEpisode {
                    subject_id: self.playback.subject_id,
                    episode_id: Some(self.playback.episode_id),
                    source_id: Some(source_id),
                });
            }
            PlaybackAction::RetryCurrentPlaybackSource => {
                self.playback.last_playback_error = None;
                self.player.fallback_attempts = 0;
                self.player.bt_stall_since = None;
                if let Some(src_id) = self.player.current_source_id.clone() {
                    let sid = self.playback.subject_id;
                    let ep_id = self.playback.episode_id;
                    let _ = self.activate_watch_subject(sid, Some(ep_id), Some(&src_id), true);
                } else {
                    self.set_playback_playing(true);
                }
            }
            PlaybackAction::SetCustomLibmpvPath(path) => {
                let cleaned = path.and_then(|p| {
                    let t = p.trim().to_owned();
                    (!t.is_empty()).then_some(t)
                });
                self.settings.player.custom_libmpv_path = cleaned.clone();
                self.services.on_reload_player_runtime(cleaned);
                let _ = save_settings(&self.paths, &self.settings);
            }
            PlaybackAction::SetSuperResolution(pref) => {
                self.settings.player.super_resolution = pref;
                self.apply_video_enhancement_settings();
            }
            PlaybackAction::SetVsrQuality(level) => {
                self.settings.player.vsr_quality = level.clamp(1, 4);
                self.apply_video_enhancement_settings();
            }
            PlaybackAction::SetAnime4kPreset(preset) => {
                self.settings.player.anime4k_preset = preset;
                self.apply_video_enhancement_settings();
            }
            PlaybackAction::SetHdrMode(mode) => {
                self.settings.player.hdr_mode = mode;
                self.apply_video_enhancement_settings();
            }
            PlaybackAction::CycleSuperResolution => {
                let next = self.settings.player.super_resolution.next();
                self.settings.player.super_resolution = next;
                self.apply_video_enhancement_settings();
                self.push_toast(
                    format!("超分辨率：{}", next.label_zh()),
                    self.playback.enhancement.fallback_reason.clone(),
                    ToastSeverity::Info,
                );
            }
            PlaybackAction::CycleHdrMode => {
                let next = self.settings.player.hdr_mode.next();
                self.settings.player.hdr_mode = next;
                self.apply_video_enhancement_settings();
                self.push_toast(
                    format!("HDR 模式：{}", next.label_zh()),
                    None,
                    ToastSeverity::Info,
                );
            }
            PlaybackAction::SetDefaultPlaybackSpeed(speed) => {
                let clamped = speed.clamp(0.25, 4.0);
                self.settings.player.default_speed = clamped;
                self.apply_playback_speed(clamped);
                let _ = save_settings(&self.paths, &self.settings);
            }
            PlaybackAction::SetAutoPlayNext(enabled) => {
                self.settings.player.auto_play_next = enabled;
                if !enabled {
                    self.playback.auto_next_countdown_secs = None;
                }
                let _ = save_settings(&self.paths, &self.settings);
            }
            PlaybackAction::SetAutoMarkWatched(enabled) => {
                self.settings.player.auto_mark_watched = enabled;
                let _ = save_settings(&self.paths, &self.settings);
            }
            PlaybackAction::SetAutoMarkThreshold(threshold) => {
                self.settings.player.auto_mark_watched_threshold = threshold.clamp(0.5, 0.99);
                let _ = save_settings(&self.paths, &self.settings);
            }
            PlaybackAction::SkipOpEd => {
                self.trigger_skip_op_ed();
            }
            PlaybackAction::SetAutoSkipOpEd(enabled) => {
                self.settings.player.auto_skip_op_ed = enabled;
                let _ = save_settings(&self.paths, &self.settings);
            }
            PlaybackAction::SetFixedSkipSecs(secs) => {
                self.settings.player.fixed_skip_secs = secs.clamp(15, 180);
                self.recompute_skip_segments();
                let _ = save_settings(&self.paths, &self.settings);
            }
        }
    }
}
