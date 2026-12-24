use std::time::Instant;

use crate::actions::{PlaybackAction, ShellAction};
use crate::formatters::*;
use crate::library;
use crate::persistence::save_settings;
use crate::services::{
    BangumiAsyncEvent, DiscoverQueryRequest, DiscoverQueryResponse, DiscoverQueryTarget,
    DownloadAsyncEvent, SubscriptionAsyncEvent,
};
use crate::state::AninekoApp;
use crate::types::*;
use anineko_core::{
    BangumiAccountConfig, BangumiSubject, CollectionStatus, DownloadState, EpisodeStatus,
    LocalLibraryFilter, now_unix_minute,
};
use anineko_download::DownloadManagerSnapshot;
use anineko_media::{MediaPlaybackHeaders, PlaybackState};
use anineko_source::SourceQuery;
use anineko_tracker::{BangumiSort, SearchSubjectsRequest};

impl AninekoApp {
    pub fn set_watch_surface_active(&self, active: bool) {
        self.services.set_watch_surface_active(active);
    }

    pub(crate) fn apply_download_manager_snapshot(
        &mut self,
        dl_snap: DownloadManagerSnapshot,
    ) -> TickChanges {
        let mut changes = TickChanges::default();

        if self.downloads.dht_nodes != dl_snap.dht_nodes {
            self.downloads.dht_nodes = dl_snap.dht_nodes;
            changes.downloads_changed = true;
        }
        if self.downloads.stream_cache_used_bytes != dl_snap.stream_cache_used_bytes {
            self.downloads.stream_cache_used_bytes = dl_snap.stream_cache_used_bytes;
            changes.downloads_changed = true;
        }
        if self.downloads.permanent_library_used_bytes != dl_snap.permanent_library_used_bytes {
            self.downloads.permanent_library_used_bytes = dl_snap.permanent_library_used_bytes;
            changes.downloads_changed = true;
        }
        if dl_snap.free_disk_bytes > 0 && self.downloads.free_disk_bytes != dl_snap.free_disk_bytes
        {
            self.downloads.free_disk_bytes = dl_snap.free_disk_bytes;
            self.downloads.free_disk_gib =
                dl_snap.free_disk_bytes as f32 / (1024.0 * 1024.0 * 1024.0);
            changes.downloads_changed = true;
        }

        if self.services.is_live_runtime() {
            let had_completed_count = self
                .catalog
                .downloads
                .iter()
                .filter(|t| matches!(t.state, DownloadState::Completed | DownloadState::Seeding))
                .count();
            if self.catalog.downloads != dl_snap.tasks {
                self.catalog.downloads = dl_snap.tasks;
                changes.downloads_changed = true;
                if let Some(selected) = &self.downloads.selected_id
                    && !self.catalog.downloads.iter().any(|t| &t.id == selected)
                {
                    self.downloads.selected_id =
                        self.catalog.downloads.first().map(|t| t.id.clone());
                } else if self.downloads.selected_id.is_none() {
                    self.downloads.selected_id =
                        self.catalog.downloads.first().map(|t| t.id.clone());
                }
                let now_completed_count = self
                    .catalog
                    .downloads
                    .iter()
                    .filter(|t| {
                        matches!(t.state, DownloadState::Completed | DownloadState::Seeding)
                    })
                    .count();
                if now_completed_count != had_completed_count {
                    self.request_local_library_rescan(false);
                }
            }
        } else if !dl_snap.tasks.is_empty() {
            for live_task in dl_snap.tasks {
                if let Some(existing) = self
                    .catalog
                    .downloads
                    .iter_mut()
                    .find(|t| t.id == live_task.id)
                {
                    if *existing != live_task {
                        *existing = live_task;
                        changes.downloads_changed = true;
                    }
                } else {
                    self.catalog.downloads.insert(0, live_task);
                    changes.downloads_changed = true;
                }
            }
        }

        if changes.downloads_changed {
            self.notify_completed_rss_downloads();
        }

        changes
    }

    /// Polls live backend snapshots (`DownloadManager` + `MediaPlayer` + async queries) on a
    /// throttled cadence and merges updates into UI state without blocking the UI thread.
    pub fn tick_live_services(&mut self) -> bool {
        self.tick_live_services_detailed().any()
    }

