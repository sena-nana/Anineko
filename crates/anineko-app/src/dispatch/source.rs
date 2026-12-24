//! Streaming sources, source subscriptions and watch-page source filters.

use anineko_core::{
    SourceSubscriptionConfig, StreamingSourceKind, SubjectSourceMemory, default_streaming_sources,
};
use anineko_source::{SourceQuery, parse_animeko_sources_json};

use crate::actions::SourceAction;
use crate::formatters::*;
use crate::persistence::save_settings;
use crate::services::ProxyTestResult;
use crate::state::AninekoApp;
use crate::types::*;

impl AninekoApp {
    pub(super) fn dispatch_source(&mut self, action: SourceAction) {
        match action {
            SourceAction::RefreshEpisodeSources {
                subject_id,
                episode_number,
            } => {
                if subject_id > 0 {
                    let _ = self.request_episode_sources(subject_id, episode_number);
                    self.push_toast("正在重新检索本集数据源…", None, ToastSeverity::Info);
                }
            }
            SourceAction::OpenSourceDialog(tab) => {
                self.sources.editing_id = None;
                self.sources.dialog_open = true;
                self.sources.dialog_tab = tab;
            }
            SourceAction::EditStreamingSource(id) => {
                // JSON-API sources have a free-form payload the field editor cannot represent.
                if self.settings.streaming_sources.iter().any(|s| {
                    s.id == id && !matches!(s.kind, StreamingSourceKind::AnimekoJsonApi { .. })
                }) {
                    self.sources.editing_id = Some(id);
                    self.sources.dialog_tab = SourceDialogTab::CustomServer;
                    self.sources.dialog_open = true;
                }
            }
            SourceAction::CloseSourceDialog => {
                self.sources.dialog_open = false;
                self.sources.editing_id = None;
            }
            SourceAction::SetSourceDialogTab(tab) => {
                self.sources.dialog_tab = tab;
                if tab != SourceDialogTab::CustomServer {
                    self.sources.editing_id = None;
                }
            }
            SourceAction::ToggleStreamingSource { id, enabled } => {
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
            SourceAction::TestStreamingSource(id) => {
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
                            self.sources.test_busy.insert(id);
                        } else {
                            self.sources.test_results.insert(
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
                        self.sources.test_results.insert(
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
            SourceAction::RemoveStreamingSource(id) => {
                if let Some(pos) = self
                    .settings
                    .streaming_sources
                    .iter()
                    .position(|s| s.id == id)
                {
                    let removed = self.settings.streaming_sources.remove(pos);
                    self.sources.test_results.remove(&id);
                    self.sources.test_busy.remove(&id);
                    self.apply_streaming_sources_update();
                    self.push_toast(
                        format!("已移除数据源：{}", removed.name),
                        None,
                        ToastSeverity::Info,
                    );
                }
            }
            SourceAction::UpsertStreamingSource(mut cfg) => {
                if let Some(editing_id) = self.sources.editing_id.take() {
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
                self.sources.dialog_open = false;
                self.apply_streaming_sources_update();
                self.push_toast(
                    format!("已添加/更新数据源：{name}"),
                    None,
                    ToastSeverity::Success,
                );
            }
            SourceAction::ResetDefaultStreamingSources => {
                self.settings.streaming_sources = default_streaming_sources();
                self.settings.source_subscriptions.clear();
                self.apply_streaming_sources_update();
                self.push_toast(
                    "已恢复默认内置数据源（BT / RSS）",
                    None,
                    ToastSeverity::Info,
                );
            }
            SourceAction::ImportSourcesFromJson(raw) => {
                match parse_animeko_sources_json(&raw, None) {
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
                        self.sources.dialog_open = false;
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
                }
            }
            SourceAction::AddSourceSubscription { name, url } => {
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
                self.sources.dialog_open = false;
                let _ = save_settings(&self.paths, &self.settings);
                self.dispatch(SourceAction::RefreshSourceSubscription(sub_id));
            }
            SourceAction::ToggleSourceSubscription { id, enabled } => {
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
            SourceAction::RefreshSourceSubscription(id) => {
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
                        self.sources.pending_subscription_syncs =
                            self.sources.pending_subscription_syncs.saturating_add(1);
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
            SourceAction::RefreshAllSourceSubscriptions => {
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
                            self.sources.pending_subscription_syncs =
                                self.sources.pending_subscription_syncs.saturating_add(1);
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
            SourceAction::RemoveSourceSubscription(id) => {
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
            SourceAction::SetWatchSourceSearchQuery(query) => {
                self.watch.source_search_query = query;
            }
            SourceAction::TriggerWatchSourceCustomSearch => {
                let keyword = self.watch.source_search_query.trim().to_owned();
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
                        query.season = sub.season_context();
                    }
                    if let Some(e) = ep {
                        query = query.with_episode(e);
                    }
                    if self
                        .services
                        .submit_sources_query(sid, ep_num, query.clone())
                    {
                        self.sources.pending_queries =
                            self.sources.pending_queries.saturating_add(1);
                        self.sources.pending_target = Some((sid, ep_num));
                    } else if let Some(mut items) = self.services.query_sources(&query) {
                        self.apply_source_memory_bonus(sid, &mut items);
                        self.sources.subject_id = Some(sid);
                        self.sources.episode = Some(ep_num);
                        self.catalog.sources = items;
                    }
                }
            }
            SourceAction::SaveWatchSourceAlias => {
                let sid = self.playback.subject_id;
                let alias = self.watch.source_search_query.trim().to_owned();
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
            SourceAction::SetWatchSourceProtocolFilter(proto) => {
                self.watch.source_protocol_filter = proto;
            }
            SourceAction::SetWatchSourceResolutionFilter(res) => {
                self.watch.source_resolution_filter = res;
            }
            SourceAction::SetWatchSourceSubtitleFilter(sub) => {
                self.watch.source_subtitle_filter = sub;
            }
            SourceAction::SetWatchSourceFansubFilter(fansub) => {
                self.watch.source_fansub_filter = fansub;
            }
            SourceAction::ClearWatchSourceFilters => {
                self.watch.source_protocol_filter = None;
                self.watch.source_resolution_filter = None;
                self.watch.source_subtitle_filter = None;
                self.watch.source_fansub_filter = None;
            }
            SourceAction::ToggleWatchSourceAdvanced => {
                self.watch.source_advanced_open = !self.watch.source_advanced_open;
            }
            SourceAction::ToggleWatchSourceFilters => {
                self.watch.source_filters_open = !self.watch.source_filters_open;
            }
            SourceAction::SetPreferredFansubGroups(raw) => {
                self.settings.preferred_fansub_groups = parse_comma_list(&raw);
                self.services.on_source_preferences_changed(&self.settings);
                let _ = save_settings(&self.paths, &self.settings);
            }
            SourceAction::SetPreferredSubtitleLangs(raw) => {
                self.settings.preferred_subtitle_langs = parse_comma_list(&raw);
                self.services.on_source_preferences_changed(&self.settings);
                let _ = save_settings(&self.paths, &self.settings);
            }
        }
    }
}
