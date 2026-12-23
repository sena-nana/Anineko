use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anineko_core::{
    BangumiSubject, DownloadId, DownloadState, EpisodeInfo, EpisodeStatus, LocalMediaItem,
    MediaSourceItem, SourceProtocol, StorageIntent, SubjectImages, SubjectSourceMemory,
    parse_anime_title,
};
use anineko_download::AddDownloadRequest;
use anineko_media::{MediaPlaybackHeaders, PlaybackState, TrackKind, VideoBackendKind};
use anineko_source::{SourcePreference, score_source_item_with_memory};
use anineko_tracker::{
    SkipSegment, SkipSegmentKind, SkipSegmentSource, extract_skip_segments_from_chapters,
};

use crate::actions::DownloadAction;
use crate::formatters::*;
use crate::library;
use crate::state::AninekoApp;
use crate::types::*;

impl AninekoApp {
    pub(crate) fn activate_watch_subject(
        &mut self,
        subject_id: SubjectId,
        episode_id: Option<u64>,
        source_id: Option<&str>,
        emit_toast: bool,
    ) -> bool {
        // Capture current playback progress before switching to a different episode/source.
        let prev_subject_id = self.playback.subject_id;
        let prev_episode_id = self.playback.episode_id;
        let prev_pos = self.playback.position_secs;
        let prev_dur = self.playback.duration_secs;
        if prev_subject_id > 0 && prev_pos > 1.0 {
            self.save_current_playback_resume(true);
        }

        let Some(subject) = self.subject(subject_id).cloned() else {
            return false;
        };
        let is_live = self.services.is_live_runtime();
        let target_ep = episode_id
            .and_then(|eid| subject.episodes.iter().find(|e| e.id == eid).cloned())
            .or_else(|| {
                subject
                    .episodes
                    .iter()
                    .find(|e| {
                        matches!(
                            e.status,
                            EpisodeStatus::Cached
                                | EpisodeStatus::Downloading
                                | EpisodeStatus::Unwatched
                        )
                    })
                    .cloned()
            })
            .or_else(|| subject.episodes.first().cloned());

        let (ep_id, ep_num, ep_title, ep_local_path, mut resume_pos) = match target_ep {
            Some(ref ep) => (
                ep.id,
                ep.number,
                ep.display_title().to_owned(),
                ep.local_path.clone(),
                ep.resume_position_secs
                    .or_else(|| self.local_tracking.get_resume(subject_id, ep.id))
                    .unwrap_or(if is_live { 0.0 } else { 142.0 }),
            ),
            None => {
                let fallback_ep_id = subject_id * 100 + 1;
                let fallback_resume = self
                    .local_tracking
                    .get_resume(subject_id, fallback_ep_id)
                    .unwrap_or(0.0);
                (fallback_ep_id, 1.0, "第 1 话".into(), None, fallback_resume)
            }
        };

        // Switching sources on the exact same episode preserves live position seamlessly.
        let is_source_switch_same_ep = source_id.is_some()
            && prev_subject_id == subject_id
            && prev_episode_id == ep_id
            && prev_pos > 2.0
            && (prev_dur <= 0.0 || prev_pos < prev_dur * 0.98);
        if !is_source_switch_same_ep {
            self.player.fallback_attempts = 0;
            self.player.tried_source_ids.clear();
        }
        self.player.bt_stall_since = None;
        if is_source_switch_same_ep {
            resume_pos = prev_pos;
        }
        if !is_source_switch_same_ep
            && let Some(ep_dur) = target_ep
                .as_ref()
                .and_then(|e| e.duration_secs)
                .map(f64::from)
            && ep_dur > 60.0
            && resume_pos >= ep_dur * 0.95
        {
            resume_pos = 0.0;
        }

        if !is_live {
            let source = source_id
                .and_then(|sid| self.catalog.sources.iter().find(|s| s.id == sid))
                .or_else(|| self.catalog.sources.first())
                .cloned();

            let (source_label, stream_uri) = match source {
                Some(src) => (
                    format!(
                        "{} · {} {} · {}",
                        src.fansub_group.as_deref().unwrap_or(&src.provider),
                        src.resolution.as_deref().unwrap_or("1080p"),
                        src.video_codec.as_deref().unwrap_or("HEVC"),
                        src.provider
                    ),
                    src.uri,
                ),
                None => (
                    "本地缓存 · 1080p HEVC".into(),
                    format!("http://127.0.0.1:18920/stream/{subject_id}/{ep_id}"),
                ),
            };

            let matching_dl = self
                .catalog
                .downloads
                .iter()
                .find(|d| d.subject_id == Some(subject_id))
                .map(|d| d.id.clone());

            let effective_uri = if let Some(dl_id) = matching_dl.as_ref() {
                if self
                    .services
                    .submit_start_streaming(dl_id, 0, subject_id, ep_id)
                {
                    self.downloads.pending_ops = self.downloads.pending_ops.saturating_add(1);
                    stream_uri
                } else {
                    self.services
                        .on_start_streaming(dl_id, 0)
                        .unwrap_or(stream_uri)
                }
            } else {
                stream_uri
            };

            let preserve_speed =
                if self.playback.subject_id == subject_id && self.playback.episode_id == ep_id {
                    self.playback.speed
                } else {
                    self.settings.player.default_speed.clamp(0.25, 4.0)
                };
            self.playback = PlaybackSession {
                subject_id,
                episode_id: ep_id,
                episode_number: ep_num,
                episode_title: ep_title,
                source_label,
                stream_uri: effective_uri.clone(),
                download_id: matching_dl,
                state: PlaybackState::Playing,
                position_secs: resume_pos,
                duration_secs: 1440.0,
                buffered_until_secs: (resume_pos + 560.0).min(1440.0),
                buffer_speed_bps: 8_420_000,
                volume: self.settings.player.volume,
                muted: false,
                speed: preserve_speed,
                tracks: default_demo_tracks(),
                active_audio_track: Some(1),
                active_subtitle_track: Some(1),
                chapters: Vec::new(),
                aniskip_segments: Vec::new(),
                skip_segments: Vec::new(),
                active_skip_segment: None,
                auto_skipped_keys: HashSet::new(),
                auto_marked_current_ep: false,
                auto_next_countdown_secs: None,
                last_resume_saved_at_secs: resume_pos,
                backend: if self.settings.player.prefer_dx12_zero_copy {
                    VideoBackendKind::Dx12ZeroCopy
                } else {
                    VideoBackendKind::CpuFallback
                },
                enhancement: self.playback.enhancement.clone(),
                aspect_ratio: self.settings.player.aspect_ratio,
                subtitle_delay_secs: 0.0,
                subtitle_scale: 1.0,
                last_playback_error: None,
            };
            self.watch.overlay_panel = WatchOverlayPanel::None;
            self.services.on_playback_open_at(
                &effective_uri,
                &MediaPlaybackHeaders::default(),
                subject_id,
                ep_id,
                (resume_pos > 5.0).then_some(resume_pos),
            );
            self.services.on_playback_set_speed(preserve_speed);
            self.recompute_skip_segments();
            self.trigger_danmaku_fetch_for_active_episode(true);
            self.record_watch_history_entry();
            if emit_toast {
                self.push_toast(
                    format!(
                        "正在播放《{}》第 {} 话",
                        subject.display_title(),
                        format_ep(ep_num)
                    ),
                    Some("边下边播流媒体已就绪".into()),
                    ToastSeverity::Info,
                );
            }
            return false;
        }

        // Live production mode: resolve ONLY real sources, real local files, or active downloads.
        self.sources.pending_autoplay_target = None;
        self.downloads.pending_stream_target = None;

        let explicit_source = source_id
            .and_then(|sid| self.catalog.sources.iter().find(|s| s.id == sid))
            .cloned();

        let local_file = ep_local_path
            .filter(|p| Path::new(p).is_file())
            .or_else(|| {
                self.library
                    .items
                    .iter()
                    .find(|item| {
                        item.subject_id == Some(subject_id)
                            && (item.episode_number - ep_num).abs() < 0.05
                            && Path::new(&item.path).is_file()
                    })
                    .map(|item| item.path.clone())
            });

        let matching_dl = self
            .catalog
            .downloads
            .iter()
            .find(|d| {
                d.subject_id == Some(subject_id)
                    && d.episode_number.is_none_or(|n| (n - ep_num).abs() < 0.05)
            })
            .map(|d| {
                (
                    d.id.clone(),
                    preferred_video_file_index(&d.files, Some(ep_num)),
                )
            });

        let cached_best_source = if explicit_source.is_none()
            && self.sources.subject_id == Some(subject_id)
            && self
                .sources
                .episode
                .is_some_and(|prev| (prev - ep_num).abs() < 0.05)
        {
            self.sources_for_episode(subject_id, Some(ep_num))
                .first()
                .cloned()
                .cloned()
        } else {
            None
        };

        let next_state;
        let source_label;
        let mut effective_uri = String::new();
        let mut open_headers = MediaPlaybackHeaders::default();
        let mut download_id = None;
        let mut open_immediately = false;
        let mut opened_local_file = false;
        let mut toast_detail: Option<String> = None;

        let prev_dl_id = self.playback.download_id.clone();

        if let Some(src) = explicit_source {
            if source_id.is_some() {
                self.player.fallback_attempts = 0;
                self.player.tried_source_ids.clear();
                self.record_subject_source_memory(subject_id, &src);
            }
            self.player.current_source_id = Some(src.id.clone());
            self.player.tried_source_ids.insert(src.id.clone());
            let (label, uri, dl_id, state, open_now, detail) =
                self.prepare_live_source_playback(subject_id, ep_id, ep_num, &src);
            source_label = label;
            effective_uri = uri;
            open_headers = headers_from_source(&src);
            download_id = dl_id;
            next_state = state;
            open_immediately = open_now;
            toast_detail = detail;
        } else if let Some(path) = local_file {
            self.player.current_source_id = None;
            source_label = format!("本地文件 · {}", compact_display_path(&path, 34));
            effective_uri = path;
            next_state = PlaybackState::Playing;
            open_immediately = true;
            opened_local_file = true;
            toast_detail = Some("本地视频已就绪".into());
        } else if let Some((dl_id, file_idx)) = matching_dl {
            self.player.current_source_id = None;
            download_id = Some(dl_id.clone());
            source_label = "缓存任务 · 边下边播".into();
            next_state = PlaybackState::Buffering;
            if self
                .services
                .submit_start_streaming(&dl_id, file_idx, subject_id, ep_id)
            {
                self.downloads.pending_ops = self.downloads.pending_ops.saturating_add(1);
            }
            toast_detail = Some("正在连接本地边下边播通道".into());
        } else if let Some(src) = cached_best_source {
            self.player.current_source_id = Some(src.id.clone());
            self.player.tried_source_ids.insert(src.id.clone());
            let (label, uri, dl_id, state, open_now, detail) =
                self.prepare_live_source_playback(subject_id, ep_id, ep_num, &src);
            source_label = label;
            effective_uri = uri;
            open_headers = headers_from_source(&src);
            download_id = dl_id;
            next_state = state;
            open_immediately = open_now;
            toast_detail = detail;
        } else {
            self.player.current_source_id = None;
            self.sources.pending_autoplay_target = Some((subject_id, ep_num));
            next_state = PlaybackState::Buffering;
            source_label = "正在自动检索最佳数据源…".into();
        }

        if let Some(old_dl) = prev_dl_id
            && download_id.as_ref() != Some(&old_dl)
        {
            self.services.on_stop_streaming(&old_dl);
        }

        let preserve_speed =
            if self.playback.subject_id == subject_id && self.playback.episode_id == ep_id {
                self.playback.speed
            } else {
                self.settings.player.default_speed.clamp(0.25, 4.0)
            };
        self.playback = PlaybackSession {
            subject_id,
            episode_id: ep_id,
            episode_number: ep_num,
            episode_title: ep_title,
            source_label,
            stream_uri: effective_uri.clone(),
            download_id,
            state: next_state,
            position_secs: resume_pos,
            duration_secs: 0.0,
            buffered_until_secs: 0.0,
            buffer_speed_bps: 0,
            volume: self.settings.player.volume,
            muted: false,
            speed: preserve_speed,
            tracks: Vec::new(),
            active_audio_track: None,
            active_subtitle_track: None,
            chapters: Vec::new(),
            aniskip_segments: Vec::new(),
            skip_segments: Vec::new(),
            active_skip_segment: None,
            auto_skipped_keys: HashSet::new(),
            auto_marked_current_ep: false,
            auto_next_countdown_secs: None,
            last_resume_saved_at_secs: resume_pos,
            backend: if self.settings.player.prefer_dx12_zero_copy {
                VideoBackendKind::Dx12ZeroCopy
            } else {
                VideoBackendKind::CpuFallback
            },
            enhancement: self.playback.enhancement.clone(),
            aspect_ratio: self.settings.player.aspect_ratio,
            subtitle_delay_secs: 0.0,
            subtitle_scale: 1.0,
            last_playback_error: None,
        };
        self.watch.overlay_panel = WatchOverlayPanel::None;
        if !opened_local_file && !is_synthetic_local_subject_id(subject_id) {
            let _ = self.services.submit_aniskip_query(subject_id, ep_num);
        }
        self.recompute_skip_segments();
        self.trigger_danmaku_fetch_for_active_episode(true);
        if open_immediately && !effective_uri.is_empty() {
            self.services.on_playback_open_at(
                &effective_uri,
                &open_headers,
                subject_id,
                ep_id,
                (resume_pos > 5.0).then_some(resume_pos),
            );
            self.services.on_playback_set_speed(preserve_speed);
            self.record_watch_history_entry();
        }
        if emit_toast && open_immediately {
            self.push_toast(
                format!(
                    "正在播放《{}》第 {} 话",
                    subject.display_title(),
                    format_ep(ep_num)
                ),
                toast_detail,
                ToastSeverity::Info,
            );
        } else if emit_toast && let Some(detail) = toast_detail {
            self.push_toast(
                format!(
                    "准备播放《{}》第 {} 话",
                    subject.display_title(),
                    format_ep(ep_num)
                ),
                Some(detail),
                ToastSeverity::Info,
            );
        }
        opened_local_file
    }