    /// Granular variant of [`Self::tick_live_services`] returning [`TickChanges`] so the desktop
    /// shell can perform zero-remount in-place progress updates when only playback time advanced.
    pub fn tick_live_services_detailed(&mut self) -> TickChanges {
        let mut changes = TickChanges::default();

        if self.services.is_live_runtime()
            && self.aired_minute != now_unix_minute()
            && self.refresh_aired_episodes()
        {
            self.bump_catalog_revision();
            changes.bangumi_changed = true;
        }
        if let Some(slots) = self.services.poll_air_times() {
            self.apply_air_times(slots);
            changes.bangumi_changed = true;
        }

        if let Some(dl_snap) = self.services.poll_download_manager_snapshot() {
            let dl_changes = self.apply_download_manager_snapshot(dl_snap);
            changes.downloads_changed |= dl_changes.downloads_changed;
        }

        // Poll completed asynchronous download enqueue & HTTP Range stream-start events.
        let dl_events = self.services.poll_download_events();
        for ev in dl_events {
            match ev {
                DownloadAsyncEvent::Enqueued(snapshot) => {
                    let snapshot = *snapshot;
                    self.downloads.pending_ops = self.downloads.pending_ops.saturating_sub(1);
                    let task_id = snapshot.id.clone();
                    let task_name = snapshot.name.clone();
                    let task_subject = snapshot.subject_id;
                    let video_file_idx =
                        preferred_video_file_index(&snapshot.files, snapshot.episode_number);
                    if let Some(existing) =
                        self.catalog.downloads.iter_mut().find(|t| t.id == task_id)
                    {
                        *existing = snapshot;
                    } else {
                        self.catalog.downloads.insert(0, snapshot);
                    }
                    self.downloads.selected_id = Some(task_id.clone());
                    if let Some((target_sid, target_ep)) = self.downloads.pending_stream_target
                        && self.playback.subject_id == target_sid
                        && self.playback.episode_id == target_ep
                        && task_subject == Some(target_sid)
                    {
                        self.downloads.pending_stream_target = None;
                        self.playback.download_id = Some(task_id.clone());
                        if self.services.submit_start_streaming(
                            &task_id,
                            video_file_idx,
                            target_sid,
                            target_ep,
                        ) {
                            self.downloads.pending_ops =
                                self.downloads.pending_ops.saturating_add(1);
                        }
                        changes.playback_structural = true;
                    } else {
                        self.push_toast(
                            "已加入纯 Rust 缓存队列",
                            Some(task_name),
                            ToastSeverity::Success,
                        );
                    }
                    changes.downloads_changed = true;
                }
                DownloadAsyncEvent::EnqueueFailed(msg) => {
                    self.downloads.pending_ops = self.downloads.pending_ops.saturating_sub(1);
                    if let Some((target_sid, target_ep)) =
                        self.downloads.pending_stream_target.take()
                        && self.playback.subject_id == target_sid
                        && self.playback.episode_id == target_ep
                    {
                        let _ = self.try_fallback_next_source(msg.clone());
                        changes.playback_structural = true;
                    } else {
                        self.push_toast("加入缓存队列失败", Some(msg), ToastSeverity::Error);
                    }
                    changes.downloads_changed = true;
                }
                DownloadAsyncEvent::StreamingReady {
                    download_id,
                    subject_id,
                    episode_id,
                    stream_uri,
                } => {
                    self.downloads.pending_ops = self.downloads.pending_ops.saturating_sub(1);
                    if self.playback.subject_id == subject_id
                        && (self.playback.episode_id == episode_id
                            || self.playback.download_id.as_ref() == Some(&download_id))
                        && self.playback.stream_uri != stream_uri
                    {
                        self.playback.stream_uri = stream_uri.clone();
                        self.playback.download_id = Some(download_id);
                        self.playback.state = PlaybackState::Playing;
                        self.playback.last_playback_error = None;
                        self.player.bt_stall_since = None;
                        let resume_at = (self.playback.position_secs > 5.0)
                            .then_some(self.playback.position_secs);
                        self.services.on_playback_open_at(
                            &stream_uri,
                            &MediaPlaybackHeaders::default(),
                            subject_id,
                            episode_id,
                            resume_at,
                        );
                        self.services.on_playback_set_speed(self.playback.speed);
                        self.record_watch_history_entry();
                        changes.playback_structural = true;
                    }
                }
                DownloadAsyncEvent::StreamingFailed {
                    download_id,
                    subject_id,
                    episode_id,
                } => {
                    self.downloads.pending_ops = self.downloads.pending_ops.saturating_sub(1);
                    if self.playback.subject_id == subject_id
                        && (self.playback.episode_id == episode_id
                            || self.playback.download_id.as_ref() == Some(&download_id))
                    {
                        let _ = self.try_fallback_next_source(
                            "本地边下边播流启动失败，请换一个片源".into(),
                        );
                        changes.playback_structural = true;
                    }
                }
            }
        }

        let now = Instant::now();
        let tick_dt_secs = self.last_live_tick_at.map_or(0.033, |prev| {
            now.duration_since(prev).as_secs_f64().clamp(0.0, 1.0)
        });
        self.last_live_tick_at = Some(now);

        if matches!(
            self.playback.state,
            PlaybackState::Playing | PlaybackState::Buffering
        ) && let Some(pb_snap) = self.services.poll_playback_snapshot()
            && (pb_snap.source.is_some() || pb_snap.error.is_some())
        {
            if let Some(err_msg) = pb_snap.error.clone() {
                let _ = self.try_fallback_next_source(err_msg);
                changes.playback_structural = true;
            } else {
                let mut time_changed = false;
                if (self.playback.position_secs - pb_snap.position_secs).abs() > 0.05 {
                    self.playback.position_secs = pb_snap.position_secs;
                    time_changed = true;
                }
                if pb_snap.duration_secs > 0.0
                    && (self.playback.duration_secs - pb_snap.duration_secs).abs() > 0.5
                {
                    self.playback.duration_secs = pb_snap.duration_secs;
                    time_changed = true;
                }
                if pb_snap.buffered_until_secs > 0.0
                    && (self.playback.buffered_until_secs - pb_snap.buffered_until_secs).abs()
                        > 0.25
                {
                    self.playback.buffered_until_secs = pb_snap.buffered_until_secs;
                    time_changed = true;
                }
                if let Some(backend) = pb_snap.backend
                    && self.playback.backend != backend
                {
                    self.playback.backend = backend;
                    changes.playback_structural = true;
                }
                if !pb_snap.tracks.is_empty() {
                    if self.playback.tracks != pb_snap.tracks {
                        self.playback.tracks = pb_snap.tracks.clone();
                        changes.playback_structural = true;
                    }
                    if self.playback.active_audio_track != pb_snap.active_audio_track {
                        self.playback.active_audio_track = pb_snap.active_audio_track;
                        changes.playback_structural = true;
                    }
                    if self.playback.active_subtitle_track != pb_snap.active_subtitle_track {
                        self.playback.active_subtitle_track = pb_snap.active_subtitle_track;
                        changes.playback_structural = true;
                    }
                }
                if !pb_snap.chapters.is_empty() && self.playback.chapters != pb_snap.chapters {
                    self.playback.chapters = pb_snap.chapters.clone();
                    self.recompute_skip_segments();
                    changes.playback_structural = true;
                }
                if self.playback.state == PlaybackState::Buffering
                    && pb_snap.state == PlaybackState::Playing
                {
                    self.playback.state = PlaybackState::Playing;
                    self.playback.last_playback_error = None;
                    self.player.bt_stall_since = None;
                    self.recompute_skip_segments();
                    changes.playback_structural = true;
                }
                if pb_snap.state == PlaybackState::Ended
                    && self.playback.state != PlaybackState::Ended
                {
                    self.playback.state = PlaybackState::Ended;
                    self.save_current_playback_resume(true);
                    if self.settings.player.auto_play_next && self.can_step_episode(1) {
                        self.playback.auto_next_countdown_secs = Some(f32::from(
                            self.settings.player.auto_next_countdown_secs.max(1),
                        ));
                    }
                    changes.playback_structural = true;
                }

                if self.playback.state == PlaybackState::Playing {
                    if (self.playback.position_secs - self.playback.last_resume_saved_at_secs).abs()
                        >= 5.0
                    {
                        self.save_current_playback_resume(true);
                    }
                    self.maybe_auto_mark_current_episode_watched();
                    if self.update_active_skip_segment() {
                        changes.playback_structural = true;
                    }
                }

                if time_changed && !changes.playback_structural {
                    changes.playback_time_only = true;
                }
                if matches!(self.nav.route, Route::Watch(_))
                    && self.settings.danmaku.enabled
                    && self.playback.state == PlaybackState::Playing
                {
                    self.push_danmaku_overlay(false);
                }
            }
        }

        if self.services.is_live_runtime()
            && self.playback.state == PlaybackState::Buffering
            && self.playback.stream_uri.is_empty()
            && self.playback.download_id.is_some()
        {
            let dl_id = self.playback.download_id.as_ref();
            let dl_bps = dl_id
                .and_then(|id| self.catalog.downloads.iter().find(|t| &t.id == id))
                .map_or(0, |t| t.download_bps);
            if dl_bps == 0 {
                let stalled_since = *self.player.bt_stall_since.get_or_insert(now);
                if now.duration_since(stalled_since) >= std::time::Duration::from_secs(30) {
                    let _ = self
                        .try_fallback_next_source("BT 节点连接超时（连续 30 秒无有效速度）".into());
                    changes.playback_structural = true;
                }
            } else {
                self.player.bt_stall_since = None;
            }
        } else {
            self.player.bt_stall_since = None;
        }

        changes.settings_changed |= self.poll_update_state();

        let mut finished_install_path: Option<String> = None;
        let mut failed_install_err: Option<String> = None;
        let mut clear_install_rx = false;
        if let Some(rx) = &self.player.install_rx {
            while let Ok(state) = rx.try_recv() {
                match &state {
                    crate::runtime_installer::LibmpvInstallState::Done(path) => {
                        finished_install_path = Some(path.clone());
                        clear_install_rx = true;
                    }
                    crate::runtime_installer::LibmpvInstallState::Failed(err) => {
                        failed_install_err = Some(err.clone());
                        clear_install_rx = true;
                    }
                    _ => {}
                }
                if self.player.install_state != state {
                    self.player.install_state = state;
                    changes.player_runtime_changed = true;
                    changes.playback_structural = true;
                    changes.downloads_changed = true;
                }
            }
        }
        if clear_install_rx {
            self.player.install_rx = None;
        }
        if let Some(dll_path) = finished_install_path {
            self.settings.player.custom_libmpv_path = Some(dll_path.clone());
            self.services.on_reload_player_runtime(Some(dll_path));
            let _ = save_settings(&self.paths, &self.settings);
            self.push_toast("播放内核安装完成，正在启用", None, ToastSeverity::Success);
        }
        if let Some(err) = failed_install_err {
            self.push_toast("播放内核安装失败", Some(err), ToastSeverity::Error);
        }

        let aniskip_responses = self.services.poll_aniskip_responses();
        if !aniskip_responses.is_empty() {
            for resp in aniskip_responses {
                if resp.subject_id == self.playback.subject_id
                    && (resp.episode_number - self.playback.episode_number).abs() < 0.05
                {
                    self.playback.aniskip_segments = resp.segments;
                    self.recompute_skip_segments();
                    if self.update_active_skip_segment() {
                        changes.playback_structural = true;
                    }
                }
            }
        }

        let danmaku_results = self.services.poll_danmaku_results();
        if !danmaku_results.is_empty() {
            for res in danmaku_results {
                if res.subject_id == self.playback.subject_id
                    && res.episode_id == self.playback.episode_id
                {
                    self.danmaku.loading = false;
                    self.danmaku.source_label = res.source_label;
                    self.danmaku.error = res.error;
                    self.danmaku.comments = res.comments.clone();
                    self.sync_danmaku_engine_settings();
                    self.danmaku.engine.load_comments(res.comments);
                    self.danmaku.engine.seek(self.playback.position_secs);
                    self.push_danmaku_overlay(true);
                    changes.playback_structural = true;
                }
            }
        }

        if let Some(remaining) = self.playback.auto_next_countdown_secs {
            let prev_ceil = remaining.ceil() as i32;
            let next = remaining - tick_dt_secs as f32;
            if next <= 0.0 {
                self.playback.auto_next_countdown_secs = None;
                self.dispatch(PlaybackAction::PlayNextEpisode);
                changes.playback_structural = true;
            } else {
                self.playback.auto_next_countdown_secs = Some(next);
                if (next.ceil() as i32) != prev_ceil {
                    changes.playback_structural = true;
                }
            }
        }

        if let Some(proxy_res) = self.services.poll_proxy_test_result() {
            self.system.proxy_test_busy = false;
            let severity = if proxy_res.success {
                ToastSeverity::Success
            } else {
                ToastSeverity::Error
            };
            self.push_toast(
                if proxy_res.success {
                    "网络代理连通性测试通过"
                } else {
                    "网络代理连通性测试失败"
                },
                Some(proxy_res.message.clone()),
                severity,
            );
            self.system.proxy_test_result = Some(proxy_res);
            changes.bangumi_changed = true;
        }

        for (source_id, res) in self.services.poll_source_test_results() {
            self.sources.test_busy.remove(&source_id);
            self.sources.test_results.insert(source_id, res);
            changes.sources_changed = true;
        }

        if let Some((_, set_at)) = &self.watch.osd_message
            && set_at.elapsed() >= std::time::Duration::from_millis(1800)
        {
            self.watch.osd_message = None;
            changes.playback_time_only = true;
        }

        let rss_results = self.services.poll_rss_results();
        if !rss_results.is_empty() {
            self.rss.poll_busy = false;
            let manual = std::mem::take(&mut self.rss.poll_manual);
            if self.apply_rss_poll_results_with_mode(rss_results, manual) {
                changes.downloads_changed = true;
            }
        }
        if self.services.is_live_runtime()
            && !self.rss.poll_busy
            && self.rss.store.rules.iter().any(|r| r.enabled)
        {
            let interval = std::time::Duration::from_secs(
                u64::from(self.rss.store.poll_interval_mins.max(1)) * 60,
            );
            if self
                .rss
                .last_poll_at
                .is_none_or(|last| last.elapsed() >= interval)
            {
                self.trigger_rss_poll_now(false);
            }
        }

        if let Some(runtime_info) = self.services.query_player_runtime_info()
            && self.player.runtime_info != runtime_info
        {
            self.player.unavailable_reason = runtime_info.unavailable_reason.clone();
            self.player.runtime_info = runtime_info;
            changes.player_runtime_changed = true;
            changes.playback_structural = true;
        }

        if let Some(telemetry) = self.services.query_enhancement_telemetry()
            && self.playback.enhancement != telemetry
        {
            self.playback.enhancement = telemetry;
            changes.playback_structural = true;
            changes.playback_time_only = false;
        }

        // Poll completed asynchronous Bangumi Discover queries (seasonal / genre / index search).
        let discover_responses = self.services.poll_discover_responses();
        if !discover_responses.is_empty() {
            for resp in discover_responses {
                self.apply_discover_query_response(resp);
            }
            changes.discover_changed = true;
        }

        // Poll completed asynchronous Bangumi Account & Collection Sync events.
        let bangumi_events = self.services.poll_bangumi_events();
        if !bangumi_events.is_empty() {
            for ev in bangumi_events {
                self.apply_bangumi_event(ev);
            }
            changes.bangumi_changed = true;
        }

        // Poll completed asynchronous RSS/online media source queries.
        let source_responses = self.services.poll_sources_responses();
        if !source_responses.is_empty() {
            let is_live = self.services.is_live_runtime();
            for resp in source_responses {
                self.sources.pending_queries = self.sources.pending_queries.saturating_sub(1);
                let matches_target = self.sources.pending_target.is_none_or(|(sid, ep)| {
                    sid == resp.subject_id && (ep - resp.episode_number).abs() < 0.05
                });
                if matches_target && (is_live || !resp.items.is_empty()) {
                    let mut items = resp.items;
                    self.apply_source_memory_bonus(resp.subject_id, &mut items);
                    // An empty answer from unreachable sources says nothing about the episode.
                    if !items.is_empty() || resp.failures.is_empty() {
                        self.remember_release(
                            resp.subject_id,
                            resp.episode_number,
                            !items.is_empty(),
                        );
                    }
                    self.sources.subject_id = Some(resp.subject_id);
                    self.sources.episode = Some(resp.episode_number);
                    self.sources.last_failures = resp.failures;
                    self.catalog.sources = items;
                    changes.sources_changed = true;

                    if is_live
                        && let Some((auto_sid, auto_ep)) = self.sources.pending_autoplay_target
                        && auto_sid == resp.subject_id
                        && (auto_ep - resp.episode_number).abs() < 0.05
                        && self.playback.subject_id == resp.subject_id
                        && (self.playback.episode_number - resp.episode_number).abs() < 0.05
                        && matches!(self.nav.route, Route::Watch(_))
                    {
                        self.sources.pending_autoplay_target = None;
                        let _ = self
                            .try_autoplay_from_loaded_sources(resp.subject_id, resp.episode_number);
                        changes.playback_structural = true;
                    }
                }
            }
            if self.sources.pending_queries == 0 {
                self.sources.pending_target = None;
            }
        }

        // Poll completed asynchronous Animeko source subscription sync events.
        let sub_events = self.services.poll_subscription_events();
        if !sub_events.is_empty() {
            for ev in sub_events {
                self.sources.pending_subscription_syncs =
                    self.sources.pending_subscription_syncs.saturating_sub(1);
                match ev {
                    SubscriptionAsyncEvent::Synced {
                        subscription_id,
                        sources,
                        synced_at_unix,
                    } => {
                        self.apply_subscription_sync_success(
                            &subscription_id,
                            sources,
                            synced_at_unix,
                        );
                    }
                    SubscriptionAsyncEvent::Failed {
                        subscription_id,
                        error,
                    } => {
                        if let Some(sub) = self
                            .settings
                            .source_subscriptions
                            .iter_mut()
                            .find(|s| s.id == subscription_id)
                        {
                            sub.last_error = Some(error.clone());
                        }
                        self.push_toast("刷新订阅源失败", Some(error), ToastSeverity::Error);
                    }
                }
            }
            changes.sources_changed = true;
        }

        // Poll completed asynchronous full local library & archived disk scans.
        let full_scans = self.services.poll_local_library_scan_results();
        if let Some(mut result) = full_scans.into_iter().last() {
            library::resolve_subject_matches_with_bindings(
                &mut result.user_items,
                &self.catalog.subjects,
                &self.library.bindings,
            );
            library::resolve_subject_matches_with_bindings(
                &mut result.cached_disk_items,
                &self.catalog.subjects,
                &self.library.bindings,
            );
            library::resolve_library_entry_matches_with_bindings(
                &mut result.archived_entries,
                &self.catalog.subjects,
                &self.library.bindings,
            );
            if self.services.is_live_runtime() && self.catalog.library != result.archived_entries {
                self.catalog.library = result.archived_entries;
                changes.downloads_changed = true;
            }
            self.merge_local_library_items_with_disk(result.cached_disk_items, result.user_items);
            self.library.pending_scan = false;
            changes.library_changed = true;
            if std::mem::take(&mut self.library.notify_scan_complete) {
                let groups = self.local_library_group_count(LocalLibraryFilter::All);
                let files = self.library.items.len();
                self.push_toast(
                    "本地库重新扫描完成",
                    Some(format!("共索引 {groups} 部番剧 · {files} 个视频文件")),
                    ToastSeverity::Success,
                );
            }
        }

        // Poll completed asynchronous local library directory scans (legacy hook fallback).
        let scan_batches = self.services.poll_local_library_scans();
        if let Some(mut user_items) = scan_batches.into_iter().last() {
            library::resolve_subject_matches_with_bindings(
                &mut user_items,
                &self.catalog.subjects,
                &self.library.bindings,
            );
            self.merge_local_library_items(user_items);
            self.library.pending_scan = false;
            changes.library_changed = true;
            if std::mem::take(&mut self.library.notify_scan_complete) {
                let groups = self.local_library_group_count(LocalLibraryFilter::All);
                let files = self.library.items.len();
                self.push_toast(
                    "本地库重新扫描完成",
                    Some(format!("共索引 {groups} 部番剧 · {files} 个视频文件")),
                    ToastSeverity::Success,
                );
            }
        }

        let states = self.episode_state_fingerprint();
        if self.episode_states != states {
            self.episode_states = states;
            changes.episode_states_changed = true;
        }

        changes
    }

