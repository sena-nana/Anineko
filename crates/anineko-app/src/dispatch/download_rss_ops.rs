use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anineko_core::storage::{load_json_versioned, save_json_atomic};
use anineko_core::{
    DownloadBackendKind, DownloadFileEntry, DownloadId, DownloadState, DownloadTaskSnapshot,
    EpisodeInfo, EpisodeStatus, FilePriority, PieceState, RssRuleAction, RssRuleKind,
    RssSeenEpisodeRecord, RssSubscriptionRule, RssSubscriptionStore, SeasonContext,
    SourceMemoryStore, StorageIntent, StreamingSourceConfig, format_jellyfin_episode_path,
    season_from_title,
};
use anineko_download::{AddDownloadRequest, available_disk_space_bytes};
use anineko_source::{RssMatchDecision, SourceQuery};

use crate::actions::{
    AccountAction, AppAction, DiscoverAction, DownloadAction, LibraryAction, PlaybackAction,
    SettingsAction, ShellAction,
};
use crate::formatters::*;
use crate::persistence::save_settings;
use crate::services::{PendingSystemNotification, RssPollResult};
use crate::state::AninekoApp;
use crate::types::*;

impl AninekoApp {
    pub(crate) fn apply_streaming_sources_update(&mut self) {
        self.services
            .on_streaming_sources_changed(&self.settings.streaming_sources);
        let _ = save_settings(&self.paths, &self.settings);
    }

    pub(crate) fn apply_subscription_sync_success(
        &mut self,
        subscription_id: &str,
        mut incoming_sources: Vec<StreamingSourceConfig>,
        synced_at_unix: u64,
    ) {
        let Some((sub_url, sub_enabled, sub_name)) = self
            .settings
            .source_subscriptions
            .iter()
            .find(|s| s.id == subscription_id)
            .map(|s| (s.url.clone(), s.enabled, s.name.clone()))
        else {
            return;
        };

        let prev_overrides: HashMap<String, bool> = self
            .settings
            .streaming_sources
            .iter()
            .filter(|s| s.subscription_url.as_deref() == Some(sub_url.as_str()))
            .map(|s| (s.id.clone(), s.enabled))
            .collect();

        for src in &mut incoming_sources {
            src.subscription_url = Some(sub_url.clone());
            src.enabled = if !sub_enabled {
                false
            } else {
                prev_overrides.get(&src.id).copied().unwrap_or(src.enabled)
            };
        }

        let count = incoming_sources.len();
        self.settings
            .streaming_sources
            .retain(|s| s.subscription_url.as_deref() != Some(sub_url.as_str()));
        self.settings.streaming_sources.extend(incoming_sources);

        if let Some(sub) = self
            .settings
            .source_subscriptions
            .iter_mut()
            .find(|s| s.id == subscription_id)
        {
            sub.last_updated_unix = Some(synced_at_unix);
            sub.source_count = count;
            sub.last_error = None;
        }

        self.apply_streaming_sources_update();
        if self.services.is_live_runtime()
            && let Route::Detail(sid) | Route::Watch(sid) = self.nav.route
        {
            let target_ep = self.sources.episode.or(Some(self.playback.episode_number));
            let _ = self.request_episode_sources(sid, target_ep);
        }
        self.push_toast(
            format!("订阅《{sub_name}》同步成功"),
            Some(format!("共更新 {count} 个流媒体源")),
            ToastSeverity::Success,
        );
    }