    pub(crate) fn prepare_live_source_playback(
        &mut self,
        subject_id: SubjectId,
        ep_id: u64,
        ep_num: f32,
        src: &MediaSourceItem,
    ) -> (
        String,
        String,
        Option<DownloadId>,
        PlaybackState,
        bool,
        Option<String>,
    ) {
        let label = format!(
            "{} · {} {} · {}",
            src.fansub_group.as_deref().unwrap_or(&src.provider),
            src.resolution.as_deref().unwrap_or("1080p"),
            src.video_codec.as_deref().unwrap_or("HEVC"),
            src.provider
        );
        match src.protocol {
            SourceProtocol::Http | SourceProtocol::Hls => (
                label,
                src.uri.clone(),
                None,
                PlaybackState::Playing,
                true,
                Some("正在缓冲在线流媒体".into()),
            ),
            SourceProtocol::BitTorrent => {
                let existing_dl = self
                    .catalog
                    .downloads
                    .iter()
                    .find(|d| {
                        (src.info_hash.is_some() && d.info_hash == src.info_hash)
                            || d.source_uri == src.uri
                    })
                    .map(|d| {
                        (
                            d.id.clone(),
                            preferred_video_file_index(&d.files, Some(ep_num)),
                        )
                    });
                if let Some((dl_id, file_idx)) = existing_dl {
                    if self
                        .services
                        .submit_start_streaming(&dl_id, file_idx, subject_id, ep_id)
                    {
                        self.downloads.pending_ops = self.downloads.pending_ops.saturating_add(1);
                    }
                    (
                        label,
                        String::new(),
                        Some(dl_id),
                        PlaybackState::Buffering,
                        false,
                        Some("正在启动本地 BT 边下边播".into()),
                    )
                } else {
                    let req = AddDownloadRequest {
                        uri: src.uri.clone(),
                        save_dir: PathBuf::from(&self.settings.download.stream_cache_dir),
                        intent: StorageIntent::StreamCache,
                        subject_id: Some(subject_id),
                        episode_number: Some(ep_num),
                        start_paused: false,
                        http_headers: Vec::new(),
                        proxy_url: self.settings.proxy.effective_http_proxy_url(),
                    };
                    if self.services.submit_download_enqueue(&req) {
                        self.downloads.pending_ops = self.downloads.pending_ops.saturating_add(1);
                        self.downloads.pending_stream_target = Some((subject_id, ep_id));
                        (
                            label,
                            String::new(),
                            None,
                            PlaybackState::Buffering,
                            false,
                            Some("正在连接 BT 节点准备边下边播".into()),
                        )
                    } else {
                        (
                            "连接数据源失败 · 请在右侧「数据源」切换其他源".into(),
                            String::new(),
                            None,
                            PlaybackState::Idle,
                            false,
                            None,
                        )
                    }
                }
            }
        }
    }

