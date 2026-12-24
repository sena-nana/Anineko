//! Collections, episode check-ins, reviews and watch history.

use std::path::Path;

use anineko_core::{CollectionStatus, EpisodeStatus};

use crate::actions::{PlaybackAction, TrackingAction};
use crate::formatters::*;
use crate::state::AninekoApp;
use crate::types::*;

impl AninekoApp {
    pub(super) fn dispatch_tracking(&mut self, action: TrackingAction) {
        match action {
            TrackingAction::UpdateSubjectReview {
                subject_id,
                rate,
                comment,
                tags,
            } => {
                let clean_rate = rate.filter(|&r| (1..=10).contains(&r));
                let clean_comment = comment
                    .map(|c| c.trim().to_owned())
                    .filter(|c| !c.is_empty());
                let clean_tags: Vec<String> = tags
                    .into_iter()
                    .map(|t| t.trim().to_owned())
                    .filter(|t| !t.is_empty())
                    .collect();
                let (status, subject_clone) = if let Some(subject) = self.subject_mut(subject_id) {
                    let status = subject
                        .collection
                        .unwrap_or(anineko_core::CollectionStatus::Watching);
                    subject.collection = Some(status);
                    subject.user_rate = clean_rate;
                    subject.user_comment = clean_comment.clone();
                    subject.user_tags = clean_tags.clone();
                    (status, Some(subject.clone()))
                } else {
                    (anineko_core::CollectionStatus::Watching, None)
                };
                self.bump_catalog_revision();
                if let Some(sub) = &subject_clone
                    && !is_synthetic_local_subject_id(subject_id)
                {
                    self.services.ensure_cached_subject(sub);
                }
                if !self.settings.bangumi.connected {
                    self.local_tracking.collections.insert(subject_id, status);
                    self.save_local_tracking();
                }
                if !is_synthetic_local_subject_id(subject_id) {
                    self.services.on_subject_review_updated(
                        subject_id,
                        status,
                        clean_rate,
                        clean_comment,
                        clean_tags,
                    );
                }
                self.push_toast("已保存评分与短评", None, ToastSeverity::Success);
            }
            TrackingAction::SetCollectionTab(status) => {
                self.tracking.collection_tab = status;
                self.tracking.show_history = false;
                self.tracking.visible_limit = 36;
            }
            TrackingAction::OpenTrackingHistoryTab => {
                self.tracking.show_history = true;
            }
            TrackingAction::SetTrackingViewMode(mode) => {
                self.tracking.view_mode = mode;
            }
            TrackingAction::SetSubjectCollection { subject_id, status } => {
                let is_cloud = self.settings.bangumi.connected;
                let before = self.subject(subject_id).and_then(|s| s.collection);
                let subject_clone = if let Some(subject) = self.subject_mut(subject_id) {
                    subject.collection = Some(status);
                    Some(subject.clone())
                } else {
                    None
                };
                if let Some(subject) = subject_clone {
                    let title = subject.display_title().to_owned();
                    self.bump_catalog_revision();
                    if !is_synthetic_local_subject_id(subject_id)
                        && (is_cloud || !self.services.is_live_bangumi_service())
                    {
                        self.services.ensure_cached_subject(&subject);
                        self.services.on_collection_updated(subject_id, status);
                    }
                    if !is_cloud {
                        self.local_tracking.collections.insert(subject_id, status);
                        self.local_tracking
                            .cached_subjects
                            .insert(subject_id, subject);
                        self.save_local_tracking();
                    }
                    let detail = if is_cloud {
                        Some("已保存本地，正在同步至 Bangumi".into())
                    } else if self.services.is_live_bangumi_service() {
                        Some("已保存至本地追番（登录 Bangumi 后可云同步）".into())
                    } else {
                        Some("离线预览模式：仅更新本地状态".into())
                    };
                    self.push_toast(
                        format!("已将《{title}》标记为「{}」", status.label_zh()),
                        detail,
                        ToastSeverity::Success,
                    );
                    self.sync_follow_rule(subject_id, before, Some(status));
                    if status == CollectionStatus::Watching {
                        self.follow(FollowTarget::Subject(subject_id));
                    }
                }
            }
            TrackingAction::SetEpisodeStatus {
                subject_id,
                episode_id,
                status,
            } => {
                let is_cloud = self.settings.bangumi.connected;
                let updated = self.mutate_episode_status(subject_id, episode_id, status);
                if let Some((title, ep_num)) = updated {
                    if let Some(sub) = self.subject(subject_id).cloned()
                        && (is_cloud || !self.services.is_live_bangumi_service())
                    {
                        self.services.ensure_cached_subject(&sub);
                    }
                    if !is_synthetic_local_subject_id(subject_id)
                        && (is_cloud || !self.services.is_live_bangumi_service())
                    {
                        self.services
                            .on_episode_status_updated(subject_id, episode_id, status);
                    }
                    if !is_cloud {
                        self.local_tracking.set_episode_watched(
                            subject_id,
                            episode_id,
                            status == EpisodeStatus::Watched,
                        );
                        if let Some(sub) = self.subject(subject_id).cloned() {
                            if let Some(col) = sub.collection {
                                self.local_tracking.collections.insert(subject_id, col);
                            }
                            self.local_tracking.cached_subjects.insert(subject_id, sub);
                        }
                        self.save_local_tracking();
                    }
                    let detail = if is_cloud {
                        Some("已保存本地，正在同步至 Bangumi".into())
                    } else if self.services.is_live_bangumi_service() {
                        Some("已保存至本地追番进度".into())
                    } else {
                        Some("离线预览模式：仅更新本地进度".into())
                    };
                    self.push_toast(
                        format!(
                            "《{title}》第 {} 话 → {}",
                            format_ep(ep_num),
                            status.label_zh()
                        ),
                        detail,
                        ToastSeverity::Success,
                    );
                }
            }
            TrackingAction::QuickCheckInNext(subject_id) => {
                let next_ep = self
                    .subject(subject_id)
                    .and_then(|s| s.next_episode())
                    .map(|ep| ep.id);
                if let Some(episode_id) = next_ep {
                    self.dispatch(TrackingAction::SetEpisodeStatus {
                        subject_id,
                        episode_id,
                        status: EpisodeStatus::Watched,
                    });
                } else {
                    self.push_toast("已放送集数全部看过", None, ToastSeverity::Info);
                }
            }
            TrackingAction::FollowAllAiring => self.follow(FollowTarget::AllAiring),
            TrackingAction::SetFollowMode(mode) => {
                self.settings.follow_mode = Some(mode);
                self.persist_settings_quiet();
                if let Some(target) = self.tracking.follow_prompt.take() {
                    self.follow(target);
                }
            }
            TrackingAction::SetSubjectFollowMode { subject_id, mode } => {
                self.set_subject_follow_mode(subject_id, mode);
            }
            TrackingAction::CloseFollowPrompt => self.tracking.follow_prompt = None,
            TrackingAction::ResumeWatchHistory(entry_id) => {
                if let Some(entry) = self
                    .watch_history
                    .iter()
                    .find(|e| e.id == entry_id)
                    .cloned()
                {
                    let entry_local_exists = entry
                        .local_path
                        .as_deref()
                        .filter(|p| Path::new(p).is_file());
                    if let Some(sid) = entry.subject_id {
                        if let Some(ep_id) = entry.episode_id {
                            self.local_tracking
                                .set_resume(sid, ep_id, entry.position_secs);
                        }
                        if let Some(sub) = self.subject(sid) {
                            let catalog_ep_has_local_file = sub
                                .episodes
                                .iter()
                                .find(|ep| {
                                    entry.episode_id == Some(ep.id)
                                        || (ep.number - entry.episode_number).abs() < 0.05
                                })
                                .and_then(|ep| ep.local_path.as_deref())
                                .is_some_and(|p| Path::new(p).is_file());
                            if !catalog_ep_has_local_file && let Some(path) = entry_local_exists {
                                self.play_local_file(
                                    Some(sid),
                                    &entry.title,
                                    entry.episode_number,
                                    path,
                                );
                                return;
                            }
                            self.dispatch(PlaybackAction::PlayEpisode {
                                subject_id: sid,
                                episode_id: entry.episode_id,
                                source_id: None,
                            });
                            return;
                        }
                    }
                    if let Some(path) = entry_local_exists {
                        self.play_local_file(
                            entry.subject_id,
                            &entry.title,
                            entry.episode_number,
                            path,
                        );
                    } else {
                        self.push_toast(
                            "无法恢复观看",
                            Some("本地文件不存在或条目未加载".into()),
                            ToastSeverity::Warning,
                        );
                    }
                }
            }
            TrackingAction::RemoveWatchHistoryEntry(entry_id) => {
                self.watch_history.retain(|e| e.id != entry_id);
                self.save_watch_history();
            }
            TrackingAction::ClearWatchHistory => {
                self.watch_history.clear();
                self.save_watch_history();
                self.push_toast("已清空观看历史记录", None, ToastSeverity::Info);
            }
            TrackingAction::ConfirmMergeLocalToBangumi => {
                self.confirm_merge_local_to_bangumi();
            }
            TrackingAction::DismissLocalBangumiMerge => {
                self.account.pending_local_merge = None;
            }
            TrackingAction::LoadMoreTracking => {
                self.tracking.visible_limit = self.tracking.visible_limit.saturating_add(36);
            }
            TrackingAction::LoadMoreDetailEpisodes => {
                self.watch.detail_episode_limit =
                    self.watch.detail_episode_limit.saturating_add(48);
            }
        }
    }
}