    /// Returns true while any asynchronous Bangumi Discover query is still in flight.
    #[must_use]
    pub fn has_pending_discover_queries(&self) -> bool {
        self.discover.pending_season_query_id.is_some()
            || self.discover.pending_index_query_id.is_some()
            || self.discover.pending_genre_query_id.is_some()
            || self.palette.pending_query_id.is_some()
    }

    /// Returns true while any Bangumi authentication, OAuth2 callback wait, or collection sync is active.
    #[must_use]
    pub fn has_pending_bangumi_activity(&self) -> bool {
        self.account.session_checking
            || self.account.auth_busy
            || self.account.oauth_waiting
            || self.account.sync_busy
    }

    /// Returns true while any asynchronous RSS/online media source query is still in flight.
    #[must_use]
    pub fn has_pending_sources_queries(&self) -> bool {
        self.sources.pending_queries > 0
    }

    /// Returns true while an asynchronous local library directory scan is running in the background.
    #[must_use]
    pub fn has_pending_local_library_scan(&self) -> bool {
        self.library.pending_scan
    }

    /// Returns `true` when any live background activity needs active UI polling
    /// (active video playback on Watch, downloading/seeding tasks, or in-flight async
    /// Discover, Bangumi, source, download, or local-library work).
    ///
    /// When `false`, the desktop shell can back off idle wakeups to `1500ms`.
    #[must_use]
    pub fn has_active_background_work(&self) -> bool {
        let playing_on_watch = matches!(self.nav.route, Route::Watch(_))
            && self.playback.state == PlaybackState::Playing;
        let has_active_downloads = self.catalog.downloads.iter().any(|t| {
            matches!(
                t.state,
                DownloadState::Downloading
                    | DownloadState::Seeding
                    | DownloadState::Queued
                    | DownloadState::ResolvingMetadata
                    | DownloadState::Checking
            )
        });
        playing_on_watch
            || has_active_downloads
            || self.downloads.pending_ops > 0
            || self.has_pending_discover_queries()
            || self.has_pending_bangumi_activity()
            || self.has_pending_sources_queries()
            || self.sources.pending_subscription_syncs > 0
            || self.danmaku.loading
            || self.has_pending_local_library_scan()
    }