    pub(crate) fn try_autoplay_from_loaded_sources(
        &mut self,
        subject_id: SubjectId,
        ep_num: f32,
    ) -> bool {
        let Some(best_src) = self
            .sources_for_episode(subject_id, Some(ep_num))
            .first()
            .cloned()
            .cloned()
        else {
            self.playback.state = PlaybackState::Idle;
            self.playback.source_label = "未找到可用播放源 · 请在右侧「数据源」重试".into();
            return false;
        };

        let ep_id = self.playback.episode_id;
        let open_headers = headers_from_source(&best_src);
        self.player.current_source_id = Some(best_src.id.clone());
        self.player.tried_source_ids.insert(best_src.id.clone());
        self.player.bt_stall_since = None;
        let prev_dl = self.playback.download_id.clone();
        let (label, uri, dl_id, state, open_now, _) =
            self.prepare_live_source_playback(subject_id, ep_id, ep_num, &best_src);
        if let Some(old_dl) = prev_dl
            && dl_id.as_ref() != Some(&old_dl)
        {
            self.services.on_stop_streaming(&old_dl);
        }
        self.playback.source_label = label;
        self.playback.stream_uri = uri.clone();
        self.playback.download_id = dl_id;
        self.playback.state = state;
        self.playback.last_playback_error = None;
        if open_now && !uri.is_empty() {
            let resume_at =
                (self.playback.position_secs > 5.0).then_some(self.playback.position_secs);
            self.services
                .on_playback_open_at(&uri, &open_headers, subject_id, ep_id, resume_at);
            self.services.on_playback_set_speed(self.playback.speed);
            self.record_watch_history_entry();
            if let Some(pos) = resume_at {
                self.push_toast(
                    format!("已从 {} 续播", format_mm_ss(pos)),
                    None,
                    ToastSeverity::Info,
                );
            }
        }
        true
    }