    pub(crate) fn enqueue_download(&mut self, draft: NewDownloadDraft) {
        let uri = draft.uri.trim();
        if uri.is_empty() {
            self.push_toast(
                "请输入磁力链接、HTTP 或 HLS 地址",
                None,
                ToastSeverity::Warning,
            );
            return;
        }
        let save_dir = match draft.intent {
            StorageIntent::StreamCache => self.settings.download.stream_cache_dir.clone(),
            StorageIntent::PermanentLibrary => self.settings.download.permanent_library_dir.clone(),
        };
        let mut http_headers = Vec::new();
        if let Some(src) = self.catalog.sources.iter().find(|s| s.uri.trim() == uri) {
            http_headers.extend(src.http_headers.iter().cloned());
            if let Some(ref r) = src.referer
                && !r.trim().is_empty()
            {
                http_headers.push(("Referer".to_owned(), r.clone()));
            }
            if let Some(ref ua) = src.user_agent
                && !ua.trim().is_empty()
            {
                http_headers.push(("User-Agent".to_owned(), ua.clone()));
            }
        }
        let req = AddDownloadRequest {
            uri: uri.to_owned(),
            save_dir: save_dir.clone().into(),
            intent: draft.intent,
            subject_id: draft.subject_id,
            episode_number: draft.episode_number,
            start_paused: draft.start_paused,
            http_headers,
            proxy_url: self.settings.proxy.effective_http_proxy_url(),
        };

        if self.services.submit_download_enqueue(&req) {
            self.downloads.pending_ops = self.downloads.pending_ops.saturating_add(1);
            self.downloads.new_dialog_open = false;
            self.downloads.new_draft.uri.clear();
            self.downloads.new_draft.title_hint.clear();
            self.push_toast(
                "正在加入纯 Rust 缓存队列",
                Some(if !draft.title_hint.trim().is_empty() {
                    draft.title_hint.trim().to_owned()
                } else {
                    compact_display_path(uri, 48)
                }),
                ToastSeverity::Info,
            );
            return;
        }

        let snapshot = if let Some(live) = self.services.on_download_enqueued(&req) {
            live
        } else {
            self.downloads.next_task_seq += 1;
            let seq = self.downloads.next_task_seq;
            let backend = if uri.starts_with("magnet:") || uri.ends_with(".torrent") {
                DownloadBackendKind::Librqbit
            } else if uri.contains(".m3u8") {
                DownloadBackendKind::Hls
            } else {
                DownloadBackendKind::HttpSegmented
            };
            let title = if !draft.title_hint.trim().is_empty() {
                draft.title_hint.trim().to_owned()
            } else if let Some(sid) = draft.subject_id
                && let Some(sub) = self.subject(sid)
            {
                let ep = draft.episode_number.unwrap_or(1.0);
                format!(
                    "[LoliHouse] {} - {:0>2} [1080p HEVC]",
                    sub.display_title(),
                    format_ep(ep)
                )
            } else {
                format!("缓存任务 #{seq}")
            };
            let hardlink_target = draft.subject_id.and_then(|sid| {
                let sub = self.subject(sid)?;
                Some(
                    format_jellyfin_episode_path(
                        Path::new(&self.settings.download.permanent_library_dir),
                        sub.display_title(),
                        sub.season_number,
                        draft.episode_number.unwrap_or(1.0),
                        Some("LoliHouse"),
                        "mkv",
                    )
                    .to_string_lossy()
                    .into_owned(),
                )
            });
            let state = if draft.start_paused {
                DownloadState::Paused
            } else {
                DownloadState::Downloading
            };
            let dl_bps = if draft.start_paused { 0 } else { 6_400_000 };
            let ul_bps = if draft.start_paused { 0 } else { 320_000 };
            DownloadTaskSnapshot {
                id: DownloadId::new(format!("dl-user-{seq}")),
                name: title.clone(),
                backend,
                intent: draft.intent,
                state,
                subject_id: draft.subject_id,
                episode_number: draft.episode_number,
                info_hash: (backend == DownloadBackendKind::Librqbit)
                    .then(|| format!("{seq:040x}")),
                source_uri: uri.to_owned(),
                save_dir,
                hardlink_target,
                total_bytes: 524_288_000,
                downloaded_bytes: 26_214_400,
                uploaded_bytes: 0,
                download_bps: dl_bps,
                upload_bps: ul_bps,
                progress: 0.05,
                eta_secs: (!draft.start_paused).then_some(78),
                ratio: 0.0,
                connected_peers: if draft.start_paused { 0 } else { 18 },
                connected_seeds: if draft.start_paused { 0 } else { 11 },
                total_pieces: 500,
                piece_length: 1_048_576,
                piece_states: vec![PieceState::Requested; 160],
                files: vec![DownloadFileEntry {
                    index: 0,
                    relative_path: format!("{title}.mkv"),
                    size_bytes: 524_288_000,
                    downloaded_bytes: 26_214_400,
                    priority: FilePriority::High,
                    is_video: true,
                    parsed_episode: draft.episode_number,
                }],
                trackers: Vec::new(),
                peers: Vec::new(),
                speed_history: Vec::new(),
                stream_url: None,
                error_message: None,
                created_at_unix: 1_760_900_000 + seq,
            }
        };

        let task_id = snapshot.id.clone();
        let task_name = snapshot.name.clone();
        self.catalog.downloads.insert(0, snapshot);
        self.downloads.selected_id = Some(task_id);
        self.downloads.new_dialog_open = false;
        self.downloads.new_draft.uri.clear();
        self.downloads.new_draft.title_hint.clear();
        self.push_toast(
            "已加入纯 Rust 缓存队列",
            Some(task_name),
            ToastSeverity::Success,
        );
    }