    /// Drains any external HTTPS URLs queued by async flows (e.g. OAuth2 browser authorization).
    pub fn take_pending_external_urls(&mut self) -> Vec<String> {
        std::mem::take(&mut self.system.pending_external_urls)
    }

    /// Total number of anime subjects currently tracked across all 5 Bangumi collection buckets.
    #[must_use]
    pub fn total_bangumi_collection_count(&self) -> usize {
        self.catalog
            .subjects
            .iter()
            .filter(|s| s.collection.is_some())
            .count()
    }

    /// Human-readable relative/formatted Chinese label for the last successful Bangumi sync time.
    #[must_use]
    pub fn format_last_sync_zh(&self) -> String {
        let Some(ts) = self.settings.bangumi_last_sync_unix else {
            return "尚未同步".into();
        };
        let now = now_unix_secs();
        let diff = now.saturating_sub(ts);
        if diff < 60 {
            "刚刚同步".into()
        } else if diff < 3600 {
            format!("{} 分钟前", diff / 60)
        } else if diff < 86_400 {
            format!("{} 小时前", diff / 3600)
        } else {
            format!("{} 天前", diff / 86_400)
        }
    }

    /// Queries the live multi-source aggregator synchronously for a subject/episode and refreshes
    /// `catalog.sources`. Prefer [`Self::request_episode_sources`] on UI interactions so HTTP RSS
    /// fetches never block the UI thread.
    pub fn refresh_episode_sources(
        &mut self,
        subject_id: SubjectId,
        episode: Option<f32>,
    ) -> usize {
        let Some(subject) = self.subject(subject_id) else {
            return 0;
        };
        let mut query = SourceQuery::for_subject(subject);
        if let Some(ep) = episode {
            query = query.with_episode(ep);
        }
        if let Some(items) = self.services.query_sources(&query) {
            let count = items.len();
            self.catalog.sources = items;
            count
        } else {
            0
        }
    }

