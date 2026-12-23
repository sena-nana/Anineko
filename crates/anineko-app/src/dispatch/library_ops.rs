use crate::services::BangumiHooks;
use std::path::Path;

use anineko_core::storage::{load_json_versioned, save_json_atomic};
use anineko_core::{
    BangumiSubject, CollectionStatus, EpisodeStatus, LocalLibraryOrigin, LocalTrackingState,
    WatchHistoryEntry,
};

use crate::actions::TrackingAction;
use crate::formatters::*;
use crate::library;
use crate::persistence::save_settings;
use crate::state::AninekoApp;
use crate::types::*;

impl AninekoApp {
    pub(crate) fn add_user_library_path(&mut self, raw_path: &str) {
        let cleaned = library::sanitize_user_path(raw_path);
        if cleaned.is_empty() {
            self.push_toast("请输入本地目录或视频文件路径", None, ToastSeverity::Warning);
            return;
        }
        let target = Path::new(&cleaned);
        if !target.exists() {
            self.push_toast("路径不存在或无法访问", Some(cleaned), ToastSeverity::Error);
            return;
        }
        if target.is_file() && !library::is_supported_video_path(target) {
            self.push_toast(
                "不支持的视频文件格式",
                Some("支持 .mkv / .mp4 / .webm / .avi / .mov / .m4v".into()),
                ToastSeverity::Warning,
            );
            return;
        }

        let new_key = library::normalize_path_key(&cleaned);
        let already_exists = self
            .settings
            .user_library_dirs
            .iter()
            .any(|existing| library::normalize_path_key(existing) == new_key);

        if already_exists {
            self.add_library_dialog_open = false;
            if self.request_local_library_rescan(true) {
                self.push_toast(
                    "该本地路径已在库中，正在后台重新扫描",
                    Some(compact_display_path(&cleaned, 48)),
                    ToastSeverity::Info,
                );
            } else {
                self.push_toast(
                    "该本地路径已在库中，已重新扫描",
                    Some(compact_display_path(&cleaned, 48)),
                    ToastSeverity::Info,
                );
            }
            return;
        }

        self.settings.user_library_dirs.push(cleaned.clone());
        self.add_library_dialog_open = false;
        let _ = save_settings(&self.paths, &self.settings);

        if self.request_local_library_rescan(true) {
            self.push_toast(
                "已添加本地路径，正在后台扫描视频文件",
                Some(compact_display_path(&cleaned, 48)),
                ToastSeverity::Info,
            );
            return;
        }

        let scanned_count = library::scan_path_for_media(
            target,
            LocalLibraryOrigin::UserAdded,
            &self.catalog.subjects,
        )
        .len();

        if scanned_count > 0 {
            self.push_toast(
                format!("已添加本地路径并扫描到 {scanned_count} 个视频文件"),
                Some(compact_display_path(&cleaned, 48)),
                ToastSeverity::Success,
            );
        } else {
            self.push_toast(
                "已添加本地目录（暂未发现视频文件）",
                Some("放入 .mkv / .mp4 等动画视频后点击「重新扫描」即可显示".into()),
                ToastSeverity::Info,
            );
        }
    }

    pub(crate) fn remove_user_library_path(&mut self, path_to_remove: &str) {
        let remove_key = library::normalize_path_key(path_to_remove);
        let before = self.settings.user_library_dirs.len();
        self.settings
            .user_library_dirs
            .retain(|existing| library::normalize_path_key(existing) != remove_key);

        if self.settings.user_library_dirs.len() < before {
            self.request_local_library_rescan(false);
            let _ = save_settings(&self.paths, &self.settings);
            self.push_toast(
                "已从本地库索引移除该目录",
                Some("磁盘上的本地文件未被删除".into()),
                ToastSeverity::Info,
            );
        }
    }

    /// Returns up to `limit` most recent incomplete watch history entries for the `继续观看` shelf.
    #[must_use]
    pub fn continue_watching_entries(&self, limit: usize) -> Vec<&WatchHistoryEntry> {
        self.watch_history
            .iter()
            .filter(|entry| !entry.is_completed() && entry.position_secs >= 10.0)
            .take(limit)
            .collect()
    }

    pub(crate) fn load_local_tracking_and_history(&mut self) {
        if let Ok(Some(env)) = load_json_versioned::<LocalTrackingState>(
            &self.paths.local_tracking_file(),
            LOCAL_TRACKING_SCHEMA_VERSION,
        ) {
            self.local_tracking = env.payload;
        }
        if let Ok(Some(env)) = load_json_versioned::<Vec<WatchHistoryEntry>>(
            &self.paths.watch_history_file(),
            WATCH_HISTORY_SCHEMA_VERSION,
        ) {
            self.watch_history = env.payload;
            self.watch_history
                .sort_by_key(|a| std::cmp::Reverse(a.last_watched_unix));
        }
        self.apply_local_tracking_to_catalog();
    }

