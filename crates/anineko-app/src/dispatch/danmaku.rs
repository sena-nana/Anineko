//! Danmaku display, provider credentials and local comments.

use std::path::Path;

use anineko_core::DanmakuFilterRule;

use crate::actions::DanmakuAction;
use crate::state::AninekoApp;
use crate::types::*;

impl AninekoApp {
    pub(super) fn dispatch_danmaku(&mut self, action: DanmakuAction) {
        match action {
            DanmakuAction::ToggleDanmaku => {
                let next = !self.settings.danmaku.enabled;
                self.dispatch(DanmakuAction::SetDanmakuEnabled(next));
                self.set_watch_osd(if next {
                    "弹幕已开启"
                } else {
                    "弹幕已关闭"
                });
            }
            DanmakuAction::SetDanmakuEnabled(enabled) => {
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
            DanmakuAction::SetDanmakuOpacity(opacity) => {
                self.settings.danmaku.opacity = opacity.clamp(0.15, 1.0);
                self.sync_danmaku_engine_settings();
                self.push_danmaku_overlay(true);
                self.persist_settings_quiet();
            }
            DanmakuAction::SetDanmakuDensity(density) => {
                self.settings.danmaku.density = density.clamp(0.15, 1.0);
                self.sync_danmaku_engine_settings();
                self.push_danmaku_overlay(true);
                self.persist_settings_quiet();
            }
            DanmakuAction::SetDanmakuFontSize(font_size) => {
                self.settings.danmaku.font_size = font_size.clamp(14, 48);
                self.sync_danmaku_engine_settings();
                self.push_danmaku_overlay(true);
                self.persist_settings_quiet();
            }
            DanmakuAction::SetDanmakuModeFilter {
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
            DanmakuAction::SetDanmakuApiBaseUrl(url) => {
                let trimmed = url.trim().trim_end_matches('/').to_owned();
                if !trimmed.is_empty() {
                    self.settings.danmaku.api_base_url = trimmed;
                    self.persist_settings_quiet();
                }
            }
            DanmakuAction::SetDanmakuAppId(app_id) => {
                let trimmed = app_id.trim().to_owned();
                self.settings.danmaku.app_id = (!trimmed.is_empty()).then_some(trimmed);
                self.persist_settings_quiet();
            }
            DanmakuAction::SetDanmakuAppSecret(app_secret) => {
                let trimmed = app_secret.trim().to_owned();
                self.settings.danmaku.app_secret = (!trimmed.is_empty()).then_some(trimmed);
                self.persist_settings_quiet();
            }
            DanmakuAction::SetDanmakuRuleDraftKind(kind) => {
                self.danmaku_rule_draft.0 = kind;
                self.danmaku_rule_error = None;
            }
            DanmakuAction::SetDanmakuRuleDraftPattern(pattern) => {
                self.danmaku_rule_draft.1 = pattern;
            }
            DanmakuAction::AddDanmakuRule => self.add_danmaku_rule(),
            DanmakuAction::SetDanmakuRuleEnabled { id, enabled } => {
                let rules = &mut self.settings.danmaku.filter_rules;
                if let Some(rule) = rules.iter_mut().find(|rule| rule.id == id) {
                    rule.enabled = enabled;
                    self.apply_danmaku_rules();
                }
            }
            DanmakuAction::RemoveDanmakuRule(id) => {
                self.settings
                    .danmaku
                    .filter_rules
                    .retain(|rule| rule.id != id);
                self.apply_danmaku_rules();
            }
            DanmakuAction::ImportLocalDanmakuFile(path) => {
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
            DanmakuAction::SendLocalDanmaku(text) => {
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
            DanmakuAction::ReloadDanmaku => {
                if !self.settings.danmaku.enabled {
                    self.settings.danmaku.enabled = true;
                }
                self.trigger_danmaku_fetch_for_active_episode(true);
            }
        }
    }

    fn add_danmaku_rule(&mut self) {
        let (kind, pattern) = (self.danmaku_rule_draft.0, self.danmaku_rule_draft.1.trim());
        if pattern.is_empty() {
            return;
        }
        let rules = &self.settings.danmaku.filter_rules;
        if rules
            .iter()
            .any(|rule| rule.kind == kind && rule.pattern == pattern)
        {
            self.danmaku_rule_error = Some("这条规则已经存在".to_owned());
            return;
        }
        let next = rules
            .iter()
            .filter_map(|rule| rule.id.strip_prefix("rule-")?.parse::<u64>().ok())
            .max()
            .map_or(1, |last| last + 1);
        let rule = DanmakuFilterRule {
            id: format!("rule-{next}"),
            enabled: true,
            kind,
            pattern: pattern.to_owned(),
            case_sensitive: false,
        };
        if anineko_danmaku::DanmakuFilter::new()
            .apply_rule(&rule)
            .is_err()
        {
            self.danmaku_rule_error = Some("正则表达式无效".to_owned());
            return;
        }
        self.settings.danmaku.filter_rules.push(rule);
        self.danmaku_rule_draft.1.clear();
        self.danmaku_rule_error = None;
        self.apply_danmaku_rules();
    }

    fn apply_danmaku_rules(&mut self) {
        self.sync_danmaku_engine_settings();
        self.push_danmaku_overlay(true);
        self.persist_settings_quiet();
    }
}