    /// Submits a non-blocking background RSS/online media source query for a subject/episode
    /// (falling back to synchronous [`AppServiceHooks::query_sources`] only when the active
    /// hooks do not support async source queries). Returns `true` if queued asynchronously.
    pub fn request_episode_sources(&mut self, subject_id: SubjectId, episode: Option<f32>) -> bool {
        let Some((query, total_episodes)) = self
            .subject(subject_id)
            .map(|s| (SourceQuery::for_subject(s), s.total_episodes))
        else {
            return false;
        };
        let ep_num = episode.unwrap_or(self.playback.episode_number);
        if self.services.is_live_runtime()
            && (self.sources.subject_id != Some(subject_id)
                || self
                    .sources
                    .episode
                    .is_some_and(|prev| (prev - ep_num).abs() >= 0.05))
        {
            self.catalog.sources.clear();
            self.sources.subject_id = Some(subject_id);
            self.sources.episode = Some(ep_num);
        }
        let mut query = query.with_allow_unnumbered_episode(total_episodes == 1 && ep_num <= 1.0);
        if let Some(mem) = self.source_memory.subjects.get(&subject_id) {
            for alias in &mem.custom_search_aliases {
                let trimmed = alias.trim();
                if !trimmed.is_empty() {
                    query = query.with_fallback_keyword(trimmed.to_owned());
                }
            }
        }
        if let Some(ep) = episode {
            query = query.with_episode(ep);
        }
        if self
            .services
            .submit_sources_query(subject_id, ep_num, query.clone())
        {
            self.sources.pending_queries = self.sources.pending_queries.saturating_add(1);
            self.sources.pending_target = Some((subject_id, ep_num));
            return true;
        }
        if let Some(mut items) = self.services.query_sources(&query) {
            self.apply_source_memory_bonus(subject_id, &mut items);
            self.sources.subject_id = Some(subject_id);
            self.sources.episode = Some(ep_num);
            self.catalog.sources = items;
            if self.services.is_live_runtime()
                && let Some((auto_sid, auto_ep)) = self.sources.pending_autoplay_target
                && auto_sid == subject_id
                && (auto_ep - ep_num).abs() < 0.05
            {
                self.sources.pending_autoplay_target = None;
                let _ = self.try_autoplay_from_loaded_sources(subject_id, ep_num);
            }
        } else if self.services.is_live_runtime()
            && let Some((auto_sid, auto_ep)) = self.sources.pending_autoplay_target
            && auto_sid == subject_id
            && (auto_ep - ep_num).abs() < 0.05
        {
            self.sources.pending_autoplay_target = None;
            let _ = self.try_autoplay_from_loaded_sources(subject_id, ep_num);
        }
        false
    }

    /// Convenience helper for direct navigation.
    pub fn navigate(&mut self, route: Route) {
        self.dispatch(ShellAction::Navigate(route));
    }

    pub(crate) fn clear_all_collection_flags(&mut self) {
        for subject in &mut self.catalog.subjects {
            subject.collection = None;
        }
        self.bump_catalog_revision();
    }

    pub(crate) fn open_bangumi_login_dialog(&mut self, error: Option<String>) {
        if !self.account.dialog_open {
            self.account.dialog_open = true;
            if self.account.oauth_client_id.is_empty()
                && let Some(saved_id) = &self.settings.bangumi_oauth_client_id
            {
                self.account.oauth_client_id = saved_id.clone();
            }
            self.account.auth_error = error;
        } else if error.is_some() {
            self.account.auth_error = error;
        }
    }