    pub(crate) fn apply_local_tracking_to_catalog(&mut self) {
        let cached: Vec<BangumiSubject> = self
            .local_tracking
            .cached_subjects
            .values()
            .cloned()
            .collect();
        for sub in cached {
            if self.subject(sub.id).is_none() {
                self.push_subject(sub);
            }
        }

        let is_cloud = self.settings.bangumi.connected;
        if !is_cloud {
            let collections: Vec<(SubjectId, CollectionStatus)> = self
                .local_tracking
                .collections
                .iter()
                .map(|(&k, &v)| (k, v))
                .collect();
            for (sid, status) in collections {
                if let Some(sub) = self.subject_mut(sid) {
                    sub.collection = Some(status);
                }
            }
            let watched_map: Vec<(SubjectId, Vec<u64>)> = self
                .local_tracking
                .watched_episodes
                .iter()
                .map(|(&k, v)| (k, v.clone()))
                .collect();
            for (sid, watched_ids) in watched_map {
                if let Some(sub) = self.subject_mut(sid) {
                    for ep in &mut sub.episodes {
                        if watched_ids.contains(&ep.id) {
                            ep.status = EpisodeStatus::Watched;
                        }
                    }
                    sub.watched_episodes = sub
                        .episodes
                        .iter()
                        .filter(|ep| ep.status == EpisodeStatus::Watched)
                        .count() as u32;
                }
            }
        }

        let resume_entries: Vec<(String, f64)> = self
            .local_tracking
            .resume_positions
            .iter()
            .map(|(k, &v)| (k.clone(), v))
            .collect();
        for (key, secs) in resume_entries {
            if let Some((sid_str, ep_str)) = key.split_once(':')
                && let (Ok(sid), Ok(ep_id)) = (sid_str.parse::<u64>(), ep_str.parse::<u64>())
                && let Some(sub) = self.subject_mut(sid)
                && let Some(ep) = sub.episodes.iter_mut().find(|e| e.id == ep_id)
            {
                ep.resume_position_secs = Some(secs);
            }
        }
        self.bump_catalog_revision();
    }

    pub(crate) fn save_local_tracking(&self) {
        if self.paths.ensure_dirs().is_ok() {
            let _ = save_json_atomic(
                &self.paths.local_tracking_file(),
                LOCAL_TRACKING_SCHEMA_VERSION,
                &self.local_tracking,
            );
        }
    }

    pub(crate) fn save_watch_history(&self) {
        if self.paths.ensure_dirs().is_ok() {
            let _ = save_json_atomic(
                &self.paths.watch_history_file(),
                WATCH_HISTORY_SCHEMA_VERSION,
                &self.watch_history,
            );
        }
    }

    pub(crate) fn upsert_watch_history_from_playback(&mut self) {
        if self.playback.stream_uri.is_empty() && self.playback.subject_id == 0 {
            return;
        }
        let sid = (self.playback.subject_id > 0).then_some(self.playback.subject_id);
        let ep_id = (self.playback.episode_id > 0).then_some(self.playback.episode_id);
        let local_path = if Path::new(&self.playback.stream_uri).is_file() {
            Some(self.playback.stream_uri.clone())
        } else {
            None
        };
        let (title, poster_url) = if let Some(subject) = sid.and_then(|id| self.subject(id)) {
            (
                subject.display_title().to_owned(),
                subject.images.poster_url.clone(),
            )
        } else if !self.playback.episode_title.is_empty() {
            (self.playback.episode_title.clone(), String::new())
        } else {
            ("本地视频".to_owned(), String::new())
        };
        let key = if let (Some(s), Some(e)) = (sid, ep_id) {
            format!("bg:{s}:{e}")
        } else if let Some(lp) = &local_path {
            format!("file:{lp}")
        } else {
            format!("uri:{}", self.playback.stream_uri)
        };
        self.watch_history.retain(|entry| {
            if entry.id == key {
                return false;
            }
            if let (Some(s), Some(e)) = (sid, ep_id)
                && entry.subject_id == Some(s)
                && entry.episode_id == Some(e)
            {
                return false;
            }
            if let (Some(lp), Some(existing_lp)) = (&local_path, &entry.local_path)
                && lp == existing_lp
            {
                return false;
            }
            true
        });
        self.watch_history.insert(
            0,
            WatchHistoryEntry {
                id: key,
                subject_id: sid,
                title,
                poster_url,
                episode_id: ep_id,
                episode_number: self.playback.episode_number,
                episode_title: self.playback.episode_title.clone(),
                position_secs: self.playback.position_secs.max(0.0),
                duration_secs: self.playback.duration_secs.max(0.0),
                source_label: self.playback.source_label.clone(),
                local_path,
                last_watched_unix: now_unix_secs(),
            },
        );
        self.watch_history.truncate(MAX_WATCH_HISTORY_ITEMS);
    }

