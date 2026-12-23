//! Auto-follow (RSS) rules and polling.

use crate::actions::RssAction;
use crate::formatters::*;
use crate::state::AninekoApp;
use crate::types::*;

impl AninekoApp {
    pub(super) fn dispatch_rss(&mut self, action: RssAction) {
        match action {
            RssAction::QuickFollowCurrentAnimeRss => {
                let sid = self.active_watch_subject().id;
                let ep_hint = self.playback.episode_number.max(1.0);
                self.quick_follow_anime_rss(sid, ep_hint);
            }
            RssAction::QuickFollowAnimeRss(subject_id) => {
                let ep_hint = if self.playback.subject_id == subject_id {
                    self.playback.episode_number.max(1.0)
                } else {
                    1.0
                };
                self.quick_follow_anime_rss(subject_id, ep_hint);
            }
            RssAction::OpenRssRuleDialog(rule_id) => {
                self.rss_editing_rule = rule_id
                    .as_deref()
                    .and_then(|id| self.rss_store.rules.iter().find(|r| r.id == id).cloned());
                self.rss_rule_dialog_open = true;
            }
            RssAction::CloseRssRuleDialog => {
                self.rss_rule_dialog_open = false;
                self.rss_editing_rule = None;
            }
            RssAction::SaveRssRule(boxed_rule) => {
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
            RssAction::DeleteRssRule(rule_id) => {
                let prev = self.rss_store.rules.len();
                self.rss_store.rules.retain(|r| r.id != rule_id);
                if self.rss_store.rules.len() != prev {
                    self.save_rss_store();
                    self.push_toast("已删除 RSS 追新规则", None, ToastSeverity::Info);
                }
            }
            RssAction::ToggleRssRuleEnabled(rule_id) => {
                if let Some(rule) = self.rss_store.rules.iter_mut().find(|r| r.id == rule_id) {
                    rule.enabled = !rule.enabled;
                    self.save_rss_store();
                }
            }
            RssAction::TriggerRssCheckNow => {
                self.trigger_rss_poll_now(true);
            }
            RssAction::SetRssPollIntervalMins(mins) => {
                self.rss_store.poll_interval_mins = mins.clamp(5, 360);
                self.save_rss_store();
            }
            RssAction::SetRssWindowsNotifications(enabled) => {
                self.rss_store.windows_notifications_enabled = enabled;
                self.save_rss_store();
            }
        }
    }
}