    pub(crate) fn apply_bangumi_event(&mut self, event: BangumiAsyncEvent) {
        match event {
            BangumiAsyncEvent::SessionMissing => {
                self.account.session_checking = false;
                self.account.cached_session_unverified = false;
                self.account.sync_busy = false;
                self.account.auth_busy = false;
                self.account.oauth_waiting = false;
                let was_connected = self.settings.bangumi.connected;
                self.settings.bangumi = BangumiAccountConfig::default();
                self.settings.bangumi_last_sync_unix = None;
                self.clear_all_collection_flags();
                self.apply_local_tracking_to_catalog();
                if let Some(saved_id) = self.settings.bangumi_oauth_client_id.clone()
                    && self.account.oauth_client_id.trim().is_empty()
                {
                    self.account.oauth_client_id = saved_id;
                }
                if was_connected {
                    let _ = save_settings(&self.paths, &self.settings);
                    self.open_bangumi_login_dialog(None);
                }
            }
            BangumiAsyncEvent::SessionExpired(msg) => {
                self.account.session_checking = false;
                self.account.cached_session_unverified = false;
                self.account.sync_busy = false;
                self.account.auth_busy = false;
                self.account.oauth_waiting = false;
                self.settings.bangumi = BangumiAccountConfig::default();
                self.settings.bangumi_last_sync_unix = None;
                self.clear_all_collection_flags();
                self.apply_local_tracking_to_catalog();
                let _ = save_settings(&self.paths, &self.settings);
                self.push_toast(
                    "Bangumi 登录凭据已过期",
                    Some(msg.clone()),
                    ToastSeverity::Warning,
                );
                self.open_bangumi_login_dialog(Some(msg));
            }
            BangumiAsyncEvent::AuthSucceeded {
                account,
                collections,
                synced_at_unix,
                silent,
            } => {
                let display = account
                    .nickname
                    .clone()
                    .or_else(|| account.username.clone())
                    .unwrap_or_else(|| "Bangumi".into());
                let count = collections.len();
                self.settings.bangumi = account;
                self.account.auth_busy = false;
                self.account.oauth_waiting = false;
                self.account.sync_busy = false;
                self.account.session_checking = false;
                self.account.cached_session_unverified = false;
                self.account.auth_error = None;
                self.account.token_input.clear();
                self.account.oauth_client_secret.clear();
                self.apply_bangumi_collections(collections, synced_at_unix);
                let local_col_count = self.local_tracking.collections.len();
                let local_ep_count: usize = self
                    .local_tracking
                    .watched_episodes
                    .values()
                    .map(Vec::len)
                    .sum();
                if (local_col_count > 0 || local_ep_count > 0) && !silent {
                    self.account.pending_local_merge = Some(LocalBangumiMergeSummary {
                        collection_count: local_col_count,
                        watched_episode_count: local_ep_count,
                    });
                }
                if !silent {
                    self.account.dialog_open = false;
                    self.push_toast(
                        format!("已登录 Bangumi · {display}"),
                        Some(format!("已同步 {count} 部真实追番收藏")),
                        ToastSeverity::Success,
                    );
                }
            }
            BangumiAsyncEvent::AuthFailed(message) => {
                self.account.session_checking = false;
                self.account.cached_session_unverified = false;
                self.account.auth_busy = false;
                self.account.oauth_waiting = false;
                self.account.sync_busy = false;
                self.account.auth_error = Some(message.clone());
                self.push_toast("Bangumi 登录失败", Some(message), ToastSeverity::Error);
            }
            BangumiAsyncEvent::OAuthAuthorizeReady { authorize_url } => {
                if authorize_url.starts_with("https://") {
                    self.system.pending_external_urls.push(authorize_url);
                }
            }
            BangumiAsyncEvent::OAuthCancelled => {
                self.account.oauth_waiting = false;
                self.account.auth_busy = false;
            }
            BangumiAsyncEvent::CollectionsSynced {
                collections,
                synced_at_unix,
                silent,
            } => {
                let count = collections.len();
                self.account.session_checking = false;
                self.account.sync_busy = false;
                self.apply_bangumi_collections(collections, synced_at_unix);
                if !silent {
                    self.push_toast(
                        format!("Bangumi 追番同步完成（共 {count} 部）"),
                        Some("已更新全部五态收藏与观看进度".into()),
                        ToastSeverity::Success,
                    );
                }
            }
            BangumiAsyncEvent::SubjectDetailRefreshed(incoming) => {
                if self
                    .hydration
                    .detail_error
                    .as_ref()
                    .is_some_and(|(sid, _)| *sid == incoming.id)
                {
                    self.hydration.detail_error = None;
                }
                self.apply_subject_detail_refresh(incoming);
            }
            BangumiAsyncEvent::SubjectDetailFailed {
                subject_id,
                message,
            } => {
                self.hydration.detail_error = Some((subject_id, message));
            }
            BangumiAsyncEvent::SyncError { operation, message } => {
                self.account.session_checking = false;
                self.account.cached_session_unverified = false;
                self.account.sync_busy = false;
                self.push_toast(
                    format!("Bangumi {operation}失败"),
                    Some(message),
                    ToastSeverity::Error,
                );
            }
        }
    }

    pub(crate) fn apply_bangumi_collections(
        &mut self,
        collections: Vec<BangumiSubject>,
        synced_at_unix: u64,
    ) {
        let before: Vec<(SubjectId, Option<CollectionStatus>)> = self
            .catalog
            .subjects
            .iter()
            .map(|s| (s.id, s.collection))
            .collect();
        self.clear_all_collection_flags();
        for mut incoming in collections {
            if incoming.display_title().trim().is_empty() {
                continue;
            }
            let watched = incoming.watched_episodes;
            if incoming.episodes.is_empty() && !self.services.is_live_runtime() {
                let total = incoming.total_episodes.max(watched).clamp(1, 200);
                let mut synth = synth_episodes_for_subject(&incoming, total);
                for ep in &mut synth {
                    if (ep.number.round() as u32) <= watched {
                        ep.status = EpisodeStatus::Watched;
                    } else if ep.status == EpisodeStatus::Watched {
                        ep.status = EpisodeStatus::Unwatched;
                    }
                }
                incoming.episodes = synth;
                if incoming.total_episodes == 0 {
                    incoming.total_episodes = total;
                }
            }
            if let Some(existing) = self.subject_mut(incoming.id) {
                existing.collection = incoming.collection;
                existing.watched_episodes = incoming.watched_episodes;
                if incoming.user_rate.is_some() {
                    existing.user_rate = incoming.user_rate;
                }
                if incoming.user_comment.is_some() {
                    existing.user_comment = incoming.user_comment;
                }
                if !incoming.user_tags.is_empty() {
                    existing.user_tags = incoming.user_tags;
                }
                if incoming.total_episodes > 0 {
                    existing.total_episodes = incoming.total_episodes;
                }
                if incoming.aired_episodes > 0 {
                    existing.aired_episodes = incoming.aired_episodes;
                }
                if incoming.score > 0.0 {
                    existing.score = incoming.score;
                }
                if incoming.rank.is_some() {
                    existing.rank = incoming.rank;
                }
                if incoming.images.poster_url.starts_with("http") {
                    existing.images = incoming.images;
                }
                if existing.summary.trim().is_empty() && !incoming.summary.trim().is_empty() {
                    existing.summary = incoming.summary;
                }
                if existing.air_date.trim().is_empty() && !incoming.air_date.trim().is_empty() {
                    existing.air_date = incoming.air_date;
                }
                for tag in incoming.tags {
                    if !existing.tags.iter().any(|t| t == &tag) && existing.tags.len() < 16 {
                        existing.tags.push(tag);
                    }
                }
                if existing.episodes.is_empty() {
                    existing.episodes = incoming.episodes;
                } else if !incoming.episodes.is_empty() {
                    for ep in &mut existing.episodes {
                        if let Some(inc) = incoming
                            .episodes
                            .iter()
                            .find(|inc| inc.id == ep.id)
                            .or_else(|| {
                                incoming
                                    .episodes
                                    .iter()
                                    .find(|inc| (inc.number - ep.number).abs() < 0.05)
                            })
                        {
                            ep.status = inc.status;
                        }
                    }
                } else {
                    for ep in &mut existing.episodes {
                        let ep_num = ep.number.round() as u32;
                        if ep_num <= watched {
                            ep.status = EpisodeStatus::Watched;
                        } else if ep.status == EpisodeStatus::Watched {
                            ep.status = EpisodeStatus::Unwatched;
                        }
                    }
                }
            } else {
                self.push_subject(incoming);
            }
        }
        self.bump_catalog_revision();
        // A status changed on the website pauses or resumes the rule just like one changed here.
        for (id, status) in before {
            let after = self.subject(id).and_then(|s| s.collection);
            self.sync_follow_rule(id, status, after);
        }
        self.settings.bangumi_last_sync_unix = Some(synced_at_unix);
        let _ = save_settings(&self.paths, &self.settings);
    }