    pub(crate) fn record_watch_history_entry(&mut self) {
        self.upsert_watch_history_from_playback();
        self.save_watch_history();
    }

    pub(crate) fn save_current_playback_resume(&mut self, force_disk: bool) {
        let pos = self.playback.position_secs;
        if !pos.is_finite() || pos < 1.0 {
            return;
        }
        let sid = self.playback.subject_id;
        let ep_id = self.playback.episode_id;
        if sid > 0 && ep_id > 0 {
            self.local_tracking.set_resume(sid, ep_id, pos);
            if let Some(sub) = self.subject_mut(sid)
                && let Some(ep) = sub.episodes.iter_mut().find(|e| e.id == ep_id)
            {
                ep.resume_position_secs = Some(pos);
            }
        }
        self.upsert_watch_history_from_playback();
        self.playback.last_resume_saved_at_secs = pos;
        if force_disk {
            self.save_local_tracking();
            self.save_watch_history();
        }
    }

    pub(crate) fn maybe_auto_mark_current_episode_watched(&mut self) {
        if !self.settings.player.auto_mark_watched
            || self.playback.auto_marked_current_ep
            || self.playback.duration_secs <= 30.0
        {
            return;
        }
        let sid = self.playback.subject_id;
        let ep_id = self.playback.episode_id;
        if sid == 0 || ep_id == 0 {
            return;
        }
        let ratio = (self.playback.position_secs / self.playback.duration_secs).clamp(0.0, 1.0);
        if ratio < f64::from(self.settings.player.auto_mark_watched_threshold) {
            return;
        }
        self.playback.auto_marked_current_ep = true;
        let already_watched = self
            .subject(sid)
            .and_then(|s| s.episodes.iter().find(|e| e.id == ep_id))
            .is_some_and(|e| e.status == EpisodeStatus::Watched);
        if !already_watched {
            self.dispatch(TrackingAction::SetEpisodeStatus {
                subject_id: sid,
                episode_id: ep_id,
                status: EpisodeStatus::Watched,
            });
        }
    }

    pub(crate) fn confirm_merge_local_to_bangumi(&mut self) {
        let collections: Vec<(SubjectId, CollectionStatus)> = self
            .local_tracking
            .collections
            .iter()
            .map(|(&k, &v)| (k, v))
            .collect();
        let watched_map: Vec<(SubjectId, Vec<u64>)> = self
            .local_tracking
            .watched_episodes
            .iter()
            .map(|(&k, v)| (k, v.clone()))
            .collect();

        let mut merged_collections = 0usize;
        let mut merged_episodes = 0usize;

        for (sid, local_status) in collections {
            if is_synthetic_local_subject_id(sid) {
                continue;
            }
            let needs_update = self.subject(sid).is_none_or(|sub| sub.collection.is_none());
            if needs_update {
                if let Some(sub) = self.subject_mut(sid) {
                    sub.collection = Some(local_status);
                }
                self.services.on_collection_updated(sid, local_status);
                merged_collections += 1;
            }
        }

        for (sid, ep_ids) in watched_map {
            if is_synthetic_local_subject_id(sid) {
                continue;
            }
            for ep_id in ep_ids {
                let needs_update = self
                    .subject(sid)
                    .and_then(|sub| sub.episodes.iter().find(|e| e.id == ep_id))
                    .is_none_or(|ep| ep.status != EpisodeStatus::Watched);
                if needs_update {
                    let _ = self.mutate_episode_status(sid, ep_id, EpisodeStatus::Watched);
                    self.services
                        .on_episode_status_updated(sid, ep_id, EpisodeStatus::Watched);
                    merged_episodes += 1;
                }
            }
        }

        self.pending_local_bangumi_merge = None;
        self.bump_catalog_revision();
        self.push_toast(
            "已将本地追番进度合并至 Bangumi",
            Some(format!(
                "同步 {merged_collections} 部收藏、{merged_episodes} 话已看记录"
            )),
            ToastSeverity::Success,
        );
    }
}