    pub(crate) fn batch_cache_unwatched(&mut self, subject_id: SubjectId) {
        let Some(subject) = self.subject(subject_id).cloned() else {
            return;
        };
        let unwatched: Vec<EpisodeInfo> = subject
            .episodes
            .iter()
            .filter(|e| e.status == EpisodeStatus::Unwatched)
            .cloned()
            .collect();
        if unwatched.is_empty() {
            self.push_toast(
                format!("《{}》没有待缓存的未看集", subject.display_title()),
                None,
                ToastSeverity::Info,
            );
            return;
        }
        let count = unwatched.len();
        if self.services.is_live_runtime() {
            let episodes: Vec<(u64, f32)> = unwatched.iter().map(|e| (e.id, e.number)).collect();
            if self.services.submit_cache_episodes(
                SourceQuery::for_subject(&subject),
                episodes,
                StorageIntent::PermanentLibrary,
                PathBuf::from(&self.settings.download.permanent_library_dir),
            ) {
                self.downloads.pending_ops = self.downloads.pending_ops.saturating_add(1);
                self.push_toast(
                    format!(
                        "正在为《{}》检索真实资源（{count} 集）",
                        subject.display_title()
                    ),
                    Some("将自动从 Mikan / DMHY 匹配并加入缓存队列".into()),
                    ToastSeverity::Info,
                );
            } else {
                self.push_toast(
                    "无法发起批量缓存",
                    Some("当前无可用后台下载服务".into()),
                    ToastSeverity::Warning,
                );
            }
            return;
        }
        for ep in &unwatched {
            let ep_num = ep.number.round() as u32;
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
            let _ = self.mutate_episode_status(subject_id, ep.id, EpisodeStatus::Downloading);
        }
        self.push_toast(
            format!(
                "已为《{}》批量加入 {count} 集缓存任务",
                subject.display_title()
            ),
            Some("完成后将自动创建 Windows NTFS 硬链接".into()),
            ToastSeverity::Success,
        );
    }

    pub(crate) fn execute_command(&mut self, cmd_id: &str) {
        if let Some(id_str) = cmd_id.strip_prefix("subject:")
            && let Ok(subject_id) = id_str.parse::<SubjectId>()
        {
            self.dispatch(ShellAction::OpenAnimeDetail(subject_id));
            return;
        }
        if let Some(query) = cmd_id.strip_prefix("search_bangumi:") {
            self.dispatch(DiscoverAction::SearchBangumi(query.to_owned()));
            return;
        }
        match cmd_id {
            "route:tracking" => self.dispatch(ShellAction::Navigate(Route::Tracking)),
            "route:schedule" => self.dispatch(ShellAction::Navigate(Route::Schedule)),
            "route:discover" => self.dispatch(ShellAction::Navigate(Route::Discover)),
            "route:cache" => self.dispatch(ShellAction::Navigate(Route::Cache)),
            "route:rss" => {
                self.dispatch(ShellAction::Navigate(Route::Cache));
                self.dispatch(DownloadAction::SetCacheSection(
                    CacheViewSection::RssSubscriptions,
                ));
            }
            "route:library" => self.dispatch(ShellAction::Navigate(Route::Library)),
            "route:settings" => self.dispatch(ShellAction::Navigate(Route::Settings)),
            "action:bangumi_account" => self.dispatch(AccountAction::OpenBangumiAccountDialog),
            "action:sync_bangumi" => self.dispatch(AccountAction::SyncBangumiCollections),
            "action:new_download" => self.dispatch(AppAction::Download(
                DownloadAction::OpenNewDownloadDialog(None),
            )),
            "action:add_library_dir" => {
                self.dispatch(ShellAction::Navigate(Route::Library));
                self.dispatch(LibraryAction::OpenAddLibraryDialog);
            }
            "action:pause_all" => self.dispatch(DownloadAction::PauseAllDownloads),
            "action:resume_all" => self.dispatch(DownloadAction::ResumeAllDownloads),
            "action:toggle_theme" => self.dispatch(SettingsAction::CycleTheme),
            "action:mark_watched" => self.dispatch(AppAction::Playback(
                PlaybackAction::MarkCurrentEpisodeWatched,
            )),
            "action:toggle_page_fullscreen" => self.dispatch(PlaybackAction::TogglePageFullscreen),
            "action:toggle_monitor_fullscreen" => {
                self.dispatch(PlaybackAction::ToggleMonitorFullscreen)
            }
            "action:toggle_pip" => self.dispatch(PlaybackAction::TogglePip),
            "action:cycle_vsr" => self.dispatch(PlaybackAction::CycleSuperResolution),
            "action:cycle_hdr" => self.dispatch(PlaybackAction::CycleHdrMode),
            _ => {}
        }
    }

