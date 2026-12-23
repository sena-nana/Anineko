//! Download tasks, transfer limits, storage locations and the shared delete confirmation.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anineko_core::{
    DownloadId, DownloadState, EpisodeStatus, LocalLibraryFilter, SpeedLimitMode, StorageIntent,
    format_jellyfin_episode_path, parse_anime_title,
};
use anineko_source::SourceQuery;

use crate::actions::{AppAction, DownloadAction, LibraryAction, RssAction, SourceAction};
use crate::formatters::*;
use crate::library;
use crate::state::AninekoApp;
use crate::types::*;

impl AninekoApp {
    pub(super) fn dispatch_download(&mut self, action: DownloadAction) {
        match action {
            DownloadAction::PromoteActiveStreamToPermanent => {
                if let Some(id) = self.playback.download_id.clone() {
                    self.dispatch(AppAction::Download(
                        DownloadAction::PromoteDownloadToPermanent(id),
                    ));
                } else {
                    self.push_toast("当前播放已是本地永久媒体库文件", None, ToastSeverity::Info);
                }
            }
            DownloadAction::PromoteSubjectStreamToPermanent(subject_id) => {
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
                    self.dispatch(AppAction::Download(
                        DownloadAction::PromoteDownloadToPermanent(id),
                    ));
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
            DownloadAction::CacheSingleEpisode {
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
                                episode_number: Some(ep.number),
                                intent: StorageIntent::PermanentLibrary,
                                start_paused: false,
                            });
                        } else if self.services.submit_cache_episodes(
                            SourceQuery::for_subject(&subject),
                            vec![(ep.id, ep.number)],
                            StorageIntent::PermanentLibrary,
                            PathBuf::from(&self.settings.download.permanent_library_dir),
                        ) {
                            self.downloads.pending_ops =
                                self.downloads.pending_ops.saturating_add(1);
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
                            episode_number: Some(ep.number),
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
            DownloadAction::SetCacheSection(section) => {
                self.downloads.section = section;
                match section {
                    CacheViewSection::Tasks => {
                        if self.downloads.filter == DownloadFilter::RssSubscriptions {
                            self.downloads.filter = DownloadFilter::All;
                        }
                    }
                    CacheViewSection::RssSubscriptions => {
                        self.downloads.filter = DownloadFilter::RssSubscriptions;
                    }
                }
            }
            DownloadAction::SelectDownload(id) => {
                if self.catalog.downloads.iter().any(|d| d.id == id) {
                    // Selecting opens the inspector; selecting the same task again closes it.
                    self.downloads.inspector_open = !(self.downloads.inspector_open
                        && self.downloads.selected_id.as_ref() == Some(&id));
                    self.downloads.selected_id = Some(id);
                }
            }
            DownloadAction::SetDownloadFilter(filter) => {
                if filter == DownloadFilter::ArchivedLibrary {
                    self.navigate(Route::Library);
                    self.library.filter = LocalLibraryFilter::Cached;
                    return;
                }
                if filter == DownloadFilter::RssSubscriptions {
                    self.downloads.section = CacheViewSection::RssSubscriptions;
                    self.downloads.filter = filter;
                    return;
                }
                self.downloads.section = CacheViewSection::Tasks;
                self.downloads.filter = filter;
                let visible_ids: Vec<DownloadId> = self
                    .filtered_downloads()
                    .into_iter()
                    .map(|t| t.id.clone())
                    .collect();
                if let Some(selected) = &self.downloads.selected_id {
                    if !visible_ids.contains(selected) {
                        self.downloads.selected_id = visible_ids.into_iter().next();
                    }
                } else {
                    self.downloads.selected_id = visible_ids.into_iter().next();
                }
            }
            DownloadAction::SetDownloadSearch(query) => {
                self.downloads.search = query;
            }
            DownloadAction::SelectDownloadInspectorTab(tab) => {
                self.downloads.inspector_tab = tab;
            }
            DownloadAction::ToggleCacheInspector => {
                self.downloads.inspector_open = !self.downloads.inspector_open;
            }
            DownloadAction::PauseDownload(id) => {
                if let Some(name) = self.pause_download(&id) {
                    self.push_toast("已暂停任务", Some(name), ToastSeverity::Info);
                }
            }
            DownloadAction::ResumeDownload(id) => {
                if let Some((name, was_error)) = self.resume_download(&id) {
                    let title = if was_error {
                        "正在重试任务"
                    } else {
                        "已恢复任务"
                    };
                    self.push_toast(title, Some(name), ToastSeverity::Success);
                }
            }
            DownloadAction::SetMaxActiveDownloads(max) => {
                self.settings.download.max_active_downloads = max;
                self.services.on_download_runtime_options_changed(
                    &self.settings.download,
                    self.downloads.sequential,
                );
                self.persist_settings_quiet();
            }
            DownloadAction::SetDownloadSelecting(selecting) => {
                self.downloads.selection = selecting.then(BTreeSet::new);
            }
            DownloadAction::ToggleDownloadSelected(id) => {
                let selection = self.downloads.selection.get_or_insert_default();
                if !selection.remove(&id) {
                    selection.insert(id);
                }
            }
            DownloadAction::ToggleAllDownloadsSelected => {
                let visible: BTreeSet<DownloadId> = self
                    .filtered_downloads()
                    .into_iter()
                    .map(|task| task.id.clone())
                    .collect();
                let selection = self.downloads.selection.get_or_insert_default();
                if visible.is_subset(selection) {
                    selection.clear();
                } else {
                    selection.extend(visible);
                }
            }
            DownloadAction::PauseSelectedDownloads => {
                let count = self
                    .selected_downloads(|state| {
                        !matches!(
                            state,
                            DownloadState::Paused | DownloadState::Completed | DownloadState::Error
                        )
                    })
                    .iter()
                    .filter_map(|id| self.pause_download(id))
                    .count();
                self.push_toast(format!("已暂停 {count} 个任务"), None, ToastSeverity::Info);
            }
            DownloadAction::ResumeSelectedDownloads => {
                let count = self
                    .selected_downloads(|state| {
                        matches!(state, DownloadState::Paused | DownloadState::Error)
                    })
                    .iter()
                    .filter_map(|id| self.resume_download(id))
                    .count();
                self.push_toast(
                    format!("已开始 {count} 个任务"),
                    None,
                    ToastSeverity::Success,
                );
            }
            DownloadAction::OpenDeleteSelectedDownloadsDialog => {
                let ids = self.selected_downloads(|_| true);
                if !ids.is_empty() {
                    self.downloads.delete_confirm_target =
                        Some(DeleteConfirmTarget::Downloads(ids));
                    self.downloads.delete_confirm_remove_files = false;
                }
            }
            DownloadAction::PauseAllDownloads => {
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
            DownloadAction::ResumeAllDownloads => {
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
            DownloadAction::RemoveDownload { id, delete_files } => {
                if let Some(name) = self.remove_download(&id, delete_files) {
                    if delete_files {
                        self.request_local_library_rescan(false);
                    }
                    self.push_toast(
                        if delete_files {
                            "已移除任务并删除本地文件"
                        } else {
                            "已移除下载任务（保留本地文件）"
                        },
                        Some(name),
                        ToastSeverity::Info,
                    );
                }
            }
            DownloadAction::PlayDownloadTask(id) => {
                self.play_download_task(&id);
            }
            DownloadAction::OpenDeleteDownloadDialog(id) => {
                if let Some(task) = self.catalog.downloads.iter().find(|t| t.id == id) {
                    self.downloads.delete_confirm_target = Some(DeleteConfirmTarget::Download {
                        id: task.id.clone(),
                        name: task.name.clone(),
                        intent: task.intent,
                        save_dir: task.save_dir.clone(),
                    });
                    self.downloads.delete_confirm_remove_files = false;
                }
            }
            DownloadAction::OpenDeleteLibraryEntryDialog(file_path) => {
                if let Some(entry) = self
                    .catalog
                    .library
                    .iter()
                    .find(|e| e.file_path == file_path)
                {
                    let ep_part = entry
                        .episode
                        .map_or_else(|| "合集".into(), |e| format!("第 {} 话", format_ep(e)));
                    self.downloads.delete_confirm_target =
                        Some(DeleteConfirmTarget::ArchivedFile {
                            title: format!("{} · {ep_part}", entry.subject_title),
                            file_path: entry.file_path.clone(),
                            intent: entry.intent,
                        });
                    self.downloads.delete_confirm_remove_files = false;
                } else if let Some(item) = self.library.items.iter().find(|i| {
                    library::normalize_path_key(&i.path) == library::normalize_path_key(&file_path)
                }) {
                    let intent = match item.origin {
                        anineko_core::LocalLibraryOrigin::Cached => StorageIntent::PermanentLibrary,
                        anineko_core::LocalLibraryOrigin::UserAdded => StorageIntent::StreamCache,
                    };
                    self.downloads.delete_confirm_target =
                        Some(DeleteConfirmTarget::ArchivedFile {
                            title: format!(
                                "{} · 第 {} 话",
                                item.title,
                                format_ep(item.episode_number)
                            ),
                            file_path: item.path.clone(),
                            intent,
                        });
                    self.downloads.delete_confirm_remove_files = false;
                }
            }
            DownloadAction::OpenDeleteUserLibraryDirDialog(dir_path) => {
                self.downloads.delete_confirm_target =
                    Some(DeleteConfirmTarget::UserLibraryDir { path: dir_path });
                self.downloads.delete_confirm_remove_files = false;
            }
            DownloadAction::OpenDeleteRssRuleDialog(rule_id) => {
                if let Some(rule) = self.rss.store.rules.iter().find(|r| r.id == rule_id) {
                    self.downloads.delete_confirm_target = Some(DeleteConfirmTarget::RssRule {
                        id: rule.id.clone(),
                        name: rule.name.clone(),
                    });
                    self.downloads.delete_confirm_remove_files = false;
                }
            }
            DownloadAction::OpenDeleteStreamingSourceDialog(source_id) => {
                if let Some(src) = self
                    .settings
                    .streaming_sources
                    .iter()
                    .find(|s| s.id == source_id)
                {
                    self.downloads.delete_confirm_target =
                        Some(DeleteConfirmTarget::StreamingSource {
                            id: src.id.clone(),
                            name: src.name.clone(),
                        });
                    self.downloads.delete_confirm_remove_files = false;
                }
            }
            DownloadAction::OpenDeleteSourceSubscriptionDialog(sub_id) => {
                if let Some(sub) = self
                    .settings
                    .source_subscriptions
                    .iter()
                    .find(|s| s.id == sub_id)
                {
                    self.downloads.delete_confirm_target =
                        Some(DeleteConfirmTarget::SourceSubscription {
                            id: sub.id.clone(),
                            name: sub.name.clone(),
                        });
                    self.downloads.delete_confirm_remove_files = false;
                }
            }
            DownloadAction::SetDeleteConfirmRemoveFiles(remove) => {
                self.downloads.delete_confirm_remove_files = remove;
            }
            DownloadAction::CloseDeleteConfirmDialog => {
                self.downloads.delete_confirm_target = None;
                self.downloads.delete_confirm_remove_files = false;
            }
            DownloadAction::ConfirmDeleteDialog => {
                let target = self.downloads.delete_confirm_target.take();
                let delete_files = self.downloads.delete_confirm_remove_files;
                self.downloads.delete_confirm_remove_files = false;
                if let Some(target) = target {
                    match target {
                        DeleteConfirmTarget::Download { id, .. } => {
                            self.dispatch(DownloadAction::RemoveDownload { id, delete_files });
                        }
                        DeleteConfirmTarget::Downloads(ids) => {
                            let count = ids
                                .iter()
                                .filter_map(|id| self.remove_download(id, delete_files))
                                .count();
                            if delete_files {
                                self.request_local_library_rescan(false);
                            }
                            self.downloads.selection = None;
                            self.push_toast(
                                if delete_files {
                                    format!("已移除 {count} 个任务并删除本地文件")
                                } else {
                                    format!("已移除 {count} 个任务（保留本地文件）")
                                },
                                None,
                                ToastSeverity::Info,
                            );
                        }
                        DeleteConfirmTarget::ArchivedFile { file_path, .. } => {
                            self.dispatch(LibraryAction::RemoveLibraryEntry {
                                file_path,
                                delete_file: delete_files,
                            });
                        }
                        DeleteConfirmTarget::UserLibraryDir { path } => {
                            self.dispatch(AppAction::Library(
                                LibraryAction::RemoveUserLibraryPath(path),
                            ));
                        }
                        DeleteConfirmTarget::RssRule { id, .. } => {
                            self.dispatch(RssAction::DeleteRssRule(id));
                        }
                        DeleteConfirmTarget::StreamingSource { id, .. } => {
                            self.dispatch(SourceAction::RemoveStreamingSource(id));
                        }
                        DeleteConfirmTarget::SourceSubscription { id, .. } => {
                            self.dispatch(AppAction::Source(
                                SourceAction::RemoveSourceSubscription(id),
                            ));
                        }
                    }
                }
            }
            DownloadAction::PromoteDownloadToPermanent(id) => {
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
            DownloadAction::SetFilePriority {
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
            DownloadAction::SetSpeedLimitMode(mode) => {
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
            DownloadAction::SetSpeedCaps {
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
            DownloadAction::SetSpeedScheduleHours {
                start_hour,
                end_hour,
            } => {
                let schedule = &mut self.settings.download.schedule;
                schedule.start_hour = start_hour.min(23);
                schedule.end_hour = end_hour.min(23);
                self.apply_speed_settings();
            }
            DownloadAction::EnqueueDownload(draft) => {
                self.enqueue_download(draft);
            }
            DownloadAction::BatchCacheUnwatched(subject_id) => {
                self.batch_cache_unwatched(subject_id);
            }
            DownloadAction::ClearStreamCache => {
                self.services.on_clear_stream_cache();
                let before = self.catalog.library.len();
                self.catalog
                    .library
                    .retain(|entry| entry.intent != StorageIntent::StreamCache);
                let removed = before.saturating_sub(self.catalog.library.len());
                self.downloads.stream_cache_used_bytes = 0;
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
            DownloadAction::HardlinkDownload(id) => {
                if let Some(task) = self.catalog.downloads.iter().find(|d| d.id == id).cloned() {
                    let parsed = parse_anime_title(&task.name);
                    let (title, season) = task.subject_id.and_then(|sid| self.subject(sid)).map_or(
                        (task.name.clone(), parsed.season.unwrap_or(1)),
                        |s| {
                            (
                                s.display_title().to_owned(),
                                s.season_number.max(s.season_context().season.unwrap_or(1)),
                            )
                        },
                    );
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
            DownloadAction::SetSequentialDownload(enabled) => {
                self.downloads.sequential = enabled;
                self.services
                    .on_download_runtime_options_changed(&self.settings.download, enabled);
            }
            DownloadAction::OpenNewDownloadDialog(uri) => {
                self.downloads.new_dialog_open = true;
                if let Some(u) = uri {
                    self.downloads.new_draft.uri = u;
                }
            }
            DownloadAction::CloseNewDownloadDialog => {
                self.downloads.new_dialog_open = false;
            }
            DownloadAction::SetAutoHardlink(enabled) => {
                self.settings.download.auto_hardlink_on_complete = enabled;
                self.services.on_download_runtime_options_changed(
                    &self.settings.download,
                    self.downloads.sequential,
                );
                self.persist_settings_quiet();
            }
            DownloadAction::SetDhtEnabled(enabled) => {
                self.settings.download.enable_dht = enabled;
                self.services.on_download_runtime_options_changed(
                    &self.settings.download,
                    self.downloads.sequential,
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
            DownloadAction::SetStreamCacheQuota(gib) => {
                let clamped = gib.clamp(4, 512);
                self.settings.download.stream_cache_quota_gib = clamped;
                self.apply_storage_domain_change(
                    &format!("已更新流缓存配额为 {clamped} GiB"),
                    self.settings.download.stream_cache_dir.clone(),
                );
            }
            DownloadAction::SetStreamCacheDir(raw_path) => {
                self.update_download_dir(true, &raw_path);
            }
            DownloadAction::SetPermanentLibraryDir(raw_path) => {
                self.update_download_dir(false, &raw_path);
            }
            DownloadAction::ResetDownloadDirsToDefault => {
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
        }
    }

    /// Selected tasks that still exist and whose state passes `filter`, in list order.
    fn selected_downloads(&self, filter: impl Fn(DownloadState) -> bool) -> Vec<DownloadId> {
        let Some(selection) = &self.downloads.selection else {
            return Vec::new();
        };
        self.catalog
            .downloads
            .iter()
            .filter(|task| selection.contains(&task.id) && filter(task.state))
            .map(|task| task.id.clone())
            .collect()
    }

    /// Returns the task name, or `None` if there is no such task.
    fn pause_download(&mut self, id: &DownloadId) -> Option<String> {
        let task = self.catalog.downloads.iter_mut().find(|t| &t.id == id)?;
        task.state = DownloadState::Paused;
        task.download_bps = 0;
        task.upload_bps = 0;
        task.eta_secs = None;
        let name = task.name.clone();
        self.services.on_download_paused(id);
        Some(name)
    }

    /// Returns the task name and whether it had failed, or `None` if there is no such task.
    fn resume_download(&mut self, id: &DownloadId) -> Option<(String, bool)> {
        let is_live = self.services.is_live_runtime();
        let task = self.catalog.downloads.iter_mut().find(|t| &t.id == id)?;
        let was_done = task.progress >= 0.999;
        let was_error = task.state == DownloadState::Error;
        task.error_message = None;
        task.state = if was_done {
            DownloadState::Seeding
        } else if is_live {
            // The engine reports back whether it started or waits for a slot.
            DownloadState::Queued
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
        self.services.on_download_resumed(id);
        Some((name, was_error))
    }

    /// Returns the name of the removed task.
    fn remove_download(&mut self, id: &DownloadId, delete_files: bool) -> Option<String> {
        let pos = self.catalog.downloads.iter().position(|t| &t.id == id)?;
        let removed = self.catalog.downloads.remove(pos);
        self.services.on_download_removed(id, delete_files);
        if self.downloads.selected_id.as_ref() == Some(id) {
            self.downloads.selected_id = self.catalog.downloads.first().map(|t| t.id.clone());
        }
        Some(removed.name)
    }
}