    pub(crate) fn try_fallback_next_source(&mut self, reason: String) -> bool {
        let sid = self.playback.subject_id;
        let ep_id = self.playback.episode_id;
        let ep_num = self.playback.episode_number;
        self.player.bt_stall_since = None;

        if sid > 0 && self.services.is_live_runtime() && self.player.fallback_attempts < 2 {
            let next_src = self
                .sources_for_episode(sid, (ep_num > 0.0).then_some(ep_num))
                .into_iter()
                .find(|src| {
                    !self.player.tried_source_ids.contains(&src.id)
                        && self.player.current_source_id.as_deref() != Some(src.id.as_str())
                })
                .cloned();
            if let Some(src) = next_src {
                self.player.fallback_attempts = self.player.fallback_attempts.saturating_add(1);
                self.player.current_source_id = Some(src.id.clone());
                self.player.tried_source_ids.insert(src.id.clone());
                let prev_dl = self.playback.download_id.clone();
                let open_headers = headers_from_source(&src);
                let (label, uri, dl_id, state, open_now, _) =
                    self.prepare_live_source_playback(sid, ep_id, ep_num, &src);
                if let Some(old_dl) = prev_dl
                    && dl_id.as_ref() != Some(&old_dl)
                {
                    self.services.on_stop_streaming(&old_dl);
                }
                self.playback.source_label = label;
                self.playback.stream_uri = uri.clone();
                self.playback.download_id = dl_id;
                self.playback.state = state;
                self.playback.last_playback_error = None;
                if open_now && !uri.is_empty() {
                    let resume_at =
                        (self.playback.position_secs > 5.0).then_some(self.playback.position_secs);
                    self.services
                        .on_playback_open_at(&uri, &open_headers, sid, ep_id, resume_at);
                    self.services.on_playback_set_speed(self.playback.speed);
                    self.record_watch_history_entry();
                }
                self.push_toast(
                    "当前线路不可用，已自动切换至备用线路",
                    Some(src.title),
                    ToastSeverity::Info,
                );
                return true;
            }
        }

        if let Some(old_dl) = self.playback.download_id.take() {
            self.services.on_stop_streaming(&old_dl);
        }
        self.downloads.pending_stream_target = None;
        self.sources.pending_autoplay_target = None;
        self.playback.state = PlaybackState::Idle;
        self.playback.last_playback_error = Some(reason.clone());
        self.push_toast("播放失败", Some(reason), ToastSeverity::Error);
        false
    }

    pub(crate) fn play_local_file(
        &mut self,
        subject_id: Option<SubjectId>,
        title: &str,
        episode_number: f32,
        path: &str,
    ) {
        if !matches!(self.nav.route, Route::Watch(_)) {
            self.nav.previous_route = self.nav.route;
        }

        let resolved_sid = subject_id
            .filter(|&sid| self.subject(sid).is_some())
            .or_else(|| library::match_subject_id(title, &[], &self.catalog.subjects))
            .unwrap_or_else(|| self.ensure_local_watch_subject(title, episode_number, path));

        let (ep_id, ep_title, resume_pos) = self
            .subject(resolved_sid)
            .and_then(|sub| {
                sub.episodes
                    .iter()
                    .find(|ep| (ep.number - episode_number).abs() < 0.05)
                    .map(|ep| {
                        (
                            ep.id,
                            ep.display_title().to_owned(),
                            ep.resume_position_secs.unwrap_or(0.0),
                        )
                    })
            })
            .unwrap_or_else(|| {
                (
                    resolved_sid
                        .saturating_mul(1000)
                        .saturating_add(episode_number.max(1.0).round() as u64),
                    title.to_owned(),
                    0.0,
                )
            });

        self.save_current_playback_resume(true);
        let resume_pos = if resume_pos > 0.0 {
            resume_pos
        } else {
            self.local_tracking
                .get_resume(resolved_sid, ep_id)
                .unwrap_or(0.0)
        };
        let speed = self.settings.player.default_speed.clamp(0.25, 4.0);
        self.playback = PlaybackSession {
            subject_id: resolved_sid,
            episode_id: ep_id,
            episode_number,
            episode_title: ep_title,
            source_label: format!("本地文件 · {}", compact_display_path(path, 34)),
            stream_uri: path.to_owned(),
            download_id: None,
            state: PlaybackState::Playing,
            position_secs: resume_pos,
            duration_secs: 1440.0,
            buffered_until_secs: 1440.0,
            buffer_speed_bps: 0,
            volume: self.settings.player.volume,
            muted: false,
            speed,
            tracks: Vec::new(),
            active_audio_track: None,
            active_subtitle_track: None,
            chapters: Vec::new(),
            aniskip_segments: Vec::new(),
            skip_segments: Vec::new(),
            active_skip_segment: None,
            auto_skipped_keys: HashSet::new(),
            auto_marked_current_ep: false,
            auto_next_countdown_secs: None,
            last_resume_saved_at_secs: resume_pos,
            backend: if self.settings.player.prefer_dx12_zero_copy {
                VideoBackendKind::Dx12ZeroCopy
            } else {
                VideoBackendKind::CpuFallback
            },
            enhancement: self.playback.enhancement.clone(),
            aspect_ratio: self.settings.player.aspect_ratio,
            subtitle_delay_secs: 0.0,
            subtitle_scale: 1.0,
            last_playback_error: None,
        };
        self.watch.overlay_panel = WatchOverlayPanel::None;
        if !is_synthetic_local_subject_id(resolved_sid) {
            let _ = self
                .services
                .submit_aniskip_query(resolved_sid, episode_number);
        }
        self.recompute_skip_segments();
        self.services.on_playback_open_at(
            path,
            &MediaPlaybackHeaders::default(),
            resolved_sid,
            ep_id,
            (resume_pos > 5.0).then_some(resume_pos),
        );
        self.trigger_danmaku_fetch_for_active_episode(true);
        self.services.on_playback_set_speed(speed);
        self.record_watch_history_entry();
        let prev_route = self.nav.route;
        self.nav.route = Route::Watch(resolved_sid);
        self.push_nav_history(prev_route);
        let resume_note = if resume_pos > 5.0 {
            format!(
                "已从 {} 续播 · {}",
                format_mm_ss(resume_pos),
                compact_display_path(path, 36)
            )
        } else {
            compact_display_path(path, 48)
        };
        self.push_toast(
            format!("正在本地播放《{title}》第 {} 话", format_ep(episode_number)),
            Some(resume_note),
            ToastSeverity::Info,
        );
    }