    /// Appends a transient toast notification (retaining the latest 6 entries).
    pub fn push_toast(
        &mut self,
        title: impl Into<String>,
        detail: Option<String>,
        severity: ToastSeverity,
    ) {
        let id = self.next_toast_id;
        self.next_toast_id += 1;
        self.toasts.push(ToastMessage {
            id,
            title: title.into(),
            detail,
            severity,
        });
        if self.toasts.len() > 6 {
            let overflow = self.toasts.len() - 6;
            self.toasts.drain(0..overflow);
        }
    }

    pub(crate) fn update_download_dir(&mut self, is_stream_cache: bool, raw_path: &str) {
        let trimmed = raw_path.trim().trim_matches('"').trim();
        if trimmed.is_empty() {
            self.push_toast("目录路径不能为空", None, ToastSeverity::Warning);
            return;
        }
        let target = PathBuf::from(trimmed);
        if let Err(err) = std::fs::create_dir_all(&target) {
            self.push_toast(
                "无法创建或访问所选目录",
                Some(format!("{trimmed}（{err}）")),
                ToastSeverity::Error,
            );
            return;
        }
        let normalized = target.to_string_lossy().into_owned();
        if is_stream_cache {
            self.settings.download.stream_cache_dir = normalized.clone();
            self.apply_storage_domain_change("已更新临时缓存目录", normalized);
        } else {
            self.settings.download.permanent_library_dir = normalized.clone();
            self.apply_storage_domain_change("已更新永久媒体库目录", normalized);
        }
    }

    pub(crate) fn apply_storage_domain_change(&mut self, toast_title: &str, detail: String) {
        self.services.on_storage_domains_changed(
            &self.settings.download.stream_cache_dir,
            &self.settings.download.permanent_library_dir,
            self.settings.download.stream_cache_quota_gib,
        );
        if self.services.is_live_runtime() {
            self.downloads.free_disk_bytes = available_disk_space_bytes(Path::new(
                &self.settings.download.permanent_library_dir,
            ))
            .or_else(|| {
                available_disk_space_bytes(Path::new(&self.settings.download.stream_cache_dir))
            })
            .unwrap_or(0);
            self.downloads.free_disk_gib =
                self.downloads.free_disk_bytes as f32 / (1024.0 * 1024.0 * 1024.0);
        }
        match save_settings(&self.paths, &self.settings) {
            Ok(()) => {
                self.push_toast(toast_title, Some(detail), ToastSeverity::Success);
            }
            Err(err) => {
                self.push_toast(
                    "已更新当前运行目录，但保存设置失败",
                    Some(err.to_string()),
                    ToastSeverity::Warning,
                );
            }
        }
        self.request_local_library_rescan(false);
    }

    pub(crate) fn apply_proxy_change(&mut self) {
        let _ = save_settings(&self.paths, &self.settings);
        self.services.on_proxy_changed(&self.settings.proxy);
        if self.services.is_live_runtime() && !self.hydration.done && !self.hydration.busy {
            self.hydration.error = None;
            self.hydration.retry_requested = true;
            self.hydration.cover_retry_requested = true;
        }
    }

    pub fn take_pending_system_notifications(&mut self) -> Vec<PendingSystemNotification> {
        std::mem::take(&mut self.system.pending_system_notifications)
    }