    pub(crate) fn apply_subject_detail_refresh(&mut self, mut incoming: BangumiSubject) {
        if incoming.display_title().trim().is_empty() {
            return;
        }
        let sid = incoming.id;
        if let Some(existing) = self.subject_mut(sid) {
            incoming.keep_extras_of(existing);
            if incoming.collection.is_none() {
                incoming.collection = existing.collection;
            }
            if incoming.user_rate.is_none() {
                incoming.user_rate = existing.user_rate;
            }
            if incoming.user_comment.is_none() {
                incoming.user_comment = existing.user_comment.clone();
            }
            if incoming.user_tags.is_empty() && !existing.user_tags.is_empty() {
                incoming.user_tags = existing.user_tags.clone();
            }
            if incoming.summary.trim().is_empty() && !existing.summary.trim().is_empty() {
                incoming.summary = existing.summary.clone();
            }
            if incoming.studio.is_none() {
                incoming.studio = existing.studio.clone();
            }
            if !incoming.images.poster_url.starts_with("http")
                && existing.images.poster_url.starts_with("http")
            {
                incoming.images = existing.images.clone();
            }
            if !incoming.episodes.is_empty() {
                for ep in &mut incoming.episodes {
                    if let Some(old) = existing
                        .episodes
                        .iter()
                        .find(|e| (e.number - ep.number).abs() < 0.05)
                    {
                        ep.download_progress = old.download_progress;
                        ep.local_path = old.local_path.clone();
                        ep.resume_position_secs = old.resume_position_secs;
                        if ep.status == EpisodeStatus::Unwatched
                            && matches!(
                                old.status,
                                EpisodeStatus::Cached | EpisodeStatus::Downloading
                            )
                        {
                            ep.status = old.status;
                        }
                    }
                }
            } else {
                incoming.episodes = existing.episodes.clone();
            }
            *existing = incoming;
            self.bump_catalog_revision();
        } else {
            self.push_subject(incoming);
        }

        if self.playback.subject_id == sid
            && let Some(sub) = self.subject(sid).cloned()
            && let Some(ep) = sub
                .episode_by_number(self.playback.episode_number)
                .or_else(|| sub.episodes.first())
        {
            let old_ep_id = self.playback.episode_id;
            let old_ep_num = self.playback.episode_number;
            self.playback.episode_id = ep.id;
            self.playback.episode_number = ep.number;
            if !ep.display_title().is_empty() {
                self.playback.episode_title = ep.display_title().to_owned();
            }
            if self.downloads.pending_stream_target == Some((sid, old_ep_id)) {
                self.downloads.pending_stream_target = Some((sid, ep.id));
            }
            if (ep.number - old_ep_num).abs() >= 0.05
                && self.sources.pending_autoplay_target == Some((sid, old_ep_num))
            {
                self.sources.pending_autoplay_target = Some((sid, ep.number));
                let _ = self.request_episode_sources(sid, Some(ep.number));
            }
        }
    }

    pub(crate) fn trigger_season_query(&mut self) {
        self.trigger_season_query_page(0);
    }

    pub(crate) fn trigger_season_query_page(&mut self, offset: usize) {
        let bounds = air_date_bounds_for_filter(self.discover.season_year, self.discover.quarter);
        let req = SearchSubjectsRequest::anime("")
            .with_sort(self.discover.sort.to_search_sort())
            .with_air_date_bounds(bounds);
        self.dispatch_discover_query_at(DiscoverQueryTarget::Season, req, 25, offset);
    }

    pub(crate) fn trigger_index_query(&mut self) {
        self.trigger_index_query_page(0);
    }

    pub(crate) fn trigger_index_query_page(&mut self, offset: usize) {
        let mut req = SearchSubjectsRequest::anime(&self.discover.search_query)
            .with_sort(self.discover.sort.to_search_sort());
        if let Some(genre) = &self.discover.genre {
            req = req.with_tag(genre);
        }
        let bounds =
            air_date_bounds_for_filter(self.discover.index_year, self.discover.index_quarter);
        if !bounds.is_empty() {
            req = req.with_air_date_bounds(bounds);
        }
        self.dispatch_discover_query_at(DiscoverQueryTarget::Index, req, 25, offset);
    }

    pub(crate) fn trigger_featured_genre_query(&mut self) {
        let req = SearchSubjectsRequest::anime("")
            .with_sort(BangumiSort::Heat)
            .with_tag(&self.discover.featured_genre);
        self.dispatch_discover_query_at(DiscoverQueryTarget::FeaturedGenre, req, 15, 0);
    }

    pub(crate) fn trigger_palette_search(&mut self, keyword: &str) {
        let req =
            SearchSubjectsRequest::anime(keyword).with_sort(anineko_tracker::SearchSort::Match);
        self.dispatch_discover_query_at(DiscoverQueryTarget::CommandPaletteSearch, req, 8, 0);
    }