    pub(crate) fn play_download_task(&mut self, id: &DownloadId) {
        let Some(task) = self.catalog.downloads.iter().find(|t| t.id == *id).cloned() else {
            return;
        };

        let local_file = resolve_task_local_video_path(&task);
        let parsed = parse_anime_title(&task.name);
        let ep_num = task.episode_number.or(parsed.episode).unwrap_or(1.0);
        let display_title = task
            .subject_id
            .and_then(|sid| self.subject(sid))
            .map(|s| s.display_title().to_owned())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                if parsed.title.trim().is_empty() {
                    task.name.clone()
                } else {
                    parsed.title.clone()
                }
            });

        let is_complete = matches!(
            task.state,
            DownloadState::Completed | DownloadState::Seeding
        ) || task.progress >= 0.999;

        if is_complete && let Some(path) = local_file.as_deref() {
            self.play_local_file(task.subject_id, &display_title, ep_num, path);
            return;
        }

        if let Some(sid) = task.subject_id {
            let ep_id = self
                .subject(sid)
                .and_then(|sub| {
                    sub.episodes
                        .iter()
                        .find(|ep| (ep.number - ep_num).abs() < 0.05)
                        .or_else(|| sub.episodes.first())
                        .map(|ep| ep.id)
                })
                .unwrap_or_else(|| {
                    sid.saturating_mul(1000)
                        .saturating_add(ep_num.max(1.0).round() as u64)
                });

            if matches!(task.state, DownloadState::Paused | DownloadState::Error) {
                self.dispatch(DownloadAction::ResumeDownload(task.id.clone()));
            }

            let file_idx = preferred_video_file_index(&task.files, Some(ep_num));
            if self
                .services
                .submit_start_streaming(&task.id, file_idx, sid, ep_id)
            {
                self.downloads.pending_ops = self.downloads.pending_ops.saturating_add(1);
                if !matches!(self.nav.route, Route::Watch(_)) {
                    self.nav.previous_route = self.nav.route;
                }
                let ep_title = self
                    .subject(sid)
                    .and_then(|sub| {
                        sub.episodes
                            .iter()
                            .find(|ep| ep.id == ep_id)
                            .map(|ep| ep.display_title().to_owned())
                    })
                    .unwrap_or_else(|| format!("第 {} 话", format_ep(ep_num)));
                self.save_current_playback_resume(true);
                let resume_pos = self.local_tracking.get_resume(sid, ep_id).unwrap_or(0.0);
                let speed = self.settings.player.default_speed.clamp(0.25, 4.0);
                self.playback = PlaybackSession {
                    subject_id: sid,
                    episode_id: ep_id,
                    episode_number: ep_num,
                    episode_title: ep_title,
                    source_label: format!(
                        "本地边下边播 · {}",
                        compact_display_path(&task.name, 28)
                    ),
                    stream_uri: String::new(),
                    download_id: Some(task.id.clone()),
                    state: PlaybackState::Buffering,
                    position_secs: resume_pos,
                    duration_secs: 1440.0,
                    buffered_until_secs: 0.0,
                    buffer_speed_bps: task.download_bps,
                    volume: self.settings.player.volume,
                    muted: false,
                    speed,
                    tracks: Vec::new(),
                    active_audio_track: None,
                    active_subtitle_track: None,
                    chapters: Vec::new(),
                    aniskip_segments: Vec::new(),
                    skip_segments: Vec::new(),
                    active_skip_segment: None,
                    auto_skipped_keys: HashSet::new(),
                    auto_marked_current_ep: false,
                    auto_next_countdown_secs: None,
                    last_resume_saved_at_secs: resume_pos,
                    backend: if self.settings.player.prefer_dx12_zero_copy {
                        VideoBackendKind::Dx12ZeroCopy
                    } else {
                        VideoBackendKind::CpuFallback
                    },
                    enhancement: self.playback.enhancement.clone(),
                    aspect_ratio: self.settings.player.aspect_ratio,
                    subtitle_delay_secs: 0.0,
                    subtitle_scale: 1.0,
                    last_playback_error: None,
                };
                self.watch.overlay_panel = WatchOverlayPanel::None;
                if !is_synthetic_local_subject_id(sid) {
                    let _ = self.services.submit_aniskip_query(sid, ep_num);
                }
                self.recompute_skip_segments();
                self.trigger_danmaku_fetch_for_active_episode(true);
                let prev_route = self.nav.route;
                self.nav.route = Route::Watch(sid);
                self.push_nav_history(prev_route);
                self.push_toast(
                    "正在启动本地边下边播",
                    Some(display_title),
                    ToastSeverity::Info,
                );
            } else if let Some(path) = local_file.as_deref() {
                self.play_local_file(Some(sid), &display_title, ep_num, path);
            } else {
                let prev_route = self.nav.route;
                if !matches!(self.nav.route, Route::Watch(_)) {
                    self.nav.previous_route = self.nav.route;
                }
                let _ = self.activate_watch_subject(sid, Some(ep_id), None, true);
                self.nav.route = Route::Watch(sid);
                self.push_nav_history(prev_route);
            }
            return;
        }

        if let Some(path) = local_file.as_deref() {
            self.play_local_file(None, &display_title, ep_num, path);
            return;
        }

        let synthetic_sid = self.ensure_local_watch_subject(&display_title, ep_num, &task.save_dir);
        let ep_id = self
            .subject(synthetic_sid)
            .and_then(|sub| sub.episodes.first().map(|ep| ep.id))
            .unwrap_or_else(|| {
                synthetic_sid
                    .saturating_mul(1000)
                    .saturating_add(ep_num.max(1.0).round() as u64)
            });

        if matches!(task.state, DownloadState::Paused | DownloadState::Error) {
            self.dispatch(DownloadAction::ResumeDownload(task.id.clone()));
        }

        let file_idx = preferred_video_file_index(&task.files, Some(ep_num));
        if self
            .services
            .submit_start_streaming(&task.id, file_idx, synthetic_sid, ep_id)
        {
            self.downloads.pending_ops = self.downloads.pending_ops.saturating_add(1);
            if !matches!(self.nav.route, Route::Watch(_)) {
                self.nav.previous_route = self.nav.route;
            }
            self.save_current_playback_resume(true);
            let resume_pos = self
                .local_tracking
                .get_resume(synthetic_sid, ep_id)
                .unwrap_or(0.0);
            let speed = self.settings.player.default_speed.clamp(0.25, 4.0);
            self.playback = PlaybackSession {
                subject_id: synthetic_sid,
                episode_id: ep_id,
                episode_number: ep_num,
                episode_title: format!("第 {} 话", format_ep(ep_num)),
                source_label: format!("本地边下边播 · {}", compact_display_path(&task.name, 28)),
                stream_uri: String::new(),
                download_id: Some(task.id.clone()),
                state: PlaybackState::Buffering,
                position_secs: resume_pos,
                duration_secs: 1440.0,
                buffered_until_secs: 0.0,
                buffer_speed_bps: task.download_bps,
                volume: self.settings.player.volume,
                muted: false,
                speed,
                tracks: Vec::new(),
                active_audio_track: None,
                active_subtitle_track: None,
                chapters: Vec::new(),
                aniskip_segments: Vec::new(),
                skip_segments: Vec::new(),
                active_skip_segment: None,
                auto_skipped_keys: HashSet::new(),
                auto_marked_current_ep: false,
                auto_next_countdown_secs: None,
                last_resume_saved_at_secs: resume_pos,
                backend: if self.settings.player.prefer_dx12_zero_copy {
                    VideoBackendKind::Dx12ZeroCopy
                } else {
                    VideoBackendKind::CpuFallback
                },
                enhancement: self.playback.enhancement.clone(),
                aspect_ratio: self.settings.player.aspect_ratio,
                subtitle_delay_secs: 0.0,
                subtitle_scale: 1.0,
                last_playback_error: None,
            };
            self.watch.overlay_panel = WatchOverlayPanel::None;
            self.recompute_skip_segments();
            self.trigger_danmaku_fetch_for_active_episode(true);
            let prev_route = self.nav.route;
            self.nav.route = Route::Watch(synthetic_sid);
            self.push_nav_history(prev_route);
            self.push_toast(
                "正在启动本地边下边播",
                Some(display_title),
                ToastSeverity::Info,
            );
        } else {
            self.push_toast(
                "任务尚未下载完成或正在解析元数据，暂无法播放",
                Some(task.name),
                ToastSeverity::Warning,
            );
        }
    }

    pub(crate) fn ensure_local_watch_subject(
        &mut self,
        title: &str,
        episode_number: f32,
        path: &str,
    ) -> SubjectId {
        let title_key = library::normalize_title_key(title);
        let synthetic_id =
            SYNTHETIC_LOCAL_SUBJECT_ID_BASE + (library::fnv1a_64(&title_key) % 90_000_000);
        if self.subject(synthetic_id).is_some() {
            return synthetic_id;
        }

        let matching_files: Vec<LocalMediaItem> = self
            .library
            .items
            .iter()
            .filter(|item| library::normalize_title_key(&item.title) == title_key)
            .cloned()
            .collect();

        let episodes: Vec<EpisodeInfo> = if matching_files.is_empty() {
            vec![EpisodeInfo {
                id: synthetic_id * 1000 + episode_number.max(1.0).round() as u64,
                subject_id: synthetic_id,
                number: episode_number,
                sort_order: episode_number.max(1.0).round() as u32,
                name: format!("Episode {}", format_ep(episode_number)),
                name_cn: format!("第 {} 话（本地文件）", format_ep(episode_number)),
                air_date: None,
                duration_secs: Some(1440),
                thumbnail_url: None,
                status: EpisodeStatus::Cached,
                download_progress: None,
                local_path: Some(path.to_owned()),
                resume_position_secs: None,
            }]
        } else {
            matching_files
                .iter()
                .enumerate()
                .map(|(idx, item)| EpisodeInfo {
                    id: synthetic_id * 1000 + (idx as u64) + 1,
                    subject_id: synthetic_id,
                    number: item.episode_number,
                    sort_order: (idx as u32) + 1,
                    name: format!("Episode {}", format_ep(item.episode_number)),
                    name_cn: Path::new(&item.path)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&item.title)
                        .to_owned(),
                    air_date: None,
                    duration_secs: Some(1440),
                    thumbnail_url: None,
                    status: EpisodeStatus::Cached,
                    download_progress: None,
                    local_path: Some(item.path.clone()),
                    resume_position_secs: None,
                })
                .collect()
        };

        let total = episodes.len() as u32;
        self.push_subject(BangumiSubject {
            id: synthetic_id,
            name: title.to_owned(),
            name_cn: title.to_owned(),
            summary: format!("用户添加的本地番剧目录（共 {total} 个本地视频文件）。"),
            score: 0.0,
            rank: None,
            air_date: String::new(),
            air_day: None,
            air_time: None,
            total_episodes: total,
            aired_episodes: total,
            watched_episodes: 0,
            season_number: 1,
            studio: Some("本地媒体库".into()),
            tags: vec!["本地添加".into()],
            images: SubjectImages::default(),
            collection: None,
            user_rate: None,
            user_comment: None,
            user_tags: Vec::new(),
            episodes,
        });
        synthetic_id
    }

    pub(crate) fn apply_playback_speed(&mut self, speed: f64) {
        let clamped = speed.clamp(0.25, 4.0);
        self.playback.speed = clamped;
        self.services.on_playback_set_speed(clamped);
    }

    pub(crate) fn select_audio_track(&mut self, track_id: Option<i64>) {
        self.playback.active_audio_track = track_id;
        for track in &mut self.playback.tracks {
            if track.kind == TrackKind::Audio {
                track.selected = track_id == Some(track.id);
            }
        }
        self.services.on_playback_set_audio_track(track_id);
    }

    pub(crate) fn select_subtitle_track(&mut self, track_id: Option<i64>) {
        self.playback.active_subtitle_track = track_id;
        for track in &mut self.playback.tracks {
            if track.kind == TrackKind::Subtitle {
                track.selected = track_id == Some(track.id);
            }
        }
        self.services.on_playback_set_subtitle_track(track_id);
    }

    pub(crate) fn record_subject_source_memory(
        &mut self,
        subject_id: SubjectId,
        src: &MediaSourceItem,
    ) {
        if subject_id == 0 {
            return;
        }
        let entry = self
            .source_memory
            .subjects
            .entry(subject_id)
            .or_insert_with(|| SubjectSourceMemory {
                subject_id,
                ..Default::default()
            });
        entry.subject_id = subject_id;
        if !src.provider.trim().is_empty() {
            entry.preferred_provider_id = Some(src.provider.trim().to_owned());
        }
        if let Some(fansub) = src
            .fansub_group
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            entry.preferred_fansub = Some(fansub.to_owned());
        }
        if let Some(res) = src
            .resolution
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            entry.preferred_resolution = Some(res.to_owned());
        }
        if let Some(sub) = src
            .subtitle_tags
            .iter()
            .map(|s| s.trim())
            .find(|s| !s.is_empty())
        {
            entry.preferred_subtitle_tag = Some(sub.to_owned());
        }
        self.save_source_memory();
    }

    pub(crate) fn apply_source_memory_bonus(
        &self,
        subject_id: SubjectId,
        items: &mut [MediaSourceItem],
    ) {
        let pref = SourcePreference {
            preferred_groups: self.settings.preferred_fansub_groups.clone(),
            preferred_subtitles: self.settings.preferred_subtitle_langs.clone(),
            ..SourcePreference::default()
        };
        let memory = self.source_memory.subjects.get(&subject_id);
        for item in items.iter_mut() {
            let breakdown = score_source_item_with_memory(item, &pref, memory);
            item.quality_score = breakdown.score;
            item.score_reasons = breakdown.reasons;
        }
        items.sort_by(|a, b| {
            b.quality_score
                .cmp(&a.quality_score)
                .then_with(|| b.seeders.unwrap_or(0).cmp(&a.seeders.unwrap_or(0)))
                .then_with(|| a.title.cmp(&b.title))
        });
    }

    pub(crate) fn recompute_skip_segments(&mut self) {
        let chapters: Vec<(f64, String)> = self
            .playback
            .chapters
            .iter()
            .map(|c| (c.start_secs, c.title.clone()))
            .collect();
        let l1 = extract_skip_segments_from_chapters(&chapters, self.playback.duration_secs);
        let mut merged = l1.clone();

        for seg in &self.playback.aniskip_segments {
            let covered_by_l1 = l1.iter().any(|c| c.kind == seg.kind);
            if !covered_by_l1 {
                merged.push(seg.clone());
            }
        }

        let has_op = merged.iter().any(|s| s.kind == SkipSegmentKind::Op);
        if !has_op && self.playback.duration_secs >= 180.0 {
            let fixed = f64::from(self.settings.player.fixed_skip_secs.clamp(15, 180));
            merged.push(SkipSegment {
                kind: SkipSegmentKind::Op,
                start_secs: 0.0,
                end_secs: fixed.min((self.playback.duration_secs - 10.0).max(0.0)),
                source: SkipSegmentSource::FixedFallback,
            });
        }

        merged.sort_by(|a, b| a.start_secs.total_cmp(&b.start_secs));
        self.playback.skip_segments = merged;
        let _ = self.update_active_skip_segment();
    }

    pub(crate) fn update_active_skip_segment(&mut self) -> bool {
        let prev = self.playback.active_skip_segment.clone();
        let pos = self.playback.position_secs;
        let mut next = self
            .playback
            .skip_segments
            .iter()
            .find(|seg| pos >= seg.start_secs && pos < (seg.end_secs - 1.5).max(seg.start_secs))
            .cloned();

        if self.settings.player.auto_skip_op_ed
            && self.playback.state == PlaybackState::Playing
            && let Some(seg) = next.clone()
        {
            let key = format!(
                "{}:{}:{:?}:{:.0}",
                self.playback.subject_id, self.playback.episode_id, seg.kind, seg.start_secs
            );
            if self.playback.auto_skipped_keys.insert(key) {
                self.seek_playback_to(seg.end_secs);
                next = None;
            }
        }

        self.playback.active_skip_segment = next;
        prev != self.playback.active_skip_segment
    }

    pub(crate) fn trigger_skip_op_ed(&mut self) {
        if let Some(seg) = self.playback.active_skip_segment.clone() {
            self.seek_playback_to(seg.end_secs);
            let msg = match seg.kind {
                SkipSegmentKind::Op => "已跳过片头",
                SkipSegmentKind::Ed => "已跳过片尾",
            };
            self.push_toast(msg, None, ToastSeverity::Info);
        } else if self.playback.duration_secs > 0.0 {
            let fixed = f64::from(self.settings.player.fixed_skip_secs.clamp(15, 180));
            let target = (self.playback.position_secs + fixed)
                .min((self.playback.duration_secs - 1.0).max(0.0));
            self.seek_playback_to(target);
            self.push_toast(
                "已快进跳过片头",
                Some(format!("+{fixed:.0}s")),
                ToastSeverity::Info,
            );
        }
        let _ = self.update_active_skip_segment();
    }

    pub(crate) fn sync_danmaku_engine_settings(&mut self) {
        let cfg = &self.settings.danmaku;
        self.danmaku.engine.set_opacity(cfg.opacity);
        self.danmaku.engine.set_density(cfg.density);
        let mut filter = anineko_danmaku::DanmakuFilter::from_rules_lossy(&cfg.filter_rules);
        filter.set_mode_enabled(anineko_core::DanmakuMode::Scroll, cfg.show_scroll);
        filter.set_mode_enabled(anineko_core::DanmakuMode::Top, cfg.show_top);
        filter.set_mode_enabled(anineko_core::DanmakuMode::Bottom, cfg.show_bottom);
        self.danmaku.engine.set_filter(filter);
    }

    pub(crate) fn clear_danmaku_overlay(&mut self) {
        if self.danmaku.last_overlay_hash != 0 {
            self.services.on_playback_clear_danmaku_overlay();
            self.danmaku.last_overlay_hash = 0;
        }
        self.danmaku.last_overlay_push_at = None;
    }

    pub(crate) fn push_danmaku_overlay(&mut self, force: bool) {
        if !self.settings.danmaku.enabled
            || !matches!(self.nav.route, Route::Watch(_))
            || self.playback.episode_id == 0
        {
            self.clear_danmaku_overlay();
            return;
        }
        if !force
            && self
                .danmaku
                .last_overlay_push_at
                .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(80))
        {
            return;
        }
        let positioned = self.danmaku.engine.layout_at(self.playback.position_secs);
        let ass = anineko_danmaku::format_positioned_danmaku_as_ass(
            &positioned,
            1280,
            720,
            self.settings.danmaku.font_size,
        );
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&ass, &mut hasher);
        let hash = std::hash::Hasher::finish(&hasher).max(1);
        if hash != self.danmaku.last_overlay_hash || force {
            self.danmaku.last_overlay_push_at = Some(std::time::Instant::now());
            if ass.is_empty() {
                if self.danmaku.last_overlay_hash != 0 {
                    self.services.on_playback_clear_danmaku_overlay();
                }
                self.danmaku.last_overlay_hash = 0;
            } else {
                self.danmaku.last_overlay_hash = hash;
                self.services
                    .on_playback_set_danmaku_overlay(1280, 720, ass);
            }
        }
    }

    pub(crate) fn trigger_danmaku_fetch_for_active_episode(&mut self, force: bool) {
        let sid = self.playback.subject_id;
        let ep_id = self.playback.episode_id;
        if sid == 0 || ep_id == 0 {
            self.danmaku.comments.clear();
            self.danmaku.engine.load_comments(Vec::new());
            self.clear_danmaku_overlay();
            return;
        }
        if !force && self.danmaku.fetched_key == Some((sid, ep_id)) {
            return;
        }
        self.sync_danmaku_engine_settings();
        if !self.settings.danmaku.enabled {
            self.danmaku.fetched_key = None;
            self.clear_danmaku_overlay();
            return;
        }
        if force {
            self.danmaku.comments.clear();
            self.danmaku.engine.load_comments(Vec::new());
            self.danmaku.error = None;
            self.clear_danmaku_overlay();
        }
        let anime_title = self
            .subject(sid)
            .map(|s| s.display_title().to_owned())
            .unwrap_or_default();
        let raw_uri = self.playback.stream_uri.trim();
        let file_path = if raw_uri.is_empty()
            || raw_uri.starts_with("http://")
            || raw_uri.starts_with("https://")
            || raw_uri.starts_with("magnet:")
        {
            None
        } else if let Some(stripped) = raw_uri.strip_prefix("file:///") {
            Some(std::path::PathBuf::from(stripped))
        } else if !raw_uri.contains("://") {
            Some(std::path::PathBuf::from(raw_uri))
        } else {
            None
        };
        self.danmaku.fetched_key = Some((sid, ep_id));
        let req = crate::services::DanmakuFetchRequest {
            subject_id: sid,
            episode_id: ep_id,
            anime_title,
            episode_title: self.playback.episode_title.clone(),
            episode_number: self.playback.episode_number,
            file_path,
            base_url: self.settings.danmaku.api_base_url.clone(),
            app_id: self.settings.danmaku.app_id.clone(),
            app_secret: self.settings.danmaku.app_secret.clone(),
            with_related: true,
        };
        if self.services.submit_danmaku_fetch(req) {
            self.danmaku.loading = true;
            self.danmaku.error = None;
        } else {
            self.danmaku.loading = false;
        }
    }
}