    pub(crate) fn load_rss_store(&mut self) {
        if let Ok(Some(env)) = load_json_versioned::<RssSubscriptionStore>(
            &self.paths.rss_state_file(),
            RSS_STORE_SCHEMA_VERSION,
        ) {
            self.rss.store = env.payload;
        }
    }

    pub(crate) fn save_rss_store(&self) {
        if self.paths.ensure_dirs().is_ok() {
            let _ = save_json_atomic(
                &self.paths.rss_state_file(),
                RSS_STORE_SCHEMA_VERSION,
                &self.rss.store,
            );
        }
    }

    /// Announces a playable episode. Clicking the notification plays it.
    fn notify_episode_ready(
        &mut self,
        subject_id: Option<SubjectId>,
        number: Option<f32>,
        fallback_title: &str,
        how: &str,
    ) {
        let subject = subject_id.and_then(|sid| self.subject(sid));
        let episode = number
            .and_then(|n| subject?.episode_by_number(n))
            .map(|ep| ep.id);
        let title = match (subject, number) {
            (Some(subject), Some(n)) => {
                format!(
                    "《{}》{}可以看了",
                    subject.display_title(),
                    episode_label(n)
                )
            }
            _ => format!("{fallback_title} 可以看了"),
        };
        let action = if episode.is_some() {
            "，点击播放"
        } else {
            ""
        };
        let body = format!("{how}{action}");
        self.push_toast(title.clone(), Some(how.to_owned()), ToastSeverity::Success);
        if self.rss.store.windows_notifications_enabled {
            self.system
                .pending_system_notifications
                .push(PendingSystemNotification {
                    title,
                    body,
                    subject_id,
                    target_route: subject_id.map(Route::Detail).or(Some(Route::Cache)),
                    cover_path: None,
                    play_episode: episode,
                });
        }
    }

    pub(crate) fn notify_completed_rss_downloads(&mut self) {
        let seen = &self.rss.store.seen_episodes;
        let completed: Vec<_> = self
            .catalog
            .downloads
            .iter()
            .filter(|task| {
                matches!(
                    task.state,
                    DownloadState::Completed | DownloadState::Seeding
                ) && !task.source_uri.is_empty()
                    && !self.rss.notified_complete_uris.contains(&task.source_uri)
            })
            .filter_map(|task| {
                let record = seen.iter().find(|s| s.magnet_or_url == task.source_uri)?;
                // Records are newest first: an older one for the same episode was announced already.
                let upgrade = seen
                    .iter()
                    .skip_while(|s| *s != record)
                    .skip(1)
                    .any(|s| s.episode_key == record.episode_key);
                Some((
                    task.source_uri.clone(),
                    task.name.clone(),
                    task.subject_id,
                    task.episode_number,
                    upgrade,
                ))
            })
            .collect();
        for (uri, name, subject_id, number, upgrade) in completed {
            self.rss.notified_complete_uris.insert(uri);
            if upgrade {
                self.push_toast("已换成更好的版本", Some(name), ToastSeverity::Success);
            } else {
                self.notify_episode_ready(subject_id, number, &name, "已下载完成");
            }
        }
    }

    pub(crate) fn trigger_rss_poll_now(&mut self, notify_if_unavailable: bool) {
        let enabled_rules: Vec<RssSubscriptionRule> = self
            .rss
            .store
            .rules
            .iter()
            .filter(|r| r.enabled)
            .cloned()
            .map(|mut rule| {
                if let RssRuleKind::SingleAnime {
                    subject_id, title, ..
                } = &rule.kind
                {
                    rule.season = match self.subject(*subject_id) {
                        Some(subject) => subject.season_context(),
                        None => SeasonContext {
                            season: season_from_title(title).filter(|&n| n > 1),
                            ..SeasonContext::default()
                        },
                    };
                }
                rule
            })
            .collect();
        if enabled_rules.is_empty() {
            if notify_if_unavailable {
                self.push_toast("暂无启用的 RSS 追新规则", None, ToastSeverity::Info);
            }
            return;
        }
        self.rss.last_poll_at = Some(Instant::now());
        if self.services.submit_rss_poll(
            enabled_rules,
            self.rss.store.seen_episodes.clone(),
            self.settings.clone(),
        ) {
            self.rss.poll_busy = true;
            self.rss.poll_manual = notify_if_unavailable;
            if notify_if_unavailable {
                self.push_toast("正在后台检查 RSS 更新…", None, ToastSeverity::Info);
            }
        } else if notify_if_unavailable {
            self.push_toast(
                "当前运行于离线预览模式",
                Some("后台 RSS 轮询仅在在线模式发起网络请求".into()),
                ToastSeverity::Info,
            );
        }
    }