    pub(crate) fn dispatch_discover_query_at(
        &mut self,
        target: DiscoverQueryTarget,
        request: SearchSubjectsRequest,
        limit: usize,
        offset: usize,
    ) {
        self.discover.query_seq = self.discover.query_seq.saturating_add(1);
        let request_id = self.discover.query_seq;
        match target {
            DiscoverQueryTarget::Season => {
                if offset == 0 {
                    self.discover.season_error = None;
                    self.discover.season_has_more = false;
                }
            }
            DiscoverQueryTarget::Index => {
                if offset == 0 {
                    self.discover.index_error = None;
                    self.discover.index_has_more = false;
                }
            }
            DiscoverQueryTarget::FeaturedGenre => {
                self.discover.genre_error = None;
            }
            DiscoverQueryTarget::CommandPaletteSearch => {}
        }

        let submitted = self.services.submit_discover_query(DiscoverQueryRequest {
            request_id,
            target,
            request: request.clone(),
            limit,
            offset,
        });
        if submitted {
            match target {
                DiscoverQueryTarget::Season => {
                    self.discover.pending_season_query_id = Some(request_id)
                }
                DiscoverQueryTarget::Index => {
                    self.discover.pending_index_query_id = Some(request_id)
                }
                DiscoverQueryTarget::FeaturedGenre => {
                    self.discover.pending_genre_query_id = Some(request_id);
                }
                DiscoverQueryTarget::CommandPaletteSearch => {
                    self.palette.pending_query_id = Some(request_id);
                }
            }
            return;
        }

        // Synchronous fallback for test / custom hooks that implement `search_bangumi_request` or
        // `search_bangumi` without an async channel.
        let found = self
            .services
            .search_bangumi_request(&request, limit)
            .or_else(|| {
                self.services.search_bangumi(
                    &request.keyword,
                    request.sort,
                    request.filter.tag.first().map(String::as_str),
                    limit,
                )
            });
        if let Some(items) = found {
            self.apply_discover_query_response(DiscoverQueryResponse {
                request_id,
                target,
                offset,
                items,
                has_more: false,
                error: None,
            });
        }
    }

    pub(crate) fn apply_discover_query_response(&mut self, response: DiscoverQueryResponse) {
        let ids = self.merge_discovered_subjects(response.items);
        match response.target {
            DiscoverQueryTarget::Season => {
                if self.discover.pending_season_query_id.is_none()
                    || self.discover.pending_season_query_id == Some(response.request_id)
                {
                    self.discover.pending_season_query_id = None;
                    self.discover.season_error = response.error.clone();
                    if response.error.is_none() {
                        self.discover.season_has_more = response.has_more;
                        if response.offset > 0 {
                            let existing =
                                self.discover.season_results.get_or_insert_with(Vec::new);
                            for id in ids {
                                if !existing.contains(&id) {
                                    existing.push(id);
                                }
                            }
                        } else {
                            self.discover.season_results = Some(ids);
                        }
                    }
                }
            }
            DiscoverQueryTarget::Index => {
                if self.discover.pending_index_query_id.is_none()
                    || self.discover.pending_index_query_id == Some(response.request_id)
                {
                    self.discover.pending_index_query_id = None;
                    self.discover.index_error = response.error.clone();
                    if response.error.is_none() {
                        self.discover.index_has_more = response.has_more;
                        if response.offset > 0 {
                            let existing =
                                self.discover.search_results.get_or_insert_with(Vec::new);
                            for id in ids {
                                if !existing.contains(&id) {
                                    existing.push(id);
                                }
                            }
                        } else {
                            self.discover.search_results = Some(ids);
                        }
                    }
                }
            }
            DiscoverQueryTarget::FeaturedGenre => {
                if self.discover.pending_genre_query_id.is_none()
                    || self.discover.pending_genre_query_id == Some(response.request_id)
                {
                    self.discover.pending_genre_query_id = None;
                    self.discover.genre_error = response.error;
                    if self.discover.genre_error.is_none() {
                        self.discover.featured_genre_results = Some(ids);
                    }
                }
            }
            DiscoverQueryTarget::CommandPaletteSearch => {
                if self.palette.pending_query_id.is_none()
                    || self.palette.pending_query_id == Some(response.request_id)
                {
                    self.palette.pending_query_id = None;
                    if response.error.is_none() {
                        self.palette.remote_results = ids;
                    }
                }
            }
        }
    }

    pub(crate) fn merge_discovered_subjects(
        &mut self,
        found: Vec<BangumiSubject>,
    ) -> Vec<SubjectId> {
        let mut ids = Vec::with_capacity(found.len());
        for mut sub in found {
            if sub.display_title().trim().is_empty() {
                continue;
            }
            if sub.episodes.is_empty() && !self.services.is_live_runtime() {
                let total = sub.total_episodes.clamp(12, 24);
                sub.episodes = synth_episodes_for_subject(&sub, total);
                if sub.total_episodes == 0 {
                    sub.total_episodes = total;
                }
                if sub.aired_episodes == 0 {
                    sub.aired_episodes = total;
                }
            }
            let id = sub.id;
            if let Some(existing) = self.subject_mut(id) {
                if sub.images.poster_url.starts_with("http") {
                    existing.images = sub.images;
                }
                if existing.summary.trim().is_empty() && !sub.summary.trim().is_empty() {
                    existing.summary = sub.summary;
                }
                if existing.air_date.trim().is_empty() && !sub.air_date.trim().is_empty() {
                    existing.air_date = sub.air_date;
                }
                if existing.score <= 0.0 && sub.score > 0.0 {
                    existing.score = sub.score;
                }
                if existing.rank.is_none() {
                    existing.rank = sub.rank;
                }
                for tag in sub.tags {
                    if !existing.tags.iter().any(|t| t == &tag) && existing.tags.len() < 16 {
                        existing.tags.push(tag);
                    }
                }
            } else {
                self.push_subject(sub);
            }
            ids.push(id);
        }
        self.bump_catalog_revision();
        ids
    }

    pub(crate) fn mutate_episode_status(
        &mut self,
        subject_id: SubjectId,
        episode_id: u64,
        status: EpisodeStatus,
    ) -> Option<(String, f32)> {
        let before = self.subject(subject_id)?.collection;
        let (title, ep_num) = {
            let subject = self.subject_mut(subject_id)?;
            let ep = subject.episode_mut(episode_id)?;
            ep.status = status;
            let ep_num = ep.number;
            subject.watched_episodes = subject
                .episodes
                .iter()
                .filter(|e| e.status == EpisodeStatus::Watched)
                .count() as u32;
            if subject.total_episodes > 0 && subject.watched_episodes >= subject.total_episodes {
                subject.collection = Some(CollectionStatus::Done);
            } else if subject.watched_episodes > 0
                && subject.collection == Some(CollectionStatus::Wish)
            {
                subject.collection = Some(CollectionStatus::Watching);
            }
            (subject.display_title().to_owned(), ep_num)
        };
        self.bump_catalog_revision();
        let after = self.subject(subject_id)?.collection;
        self.sync_follow_rule(subject_id, before, after);
        Some((title, ep_num))
    }
}