    #[cfg(test)]
    pub(crate) fn apply_rss_poll_results(&mut self, results: Vec<RssPollResult>) -> bool {
        self.apply_rss_poll_results_with_mode(results, true)
    }

    pub(crate) fn apply_rss_poll_results_with_mode(
        &mut self,
        results: Vec<RssPollResult>,
        notify_on_error: bool,
    ) -> bool {
        let mut any_changed = false;
        let mut total_hits = 0usize;

        for res in results {
            let Some(rule) = self
                .rss
                .store
                .rules
                .iter_mut()
                .find(|r| r.id == res.rule_id)
            else {
                continue;
            };
            rule.last_checked_unix = Some(res.checked_at_unix);
            let rule_name = rule.name.clone();
            let rule_action = rule.action;
            any_changed = true;

            if let Some(err) = res.error
                && res.matched.is_empty()
            {
                if notify_on_error {
                    self.push_toast(
                        format!("RSS 检查失败：{rule_name}"),
                        Some(err),
                        ToastSeverity::Warning,
                    );
                }
                continue;
            }

            for hit in res.matched {
                total_hits += 1;
                let washout = matches!(hit.decision, RssMatchDecision::UpgradeWashout { .. });
                match rule_action {
                    RssRuleAction::AutoDownload => {
                        let episode = hit.episode_number.map(episode_label).unwrap_or_default();
                        let verb = if washout {
                            "找到更好的版本"
                        } else {
                            "开始下载"
                        };
                        self.push_toast(
                            format!("{verb}：{rule_name} {episode}"),
                            Some(hit.item.title.clone()),
                            ToastSeverity::Info,
                        );
                    }
                    // A better release of an episode already announced is not news.
                    RssRuleAction::NotifyOnly if washout => {}
                    RssRuleAction::NotifyOnly => {
                        let source = hit.item.fansub_group.as_deref().unwrap_or("片源");
                        self.notify_episode_ready(
                            hit.subject_id,
                            hit.episode_number,
                            &rule_name,
                            &format!("{source} 已发布"),
                        );
                    }
                }

                let mut dl_id_str = None;
                if rule_action == RssRuleAction::AutoDownload
                    && !self
                        .catalog
                        .downloads
                        .iter()
                        .any(|t| t.source_uri == hit.item.uri)
                {
                    let draft = NewDownloadDraft {
                        uri: hit.item.uri.clone(),
                        title_hint: hit.item.title.clone(),
                        subject_id: hit.subject_id,
                        episode_number: hit.episode_number,
                        intent: StorageIntent::PermanentLibrary,
                        start_paused: false,
                    };
                    self.enqueue_download(draft);
                    dl_id_str = self
                        .catalog
                        .downloads
                        .iter()
                        .find(|t| t.source_uri == hit.item.uri)
                        .map(|t| t.id.as_str().to_owned());
                }

                self.rss.store.seen_episodes.insert(
                    0,
                    RssSeenEpisodeRecord {
                        rule_id: hit.rule_id,
                        subject_id: hit.subject_id,
                        episode_key: hit.episode_key,
                        title: hit.item.title,
                        magnet_or_url: hit.item.uri,
                        revision: hit.revision,
                        score: hit.score,
                        matched_at_unix: res.checked_at_unix,
                        download_id: dl_id_str,
                    },
                );
            }
        }

        if any_changed {
            self.rss.store.seen_episodes.truncate(MAX_RSS_SEEN_ITEMS);
            self.save_rss_store();
        }
        total_hits > 0 || any_changed
    }

    pub(crate) fn load_source_memory(&mut self) {
        let path = self.paths.source_memory_file();
        if let Ok(raw) = std::fs::read_to_string(&path)
            && let Ok(parsed) = serde_json::from_str::<SourceMemoryStore>(&raw)
        {
            self.source_memory = parsed;
        }
    }

    pub(crate) fn save_source_memory(&self) {
        let path = self.paths.source_memory_file();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.source_memory) {
            let _ = std::fs::write(&path, json);
        }
    }
}
